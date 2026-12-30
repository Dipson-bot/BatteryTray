//! Mice and keyboards on a Logitech USB receiver (Unifying, Bolt, Lightspeed), over Logitech's HID++ 2.0 protocol.
//! Only read queries are ever sent. A device that is asleep does not answer.
use crate::devices::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::{Devices::HumanInterfaceDevice::*, Foundation::*, Storage::FileSystem::*};

const RECEIVERS: [&str; 14] = ["c52b", "c532", "c539", "c53a", "c53d", "c53f", "c541", "c543", "c545", "c547", "c548", "c54d", "c531", "c52f"];
const LONG: usize = 20; // report 11: device, feature index, function + our mark, 16 bytes
const MARK: u8 = 0x0A; // tells our answers from those to Logitech's own software

/// Whether a receiver was plugged in at the last look: its devices are then asleep, not gone.
pub static PRESENT: AtomicBool = AtomicBool::new(false);

type Answer = [u8; 16];

fn ask(h: &Handle, device: u8, feature: u8, function: u8, args: &[u8]) -> Option<Answer> {
    let mut tx = [0u8; LONG];
    tx[..4].copy_from_slice(&[0x11, device, feature, function << 4 | MARK]);
    tx[4..4 + args.len()].copy_from_slice(args);
    h.write(&tx, 200);
    let end = std::time::Instant::now() + std::time::Duration::from_millis(150);
    loop { // a moving mouse sends other reports in between
        let left = end.saturating_duration_since(std::time::Instant::now()).as_millis() as u32;
        if left == 0 { return None }
        let rx = h.read(LONG, left)?;
        if rx.len() != LONG || rx[..2] != tx[..2] { continue }
        if rx[2..4] == tx[2..4] { return rx[4..].try_into().ok() }
        if rx[2] == 0xFF && rx[3..5] == tx[2..4] { return None } // refused
    }
}

/// One device through `ask(feature index, function, arguments)`.
fn device(ask: &mut dyn FnMut(u8, u8, &[u8]) -> Option<Answer>) -> Option<Bt> {
    // the first answer also tells whether anything is there
    let index = |ask: &mut dyn FnMut(u8, u8, &[u8]) -> Option<Answer>, id: u16| ask(0, 0, &id.to_be_bytes()).map(|a| a[0]);
    let mut level = None;
    for id in [0x1004u16, 0x1000, 0x1001] {
        let i = index(ask, id)?;
        if i == 0 { continue }
        level = battery(id, &ask(i, if id == 0x1004 { 1 } else { 0 }, &[])?);
        break;
    }
    let (pct, charging) = level?;
    let (mut name, mut kind) = (String::new(), None);
    if let Some(i) = index(ask, 0x0005).filter(|i| *i != 0) {
        let len = ask(i, 0, &[])?[0].min(64) as usize;
        while name.len() < len {
            let part: String = ask(i, 1, &[name.len() as u8])?.iter().take(len - name.len()).take_while(|c| **c != 0).map(|c| if c.is_ascii() { *c as char } else { '?' }).collect();
            if part.is_empty() { break }
            name += &part;
        }
        kind = match ask(i, 2, &[])?[0] { 0 | 2 => Some(Kind::Keyboard), 3..=5 => Some(Kind::Mouse), 8 => Some(Kind::Headset), _ => None };
    }
    if name.is_empty() { name = "Logitech device".into() }
    Some(Bt { address: String::new(), name, pct, hands_free: false, via: "2.4 GHz", charging, kind, can_disconnect: false })
}

