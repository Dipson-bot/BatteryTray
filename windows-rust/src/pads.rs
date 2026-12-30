//! Game controllers that give Windows no battery percentage: PlayStation and Nintendo Switch controllers carry it in
//! their input reports, Xbox controllers tell XInput. Nothing here changes how a controller talks to games.
use crate::devices::*;
use std::ffi::c_void;
use windows::Win32::{Devices::HumanInterfaceDevice::*, Foundation::*, Storage::FileSystem::*, UI::Input::XboxController::*};

/// Battery level and whether it is charging.
type Level = (i32, bool);

/// USB vendor and product ID -> name.
fn known(vendor: u16, product: u16) -> Option<&'static str> {
    Some(match (vendor, product) {
        (0x054C, 0x05C4 | 0x09CC | 0x0BA0) => "DualShock 4", // 0BA0: Sony's wireless adapter
        (0x054C, 0x0CE6) => "DualSense",
        (0x054C, 0x0DF2) => "DualSense Edge",
        (0x057E, 0x2006) => "Joy-Con (L)",
        (0x057E, 0x2007) => "Joy-Con (R)",
        (0x057E, 0x2009) => "Switch Pro Controller",
        (0x057E, 0x2017) => "SNES Controller",
        (0x057E, 0x2019) => "N64 Controller",
        _ => return None,
    })
}

/// Vendor and product ID in a HID path: "vid_054c&pid_0ce6" over USB, "vid&0002054c_pid&0ce6" over Bluetooth.
fn ids(path: &str) -> Option<(u16, u16)> {
    let p = path.to_ascii_lowercase();
    let after = |tag: &str| { let at = p.find(tag)? + tag.len() + 1; p.get(at..).map(|s| s.chars().take_while(char::is_ascii_hexdigit).collect::<String>()) };
    let last4 = |s: String| u16::from_str_radix(s.get(s.len().checked_sub(4)?..)?, 16).ok();
    Some((last4(after("vid")?)?, last4(after("pid")?)?))
}

/// The battery in a PlayStation input report. Over Bluetooth a controller starts with a short report without it;
/// games and Steam switch it to the full one, and it is left at that: switching it here would confuse older games.
fn playstation(b: &[u8], usb: bool, product: u16) -> Option<Level> {
    if matches!(product, 0x05C4 | 0x09CC | 0x0BA0) {
        let at = match (usb, b.first()?) { (true, 0x01) => 30, (false, 0x11) => 32, _ => return None };
        let (status, more) = (*b.get(at)?, *b.get(at + 1)?);
        if product == 0x0BA0 && more & 4 != 0 { return None } // the adapter without a controller
        let (n, cable) = ((status & 15) as i32, status & 16 != 0);
        return match (cable, n) { (_, 0..=9) => Some((n * 10 + 5, cable)), (false, _) | (true, 10 | 11) => Some((100, cable)), _ => None };
    }
    let at = match (usb, b.first()?) { (true, 0x01) => 53, (false, 0x31) => 54, _ => return None };
    let status = *b.get(at)?;
    let pct = ((status & 15) as i32 * 10 + 5).min(100);
    match status >> 4 { 0 => Some((pct, false)), 1 => Some((pct, true)), 2 => Some((100, true)), _ => None }
}

/// The battery in a Switch input report: five steps.
fn switch(b: &[u8]) -> Option<Level> {
    if !matches!(b.first()?, 0x21 | 0x30 | 0x31) { return None }
    let n = b.get(2)? >> 4;
    Some((*[5, 10, 35, 70, 100].get(n as usize >> 1)?, n & 1 != 0))
}

