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
mod win;

use devices::*;
use std::{cell::{Cell, RefCell}, io::Write, sync::{atomic::Ordering::Relaxed, mpsc::*}, time::{Duration, Instant}};
use windows::{core::*, Win32::{Foundation::*, System::{Com::*, Threading::CreateMutexW}, UI::WindowsAndMessaging::*}};

const BT_MOUSE: &str = "BT Mouse"; // the same mouse over Bluetooth: one device with the 2.4 GHz one
const POLL: Duration = Duration::from_secs(20); // quick enough to follow a 2.4 GHz / Bluetooth switch
const READINGS: u32 = WM_APP + 1; // from the reading thread, with a boxed Msg
const OPEN: u32 = WM_APP + 2; // from a second start: show the window

/// Reading can take seconds, so it has its own thread: it gets Cmds and posts Msgs back.
enum Cmd { Refresh, Specs(Vec<(String, String)>) } // device keys and Bluetooth addresses
enum Msg { Levels(Option<Reading>, Vec<Bt>, Vec<Quiet>), Specs(String, String, Specs, Option<Kind>) }

pub struct App {
    host: HWND,
    tx: Sender<Cmd>,
    devices: RefCell<Vec<Device>>, // in the order they are shown
    quiet: RefCell<Vec<Quiet>>,
    settings: RefCell<settings::Settings>,
    last_poll: Cell<history::Ticks>,
    menu_open: Cell<bool>,
    strip: strip::Strip,
    card: card::Card,
    dash: dashboard::Dashboard,
    tray: tray::Tray,
}

