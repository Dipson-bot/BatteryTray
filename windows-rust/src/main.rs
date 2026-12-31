//! BatteryTray for Windows: battery levels of wireless devices next to the taskbar clock. The mouse on its HS6219
//! 2.4 GHz receiver is read through the receiver, so are devices on Logitech receivers and game controllers; every
//! connected Bluetooth device that reports a battery (keyboards, mice, headphones...) is read from Windows. Each device learns its own battery life from
//! use. Shown as a taskbar strip (drag to reorder) or as notification-area icons (drag onto the ^ to hide there).
#![windows_subsystem = "windows"]
mod card;
mod dashboard;
mod devices;
mod gfx;
mod history;
mod logitech;
mod pads;
mod settings;
mod shortcuts;
mod strip;
mod tray;
mod update;
mod win;

use devices::*;
use std::{cell::{Cell, RefCell}, io::Write, collections::HashMap, sync::{atomic::Ordering::Relaxed, mpsc::*}, time::{Duration, Instant}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, Threading::*}, UI::{Shell::*, WindowsAndMessaging::*}}};

const BT_MOUSE: &str = "BT Mouse"; // the same mouse over Bluetooth: one device with the 2.4 GHz one
const POLL: Duration = Duration::from_secs(20); // quick enough to follow a 2.4 GHz / Bluetooth switch
const CONNECTING: &str = "connecting…";
const DISCONNECTING: &str = "disconnecting…";
const BLUETOOTH: &str = "bluetooth"; // its switch in the notes
const READINGS: u32 = WM_APP + 1; // from the reading thread, with a boxed Msg
const OPEN: u32 = WM_APP + 2; // from a second start: show the window
const UPDATE: u32 = WM_APP + 4; // from the updating thread, with a boxed News
// a build for the update test runs next to the real one
const SINGLE: PCWSTR = if cfg!(feature = "test-server") { w!("BatteryTray.Test") } else { w!("BatteryTray.Strip") };
const HOST: PCWSTR = if cfg!(feature = "test-server") { w!("BatteryTray.TestHost") } else { w!("BatteryTray.Host") };