fn read(path: &str, vendor: u16, product: u16) -> Option<(Level, bool, String)> {
    let nintendo = vendor == 0x057E;
    let h = open(path, GENERIC_READ.0 | if nintendo { GENERIC_WRITE.0 } else { 0 }, FILE_FLAG_OVERLAPPED)?;
    let caps = h.caps()?;
    if caps.UsagePage != 1 || !matches!(caps.Usage, 4 | 5) { return None }
    let usb = path.to_ascii_lowercase().contains("vid_");
    let size = caps.InputReportByteLength as usize;
    let look = |wait| (0..4).map_while(|_| h.read(size, wait)).find_map(|b| if nintendo { switch(&b) } else { playstation(&b, usb, product) });
    let mut level = look(150);
    if level.is_none() && nintendo && !usb {
        // in its simple mode it only reports buttons: ask for its device info, the answer includes the battery
        let mut tx = vec![0u8; (caps.OutputReportByteLength as usize).max(49)];
        tx[..11].copy_from_slice(&[1, 0, 0, 1, 0x40, 0x40, 0, 1, 0x40, 0x40, 2]);
        h.write(&tx, 300);
        level = look(300);
    }
    Some((level?, usb, address(&h, usb, product, caps.FeatureReportByteLength as usize)))
}

/// Its Bluetooth address, so it is one device on the cable and off it; "" when it does not say.
fn address(h: &Handle, usb: bool, product: u16, feature_size: usize) -> String {
    if usb {
        let id = match product { 0x05C4 | 0x09CC => 0x12, 0x0CE6 | 0x0DF2 => 0x09, _ => return String::new() };
        let mut b = vec![0u8; feature_size.max(64)];
        b[0] = id;
        if !unsafe { HidD_GetFeature(h.0, b.as_mut_ptr() as *mut c_void, b.len() as u32) } || b[1..7] == [0; 6] { return String::new() }
        return b[1..7].iter().rev().map(|x| format!("{x:02x}")).collect();
    }
    let mut s = [0u16; 128];
    if !unsafe { HidD_GetSerialNumberString(h.0, s.as_mut_ptr() as *mut c_void, 256) } { return String::new() }
    let s: String = crate::from_wide(&s).chars().filter(char::is_ascii_hexdigit).collect();
    if s.len() == 12 { s.to_lowercase() } else { String::new() }
}

/// Wireless Xbox controllers by XInput's four levels; a wired one has no battery to show.
fn xbox() -> Vec<i32> {
    (0..4).filter_map(|i| {
        let mut b = XINPUT_BATTERY_INFORMATION::default();
        let ok = unsafe { XInputGetBatteryInformation(i, BATTERY_DEVTYPE_GAMEPAD, &mut b) } == 0;
        (ok && matches!(b.BatteryType, BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH)).then(|| xbox_level(b.BatteryLevel.0))
    }).collect()
}
fn xbox_level(n: u8) -> i32 { [5, 25, 60, 100][n.min(3) as usize] }

/// Adds the controllers to the Bluetooth devices found, without listing one twice.
pub fn add(found: &mut Vec<Bt>, quiet: &[Quiet]) {
    for path in interfaces(unsafe { &HidD_GetHidGuid() }) {
        let Some((vendor, product)) = ids(&path) else { continue };
        let Some(name) = known(vendor, product) else { continue };
        let Some(((pct, charging), usb, address)) = read(&path, vendor, product) else { continue };
        if !address.is_empty() && found.iter().any(|b| b.address == address) { continue }
        let via = if product == 0x0BA0 { "Wireless adapter" } else if usb { "USB" } else { "Bluetooth" };
        push(found, address, name, via, pct, charging);
    }
    add_xbox(found, quiet, xbox());
}

fn add_xbox(found: &mut Vec<Bt>, quiet: &[Quiet], levels: Vec<i32>) {
    let is_xbox = |n: &str| n.to_lowercase().contains("xbox");
    // the ones Windows already gives a percentage for are in XInput's list too
    let listed = found.iter().filter(|b| is_xbox(&b.name)).count();
    let mut silent = quiet.iter().filter(|q| is_xbox(&q.name));
    for pct in levels.into_iter().skip(listed) {
        match silent.next() {
            Some(q) => push(found, q.address.clone(), &q.name, "Bluetooth", pct, false),
            None => push(found, String::new(), "Xbox Controller", "Wireless", pct, false),
        }
    }
}

fn push(found: &mut Vec<Bt>, address: String, name: &str, via: &'static str, pct: i32, charging: bool) {
    numbered(found, Bt { address, name: name.into(), pct, hands_free: false, via, charging, kind: Some(Kind::Gamepad), can_disconnect: false });
}

