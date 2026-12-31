//! The BatteryTray window: every device on the left; the selected one on the right with its level, learned
//! estimates, history chart (24 h / 3 days / 7 days) and device details. Opened from the Start menu,
//! by clicking a device on the taskbar, or from the right-click menu. Closed, it uses no memory.
use crate::{app, card::*, devices::*, gfx::*, history::*, settings::Settings, shortcuts, update, win, Update};
use std::{cell::{Cell, RefCell}, collections::HashMap};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::InvalidateRect}, UI::{HiDpi::*, WindowsAndMessaging::*}}};

pub const W: f32 = 1000.0;
pub const H: f32 = 780.0;
const SIDE: f32 = 280.0;
pub const GUIDE: &str = "guide"; // selected like a device

const GUIDE_TEXT: [(&str, &str); 6] = [
    ("On the taskbar", "Point at a device for its card, click it for this window, right-click it for the menu. Move onto the card to click its Disconnect button; to have the card close at once instead, turn off \"Hover card stays open\". Drag a device sideways to reorder it, or onto the ^ arrow to hide it there."),
    ("What works", "Bluetooth keyboards, mice, headphones, speakers and pens that show a percentage in Windows Settings › Bluetooth & devices. Xbox, PlayStation (DualShock 4, DualSense) and Nintendo Switch controllers. Mice and keyboards on a Logitech Unifying, Bolt or Lightspeed receiver, and a mouse on the HS6219 receiver (USB ID 32C2:0027)."),
    ("What does not work", "Other 2.4 GHz USB receivers (Razer, Corsair, headset dongles and so on): each brand keeps its battery level to its own app. If the device also has Bluetooth, connect it that way. Wired devices and speakers that do not report a level have nothing to show."),
    ("A device is missing", "Switch it on, use it and wait 20 seconds. Many keyboards and mice send their level only in Bluetooth 5.0 (BLE) mode, not in 3.0 mode: pair them again under the name that says 5.0 or BLE. A PlayStation controller on Bluetooth sends its level only after a game or Steam has used it, or on the cable. Xbox and Switch controllers may know only a few steps, such as 100, 60, 25."),
    ("How time left is learned", "It says \"Learning…\" until the battery has dropped during at least 30 minutes of use, and \"roughly\" until half of the battery has been measured. Use the device from full to nearly empty once for good numbers. The percentage comes from the device itself, and many only report steps such as 100, 80, 60."),
    ("Good to know", "Grey number: asleep. Red: 15% or less, and a notification tells you once (again at 5%); \"Low battery alert\" turns that off. Blue: charging. Closing this window keeps BatteryTray on the taskbar; to quit, right-click a device and choose Exit. Turn on \"Start with Windows\" at the bottom left to have it every day. The switch next to a device's name puts it on the taskbar or behind the ^ arrow. Disconnect and Connect work at once for earbuds and headsets; Bluetooth 5.0 keyboards and mice and the HS6219 mouse are switched off and on in Windows instead, which needs your permission. New versions install themselves from GitHub; to turn that off, right-click a device and choose Updates. Nothing about you or your devices is sent."),
];

#[derive(Clone)]
enum Act { Select(String), Range(i32), Startup, AllInTray, CardStays, Bluetooth, OnTaskbar(String), Disconnect(String), Connect(String), CheckUpdate, UpdateNow, Alert }

pub struct Dashboard {
    pub hwnd: Cell<HWND>,
    pub selected: RefCell<String>,
    range: Cell<i32>,
    scroll: Cell<f32>, // the right side scrolls when the window is shorter than it
    pub content: Cell<f32>,
    side: Cell<f32>, // the same for the sidebar
    side_content: Cell<f32>,
    hits: RefCell<Vec<(RectF, Act)>>,
}

impl Default for Dashboard {
    fn default() -> Self {
        Dashboard { hwnd: Default::default(), selected: Default::default(), range: Cell::new(24), scroll: Default::default(), content: Default::default(), side: Default::default(), side_content: Default::default(), hits: Default::default() }
    }
}

pub struct View<'a> { pub devs: &'a [Device], pub quiet: &'a [Quiet], pub saved: &'a [Saved], pub notes: &'a HashMap<String, &'static str>, pub bluetooth_on: bool, pub settings: &'a Settings, pub update: &'a Update }