/// Reading can take seconds, so it has its own thread: it gets Cmds and posts Msgs back. Done: reads again, then clears a note.
enum Cmd { Refresh, Done(String, &'static str), Specs(Vec<(String, String)>) } // device keys and Bluetooth addresses
enum Msg { Levels(Option<Reading>, Vec<Bt>, Vec<Quiet>, Vec<Saved>, bool), Done(String, &'static str), Specs(String, String, Specs, Option<Kind>) }

pub struct App {
    host: HWND,
    tx: Sender<Cmd>,
    devices: RefCell<Vec<Device>>, // in the order they are shown
    quiet: RefCell<Vec<Quiet>>,
    saved: RefCell<Vec<Saved>>,
    notes: RefCell<HashMap<String, &'static str>>, // how connecting or disconnecting goes, by device key
    bluetooth_on: Cell<bool>,
    settings: RefCell<settings::Settings>,
    last_poll: Cell<history::Ticks>,
    menu_open: Cell<bool>,
    strip: strip::Strip,
    card: card::Card,
    dash: dashboard::Dashboard,
    tray: tray::Tray,
    low: RefCell<HashMap<String, (i32, bool)>>, // for needs_charge()
    update: RefCell<Update>,
}

/// Where the updating thread (update.rs) is. `now`: asked for by hand, so an open window is no reason to wait.
#[derive(Default)]
pub struct Update { tx: Option<Sender<update::Ask>>, checking: bool, ready: Option<String>, now: bool, installing: bool, swapped: bool }

thread_local! { static APP: Cell<Option<&'static App>> = const { Cell::new(None) } }
/// The one app, on the one UI thread; set before any window that needs it exists.
fn app() -> &'static App { APP.get().expect("app not started") }

pub fn from_wide(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    gfx::start();
    if let [cmd, dir] = &args[..] { if cmd == "--snapshot" { return snapshot(dir.as_ref()) } if cmd == "--bluetooth" { std::process::exit(!set_bluetooth(dir == "on").unwrap_or(false) as i32) } }
    if let [cmd, to, id] = &args[..] { if cmd == "--switch" { std::process::exit(!switch(id, to == "on") as i32) } } // started by run_switch()
    if let [cmd, version] = &args[..] { if cmd == "--self-test" { std::process::exit(!self_test(version) as i32) } } // started by update.rs
    std::panic::set_hook(Box::new(|e| {
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(std::env::temp_dir().join("BatteryTray-errors.log")) { let _ = writeln!(f, "{}: {e}", history::date(history::now(), true)); }
    }));
    if args.iter().any(|a| a == "--updated") {
        let _ = std::thread::spawn(levels).join(); // reading works in this version too
        update::take_over(&args);
    }
    unsafe {
        let _single = CreateMutexW(None, true, SINGLE);
        if GetLastError() == ERROR_ALREADY_EXISTS { // running already: ask that one to show its window
            if let Ok(h) = FindWindowW(HOST, None) {
                let _ = AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
                let _ = PostMessageW(Some(h), OPEN, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if !cfg!(feature = "test-server") { shortcuts::ensure() }
        let first_run = !settings::dir().join("settings.txt").exists();
        let Some(host) = win::create(HOST, host_proc, WS_POPUP, WS_EX_TOOLWINDOW, None) else { return };
        start(host, settings::Settings::load());
        SetTimer(Some(host), 1, 1000, None); // follows the taskbar and explorer restarts
        SetTimer(Some(host), 2, 50, None); // hover and dragging
        if !args.iter().any(|a| a == shortcuts::BACKGROUND) { app().open_window(first_run.then_some(dashboard::GUIDE)) } // opened from the Start menu: show the window
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 { DispatchMessageW(&m); }
    }
}

fn start(host: HWND, settings: settings::Settings) {
    let (tx, rx) = channel();
    let mut updating = Update::default();
    update::AUTO.store(settings.update, Relaxed);
    if !host.is_invalid() {
        let target = host.0 as usize;
        std::thread::spawn(move || reader(rx, |m| unsafe {
            let _ = PostMessageW(Some(HWND(target as _)), READINGS, WPARAM(0), LPARAM(Box::into_raw(Box::new(m)) as isize));
        }));
        let (ask, asks) = channel();
        updating.tx = Some(ask);
        std::thread::spawn(move || update::run(asks, |n| unsafe {
            let _ = PostMessageW(Some(HWND(target as _)), UPDATE, WPARAM(0), LPARAM(Box::into_raw(Box::new(n)) as isize));
        }));
    }
    APP.set(Some(Box::leak(Box::new(App {
        host, tx, settings: settings.into(), devices: Default::default(), quiet: Default::default(), saved: Default::default(), notes: Default::default(), bluetooth_on: true.into(), last_poll: history::now().into(), menu_open: Default::default(),
        strip: Default::default(), card: Default::default(), dash: Default::default(), tray: Default::default(), low: Default::default(), update: updating.into(),
    }))));
}

fn levels() -> Msg {
    if cfg!(feature = "test-server") { return Msg::Levels(None, vec![], vec![], vec![], true) }
    let d = dongle(); let (b, q) = bluetooth(); Msg::Levels(d, b, q, saved(), bluetooth_on())
}

/// Device details: read-only, from the receiver or Windows' cache.
fn specs(key: String, mut addr: String) -> Msg {
    let mut r = vec![];
    if key == "mouse" {
        r = receiver_specs();
        if addr.is_empty() { addr = paired_address(BT_MOUSE) } // its Bluetooth side, if paired
    }
    let (bt, kind) = bluetooth_specs(&addr);
    r.extend(bt);
    if r.is_empty() { r.push(("Address", "not reported".into())) }
    Msg::Specs(key, addr, r, kind)
}

/// Switches a device off or on in Windows: needs administrator permission, so Windows asks, and a second copy does it.
fn run_switch(id: &str, on: bool) -> bool {
    let (exe, args) = (HSTRING::from(std::env::current_exe().unwrap_or_default().as_os_str()), HSTRING::from(format!("--switch {} \"{id}\"", if on { "on" } else { "off" })));
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS, lpVerb: w!("runas"), lpFile: PCWSTR(exe.as_ptr()), lpParameters: PCWSTR(args.as_ptr()), ..Default::default() };
    unsafe {
        if ShellExecuteExW(&mut i).is_err() || i.hProcess.is_invalid() { return false } // not allowed
        let (p, mut code) = (Handle(i.hProcess), 1);
        WaitForSingleObject(p.0, 20_000) == WAIT_OBJECT_0 && GetExitCodeProcess(p.0, &mut code).is_ok() && code == 0
    }
}

fn reader(rx: Receiver<Cmd>, post: impl Fn(Msg)) {
    let mut next = Instant::now();
    loop {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Cmd::Specs(list)) => { list.into_iter().for_each(|(k, a)| post(specs(k, a))); continue }
            Ok(Cmd::Done(key, note)) => { post(levels()); post(Msg::Done(key, note)); next = Instant::now() + POLL; continue }
            Ok(Cmd::Refresh) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        post(levels());
        next = Instant::now() + POLL;
    }
}

/// Whether to say now that this battery is low: once at 15% and once at 5%, and again only after a charge.
/// Only when read twice in a row: some devices report a wrong level right after connecting.
/// told = the level of the last alert; before = the reading before this one was due too.
fn needs_charge((told, before): &mut (i32, bool), pct: i32, charging: bool) -> bool {
    if charging || pct > card::LOW + 10 { *told = i32::MAX }
    let level = if pct <= 5 { 5 } else { card::LOW };
    let due = !charging && pct <= level && level < *told;
    let tell = due && *before;
    *before = due && !tell;
    if tell { *told = level }
    tell
}

impl App {
    fn receive(&self, m: Msg, record: bool) {
        match m {
            Msg::Done(key, note) => { self.notes.borrow_mut().insert(key, note); }
            Msg::Levels(dongle, bt, quiet, saved, on) => {
                self.bluetooth_on.set(on);
                // seconds since the last poll count as use while a device is awake/connected (capped: sleep gaps are not use)
                let now = history::now();
                let since = ((now - self.last_poll.replace(now)) / history::SEC).clamp(0, 60) as i32;
                self.apply(dongle, bt, record.then_some(since));
                let devs = self.devices.borrow();
                *self.quiet.borrow_mut() = quiet.into_iter().filter(|q| !devs.iter().any(|d| d.address == q.address)).collect();
                // not the mouse's Bluetooth side while it is on 2.4 GHz, and no old pairing of a device that is connected
                let quiet = self.quiet.borrow();
                let here = devs.iter().map(|d| (&d.name, &d.address)).chain(quiet.iter().map(|q| (&q.name, &q.address)));
                *self.saved.borrow_mut() = saved.into_iter().filter(|s| {
                    (s.how != How::Itself || s.name != BT_MOUSE || !devs.iter().any(|d| d.key == "mouse")) && !here.clone().any(|(name, address)| *name == s.name && same_device(address, &s.key))
                }).collect();
                let saved = self.saved.borrow();
                self.notes.borrow_mut().retain(|k, n| matches!(*n, CONNECTING | DISCONNECTING) || saved.iter().any(|s| s.key == *k)); // connected since
            }
            Msg::Specs(key, addr, specs, kind) => if let Some(d) = self.devices.borrow_mut().iter_mut().find(|d| d.key == key) {
                (d.address, d.specs) = (addr, specs);
                if key == "mouse" { d.kind_from_device = true }
                else if let Some(k) = kind { (d.kind, d.kind_from_device) = (k, true) } // replaces the type guessed from the name
            }
        }
    }

    /// Folds one round of readings into the device list. used = seconds of use to record, None to record nothing.
    fn apply(&self, dongle: Option<Reading>, bt: Vec<Bt>, used: Option<i32>) {
        let mut devs = self.devices.borrow_mut();
        let mut seen: Vec<String> = vec![];
        let mut set = |key: String, name: String, kind: Kind, via, pct, charging, address: Option<String>, can_disconnect| {
            let known = self.settings.borrow().known(&key).filter(|k| !seen.contains(k));
            let key = known.unwrap_or(key);
            let i = self.device(&mut devs, &key, &name, kind);
            let d = &mut devs[i];
            (d.name, d.via, d.pct, d.charging, d.asleep, d.can_disconnect) = (name, via, pct, charging, false, can_disconnect);
            if !d.kind_from_device { d.kind = kind }
            if let Some(a) = address { d.address = a } // the mouse keeps it for its details while on 2.4 GHz again
            if let Some(used) = used { d.hist.record(pct, charging, used) }
            if !charging && used.is_some() { d.pct = d.hist.level().unwrap_or(pct) } // without wrong readings and swings
            seen.push(key);
        };
        let (mouse, others): (Vec<_>, Vec<_>) = bt.into_iter().partition(|b| b.name == BT_MOUSE);
        for b in others {
            let name = clean_name(&b.name);
            let kind = b.kind.unwrap_or_else(|| Kind::guess(&name, b.hands_free));
            let id = if b.address.is_empty() { name.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect() } else { b.address.clone() };
            set(format!("bt-{id}"), name, kind, b.via, b.pct, b.charging, Some(b.address), b.can_disconnect); // shortcut: connected counts as in use
        }
        match (dongle, mouse.into_iter().next()) {
            (Some(r), _) if r.online => set("mouse".into(), "Mouse".into(), Kind::Mouse, "2.4 GHz", r.pct, r.charging, None, false),
            (_, Some(b)) => set("mouse".into(), "Mouse".into(), Kind::Mouse, "Bluetooth", b.pct, false, Some(b.address), b.can_disconnect),
            (Some(r), None) if r.pct > 0 || devs.iter().any(|d| d.key == "mouse") => {
                // receiver plugged in, mouse asleep: keep the last level (the receiver remembers it at start)
                let i = self.device(&mut devs, "mouse", "Mouse", Kind::Mouse);
                if devs[i].pct == 0 { (devs[i].pct, devs[i].via) = (r.pct, "2.4 GHz") }
                (devs[i].asleep, devs[i].can_disconnect) = (true, false);
                seen.push("mouse".into());
            }
            _ => {}
        }
        if logitech::PRESENT.load(Relaxed) {
            // on a Logitech receiver, but not answering: asleep, keep the last level
            for d in devs.iter_mut().filter(|d| d.key != "mouse" && d.via == "2.4 GHz" && !seen.contains(&d.key)).collect::<Vec<_>>() {
                (d.asleep, d.charging) = (true, false);
                seen.push(d.key.clone());
            }
        }
        devs.retain(|d| seen.contains(&d.key)); // disconnected: off the taskbar
    }

    fn device(&self, devs: &mut Vec<Device>, key: &str, name: &str, kind: Kind) -> usize {
        devs.iter().position(|d| d.key == key).unwrap_or_else(|| {
            devs.push(Device {
                key: key.into(), name: name.into(), kind, via: "", pct: 0, charging: false, asleep: false, can_disconnect: false, hist: history::History::open(key),
                address: String::new(), specs: vec![], specs_at: 0, kind_from_device: false,
            });
            if !self.host.is_invalid() { self.settings.borrow_mut().seen(key) } // not for --snapshot
            devs.len() - 1
        })
    }

    /// Asks for details that are missing or old.
    fn want_specs(&self) {
        let (now, max_age) = (history::now(), history::HOUR / if self.dash.hwnd.get().is_invalid() { 2 } else { 60 });
        let list: Vec<_> = self.devices.borrow_mut().iter_mut().filter(|d| now - d.specs_at >= max_age).map(|d| { d.specs_at = now; (d.key.clone(), d.address.clone()) }).collect();
        if !list.is_empty() { let _ = self.tx.send(Cmd::Specs(list)); }
    }

    /// Brings the strip, the tray icons and the open windows up to date.
    fn show(&self) {
        let settings = self.settings.borrow();
        self.devices.borrow_mut().sort_by_cached_key(|d| (settings.rank(&d.key), d.name.clone()));
        let devs = self.devices.borrow();
        let (hidden, strip): (Vec<&Device>, Vec<&Device>) = devs.iter().partition(|d| settings.in_tray(&d.key));
        self.strip.show(strip.iter().map(|d| d.key.clone()).collect());
        if !devs.iter().any(|d| d.key == *self.card.key.borrow()) { self.card.hide() } // its device is gone
        self.tray.show(&hidden);
        self.card.redraw();
        self.dash.redraw();
    }

    fn open_window(&self, key: Option<&str>) {
        self.card.hide();
        self.dash.open(key);
    }

    fn all_in_tray(&self) -> bool {
        let (devs, s) = (self.devices.borrow(), self.settings.borrow());
        !devs.is_empty() && devs.iter().all(|d| s.in_tray(&d.key))
    }

    /// Every device (and new ones) in the notification area, or every device back on the strip.
    fn all_to_tray(&self, all: bool) {
        {
            let mut s = self.settings.borrow_mut();
            s.new_to_tray = all;
            if all { self.devices.borrow().iter().for_each(|d| s.set_tray(&d.key, true)) } else { s.tray.clear() }
            s.save();
        }
        self.card.hide();
        self.show();
    }

    /// One device on the strip, or hidden in the notification area (behind the ^ arrow).
    fn move_to_tray(&self, key: &str, hide: bool) {
        {
            let mut s = self.settings.borrow_mut();
            s.set_tray(key, hide);
            s.save();
        }
        self.card.hide();
        self.show();
    }

    pub fn disconnect(&self, key: &str) {
        self.card.hide();
        let Some((name, address, mouse, drop_link, node)) = self.devices.borrow().iter().find(|d| d.key == key).map(|d| (d.name.clone(), d.address.clone(), d.kind == Kind::Mouse, d.can_disconnect, if d.can_disconnect { None } else { d.node() })) else { return };
        if !self.busy(key, DISCONNECTING) { return }
        if drop_link {
            return self.work(key, move || {
                if !disconnect(&address) { unsafe { ShellExecuteW(None, w!("open"), w!("ms-settings:bluetooth"), None, None, SW_SHOWNORMAL); } } // to do it by hand
                ""
            })
        }
        let Some(node) = node else { self.notes.borrow_mut().remove(key); return };
        // Windows' own question follows; only without a mouse is it hard to click Connect again
        let text = format!("Disconnect {name}?\n\nWindows cannot simply disconnect this kind of device, so it is switched off on this PC. Windows will ask for permission.\n\nIt will not work here until you click Connect in BatteryTray or restart Windows. Make sure you have a touchpad or another mouse to use.");
        if mouse && unsafe { MessageBoxW(Some(self.host), &HSTRING::from(text), w!("BatteryTray"), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND) } != IDOK {
            self.notes.borrow_mut().remove(key);
            return self.dash.redraw()
        }
        self.work(key, move || {
            if !run_switch(&node, false) { unsafe { MessageBoxW(None, w!("The device was not disconnected. Click Disconnect again and choose Yes when Windows asks for permission."), w!("BatteryTray"), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND); } }
            ""
        });
    }

    pub fn connect(&self, key: &str) {
        let Some(how) = self.saved.borrow().iter().find(|s| s.key == key).map(|s| s.how.clone()) else { return };
        if !self.busy(key, CONNECTING) { return }
        let address = key.to_string();
        self.work(key, move || match how {
            How::Switch(id) => if run_switch(&id, true) { if id.starts_with("USB") { "" } else { "ready, press a key on it" } } else { "not allowed by Windows" },
            _ => if connect(&address) { "" } else { "no answer, is it on?" },
        });
    }

    /// Marks a device as busy; false when it is already.
    fn busy(&self, key: &str, what: &'static str) -> bool {
        let free = !matches!(self.notes.borrow().get(key), Some(&CONNECTING | &DISCONNECTING));
        if free { self.notes.borrow_mut().insert(key.into(), what); }
        self.dash.redraw();
        free
    }

    /// Does something slow on its own thread, so nothing else waits for it, then reads the devices and shows the note it returns.
    fn work(&self, key: &str, job: impl FnOnce() -> &'static str + Send + 'static) {
        let (key, tx) = (key.to_string(), self.tx.clone());
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }; // for connect()
            let note = job();
            let _ = tx.send(Cmd::Done(key, note));
        });
    }

    pub fn toggle_bluetooth(&self) {
        let on = !self.bluetooth_on.get();
        if !self.busy(BLUETOOTH, CONNECTING) { return }
        self.bluetooth_on.set(on); // shown at once; the next reading corrects it
        self.work(BLUETOOTH, move || {
            let ok = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(["--bluetooth", if on { "on" } else { "off" }]).status()).is_ok_and(|s| s.success());
            if !ok { unsafe { ShellExecuteW(None, w!("open"), w!("ms-settings:bluetooth"), None, None, SW_SHOWNORMAL); } } // to do it by hand
            else { wait(5, || bluetooth_on() == on); }
            ""
        });
    }

    pub fn toggle_card_stays(&self) {
        let mut s = self.settings.borrow_mut();
        s.card_stays = !s.card_stays;
        s.save();
        drop(s);
        self.dash.redraw();
    }

    pub fn toggle_alert(&self) {
        let mut s = self.settings.borrow_mut();
        s.alert = !s.alert;
        s.save();
        drop(s);
        self.dash.redraw();
    }

    /// Tells which batteries have just become low.
    fn alert(&self) {
        let (devs, mut low) = (self.devices.borrow(), self.low.borrow_mut());
        let due: Vec<_> = devs.iter().filter(|d| !d.asleep && needs_charge(low.entry(d.key.clone()).or_insert((i32::MAX, false)), d.pct, d.charging)).collect();
        if !devs.iter().any(|d| d.pct <= card::LOW && !d.charging) { self.tray.end_alert() }
        if due.is_empty() || !self.settings.borrow().alert { return }
        let line = |d: &&Device| { let ((left, _), _) = card::estimates(d); format!("{}: {}%{}", d.name, d.pct, if d.hist.learned().is_some() { format!(", {left} left") } else { String::new() }) };
        self.tray.alert(&due[0].key, &due.iter().map(line).collect::<Vec<_>>().join("\n"));
    }

    fn ask_update(&self, a: update::Ask) { if let Some(tx) = &self.update.borrow().tx { let _ = tx.send(a); } }

    fn update_news(&self, n: update::News) {
        let mut u = self.update.borrow_mut();
        match n {
            update::News::Checking(on) => u.checking = on,
            update::News::Ready { version, now } => (u.ready, u.now) = (Some(version), now),
            update::News::Swapped { by_hand } => (u.swapped, u.now) = (true, by_hand),
            update::News::Failed => (u.ready, u.now, u.installing) = (None, false, false),
        }
        drop(u);
        self.dash.redraw();
        self.update_tick();
    }

    fn update_now(&self) {
        self.update.borrow_mut().now = true;
        self.update_tick();
    }

    /// Installs an update, or closes for the new version, at a moment when nothing is open or going on.
    fn update_tick(&self) {
        let mut u = self.update.borrow_mut();
        if u.ready.is_none() || (u.installing && !u.swapped) { return }
        let working = self.notes.borrow().values().any(|n| matches!(*n, CONNECTING | DISCONNECTING));
        let open = self.menu_open.get() || self.card.visible.get() || self.strip.in_use() || !self.dash.hwnd.get().is_invalid();
        if working || !(u.now || !open && (u.swapped || update::AUTO.load(Relaxed))) { return }
        if u.swapped { drop(u); unsafe { let _ = DestroyWindow(self.host); } return }
        u.installing = true;
        let by_hand = u.now;
        drop(u);
        self.ask_update(update::Ask::Install { by_hand });
    }

    fn menu(&self) {
        enum Do { Open(Option<String>), Tray(String, bool), Disconnect(String), Connect(String), AllInTray, CardStays, Alert, Startup, Refresh, Update, CheckUpdate, AutoUpdate, Exit }
        let mut acts: Vec<Do> = vec![];
        self.card.hide();
        unsafe {
            let (Ok(m), check) = (CreatePopupMenu(), |on| if on { MF_CHECKED } else { MF_UNCHECKED }) else { return };
            let mut add = |menu: HMENU, text: &str, flags: MENU_ITEM_FLAGS, act: Option<Do>| {
                let flags = if act.is_none() { flags | MF_GRAYED } else { flags };
                if let Some(a) = act { acts.push(a) }
                let _ = AppendMenuW(menu, flags, acts.len(), &HSTRING::from(text.replace('&', "&&")));
            };
            let line = |menu: HMENU| { let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None); };
            add(m, "Open BatteryTray", MF_STRING, Some(Do::Open(None)));
            let _ = SetMenuDefaultItem(m, 0, 1);
            line(m);
            let (devs, quiet) = (self.devices.borrow(), self.quiet.borrow());
            for d in devs.iter() {
                let Ok(sub) = CreatePopupMenu() else { continue };
                let hidden = self.settings.borrow().in_tray(&d.key);
                add(sub, "Show on the taskbar", check(!hidden), Some(Do::Tray(d.key.clone(), false)));
                add(sub, "Hide in the tray (^)", check(hidden), Some(Do::Tray(d.key.clone(), true)));
                line(sub);
                add(sub, &card::last_cycle_text(d), MF_STRING, None);
                add(sub, "Open in BatteryTray", MF_STRING, Some(Do::Open(Some(d.key.clone()))));
                if d.can_disconnect || d.can_switch() { add(sub, "Disconnect", MF_STRING, Some(Do::Disconnect(d.key.clone()))) }
                else { add(sub, "To disconnect, switch the device off", MF_STRING, None) }
                let state = if d.charging { ", charging" } else if d.asleep { ", asleep" } else { "" };
                let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, &HSTRING::from(format!("{}: {}%{state} ({})", d.name, d.pct, d.via).replace('&', "&&")));
            }
            for q in quiet.iter() { add(m, &format!("{}: connected, no battery level", q.name), MF_STRING, Some(Do::Open(Some(format!("quiet-{}", q.address))))) }
            if devs.is_empty() && quiet.is_empty() { add(m, "No battery devices connected", MF_STRING, None) }
            for s in self.saved.borrow().iter().filter(|s| s.how != How::Itself) { add(m, &format!("Connect {}", s.name), MF_STRING, Some(Do::Connect(s.key.clone()))) }
            let any = !devs.is_empty();
            drop((devs, quiet));
            line(m);
            add(m, "All devices in the tray (^)", check(self.all_in_tray()), Some(Do::AllInTray));
            add(m, "Hover card stays open", check(self.settings.borrow().card_stays), Some(Do::CardStays));
            add(m, "Low battery alert", check(self.settings.borrow().alert), Some(Do::Alert));
            add(m, "Start with Windows", check(shortcuts::starts_with_windows()), Some(Do::Startup));
            if any { add(m, "Tip: drag a device along the strip to reorder it, or onto the ^ to hide it", MF_STRING, None) }
            add(m, "Quick guide", MF_STRING, Some(Do::Open(Some(dashboard::GUIDE.into()))));
            add(m, "Refresh", MF_STRING, Some(Do::Refresh));
            let u = self.update.borrow();
            if let Ok(sub) = CreatePopupMenu() {
                add(sub, if u.checking { "Checking…" } else { "Check for updates" }, MF_STRING, (!u.checking && !u.installing).then_some(Do::CheckUpdate));
                add(sub, "Update by itself", check(self.settings.borrow().update), Some(Do::AutoUpdate));
                add(sub, &format!("Version {}", update::VERSION), MF_STRING, None);
                let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, w!("Updates"));
            }
            if let (Some(v), false) = (&u.ready, u.installing) { add(m, &format!("Update to v{v} now"), MF_STRING, Some(Do::Update)) }
            drop(u);
            add(m, "Exit", MF_STRING, Some(Do::Exit));
            let _ = SetForegroundWindow(self.host); // so the menu closes when clicking elsewhere
            self.menu_open.set(true);
            let c = win::cursor();
            let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, c.x, c.y, None, self.host, None).0 as usize;
            self.menu_open.set(false);
            let _ = DestroyMenu(m); // and its submenus
            if picked == 0 { return }
            match acts.swap_remove(picked - 1) {
                Do::Open(k) => self.open_window(k.as_deref()),
                Do::Tray(k, hide) => self.move_to_tray(&k, hide),
                Do::Disconnect(k) => self.disconnect(&k),
                Do::Connect(k) => self.connect(&k),
                Do::CardStays => self.toggle_card_stays(),
                Do::Alert => self.toggle_alert(),
                Do::AllInTray => self.all_to_tray(!self.all_in_tray()),
                Do::Startup => { shortcuts::set_startup(!shortcuts::starts_with_windows()); self.dash.redraw() }
                Do::Refresh => { let _ = self.tx.send(Cmd::Refresh); }
                Do::CheckUpdate => self.ask_update(update::Ask::Check),
                Do::Update => self.update_now(),
                Do::AutoUpdate => {
                    let mut s = self.settings.borrow_mut();
                    s.update = !s.update;
                    s.save();
                    update::AUTO.store(s.update, Relaxed);
                    if s.update { self.ask_update(update::Ask::Soon) }
                }
                Do::Exit => { let _ = DestroyWindow(self.host); }
            }
        }
    }
}

extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(a) = APP.get() else { return unsafe { DefWindowProcW(h, m, w, l) } };
    match m {
        READINGS => {
            let m = *unsafe { Box::from_raw(l.0 as *mut Msg) };
            let levels = matches!(m, Msg::Levels(..));
            a.receive(m, true);
            a.want_specs();
            a.show();
            if levels { a.alert() }
        }
        OPEN => a.open_window(None),
        UPDATE => a.update_news(*unsafe { Box::from_raw(l.0 as *mut update::News) }),
        WM_TIMER if w.0 == 1 => { a.strip.place(); a.update_tick() }
        WM_TIMER => { a.card.check(); a.strip.check_mouse() }
        tray::CALLBACK => a.tray.message(l),
        WM_SETTINGCHANGE => a.show(), // light/dark switch
        WM_DESTROY => {
            a.strip.remove();
            a.tray.show(&[]);
            a.tray.end_alert();
            unsafe { PostQuitMessage(0) }
        }
        _ if m == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } => { a.tray.forget(); a.show() }
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(0)
}

/// --self-test <version>: this program is that version, starts on this computer and can draw its window.
fn self_test(version: &str) -> bool {
    start(HWND::default(), settings::Settings::load());
    let a = app();
    *a.dash.selected.borrow_mut() = dashboard::GUIDE.into();
    let b = gfx::Bitmap::new(dashboard::W as i32, dashboard::H as i32);
    a.dash.draw(&b.graphics(), 1.0, (b.w as f32, b.h as f32), false, &dashboard::View { devs: &[], quiet: &[], saved: &[], notes: &a.notes.borrow(), bluetooth_on: true, settings: &a.settings.borrow(), update: &a.update.borrow() });
    version == update::VERSION && a.dash.content.get() > 0.0
}

