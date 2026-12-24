//! Devices and the read-only queries behind them. Bluetooth is read from Windows' own device properties, which is
//! far lighter than loading the Bluetooth runtime; the HS6219 2.4 GHz receiver is asked over HID.
use crate::{from_wide, history::*};
use std::{ffi::c_void, mem::size_of};
use windows::{core::*, Win32::{
    Devices::{Bluetooth::*, DeviceAndDriverInstallation::*, HumanInterfaceDevice::*, Properties::*},
    Foundation::*, Storage::FileSystem::*, System::{IO::*, Threading::*},
}};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Mouse, Keyboard, Headset, Gamepad, Speaker, Pen, Phone, Other }

impl Kind {
    pub fn glyph(self) -> &'static str { // Segoe Fluent Icons
        match self {
            Kind::Mouse => "\u{E962}", Kind::Keyboard => "\u{E765}", Kind::Headset => "\u{E7F6}", Kind::Gamepad => "\u{E7FC}",
            Kind::Speaker => "\u{E7F5}", Kind::Pen => "\u{E70F}", Kind::Phone => "\u{E8EA}", Kind::Other => "\u{E702}",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Mouse => "Mouse", Kind::Keyboard => "Keyboard", Kind::Headset => "Headphones", Kind::Gamepad => "Controller",
            Kind::Speaker => "Speaker", Kind::Pen => "Pen", Kind::Phone => "Phone", Kind::Other => "Device",
        }
    }
    /// Until the device says what it is, guess from its name (and hands-free = audio).
    pub fn guess(name: &str, hands_free: bool) -> Kind {
        let n = format!(" {} ", name.to_lowercase());
        let has = |w: &[&str]| w.iter().any(|x| n.contains(x));
        if has(&["keyboard", " kb ", " keys", "keychron"]) { Kind::Keyboard }
        else if has(&["mouse", " mice"]) { Kind::Mouse }
        else if has(&["controller", "gamepad", "xbox", "dualsense", "dualshock", "joy-con", "8bitdo", "wireless controller"]) { Kind::Gamepad }
        else if has(&[" pen ", "stylus", "pencil"]) { Kind::Pen }
        else if has(&["speaker", "soundbar", " boom", " flip", " charge "]) { Kind::Speaker }
        else if has(&["bud", "pods", "headset", "headphone", "earphone", " tws", " wh-", " wf-", "audio"]) { Kind::Headset }
        else if has(&["phone", " galaxy s", " pixel "]) { Kind::Phone }
        else if hands_free { Kind::Headset } else { Kind::Other }
    }
}

pub type Specs = Vec<(&'static str, String)>;

/// One battery-powered device: the 2.4 GHz mouse, or any connected Bluetooth device that reports a battery.
pub struct Device {
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub via: &'static str,
    pub pct: i32,
    pub charging: bool,
    pub asleep: bool,
    pub hist: History,
    pub address: String, // Bluetooth address (12 hex digits); "" for the receiver's mouse on 2.4 GHz
    pub specs: Specs,
    pub specs_at: Ticks, // when specs were last asked for
    pub kind_from_device: bool, // kind reported by the device itself, not guessed from the name
}

impl Device {
    pub fn state(&self) -> &'static str { if self.charging { "Charging" } else if self.asleep { "Asleep" } else { "In use" } }
    /// "Keyboard · Bluetooth · In use", without the type when the name already says it.
    pub fn subtitle(&self) -> String {
        let kind = if self.name.eq_ignore_ascii_case(self.kind.name()) { String::new() } else { format!("{} · ", self.kind.name()) };
        format!("{kind}{} · {}", self.via, self.state())
    }
}

/// "Ultima atom 520 pro Hands-Free AG" -> "Ultima atom 520 pro"
pub fn clean_name(name: &str) -> String {
    let low = name.to_ascii_lowercase(); // keeps byte positions
    for tail in [" hands-free ag", " hands-free", " avrcp transport", " stereo", " le"] {
        if low.ends_with(tail) { return name[..name.len() - tail.len()].trim().into() }
    }
    name.trim().into()
}

// ---- Bluetooth ----

pub struct Bt { pub address: String, pub name: String, pub pct: i32, pub hands_free: bool, pub via: &'static str, pub charging: bool, pub kind: Option<Kind> }
pub struct Quiet { pub address: String, pub name: String } // connected, but gives Windows no battery level

const BATTERY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5), pid: 2 }; // the % Windows shows in Settings
const CONNECTED: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x83DA6326_97A6_4088_9453_A1923F573B29), pid: 15 };
const NAME: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid: 10 };