/// Two devices of one name get a number.
pub fn numbered(found: &mut Vec<Bt>, mut b: Bt) {
    let same = found.iter().filter(|f| f.name == b.name || f.name.starts_with(&format!("{} #", b.name))).count();
    if same > 0 { b.name = format!("{} #{}", b.name, same + 1) }
    found.push(b);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report(len: usize, set: &[(usize, u8)]) -> Vec<u8> { let mut b = vec![0; len]; set.iter().for_each(|(i, v)| b[*i] = *v); b }

    #[test] fn paths() {
        assert_eq!(ids(r"\\?\hid#vid_054c&pid_0ce6&mi_03#8&2f5#{4d1e55b2}"), Some((0x054C, 0x0CE6)));
        assert_eq!(ids(r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&09cc#9&1#{4d1e55b2}"), Some((0x054C, 0x09CC)));
        assert_eq!(ids(r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02045e_pid&0b13_rev&0509#1"), Some((0x045E, 0x0B13)));
        assert_eq!(ids(r"\\?\hid#converteddevice&col01#5"), None);
    }
    #[test] fn dualshock4() {
        let pad = |len, id, at: usize, status| playstation(&report(len, &[(0, id), (at, status)]), len == 64, 0x09CC);
        assert_eq!(pad(64, 1, 30, 0x18), Some((85, true))); // on the cable
        assert_eq!(pad(64, 1, 30, 0x1B), Some((100, true))); // full
        assert_eq!(pad(547, 0x11, 32, 0x03), Some((35, false)));
        assert_eq!(pad(547, 0x01, 32, 0x03), None); // the short report
        assert_eq!(pad(64, 1, 30, 0x1F), None); // battery error
        assert_eq!(playstation(&report(64, &[(0, 1), (30, 5), (31, 4)]), true, 0x0BA0), None); // adapter alone
        assert_eq!(playstation(&[0x11, 0], false, 0x09CC), None);
    }
    #[test] fn dualsense() {
        let pad = |len, id, at: usize, status| playstation(&report(len, &[(0, id), (at, status)]), len == 64, 0x0CE6);
        assert_eq!(pad(64, 1, 53, 0x16), Some((65, true)));
        assert_eq!(pad(78, 0x31, 54, 0x0A), Some((100, false)));
        assert_eq!(pad(78, 0x31, 54, 0x2A), Some((100, true)));
        assert_eq!(pad(78, 0x01, 54, 0x05), None);
        assert_eq!(pad(78, 0x31, 54, 0xF5), None);
    }
    #[test] fn nintendo() {
        assert_eq!(switch(&[0x30, 7, 0x8E, 0]), Some((100, false)));
        assert_eq!(switch(&[0x21, 7, 0x50, 0]), Some((35, true)));
        assert_eq!(switch(&[0x30, 7, 0x20, 0]), Some((10, false)));
        assert_eq!(switch(&[0x3F, 0, 0x80, 0]), None);
        assert_eq!(switch(&[]), None);
    }
    #[test] fn xbox_is_listed_once() {
        let names = |f: &[Bt]| f.iter().map(|b| format!("{} {}", b.name, b.pct)).collect::<Vec<_>>();
        let mut f = vec![];
        push(&mut f, "a1".into(), "Xbox Wireless Controller", "Bluetooth", 80, false);
        add_xbox(&mut f, &[], vec![100]); // the same one
        assert_eq!(names(&f), ["Xbox Wireless Controller 80"]);
        let mut f = vec![];
        add_xbox(&mut f, &[Quiet { address: "b2".into(), name: "Xbox Wireless Controller".into() }], vec![60, 25, 100]);
        assert_eq!(names(&f), ["Xbox Wireless Controller 60", "Xbox Controller 25", "Xbox Controller #2 100"]);
        assert_eq!(f[0].address, "b2");
        assert_eq!([0, 1, 2, 3, 9].map(xbox_level), [5, 25, 60, 100, 100]);
    }
}
