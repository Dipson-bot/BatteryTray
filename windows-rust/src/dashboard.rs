//! The BatteryTray window: every device on the left; the selected one on the right with its level, learned
//! estimates, charge counts, history chart (24 h / 3 days / 7 days) and device details. Opened from the Start menu,
//! by clicking a device on the taskbar, or from the right-click menu. Closed, it uses no memory.
use crate::{app, card::*, devices::*, gfx::*, history::*, settings::Settings, shortcuts, win};
use std::cell::{Cell, RefCell};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::InvalidateRect}, UI::{HiDpi::*, WindowsAndMessaging::*}}};

pub const W: f32 = 1000.0;
pub const H: f32 = 780.0;
const SIDE: f32 = 280.0;

#[derive(Clone)]
enum Act { Select(String), Range(i32), Startup, AllInTray, OnTaskbar(String) }

pub struct Dashboard {
    pub hwnd: Cell<HWND>,
    pub selected: RefCell<String>,
    range: Cell<i32>,
    scroll: Cell<f32>, // the right side scrolls when the window is shorter than it
    pub content: Cell<f32>,
    hits: RefCell<Vec<(RectF, Act)>>,
}

impl Default for Dashboard {
    fn default() -> Self {
        Dashboard { hwnd: Default::default(), selected: Default::default(), range: Cell::new(24), scroll: Default::default(), content: Default::default(), hits: Default::default() }
    }
}

pub struct View<'a> { pub devs: &'a [Device], pub quiet: &'a [Quiet], pub settings: &'a Settings }

impl Dashboard {
    pub fn open(&self, key: Option<&str>) {
        if let Some(k) = key { *self.selected.borrow_mut() = k.into() }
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
        let y = if x < SIDE * dpi(h) { y } else { y + self.scroll.get() }; // the sidebar stays put
        self.hits.borrow().iter().find(|(r, _)| x >= r.X && x < r.X + r.Width && y >= r.Y && y < r.Y + r.Height).map(|(_, a)| a.clone())
    }