/// Level and charging from the answer of one of the three battery features.
fn battery(id: u16, a: &Answer) -> Option<(i32, bool)> {
    match id {
        0x1004 => { // percent, or only a step: 8 full, 4 good, 2 low, 1 critical
            let pct = match (a[0], a[1]) { (1..=100, _) => a[0] as i32, (0, s) if s & 8 != 0 => 100, (0, s) if s & 4 != 0 => 50, (0, s) if s & 2 != 0 => 20, (0, s) if s & 1 != 0 => 5, _ => return None };
            Some((pct, matches!(a[2], 1..=3)))
        }
        0x1000 => (1..=100).contains(&a[0]).then_some((a[0] as i32, matches!(a[2], 1..=4))),
        _ => { // millivolts of a lithium cell
            const CURVE: [(i32, i32); 13] = [(4186, 100), (4067, 90), (3989, 80), (3922, 70), (3859, 60), (3811, 50), (3778, 40), (3751, 30), (3717, 20), (3671, 10), (3646, 5), (3579, 2), (3500, 0)];
            let mv = u16::from_be_bytes([a[0], a[1]]) as i32;
            if !(3000..=4500).contains(&mv) { return None }
            let pct = if mv >= CURVE[0].0 { 100 } else {
                CURVE.windows(2).find(|w| mv >= w[1].0).map_or(0, |w| w[1].1 + (mv - w[1].0) * (w[0].1 - w[1].1) / (w[0].0 - w[1].0))
            };
            Some((pct, a[2] & 0x80 != 0))
        }
    }
}

pub fn devices() -> Vec<Bt> {
    let (mut found, mut present) = (vec![], false);
    for path in interfaces(unsafe { &HidD_GetHidGuid() }) {
        let p = path.to_ascii_lowercase();
        if !p.contains("vid_046d&") || !RECEIVERS.iter().any(|r| p.contains(&format!("pid_{r}"))) { continue }
        let Some(caps) = open(&path, 0, FILE_FLAGS_AND_ATTRIBUTES(0)).and_then(|h| h.caps()) else { continue };
        if (caps.UsagePage, caps.Usage, caps.InputReportByteLength as usize) != (0xFF00, 2, LONG) { continue }
        let Some(h) = open(&path, GENERIC_READ.0 | GENERIC_WRITE.0, FILE_FLAG_OVERLAPPED) else { continue };
        present = true;
        found.extend((1..=6).filter_map(|n| device(&mut |feature, function, args| ask(&h, n, feature, function, args))));
    }
    PRESENT.store(present, Relaxed);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    fn a(b: &[u8]) -> Answer { let mut r = [0; 16]; r[..b.len()].copy_from_slice(b); r }

    #[test] fn levels() {
        assert_eq!(battery(0x1004, &a(&[73, 4, 0])), Some((73, false)));
        assert_eq!(battery(0x1004, &a(&[0, 2, 1])), Some((20, true)));
        assert_eq!(battery(0x1004, &a(&[0, 0, 0])), None);
        assert_eq!(battery(0x1000, &a(&[50, 20, 0])), Some((50, false)));
        assert_eq!(battery(0x1000, &a(&[0, 0, 1])), None); // unknown while charging
        assert_eq!(battery(0x1001, &a(&[0x0F, 0x13, 0x80])), Some((60, true))); // 3859 mV
        assert_eq!(battery(0x1001, &a(&[0x10, 0x68, 0])), Some((100, false))); // 4200 mV
        assert_eq!(battery(0x1001, &a(&[0, 0, 0])), None);
    }
    /// A mouse with the older battery feature and a name in two parts.
    #[test] fn whole_device() {
        let mut mouse = |feature: u8, function: u8, args: &[u8]| Some(match (feature, function) {
            (0, 0) => a(&[match args { [0x10, 0] => 6, [0, 5] => 3, _ => 0 }]),
            (6, 0) => a(&[90, 50, 0]),
            (3, 0) => a(&[20]),
            (3, 1) => a(if args[0] == 0 { b"Wireless Mouse M" } else { b"X  3" }),
            (3, 2) => a(&[3]),
            _ => return None,
        });
        let d = device(&mut mouse).unwrap();
        assert_eq!((d.name.as_str(), d.pct, d.charging, d.kind), ("Wireless Mouse MX  3", 90, false, Some(Kind::Mouse)));
        assert!(device(&mut |_, _, _| None).is_none()); // asleep, or nothing paired there
        assert!(device(&mut |_, _, _| Some([0; 16])).is_none()); // no battery feature
    }
}