thread_local! { static APP: Cell<Option<&'static App>> = const { Cell::new(None) } }
/// The one app, on the one UI thread; set before any window that needs it exists.
fn app() -> &'static App { APP.get().expect("app not started") }

pub fn from_wide(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    gfx::start();
    if let [cmd, dir] = &args[..] { if cmd == "--snapshot" { return snapshot(dir.as_ref()) } }
    std::panic::set_hook(Box::new(|e| {
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(std::env::temp_dir().join("BatteryTray-errors.log")) { let _ = writeln!(f, "{}: {e}", history::date(history::now(), true)); }
    }));
    unsafe {
        let _single = CreateMutexW(None, true, w!("BatteryTray.Strip"));
        if GetLastError() == ERROR_ALREADY_EXISTS { // running already: ask that one to show its window
            if let Ok(h) = FindWindowW(w!("BatteryTray.Host"), None) {
                let _ = AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
                let _ = PostMessageW(Some(h), OPEN, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        shortcuts::ensure();
        let first_run = !settings::dir().join("settings.txt").exists();
        let Some(host) = win::create(w!("BatteryTray.Host"), host_proc, WS_POPUP, WS_EX_TOOLWINDOW, None) else { return };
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
    if !host.is_invalid() {
        let target = host.0 as usize;
        std::thread::spawn(move || reader(rx, |m| unsafe {
            let _ = PostMessageW(Some(HWND(target as _)), READINGS, WPARAM(0), LPARAM(Box::into_raw(Box::new(m)) as isize));
        }));
    }
    APP.set(Some(Box::leak(Box::new(App {
        host, tx, settings: settings.into(), devices: Default::default(), quiet: Default::default(), last_poll: history::now().into(), menu_open: Default::default(),
        strip: Default::default(), card: Default::default(), dash: Default::default(), tray: Default::default(),
    }))));
}

fn levels() -> Msg { let d = dongle(); let (b, q) = bluetooth(); Msg::Levels(d, b, q) }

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

fn reader(rx: Receiver<Cmd>, post: impl Fn(Msg)) {
    let mut next = Instant::now();
    loop {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Cmd::Specs(list)) => { list.into_iter().for_each(|(k, a)| post(specs(k, a))); continue }
            Ok(Cmd::Refresh) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        post(levels());
        next = Instant::now() + POLL;
    }
}

impl App {
    fn receive(&self, m: Msg, record: bool) {
        match m {
            Msg::Levels(dongle, bt, quiet) => {
                // seconds since the last poll count as use while a device is awake/connected (capped: sleep gaps are not use)
                let now = history::now();
                let since = ((now - self.last_poll.replace(now)) / history::SEC).clamp(0, 60) as i32;
                self.apply(dongle, bt, record.then_some(since));
                let devs = self.devices.borrow();
                *self.quiet.borrow_mut() = quiet.into_iter().filter(|q| !devs.iter().any(|d| d.address == q.address)).collect();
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
        let mut set = |key: String, name: String, kind: Kind, via, pct, charging, address: Option<String>| {
            let i = self.device(&mut devs, &key, &name, kind);
            let d = &mut devs[i];
            (d.name, d.via, d.pct, d.charging, d.asleep) = (name, via, pct, charging, false);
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
            set(format!("bt-{id}"), name, kind, b.via, b.pct, b.charging, Some(b.address)); // shortcut: connected counts as in use
        }
        match (dongle, mouse.into_iter().next()) {
            (Some(r), _) if r.online => set("mouse".into(), "Mouse".into(), Kind::Mouse, "2.4 GHz", r.pct, r.charging, None),
            (_, Some(b)) => set("mouse".into(), "Mouse".into(), Kind::Mouse, "Bluetooth", b.pct, false, Some(b.address)),
            (Some(r), None) if r.pct > 0 || devs.iter().any(|d| d.key == "mouse") => {
                // receiver plugged in, mouse asleep: keep the last level (the receiver remembers it at start)
                let i = self.device(&mut devs, "mouse", "Mouse", Kind::Mouse);
                if devs[i].pct == 0 { (devs[i].pct, devs[i].via) = (r.pct, "2.4 GHz") }
                devs[i].asleep = true;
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
                key: key.into(), name: name.into(), kind, via: "", pct: 0, charging: false, asleep: false, hist: history::History::open(key),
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
        if strip.is_empty() && hidden.is_empty() { self.card.hide() }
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

    fn menu(&self) {
        enum Do { Open(Option<String>), Tray(String, bool), AllInTray, Startup, Refresh, Exit }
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
                let state = if d.charging { ", charging" } else if d.asleep { ", asleep" } else { "" };
                let _ = AppendMenuW(m, MF_POPUP, sub.0 as usize, &HSTRING::from(format!("{}: {}%{state} ({})", d.name, d.pct, d.via).replace('&', "&&")));
            }
            for q in quiet.iter() { add(m, &format!("{}: connected, no battery level", q.name), MF_STRING, Some(Do::Open(Some(format!("quiet-{}", q.address))))) }
            if devs.is_empty() && quiet.is_empty() { add(m, "No battery devices connected", MF_STRING, None) }
            let any = !devs.is_empty();
            drop((devs, quiet));
            line(m);
            add(m, "All devices in the tray (^)", check(self.all_in_tray()), Some(Do::AllInTray));
            add(m, "Start with Windows", check(shortcuts::starts_with_windows()), Some(Do::Startup));
            if any { add(m, "Tip: drag a device along the strip to reorder it, or onto the ^ to hide it", MF_STRING, None) }
            add(m, "Quick guide", MF_STRING, Some(Do::Open(Some(dashboard::GUIDE.into()))));
            add(m, "Refresh", MF_STRING, Some(Do::Refresh));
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
                Do::AllInTray => self.all_to_tray(!self.all_in_tray()),
                Do::Startup => { shortcuts::set_startup(!shortcuts::starts_with_windows()); self.dash.redraw() }
                Do::Refresh => { let _ = self.tx.send(Cmd::Refresh); }
                Do::Exit => { let _ = DestroyWindow(self.host); }
            }
        }
    }
}

extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(a) = APP.get() else { return unsafe { DefWindowProcW(h, m, w, l) } };
    match m {
        READINGS => {
            a.receive(*unsafe { Box::from_raw(l.0 as *mut Msg) }, true);
            a.want_specs();
            a.show();
        }
        OPEN => a.open_window(None),
        WM_TIMER if w.0 == 1 => a.strip.place(),
        WM_TIMER => { a.card.check(); a.strip.check_mouse() }
        tray::CALLBACK => a.tray.message(l),
        WM_SETTINGCHANGE => a.show(), // light/dark switch
        WM_DESTROY => {
            a.strip.remove();
            a.tray.show(&[]);
            unsafe { PostQuitMessage(0) }
        }
        _ if m == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } => { a.tray.forget(); a.show() }
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(0)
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
    let view = dashboard::View { devs: &devs, quiet: &quiet, settings: &settings };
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
    #[test] fn a_sleeping_logitech_mouse_stays() {
        start(HWND::default(), settings::Settings::load());
        let mouse = || Bt { address: String::new(), name: "Test Mouse 7".into(), pct: 70, hands_free: false, via: "2.4 GHz", charging: false, kind: Some(Kind::Mouse) };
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