/// Splits a "a\0b\0\0" list.
fn list(b: &[u16]) -> Vec<String> { b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect() }

fn device_ids(enumerator: PCWSTR) -> Vec<String> {
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    unsafe {
        let mut n = 0;
        if CM_Get_Device_ID_List_SizeW(&mut n, enumerator, flags) != CR_SUCCESS || n == 0 { return vec![] }
        let mut buf = vec![0u16; n as usize + 256]; // room for a device that appears in between
        if CM_Get_Device_ID_ListW(enumerator, &mut buf, flags) != CR_SUCCESS { return vec![] }
        list(&buf)
    }
}

fn prop(id: &str, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    unsafe {
        let (mut node, mut ty, mut len) = (0, DEVPROPTYPE(0), 1024u32);
        if CM_Locate_DevNodeW(&mut node, &HSTRING::from(id), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS { return None }
        let mut buf = vec![0u8; len as usize];
        if CM_Get_DevNode_PropertyW(node, key, &mut ty, Some(buf.as_mut_ptr()), &mut len, 0) != CR_SUCCESS { return None }
        buf.truncate(len as usize);
        Some(buf)
    }
}
fn connected(id: &str) -> bool { prop(id, &CONNECTED).is_some_and(|b| b.first().is_some_and(|v| *v != 0)) }
fn name(id: &str) -> String {
    let b = prop(id, &NAME).unwrap_or_default();
    from_wide(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).trim().into()
}

/// The 12 hex digits of a Bluetooth address inside a device id, between "_" or "&" and "_", "\" or the end.
fn address(id: &str) -> Option<String> {
    let b = id.as_bytes();
    (1..b.len().saturating_sub(11)).find(|&i| {
        matches!(b[i - 1], b'_' | b'&') && b[i..i + 12].iter().all(u8::is_ascii_hexdigit) && matches!(b.get(i + 12), None | Some(b'_' | b'\\'))
    }).map(|i| id[i..i + 12].to_ascii_lowercase())
}

/// What the Bluetooth stack knows about a paired classic device.
fn classic(addr: &str) -> Option<BLUETOOTH_DEVICE_INFO> {
    let mut i = BLUETOOTH_DEVICE_INFO { dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
    i.Address.Anonymous.ullLong = u64::from_str_radix(addr, 16).ok()?;
    unsafe { (BluetoothGetDeviceInfo(None, &mut i) == 0).then_some(i) }
}

/// Connected devices with a battery level (Bluetooth LE, classic hands-free audio, game controllers), and Bluetooth ones without.
pub fn bluetooth() -> (Vec<Bt>, Vec<Quiet>) {
    let (mut found, mut quiet): (Vec<Bt>, Vec<Quiet>) = (vec![], vec![]);
    for (enumerator, is_classic) in [(w!("BTHLE"), false), (w!("BTHENUM"), true)] {
        for id in device_ids(enumerator) {
            let up = id.to_ascii_uppercase();
            let is_device = up.starts_with("BTHLE\\DEV_") || up.starts_with("BTHENUM\\DEV_");
            if !is_device && !is_classic { continue }
            let Some(addr) = address(&id) else { continue };
            match prop(&id, &BATTERY).and_then(|b| b.first().copied()).filter(|p| *p <= 100) {
                // classic hands-free entries (earbuds, headsets) keep "connected" false even while connected: ask
                // the Bluetooth stack for the device's real state instead
                Some(pct) if connected(&id) || is_classic && classic(&addr).is_some_and(|i| i.fConnected.as_bool()) => {
                    if !found.iter().any(|b| b.address == addr) { found.push(Bt { name: name(&id), address: addr, pct: pct as i32, hands_free: is_classic, via: "Bluetooth", charging: false, kind: None }) }
                }
                None if is_device && connected(&id) && !quiet.iter().any(|q| q.address == addr) => quiet.push(Quiet { name: name(&id), address: addr }),
                _ => {}
            }
        }
    }
    crate::pads::add(&mut found, &quiet);
    crate::logitech::devices().into_iter().for_each(|d| crate::pads::numbered(&mut found, d));
    quiet.retain(|q| !found.iter().any(|b| b.address == q.address));
    (found, quiet)
}

/// Bluetooth address of a paired device by name, connected or not, or "".
pub fn paired_address(wanted: &str) -> String {
    device_ids(w!("BTHLE")).iter().find(|id| id.to_ascii_uppercase().starts_with("BTHLE\\DEV_") && name(id) == wanted).and_then(|id| address(id)).unwrap_or_default()
}

pub fn pretty_address(a: &str) -> String { a.to_uppercase().as_bytes().chunks(2).map(String::from_utf8_lossy).collect::<Vec<_>>().join(":") }

/// Bluetooth details: address, and for Bluetooth LE the Device Information service (manufacturer, model, firmware,
/// IDs) from Windows' cache, plus the device's own type (appearance / class of device).
pub fn bluetooth_specs(addr: &str) -> (Specs, Option<Kind>) {
    if addr.len() != 12 { return (vec![], None) }
    let mut r = vec![("Bluetooth address", pretty_address(addr))];
    let le = device_ids(w!("BTHLE")).iter().any(|id| id.to_ascii_uppercase().starts_with(&format!("BTHLE\\DEV_{}", addr.to_uppercase())));
    if le {
        r.push(("Connection", "Bluetooth Low Energy".into()));
        let mut kind = None;
        for (uuid, b) in gatt_values(addr) {
            let text = String::from_utf8_lossy(&b).trim_matches(['\0', ' ']).to_string();
            let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
            let label = match uuid {
                0x2A29 => "Manufacturer", 0x2A24 => "Model", 0x2A25 => "Serial number", 0x2A27 => "Hardware version",
                0x2A26 => "Firmware version", 0x2A28 => "Software version",
                0x2A50 if b.len() >= 7 => { // PnP ID: source, vendor, product, version
                    r.push(("Vendor / product ID", format!("{:04X}:{:04X} (version {:04X})", u16_at(1), u16_at(3), u16_at(5))));
                    continue;
                }
                0x2A01 if b.len() >= 2 => { // appearance: category 15 = input device
                    kind = match (u16_at(0) >> 6, u16_at(0) & 63) {
                        (15, 1) => Some(Kind::Keyboard), (15, 2) => Some(Kind::Mouse), (15, 3 | 4) => Some(Kind::Gamepad), (15, 5..=7) => Some(Kind::Pen),
                        (33, _) => Some(Kind::Speaker), (37, _) => Some(Kind::Headset), _ => None,
                    };
                    continue;
                }
                _ => continue,
            };
            if !text.is_empty() && !text.chars().any(char::is_control) { r.push((label, text)) }
        }
        return (r, kind);
    }
    let Some(info) = classic(addr) else { return (r, None) };
    let cod = info.ulClassofDevice;
    r.push(("Connection", "Bluetooth Classic".into()));
    let (major, minor) = (cod >> 8 & 31, cod >> 2 & 63);
    let (class, kind) = match major {
        1 => ("Computer", None),
        2 => ("Phone", Some(Kind::Phone)),
        4 => (match minor { 1 => "Audio / headset", 2 => "Audio / hands-free", 5 => "Audio / loudspeaker", 6 => "Audio / headphones", 7 => "Audio / portable speaker", 8 => "Audio / car", 10 => "Audio / hi-fi", _ => "Audio / video" }, Some(if matches!(minor, 5 | 7 | 8 | 10) { Kind::Speaker } else { Kind::Headset })),
        5 => match (minor & 15, cod & 0xC0) {
            (1 | 2, _) => ("Peripheral / game controller", Some(Kind::Gamepad)),
            (7, _) => ("Peripheral / pen", Some(Kind::Pen)),
            (_, 0x40) => ("Peripheral / keyboard", Some(Kind::Keyboard)),
            (_, 0x80) => ("Peripheral / mouse", Some(Kind::Mouse)),
            _ => ("Peripheral", None),
        },
        7 => ("Wearable", None),
        _ => ("Other", None),
    };
    r.push(("Device class", class.into()));
    (r, kind)
}

/// Every readable value of the Generic Access and Device Information services, by short id, from Windows' cache.
/// Windows gives each service its own device; values can only be read through that one.
fn gatt_values(addr: &str) -> Vec<(u16, Vec<u8>)> {
    let mut out = vec![];
    for path in interfaces(&GUID_BLUETOOTH_GATT_SERVICE_DEVICE_INTERFACE) {
        let low = path.to_ascii_lowercase();
        if !low.contains(&format!("_{addr}#")) || !(low.contains("{00001800-") || low.contains("{0000180a-")) { continue }
        let Some(h) = open(&path, FILE_GENERIC_READ.0, FILE_FLAGS_AND_ATTRIBUTES(0)) else { continue };
        unsafe {
            let (mut service, mut n) = ([BTH_LE_GATT_SERVICE::default()], 0);
            if BluetoothGATTGetServices(h.0, Some(&mut service), &mut n, 0).is_err() { continue }
            let _ = BluetoothGATTGetCharacteristics(h.0, Some(&service[0]), None, &mut n, 0); // asks for the count
            let mut chars = vec![BTH_LE_GATT_CHARACTERISTIC::default(); n as usize];
            if n == 0 || BluetoothGATTGetCharacteristics(h.0, Some(&service[0]), Some(&mut chars), &mut n, 0).is_err() { continue }
            for c in chars.iter().filter(|c| c.IsReadable && c.CharacteristicUuid.IsShortUuid) {
                let mut buf = [0u32; 160]; // u32: the value starts with its size; values are at most 512 bytes
                let v = buf.as_mut_ptr() as *mut BTH_LE_GATT_CHARACTERISTIC_VALUE;
                if BluetoothGATTGetCharacteristicValue(h.0, c, size_of_val(&buf) as u32, Some(v), None, 0).is_err() { continue }
                let bytes = std::slice::from_raw_parts((buf.as_ptr() as *const u8).add(4), (buf[0] as usize).min(512));
                out.push((c.CharacteristicUuid.Value.ShortUuid, bytes.to_vec()));
            }
        }
    }
    out
}

// ---- the HS6219 2.4 GHz receiver (32C2:0027) ----
// Vendor collection FF0F:0001: output report 0E <op> (16 bytes) -> input report 0E <op> ... (32 bytes).
// Only read queries are ever sent. Checked on real hardware.

pub struct Handle(pub HANDLE);
impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

pub fn open(path: &str, access: u32, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Option<Handle> {
    unsafe { CreateFileW(&HSTRING::from(path), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, flags, None).ok().map(Handle) }
}

pub fn interfaces(class: &GUID) -> Vec<String> {
    unsafe {
        let (mut n, present) = (0, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
        if CM_Get_Device_Interface_List_SizeW(&mut n, class, None, present) != CR_SUCCESS { return vec![] }
        let mut buf = vec![0u16; n as usize + 256]; // room for a device that appears in between
        if CM_Get_Device_Interface_ListW(class, None, &mut buf, present) != CR_SUCCESS { return vec![] }
        list(&buf)
    }
}

struct Dongle(Handle);

impl Dongle {
    /// None = no receiver plugged in.
    fn open() -> Option<Dongle> {
        interfaces(unsafe { &HidD_GetHidGuid() }).iter().filter(|p| p.to_ascii_lowercase().contains("vid_32c2&pid_0027")).find_map(|p| {
            let caps = open(p, 0, FILE_FLAGS_AND_ATTRIBUTES(0))?.caps()?;
            if (caps.UsagePage, caps.Usage) != (0xFF0F, 1) { return None }
            open(p, GENERIC_READ.0 | GENERIC_WRITE.0, FILE_FLAG_OVERLAPPED).map(Dongle)
        })
    }

    fn ask(&self, op: u8, timeout: u32) -> Option<[u8; 32]> {
        let mut tx = [0u8; 16];
        (tx[0], tx[1]) = (0x0E, op);
        // WriteFile got no reply in testing; the SET_REPORT path does.
        if !unsafe { HidD_SetOutputReport(self.0 .0, tx.as_ptr() as *const c_void, 16) } { return None }
        for _ in 0..5 {
            let rx: [u8; 32] = self.0.read(32, timeout)?.try_into().ok()?;
            if rx[0] == 0x0E && rx[1] == op { return Some(rx) }
        }
        None
    }

}

impl Handle {
    /// One input report of at most `size` bytes.
    pub fn read(&self, size: usize, timeout: u32) -> Option<Vec<u8>> {
        let mut rx = vec![0u8; size];
        let n = self.wait(timeout, |o| unsafe { ReadFile(self.0, Some(&mut rx), None, Some(o)) })?;
        rx.truncate(n);
        Some(rx)
    }
    pub fn write(&self, tx: &[u8], timeout: u32) { self.wait(timeout, |o| unsafe { WriteFile(self.0, Some(tx), None, Some(o)) }); }
    fn wait(&self, timeout: u32, start: impl FnOnce(*mut OVERLAPPED) -> Result<()>) -> Option<usize> {
        unsafe {
            let event = Handle(CreateEventW(None, true, false, None).ok()?);
            let mut n = 0;
            let mut o = OVERLAPPED { hEvent: event.0, ..Default::default() };
            if let Err(e) = start(&mut o) { if e.code() != ERROR_IO_PENDING.to_hresult() { return None } }
            if WaitForSingleObject(event.0, timeout) != WAIT_OBJECT_0 { let _ = CancelIoEx(self.0, Some(&o)); }
            GetOverlappedResult(self.0, &o, &mut n, true).ok()?; // also waits for a cancelled one to let go of the buffer
            Some(n as usize)
        }
    }
    pub fn caps(&self) -> Option<HIDP_CAPS> {
        unsafe {
            let (mut d, mut c) = (PHIDP_PREPARSED_DATA::default(), HIDP_CAPS::default());
            if !HidD_GetPreparsedData(self.0, &mut d) { return None }
            let ok = HidP_GetCaps(d, &mut c) == HIDP_STATUS_SUCCESS;
            HidD_FreePreparsedData(d);
            ok.then_some(c)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reading { pub pct: i32, pub online: bool, pub charging: bool }

/// b[8] & 0x7F = battery %, b[8] bit 7 = charging, b[9] bit 7 = mouse online (awake).
fn parse(b: &[u8; 32]) -> Reading { Reading { pct: (b[8] & 0x7F) as i32, online: b[9] & 0x80 != 0, charging: b[8] & 0x80 != 0 } }

/// None = no receiver; offline and 0% = receiver there but no answer.
pub fn dongle() -> Option<Reading> {
    Some(Dongle::open()?.ask(0x20, 1000).map_or(Reading { pct: 0, online: false, charging: false }, |b| parse(&b)))
}

/// Firmware (0x21 receiver, 0x61 mouse), paired mouse ID (0x2D), polling rate and DPI step (0x60), DPI steps
/// (0x62). The mouse answers only while awake.
pub fn receiver_specs() -> Specs {
    let Some(rec) = Dongle::open() else { return vec![] };
    let mut r = vec![("Receiver", "HS6219 2.4 GHz receiver".to_string()), ("Receiver USB ID", "32C2:0027".into())];
    let mut serial = [0u16; 128];
    if unsafe { HidD_GetSerialNumberString(rec.0 .0, serial.as_mut_ptr() as *mut c_void, 256) } && serial[0] != 0 { r.push(("Receiver serial", from_wide(&serial))) }
    let ask = |op| rec.ask(op, 600);
    if let Some(b) = ask(0x21) { r.push(("Receiver firmware", firmware(&b))) }
    if let Some(b) = ask(0x2D).filter(|b| b[2..6] != [0; 4]) { r.push(("Paired mouse ID", format!("{:08X}", u32::from_le_bytes([b[2], b[3], b[4], b[5]])))) }
    if let Some(b) = ask(0x61) { r.push(("Mouse firmware", firmware(&b))) }
    if let Some(set) = ask(0x60) {
        let b = set[4 + (set[2] & 3) as usize] as usize;
        r.push(("Polling rate (2.4 GHz)", format!("{} Hz", [125, 250, 500, 1000][b >> 4 & 3])));
        let steps = ask(0x62).map_or(0, |d| d[3..11].iter().filter(|x| **x != 0xFF).count());
        if steps > 0 { r.push(("DPI step", format!("{} of {steps}", (b & 7) + 1))) }
    }
    r
}

fn firmware(b: &[u8; 32]) -> String {
    let name = String::from_utf8_lossy(&b[22..30]).trim_end_matches(['\0', ' ']).to_string();
    let name = if !name.is_empty() && name.chars().all(|c| (' '..='~').contains(&c)) { name + " " } else { String::new() };
    format!("{name}{:02X}.{:02X}", b[18], b[19])
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Receiver replies captured on real hardware (mouse online, 80%, not charging; offline, last level 100%).
    #[test] fn receiver_replies() {
        let reply = |head: &[u8]| { let mut b = [0u8; 32]; b[..head.len()].copy_from_slice(head); parse(&b) };
        assert_eq!(reply(&[0x0E, 0x20, 3, 0x13, 0x14, 7, 0x0E, 0x40, 0x50, 0x80]), Reading { pct: 80, online: true, charging: false });
        assert_eq!(reply(&[0x0E, 0x20, 0, 0, 0, 0, 0, 0, 0x64, 0x0C]), Reading { pct: 100, online: false, charging: false });
    }
    #[test] fn kinds_and_names() {
        for (n, hf, k) in [("BT5.0 KB", false, Kind::Keyboard), ("BT Mouse", false, Kind::Mouse), ("Pixel Buds Pro", false, Kind::Headset),
            ("Xbox Wireless Controller", false, Kind::Gamepad), ("MX Keys", false, Kind::Keyboard), ("Ultima atom 520 pro", true, Kind::Headset), ("Open Gear", false, Kind::Other), ("DualSense Edge", false, Kind::Gamepad), ("Wireless Controller", false, Kind::Gamepad),
            ("Joy-Con (L)", false, Kind::Gamepad), ("Switch Pro Controller", false, Kind::Gamepad), ("JBL Flip 6", false, Kind::Speaker)] {
            assert_eq!(Kind::guess(n, hf), k, "{n}");
        }
        assert_eq!(clean_name("Ultima atom 520 pro Hands-Free AG"), "Ultima atom 520 pro");
        assert_eq!(clean_name("联想thinkplus-GM6"), "联想thinkplus-GM6");
    }
    #[test] fn addresses() {
        assert_eq!(address(r"BTHLE\DEV_A1B2C3D4E5F6\7&1C5EE7A3&3&A1B2C3D4E5F6").as_deref(), Some("a1b2c3d4e5f6"));
        assert_eq!(address(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}_HCIBYPASS_LOCALMFG&005D\7&5A99E3B&4&0A1B2C3D4E5F_C00000000").as_deref(), Some("0a1b2c3d4e5f"));
        assert_eq!(address(r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}\7&5A99E3B"), None);
        assert_eq!(pretty_address("a1b2c3d4e5f6"), "A1:B2:C3:D4:E5:F6");
    }
}