/// --snapshot <folder>: reads the devices once (nothing recorded) and saves the strip, each card, the window and the guide as
/// PNGs at 2x for the README, in dark and light.
fn snapshot(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    start(HWND::default(), settings::Settings::load());
    let a = app();
    a.receive(levels(), false);
    let list: Vec<_> = a.devices.borrow().iter().map(|d| (d.key.clone(), d.address.clone())).collect();
    list.into_iter().for_each(|(k, addr)| a.receive(specs(k, addr), false));
    for d in a.devices.borrow_mut().iter_mut() { // the pictures may be published: no addresses or serial numbers
        for (label, value) in d.specs.iter_mut() {
            match *label {
                "Bluetooth address" => *value = "A1:B2:C3:D4:E5:F6".into(),
                "Serial number" | "Receiver serial" | "Paired mouse ID" => *value = "0123ABCD".into(),
                _ => {}
            }
        }
    }
    let settings = a.settings.borrow();
    a.devices.borrow_mut().sort_by_cached_key(|d| (settings.rank(&d.key), d.name.clone()));
    let (devs, quiet) = (a.devices.borrow(), a.quiet.borrow());
    let example = |name: &str, kind, how| Saved { key: String::new(), name: name.into(), kind, how }; // not the names of real ones
    let saved = [example("Headphones", Kind::Headset, How::Audio), example("Wireless Controller", Kind::Gamepad, How::Itself)];
    let view = dashboard::View { devs: &devs, quiet: &quiet, saved: &saved, notes: &a.notes.borrow(), bluetooth_on: a.bluetooth_on.get(), settings: &settings, update: &a.update.borrow() };
    for (light, theme) in [(false, "dark"), (true, "light")] {
        let plate = |b: gfx::Bitmap| { // the strip on a taskbar-coloured plate, so the PNG reads on any page
            let out = gfx::Bitmap::new(b.w + 32, b.h + 16);
            let g = out.graphics();
            g.clear(gfx::gray(if light { 238 } else { 28 }));
            g.image(&b, 16.0, 8.0, b.w as f32, b.h as f32);
            drop(g);
            out
        };
        plate(strip::draw(&devs.iter().collect::<Vec<_>>(), 2.0, light).0).save(&dir.join(format!("strip-{theme}.png")));
        let window = |name: &str| {
            let mut h = dashboard::H * 2.0;
            for _ in 0..2 { // the first round measures: the whole window, no scrolling
                let b = gfx::Bitmap::new(dashboard::W as i32 * 2, h as i32);
                a.dash.draw(&b.graphics(), 2.0, (b.w as f32, b.h as f32), light, &view);
                b.save(&dir.join(format!("window-{name}-{theme}.png")));
                h = h.max(a.dash.content.get());
            }
        };
        *a.dash.selected.borrow_mut() = dashboard::GUIDE.into();
        window(dashboard::GUIDE);
        for d in devs.iter() {
            let kind = format!("{:?}", d.kind).to_lowercase();
            card::snapshot(d, 2.0, light).save(&dir.join(format!("card-{kind}-{theme}.png")));
            *a.dash.selected.borrow_mut() = d.key.clone();
            window(&kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_low_battery_is_told_once() {
        let mut s = (i32::MAX, false);
        let mut told = |levels: &[i32], charging| levels.iter().map(|p| needs_charge(&mut s, *p, charging)).collect::<Vec<_>>();
        assert_eq!(told(&[40, 5, 40, 16, 15, 15, 14, 16, 12, 12], false), [false, false, false, false, false, true, false, false, false, false]);
        assert_eq!(told(&[5, 5, 4, 0], false), [false, true, false, false]);
        assert_eq!(told(&[4, 10], true), [false, false]);
        assert_eq!(told(&[10, 10, 90, 3, 3], false), [false, true, false, false, true]); // after a charge, and straight to 5%
    }
    #[test] fn a_sleeping_logitech_mouse_stays() {
        start(HWND::default(), settings::Settings::load());
        let mouse = || Bt { address: String::new(), name: "Test Mouse 7".into(), pct: 70, hands_free: false, via: "2.4 GHz", charging: false, kind: Some(Kind::Mouse), can_disconnect: false };
        let state = || app().devices.borrow().iter().map(|d| (d.key.clone(), d.pct, d.asleep)).collect::<Vec<_>>();
        logitech::PRESENT.store(true, Relaxed);
        app().apply(None, vec![mouse()], None);
        assert_eq!(state(), [("bt-testmouse7".to_string(), 70, false)]);
        app().apply(None, vec![], None);
        assert_eq!(state(), [("bt-testmouse7".to_string(), 70, true)]);
        logitech::PRESENT.store(false, Relaxed); // receiver unplugged
        app().apply(None, vec![], None);
        assert_eq!(state(), []);
    }
}