    fn act(&self, a: Act) {
        match a {
            Act::Select(k) => { *self.selected.borrow_mut() = k; self.scroll.set(0.0) }
            Act::Range(h) => self.range.set(h),
            Act::Startup => shortcuts::set_startup(!shortcuts::starts_with_windows()),
            Act::AllInTray => app().all_to_tray(!app().all_in_tray()),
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

        // the selected device, or the first one when it is gone
        let mut selected = self.selected.borrow_mut();
        let mut quiet = v.quiet.iter().find(|q| format!("quiet-{}", q.address) == *selected);
        let dev = if quiet.is_some() { None } else { v.devs.iter().find(|d| d.key == *selected).or(v.devs.first()) };
        if dev.is_none() && quiet.is_none() { quiet = v.quiet.first() }
        *selected = dev.map(|d| d.key.clone()).or(quiet.map(|q| format!("quiet-{}", q.address))).unwrap_or_default();

        // ---- sidebar ----
        let sw = SIDE * s;
        g.rect(side, 0.0, 0.0, sw, ch);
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
        if v.devs.is_empty() && v.quiet.is_empty() { g.text("No battery devices connected", &body, dim, 24.0 * s, y) }

        // settings at the bottom of the sidebar
        let by = ch - 142.0 * s;
        g.text("SETTINGS", &caps, dim, 24.0 * s, by);
        let mut toggles = vec![
            ("Start with Windows".to_string(), shortcuts::starts_with_windows(), Act::Startup),
            ("All devices in the tray (^)".into(), !v.devs.is_empty() && v.devs.iter().all(|d| v.settings.in_tray(&d.key)), Act::AllInTray),
        ];
        if let Some(d) = dev { toggles.push((g.fit(&format!("{} on the taskbar", d.name), &body, sw - 80.0 * s), !v.settings.in_tray(&d.key), Act::OnTaskbar(d.key.clone()))) }
        for (i, (label, on, act)) in toggles.into_iter().enumerate() {
            let (x, y) = (24.0 * s, by + (24.0 + 30.0 * i as f32) * s);
            g.round(if on { rgb(0, 120, 212) } else if light { gray(200) } else { gray(80) }, x, y, 36.0 * s, 20.0 * s, 10.0 * s);
            g.dot(WHITE, x + if on { 26.0 } else { 10.0 } * s, y + 10.0 * s, 7.0 * s);
            g.text(&label, &body, fg, x + 46.0 * s, y + s);
            hit(x, y - 4.0 * s, 230.0 * s, 28.0 * s, act);
        }

        let (x0, x1) = (sw + 32.0 * s, cw - 32.0 * s);
        let w = x1 - x0;
        if let Some(q) = quiet {
            // why a connected device shows no battery, and how to get one
            self.content.set(0.0);
            self.scroll.set(0.0);
            g.text(&g.fit(&q.name, &h1, w), &h1, fg, x0, 32.0 * s);
            g.text("Connected · no battery level", &body, dim, x0 + s, 68.0 * s);
            let mut y = 112.0 * s;
            for (head, text) in [
                ("", format!("{} is connected, but it does not tell Windows its battery level, so there is nothing to show. Windows' own Bluetooth panel shows no percentage for it either.", q.name)),
                ("Why", "Many keyboards and mice have two Bluetooth modes. In the older Bluetooth 3.0 mode they send no battery level; in Bluetooth 5.0 (Low Energy) mode they do. The same device often appears as \"BT3.0 …\" in one mode and \"BT5.0 …\" in the other.".into()),
                ("To see its battery", "Remove the device in Settings › Bluetooth & devices, switch it to its Bluetooth 5.0 / BLE channel (its manual says how, often a long press on a channel key), then add it again and choose the name that says 5.0 or BLE. BatteryTray shows it within 20 seconds.".into()),
                ("Bluetooth address", pretty_address(&q.address)),
            ] {
                if !head.is_empty() { g.text(head, &h2, fg, x0, y); y += 24.0 * s }
                y += g.paragraph(&text, &body, dim, x0, y, w) + 18.0 * s;
            }
            return;
        }
        let Some(d) = dev else { return };

        // ---- selected device (scrolls) ----
        let scroll = self.scroll.get().min(self.content.get() - ch).max(0.0);
        self.scroll.set(scroll);
        g.shift(-scroll);
        let accent = accent(d, light);
        let (icon, huge, value) = (Font::new(ICONS, 26.0 * s, false), Font::new(DISPLAY, 40.0 * s, true), Font::new(DISPLAY, 20.0 * s, true));
        let mut y = 28.0 * s;
        g.round(alpha(if light { 40 } else { 56 }, accent), x0, y, 60.0 * s, 60.0 * s, 14.0 * s);
        g.text_center(d.kind.glyph(), &icon, accent, x0, y, 60.0 * s, 60.0 * s);
        let level = format!("{}%", d.pct);
        g.text_right(&level, &huge, fg, x1, y + 2.0 * s);
        g.text(&g.fit(&d.name, &h1, w - 96.0 * s - g.width(&level, &huge)), &h1, fg, x0 + 76.0 * s, y + 4.0 * s);
        g.text(&d.subtitle(), &body, dim, x0 + 77.0 * s, y + 38.0 * s);
        y += 80.0 * s;
        level_bar(g, d.pct, 20, x0, y, w, 10.0 * s, 5.0 * s, 4.0 * s, faint, accent);
        y += 30.0 * s;

        // stat tiles
        let (left, full) = estimates(d);
        let tw = (w - 36.0 * s) / 4.0;
        for (i, (label, (v, sub))) in [
            ("TIME LEFT", left), ("FULL CHARGE", full),
            ("CHARGES", (d.hist.charges.to_string(), format!("since {}", date(d.hist.since, false)))),
            ("FULL CYCLES", (format!("{:.1}", d.hist.discharged as f64 / 100.0), format!("{}% used in total", d.hist.discharged))),
        ].into_iter().enumerate() {
            let x = x0 + i as f32 * (tw + 12.0 * s);
            g.round(tile, x, y, tw, 88.0 * s, 10.0 * s);
            g.text(label, &caps, dim, x + 14.0 * s, y + 12.0 * s);
            g.text(&g.fit(&v, &value, tw - 28.0 * s), &value, fg, x + 14.0 * s, y + 30.0 * s);
            g.text(&g.fit(&sub, &small, tw - 28.0 * s), &small, dim, x + 14.0 * s, y + 62.0 * s);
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
        let (per_use, per_hour) = rates(&d.hist.levels);
        let cycle = last_full_cycle(&d.hist.levels);
        let life: Specs = vec![
            ("Drain per hour of use", per_use.map_or("learning".into(), |v| format!("{v:.1}%"))),
            ("Drain per day", per_hour.map_or("learning".into(), |v| format!("{}%", short(v * 24.0)))),
            ("Last full charge", cycle.as_ref().map_or("not measured yet".into(), |c| format!("{}% → {}% in {}", c.from.pct, c.to.pct, hours_text(c.hours())))),
            ("Use in last full charge", cycle.filter(|c| c.use_hours > 0.0).map_or("–".into(), |c| use_hours(c.use_hours))),
            ("Tracking since", date(d.hist.since, true)),
            ("Readings (7 days)", d.hist.points.len().to_string()),
        ];
        let mut details: Specs = vec![("Type", format!("{}{}", d.kind.name(), if d.kind_from_device { "" } else { " (from name)" }))];
        details.extend(d.specs.iter().cloned());
        if d.specs.is_empty() { details.push(("Details", "reading…".into())) }
        let col = (w - 24.0 * s) / 2.0;
        let mut end = 0f32;
        for (x, head, rows) in [(x0, "Battery life", life), (x0 + col + 24.0 * s, "Device details", details)] {
            g.text(head, &h2, fg, x, y);
            let mut cy = y + 28.0 * s;
            for (k, v) in rows {
                g.text(&g.fit(k, &body, col * 0.45), &body, dim, x, cy);
                g.text(&g.fit(&v, &body, col * 0.55 - 8.0 * s), &body, fg, x + col * 0.45 + 8.0 * s, cy);
                cy += 23.0 * s;
                g.line(faint, 1.0, DashStyleSolid, pt(x, cy - 4.0 * s), pt(x + col, cy - 4.0 * s));
            }
            end = end.max(cy);
        }
        let content = end + 24.0 * s;
        self.content.set(content);
        g.unshift();
        if content > ch { // a thin scroll indicator
            let th = ch * ch / content;
            g.round(faint, cw - 7.0 * s, scroll / (content - ch) * (ch - th) + 2.0 * s, 4.0 * s, th - 4.0 * s, 2.0 * s);
        }
    }
}

fn dpi(h: HWND) -> f32 { unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0 }

extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let d = &app().dash;
    match m {
        WM_PAINT => win::paint(h, |g, w, ht| {
            let (devs, quiet, settings) = (app().devices.borrow(), app().quiet.borrow(), app().settings.borrow());
            d.draw(g, dpi(h), (w as f32, ht as f32), win::apps_light(), &View { devs: &devs, quiet: &quiet, settings: &settings });
        }),
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE | WM_TIMER => d.redraw(),
        WM_LBUTTONUP => if let Some(a) = d.hit(h, l) { d.act(a) },
        WM_MOUSEMOVE => unsafe { SetCursor(LoadCursorW(None, if d.hit(h, l).is_some() { IDC_HAND } else { IDC_ARROW }).ok()); },
        WM_SETCURSOR if l.0 as u32 & 0xFFFF == HTCLIENT => return LRESULT(1), // set by WM_MOUSEMOVE
        WM_MOUSEWHEEL => {
            d.scroll.set((d.scroll.get() - (w.0 >> 16) as i16 as f32 * dpi(h) * 0.5).max(0.0)); // draw() keeps it within the content
            d.redraw();
        }
        WM_GETMINMAXINFO => unsafe {
            (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (860.0 * dpi(h)) as i32, y: (520.0 * dpi(h)) as i32 };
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