impl Dashboard {
    pub fn open(&self, key: Option<&str>) {
        if let Some(k) = key {
            *self.selected.borrow_mut() = k.into();
            self.scroll.set(0.0);
        } else if self.hwnd.get().is_invalid() && *self.selected.borrow() == GUIDE { self.selected.borrow_mut().clear() }
        unsafe {
            if self.hwnd.get().is_invalid() {
                let Some(h) = win::create(w!("BatteryTray.Window"), wndproc, WS_OVERLAPPEDWINDOW, WINDOW_EX_STYLE(0), None) else { return };
                self.hwnd.set(h);
                let mut area = RECT::default();
                let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut area as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                let (aw, ah, s) = (area.right - area.left, area.bottom - area.top, win::scale_at(area));
                let mut r = RECT { left: 0, top: 0, right: ((W * s) as i32).min(aw - 40), bottom: ((H * s) as i32).min(ah - 60) };
                let _ = AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), (96.0 * s) as u32);
                let (w, ht) = (r.right - r.left, r.bottom - r.top);
                let _ = SetWindowPos(h, None, area.left + (aw - w) / 2, area.top + ((ah - ht) / 2).max(0), w, ht, SWP_NOZORDER | SWP_NOACTIVATE);
                SetTimer(Some(h), 1, 60_000, None); // keeps "time left" and the chart's "now" current
            }
            let h = self.hwnd.get();
            let dark = BOOL::from(!win::apps_light());
            let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(h);
        }
        self.redraw();
    }

    pub fn redraw(&self) { if !self.hwnd.get().is_invalid() { unsafe { let _ = InvalidateRect(Some(self.hwnd.get()), None, false); } } }

    fn hit(&self, h: HWND, l: LPARAM) -> Option<Act> {
        let (x, y) = (l.0 as i16 as f32, (l.0 >> 16) as i16 as f32);
        let y = y + if x < SIDE * dpi(h) { self.side.get() } else { self.scroll.get() };
        self.hits.borrow().iter().find(|(r, _)| x >= r.X && x < r.X + r.Width && y >= r.Y && y < r.Y + r.Height).map(|(_, a)| a.clone())
    }

    fn act(&self, a: Act) {
        match a {
            Act::Select(k) => { *self.selected.borrow_mut() = k; self.scroll.set(0.0) }
            Act::Range(h) => self.range.set(h),
            Act::Startup => shortcuts::set_startup(!shortcuts::starts_with_windows()),
            Act::AllInTray => app().all_to_tray(!app().all_in_tray()),
            Act::CardStays => app().toggle_card_stays(),
            Act::Alert => app().toggle_alert(),
            Act::Bluetooth => app().toggle_bluetooth(),
            Act::CheckUpdate => app().ask_update(update::Ask::Check),
            Act::UpdateNow => app().update_now(),
            Act::Connect(k) => app().connect(&k),
            Act::Disconnect(k) => app().disconnect(&k),
            Act::OnTaskbar(k) => { let hidden = app().settings.borrow().in_tray(&k); app().move_to_tray(&k, !hidden) }
        }
        self.redraw();
    }

    /// Draws the whole window; also used for README screenshots.
    pub fn draw(&self, g: &G, s: f32, (cw, ch): (f32, f32), light: bool, v: &View) {
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let mut hit = |x, y, w, h, a| hits.push((RectF { X: x, Y: y, Width: w, Height: h }, a));
        let (bg, side, tile) = if light { (gray(243), gray(235), WHITE) } else { (gray(24), gray(32), gray(40)) };
        let (fg, dim, faint) = if light { (gray(26), gray(96), gray(218)) } else { (WHITE, gray(160), gray(62)) };
        let (icons, title) = (Font::new(ICONS, 18.0 * s, false), Font::new(DISPLAY, 20.0 * s, true));
        let (h1, h2) = (Font::new(DISPLAY, 24.0 * s, true), Font::new(TEXT, 14.0 * s, true));
        let (body, bold) = (Font::new(TEXT, 13.0 * s, false), Font::new(TEXT, 13.0 * s, true));
        let (small, caps) = (Font::new(TEXT, 12.0 * s, false), Font::new(TEXT, 10.5 * s, true));
        g.clear(bg);
        let switch = |on: bool, x: f32, y: f32| {
            g.round(if on { rgb(0, 120, 212) } else if light { gray(200) } else { gray(80) }, x, y, 36.0 * s, 20.0 * s, 10.0 * s);
            g.dot(WHITE, x + if on { 26.0 } else { 10.0 } * s, y + 10.0 * s, 7.0 * s);
        };

        // the selected device, or the first one when it is gone
        let mut selected = self.selected.borrow_mut();
        let guide = *selected == GUIDE || v.devs.is_empty() && v.quiet.is_empty();
        let mut quiet = v.quiet.iter().find(|q| format!("quiet-{}", q.address) == *selected);
        let dev = if quiet.is_some() || guide { None } else { v.devs.iter().find(|d| d.key == *selected).or(v.devs.first()) };
        if dev.is_none() && quiet.is_none() && !guide { quiet = v.quiet.first() }
        if !guide { *selected = dev.map(|d| d.key.clone()).or(quiet.map(|q| format!("quiet-{}", q.address))).unwrap_or_default() }

        // ---- sidebar ----
        let sw = SIDE * s;
        g.rect(side, 0.0, 0.0, sw, ch);
        let side_scroll = self.side.get().min(self.side_content.get() - ch).max(0.0);
        self.side.set(side_scroll);
        g.shift(-side_scroll);
        g.image(&Bitmap::logo(), 22.0 * s, 22.0 * s, 28.0 * s, 28.0 * s);
        g.text("BatteryTray", &title, fg, 58.0 * s, 22.0 * s);
        let (rx, rw) = (12.0 * s, sw - 24.0 * s);
        let mut y = 76.0 * s;
        if !v.devs.is_empty() || v.quiet.is_empty() { g.text("DEVICES", &caps, dim, 24.0 * s, y); y += 22.0 * s }
        for d in v.devs {
            let acc = accent(d, light);
            if dev.is_some_and(|x| x.key == d.key) {
                g.round(tile, rx, y, rw, 62.0 * s, 8.0 * s);
                g.round(acc, rx, y + 16.0 * s, 3.0 * s, 30.0 * s, 1.5 * s);
            }
            g.round(alpha(if light { 40 } else { 56 }, acc), rx + 14.0 * s, y + 13.0 * s, 36.0 * s, 36.0 * s, 9.0 * s);
            g.text_center(d.kind.glyph(), &icons, acc, rx + 14.0 * s, y + 13.0 * s, 36.0 * s, 36.0 * s);
            let pct = format!("{}%", d.pct);
            let room = rw - 88.0 * s - g.width(&pct, &h2);
            g.text_right(&pct, &h2, if d.asleep { dim } else { fg }, rx + rw - 14.0 * s, y + 21.0 * s);
            g.text(&g.fit(&d.name, &bold, room), &bold, fg, rx + 62.0 * s, y + 12.0 * s);
            let line = format!("{} · {}{}", d.via, d.state(), if v.settings.in_tray(&d.key) { " · in tray" } else { "" });
            g.text(&g.fit(&line, &small, room), &small, dim, rx + 62.0 * s, y + 32.0 * s);
            hit(rx, y, rw, 62.0 * s, Act::Select(d.key.clone()));
            y += 68.0 * s;
        }
        if !v.quiet.is_empty() {
            // connected devices that give no battery level: listed so the window never looks wrongly empty
            if !v.devs.is_empty() { y += 8.0 * s }
            g.text("CONNECTED, NO BATTERY LEVEL", &caps, dim, 24.0 * s, y);
            y += 22.0 * s;
            for q in v.quiet {
                if quiet.is_some_and(|x| x.address == q.address) { g.round(tile, rx, y, rw, 52.0 * s, 8.0 * s) }
                g.text_center(Kind::guess(&q.name, false).glyph(), &icons, dim, rx + 14.0 * s, y + 8.0 * s, 36.0 * s, 36.0 * s);
                g.text(&g.fit(&q.name, &bold, rw - 76.0 * s), &bold, fg, rx + 62.0 * s, y + 8.0 * s);
                g.text("no battery level", &small, dim, rx + 62.0 * s, y + 28.0 * s);
                hit(rx, y, rw, 52.0 * s, Act::Select(format!("quiet-{}", q.address)));
                y += 56.0 * s;
            }
        }
        if v.devs.is_empty() && v.quiet.is_empty() { g.text("No battery devices connected", &body, dim, 24.0 * s, y); y += 22.0 * s }

        if !v.saved.is_empty() {
            // paired in Windows but not connected now
            y += 8.0 * s;
            g.text("NOT CONNECTED", &caps, dim, 24.0 * s, y);
            y += 22.0 * s;
            for d in v.saved {
                let button = d.how != How::Itself;
                let bw = if button { g.width("Connect", &small) + 20.0 * s } else { 0.0 };
                let room = rw - 76.0 * s - bw;
                g.text_center(d.kind.glyph(), &icons, dim, rx + 14.0 * s, y + 8.0 * s, 36.0 * s, 36.0 * s);
                g.text(&g.fit(&d.name, &bold, room), &bold, fg, rx + 62.0 * s, y + 8.0 * s);
                let note = v.notes.get(&d.key).copied().unwrap_or_default();
                let line = if !note.is_empty() { note } else { match d.how { How::Itself => "connects when switched on", How::Switch(_) => "off on this PC", How::Audio => "saved" } };
                g.text(&g.fit(line, &small, room), &small, dim, rx + 62.0 * s, y + 28.0 * s);
                if button {
                    let bx = rx + rw - 10.0 * s - bw;
                    g.round(tile, bx, y + 14.0 * s, bw, 24.0 * s, 12.0 * s);
                    g.round_border(faint, bx, y + 14.0 * s, bw, 24.0 * s, 12.0 * s);
                    g.text_center("Connect", &small, fg, bx, y + 14.0 * s, bw, 24.0 * s);
                    hit(bx, y + 14.0 * s, bw, 24.0 * s, Act::Connect(d.key.clone()));
                }
                y += 56.0 * s;
            }
        }

        // settings at the bottom of the sidebar
        let by = (ch - 266.0 * s).max(y + 14.0 * s); // below the devices: with many of them the sidebar scrolls
        g.text("SETTINGS", &caps, dim, 24.0 * s, by);
        let toggles = [
            ("Start with Windows", shortcuts::starts_with_windows(), Act::Startup),
            ("All devices in the tray (^)", !v.devs.is_empty() && v.devs.iter().all(|d| v.settings.in_tray(&d.key)), Act::AllInTray),
            ("Hover card stays open", v.settings.card_stays, Act::CardStays),
            ("Low battery alert", v.settings.alert, Act::Alert),
            ("Bluetooth", v.bluetooth_on, Act::Bluetooth),
        ];
        for (i, (label, on, act)) in toggles.into_iter().enumerate() {
            let (x, y) = (24.0 * s, by + (24.0 + 30.0 * i as f32) * s);
            switch(on, x, y);
            g.text(label, &body, fg, x + 46.0 * s, y + s);
            hit(x, y - 4.0 * s, 230.0 * s, 28.0 * s, act);
        }

        let gy = by + 180.0 * s;
        if guide { g.round(tile, rx, gy - 5.0 * s, rw, 30.0 * s, 8.0 * s) }
        g.text_center("\u{E897}", &icons, dim, 24.0 * s, gy, 36.0 * s, 20.0 * s);
        g.text("Quick guide", &body, fg, 70.0 * s, gy + s);
        hit(rx, gy - 5.0 * s, rw, 30.0 * s, Act::Select(GUIDE.into()));

        // the version, and what to do about a newer one
        let vy = gy + 34.0 * s;
        g.text(&format!("Version {}", update::VERSION), &small, dim, 24.0 * s, vy + 3.0 * s);
        let (text, act) = match (&v.update.ready, v.update.checking, v.update.installing) {
            (_, _, true) => ("Updating…".into(), None),
            (Some(new), ..) => (format!("Update to v{new}"), Some(Act::UpdateNow)),
            (None, true, _) => ("Checking…".into(), None),
            _ => ("Check for updates".into(), Some(Act::CheckUpdate)),
        };
        let bw = g.width(&text, &small) + 20.0 * s;
        let bx = rx + rw - 10.0 * s - bw;
        let new = v.update.ready.is_some();
        g.round(if new { rgb(0, 120, 212) } else { tile }, bx, vy, bw, 24.0 * s, 12.0 * s);
        if !new { g.round_border(faint, bx, vy, bw, 24.0 * s, 12.0 * s) }
        g.text_center(&text, &small, if new { WHITE } else { fg }, bx, vy, bw, 24.0 * s);
        if let Some(a) = act { hit(bx, vy, bw, 24.0 * s, a) }
        self.side_content.set(by + 266.0 * s);
        g.unshift();
        // a thin scroll indicator for a side that does not fit
        let bar = |right: f32, scroll: f32, content: f32| if content > ch + 1.0 {
            let th = ch * ch / content;
            g.round(faint, right - 7.0 * s, scroll / (content - ch) * (ch - th) + 2.0 * s, 4.0 * s, th - 4.0 * s, 2.0 * s);
        };
        bar(sw, side_scroll, self.side_content.get());

        let (x0, x1) = (sw + 32.0 * s, cw - 32.0 * s);
        let w = x1 - x0;
        let scroll = self.scroll.get().min(self.content.get() - ch).max(0.0);
        self.scroll.set(scroll);
        g.shift(-scroll);
        let page = |head: &str, sub: &str, parts: &[(&str, &str)]| {
            g.text(&g.fit(head, &h1, w), &h1, fg, x0, 32.0 * s);
            g.text(sub, &body, dim, x0 + s, 68.0 * s);
            let mut y = 108.0 * s;
            for (head, text) in parts {
                if !head.is_empty() { g.text(head, &h2, fg, x0, y); y += 24.0 * s }
                y += g.paragraph(text, &body, dim, x0 - 2.0 * s, y, w) + 16.0 * s;
            }
            self.content.set(y + 12.0 * s);
            g.unshift();
            bar(cw, scroll, self.content.get());
        };
        if guide { return page("Quick guide", "How to use BatteryTray, and which devices it supports", &GUIDE_TEXT) }
        if let Some(q) = quiet {
            // why a connected device shows no battery, and how to get one
            return page(&q.name, "Connected · no battery level", &[
                ("", &format!("{} is connected, but it does not tell Windows its battery level, so there is nothing to show. Windows' own Bluetooth panel shows no percentage for it either.", q.name)),
                ("Why", "Many keyboards and mice have two Bluetooth modes. In the older Bluetooth 3.0 mode they send no battery level; in Bluetooth 5.0 (Low Energy) mode they do. The same device often appears as \"BT3.0 …\" in one mode and \"BT5.0 …\" in the other."),
                ("To see its battery", "Remove the device in Settings › Bluetooth & devices, switch it to its Bluetooth 5.0 / BLE channel (its manual says how, often a long press on a channel key), then add it again and choose the name that says 5.0 or BLE. BatteryTray shows it within 20 seconds."),
                ("Bluetooth address", &pretty_address(&q.address)),
            ]);
        }
        let Some(d) = dev else { return };

        // ---- selected device (scrolls) ----
        let accent = accent(d, light);
        let (icon, huge, value) = (Font::new(ICONS, 26.0 * s, false), Font::new(DISPLAY, 40.0 * s, true), Font::new(DISPLAY, 20.0 * s, true));
        let mut y = 28.0 * s;
        g.round(alpha(if light { 40 } else { 56 }, accent), x0, y, 60.0 * s, 60.0 * s, 14.0 * s);
        g.text_center(d.kind.glyph(), &icon, accent, x0, y, 60.0 * s, 60.0 * s);
        let level = format!("{}%", d.pct);
        g.text_right(&level, &huge, fg, x1, y + 2.0 * s);
        let tw = 46.0 * s + g.width("On the taskbar", &small);
        let name = g.fit(&d.name, &h1, w - 124.0 * s - g.width(&level, &huge) - tw);
        g.text(&name, &h1, fg, x0 + 76.0 * s, y + 4.0 * s);
        let tx = x0 + 92.0 * s + g.width(&name, &h1);
        switch(!v.settings.in_tray(&d.key), tx, y + 9.0 * s);
        g.text("On the taskbar", &small, dim, tx + 44.0 * s, y + 11.0 * s);
        hit(tx, y + 5.0 * s, tw, 28.0 * s, Act::OnTaskbar(d.key.clone()));
        g.text(&d.subtitle(), &body, dim, x0 + 77.0 * s, y + 38.0 * s);
        if d.can_disconnect || d.can_switch() {
            let label = if v.notes.get(&d.key).is_some_and(|n| !n.is_empty()) { "Disconnecting…" } else { "Disconnect" };
            let (bx, bw) = (x0 + 91.0 * s + g.width(&d.subtitle(), &body), g.width(label, &small) + 20.0 * s);
            g.round(tile, bx, y + 35.0 * s, bw, 24.0 * s, 12.0 * s);
            g.round_border(faint, bx, y + 35.0 * s, bw, 24.0 * s, 12.0 * s);
            g.text_center(label, &small, fg, bx, y + 35.0 * s, bw, 24.0 * s);
            hit(bx, y + 35.0 * s, bw, 24.0 * s, Act::Disconnect(d.key.clone()));
        }
        y += 80.0 * s;
        level_bar(g, d.pct, 20, x0, y, w, 10.0 * s, 5.0 * s, 4.0 * s, faint, accent);
        y += 30.0 * s;

        // stat tiles
        let (left, full) = estimates(d);
        let tw = (w - 12.0 * s) / 2.0;
        for (i, (label, (v, sub))) in [
            ("TIME LEFT", left), ("FULL CHARGE", full),
        ].into_iter().enumerate() {
            let x = x0 + i as f32 * (tw + 12.0 * s);
            g.round(tile, x, y, tw, 88.0 * s, 10.0 * s);
            g.text(label, &caps, dim, x + 14.0 * s, y + 12.0 * s);
            let room = tw - 22.0 * s;
            let font = if g.width(&v, &value) > room { &h2 } else { &value }; // a small window
            g.text(&g.fit(&v, font, room), font, fg, x + 14.0 * s, y + 30.0 * s);
            g.text(&g.fit(&sub, &small, room), &small, dim, x + 14.0 * s, y + 62.0 * s);
        }
        y += 108.0 * s;

        // history chart with range buttons
        g.text("Battery history", &h2, fg, x0, y);
        let mut bx = x1;
        let range = self.range.get();
        for (hours, label) in [(168, "7 days"), (72, "3 days"), (24, "24 h")] {
            let bw = g.width(label, &small) + 20.0 * s;
            bx -= bw;
            let on = range == hours;
            g.round(if on { accent } else { tile }, bx, y - 3.0 * s, bw, 24.0 * s, 12.0 * s);
            g.text(label, &small, if !on { fg } else if light { WHITE } else { gray(20) }, bx + 10.0 * s, y + s);
            hit(bx, y - 3.0 * s, bw, 24.0 * s, Act::Range(hours));
            bx -= 6.0 * s;
        }
        y += 32.0 * s;
        g.round(tile, x0, y, w, 178.0 * s, 10.0 * s);
        let (top, bot, left, right) = (y + 14.0 * s, y + 146.0 * s, x0 + 40.0 * s, x1 - 14.0 * s);
        let now_x = left + (right - left) * 0.8; // 80% history, 20% forecast
        for lv in [0, 50, 100] {
            let ly = bot - (bot - top) * lv as f32 / 100.0;
            g.line(faint, 1.0, DashStyleDot, pt(left, ly), pt(right, ly));
            g.text_right(&format!("{lv}%"), &small, dim, left - 8.0 * s, ly - 8.0 * s);
        }
        g.line(faint, 1.0, DashStyleSolid, pt(now_x, top), pt(now_x, bot));
        let here = chart(g, d, accent, s, (left, now_x, right), (top, bot), range as f64, range as f64 / 4.0);
        g.dot(accent, here.X, here.Y, 5.0 * s);
        g.text(&if range == 24 { "24 h ago".into() } else { format!("{} days ago", range / 24) }, &small, dim, left, bot + 8.0 * s);
        g.text("now", &small, dim, now_x - g.width("now", &small) / 2.0, bot + 8.0 * s);
        g.text_right("forecast", &small, dim, right, bot + 8.0 * s);
        y += 198.0 * s;

        // two columns: battery life and device details
        let (learned, cycle) = (d.hist.learned(), d.hist.last_full_cycle());
        let life: Specs = vec![
            ("Drain per hour of use", learned.as_ref().map_or("learning".into(), |l| format!("{:.1}%", 100.0 / l.full()))),
            ("Drain per day", learned.as_ref().and_then(|l| Some(2400.0 / l.full() / l.pace?)).map_or("learning".into(), |v| format!("{}%", short(v)))),
            ("Last full charge", cycle.as_ref().map_or("not measured yet".into(), |c| format!("{}% → {}% in {}", c.from, c.to, hours_text(c.hours)))),
            ("Use in last full charge", cycle.filter(|c| c.use_hours > 0.0).map_or("–".into(), |c| use_hours(c.use_hours))),
            ("Tracking since", date(d.hist.since(), true)),
            ("Readings (90 days)", d.hist.points.len().to_string()),
        ];
        let mut details: Specs = vec![("Type", format!("{}{}", d.kind.name(), if d.kind_from_device { "" } else { " (from name)" }))];
        details.extend(d.specs.iter().cloned());
        if d.specs.is_empty() { details.push(("Details", "reading…".into())) }
        if !d.can_disconnect && !d.can_switch() { details.push(("To disconnect", "switch the device off".into())) }
        let col = (w - 24.0 * s) / 2.0;
        let mut end = 0f32;
        for (x, head, rows) in [(x0, "Battery life", life), (x0 + col + 24.0 * s, "Device details", details)] {
            g.text(head, &h2, fg, x, y);
            let mut cy = y + 28.0 * s;
            for (k, v) in rows {
                g.text(&g.fit(k, &body, col * 0.47), &body, dim, x, cy);
                g.text(&g.fit(&v, &body, col * 0.53 - 8.0 * s), &body, fg, x + col * 0.47 + 8.0 * s, cy);
                cy += 23.0 * s;
                g.line(faint, 1.0, DashStyleSolid, pt(x, cy - 4.0 * s), pt(x + col, cy - 4.0 * s));
            }
            end = end.max(cy);
        }
        let content = end + 24.0 * s;
        self.content.set(content);
        g.unshift();
        bar(cw, scroll, content);
    }
}

