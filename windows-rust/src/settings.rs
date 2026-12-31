//! %LOCALAPPDATA%\BatteryTray\settings.txt:
//!   order=key1,key2,...  the user's device order on the taskbar strip
//!   tray=key1,...        devices hidden in the notification area (behind the ^ arrow) instead of on the strip
//!   newtray=0|1          new devices start in the notification area too
//!   cardstays=0|1        the hover card stays open while the cursor is on it
//!   update=0|1           installs new versions by itself
//!   alert=0|1            a notification when a battery is low
//! (versions 1.1-1.2 wrote "mode=tray" for "every device in the notification area"; read as such.)
use std::{fs, path::PathBuf};

pub fn dir() -> PathBuf { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("BatteryTray") }

#[derive(Default)]
pub struct Settings { pub order: Vec<String>, pub tray: Vec<String>, pub new_to_tray: bool, pub card_stays: bool, pub update: bool, pub alert: bool, legacy_all_tray: bool }

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings { card_stays: true, update: true, alert: true, ..Default::default() };
        for (k, v) in fs::read_to_string(dir().join("settings.txt")).unwrap_or_default().lines().filter_map(|l| l.split_once('=')) {
            let list = || v.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect();
            match k {
                "order" => s.order = list(),
                "tray" => s.tray = list(),
                "newtray" => s.new_to_tray = v.trim() == "1",
                "cardstays" => s.card_stays = v.trim() != "0",
                "update" => s.update = v.trim() != "0",
                "alert" => s.alert = v.trim() != "0",
                "mode" if v.trim() == "tray" => (s.new_to_tray, s.legacy_all_tray) = (true, true),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(dir());
        let _ = fs::write(dir().join("settings.txt"), format!("order={}\r\ntray={}\r\nnewtray={}\r\ncardstays={}\r\nupdate={}\r\nalert={}\r\n", self.order.join(","), self.tray.join(","), self.new_to_tray as i32, self.card_stays as i32, self.update as i32, self.alert as i32));
    }

    pub fn in_tray(&self, key: &str) -> bool { self.tray.iter().any(|k| k == key) }

    pub fn set_tray(&mut self, key: &str, hide: bool) {
        self.tray.retain(|k| k != key);
        if hide { self.tray.push(key.into()) }
    }

    /// The key this device already has here, also when it was paired again under another address.
    pub fn known(&self, key: &str) -> Option<String> {
        let address = key.strip_prefix("bt-")?;
        self.order.iter().find(|k| k.strip_prefix("bt-").is_some_and(|a| crate::devices::same_device(a, address))).cloned()
    }

    /// A device seen for the first time: remembered, and put in the notification area if new devices go there.
    pub fn seen(&mut self, key: &str) {
        let known = self.order.iter().any(|k| k == key);
        if known && !self.legacy_all_tray { return }
        if !known { self.order.insert(if key == "mouse" { 0 } else { self.order.len() }, key.into()) } // the mouse starts first
        if self.new_to_tray { self.set_tray(key, true) }
        self.save();
    }

    /// Place in the user's order; devices never placed go last (mouse first, then by name).
    pub fn rank(&self, key: &str) -> (usize, bool) {
        (self.order.iter().position(|k| k == key).unwrap_or(usize::MAX), key != "mouse")
    }

    pub fn remember(&mut self, mut keys: Vec<String>) {
        keys.extend(self.order.iter().filter(|k| !keys.contains(k)).cloned().collect::<Vec<_>>()); // keep the place of devices not shown now
        self.order = keys;
        self.save();
    }
}