fn dpi(h: HWND) -> f32 { unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0 }

extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let d = &app().dash;
    match m {
        WM_PAINT => win::paint(h, |g, w, ht| {
            let (devs, quiet, saved, settings) = (app().devices.borrow(), app().quiet.borrow(), app().saved.borrow(), app().settings.borrow());
            d.draw(g, dpi(h), (w as f32, ht as f32), win::apps_light(), &View { devs: &devs, quiet: &quiet, saved: &saved, notes: &app().notes.borrow(), bluetooth_on: app().bluetooth_on.get(), settings: &settings, update: &app().update.borrow() });
        }),
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE | WM_TIMER => d.redraw(),
        WM_LBUTTONUP => if let Some(a) = d.hit(h, l) { d.act(a) },
        WM_MOUSEMOVE => unsafe { SetCursor(LoadCursorW(None, if d.hit(h, l).is_some() { IDC_HAND } else { IDC_ARROW }).ok()); },
        WM_SETCURSOR if l.0 as u32 & 0xFFFF == HTCLIENT => return LRESULT(1), // set by WM_MOUSEMOVE
        WM_MOUSEWHEEL => {
            let mut p = win::cursor();
            unsafe { let _ = windows::Win32::Graphics::Gdi::ScreenToClient(h, &mut p); }
            let side = if (p.x as f32) < SIDE * dpi(h) { &d.side } else { &d.scroll };
            side.set((side.get() - (w.0 >> 16) as i16 as f32 * dpi(h) * 0.5).max(0.0)); // draw() keeps it within the content
            d.redraw();
        }
        WM_GETMINMAXINFO => unsafe {
            (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (900.0 * dpi(h)) as i32, y: (520.0 * dpi(h)) as i32 };
        },
        WM_DPICHANGED => unsafe {
            let r = *(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        },
        WM_DESTROY => d.hwnd.set(HWND::default()),
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(0)
}
