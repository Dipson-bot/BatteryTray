//! Hover card for one device: icon tile, name and state, level, segmented bar, "time left" and "full charge"
//! tiles, 12 h history with a 12 h forecast, and the last measured full charge.
use crate::{app, devices::Device, gfx::*, history::*, win};
use std::cell::{Cell, RefCell};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::InvalidateRect}, UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*}}};

pub const LOW: i32 = 15;
pub const W: f32 = 328.0;
pub const H: f32 = 326.0;
const GRACE: u32 = 8; // checks of 50 ms: time to cross the gap between the taskbar and the card

pub fn low_color(light: bool) -> Color { if light { rgb(196, 43, 28) } else { rgb(255, 99, 97) } }
pub fn accent(d: &Device, light: bool) -> Color {
    if d.charging { if light { rgb(0, 95, 184) } else { rgb(96, 205, 255) } }
    else if d.pct <= LOW { low_color(light) }
    else if light { rgb(16, 124, 16) } else { rgb(108, 203, 95) }
}
fn back(light: bool) -> Color { if light { gray(250) } else { gray(32) } }

#[derive(Default)]
pub struct Card { hwnd: Cell<HWND>, pub key: RefCell<String>, pub visible: Cell<bool>, anchor: Cell<RECT>, away: Cell<u32> }

/// The Disconnect button, only on a card that can be clicked: x, y, width, height, below everything else.
fn button(d: &Device) -> Option<(f32, f32, f32, f32)> { ((d.can_disconnect || d.can_switch()) && app().settings.borrow().card_stays).then_some((18.0, H, W - 36.0, 30.0)) }
fn height(d: &Device) -> f32 { button(d).map_or(H, |(_, y, _, h)| y + h + 16.0) }

impl Card {
    /// Shows the device's card above `item`, until the cursor leaves `anchor` (and the card, if it stays).
    pub fn show(&self, key: &str, item: RECT, anchor: RECT) {
        let light = win::taskbar_light();
        if self.hwnd.get().is_invalid() {
            let Some(h) = win::create(w!("BatteryTray.Card"), wndproc, WS_POPUP, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, None) else { return };
            self.hwnd.set(h);
        }
        let h = self.hwnd.get();
        *self.key.borrow_mut() = key.into();
        self.anchor.set(anchor);
        self.away.set(0);
        let tall = app().devices.borrow().iter().find(|d| d.key == key).map_or(H, height);
        let s = win::scale_at(anchor);
        let (area, w, ht, m) = (win::work_area(anchor), (W * s) as i32, (tall * s) as i32, (8.0 * s) as i32);
        let x = ((item.left + item.right - w) / 2).min(area.right - w - m).max(area.left + m);
        // above the taskbar, or above the icon when it sits higher up (hidden-icons flyout)
        let y = (area.bottom.min(item.top) - ht - (10.0 * s) as i32).max(area.top);
        unsafe {
            let (round, border) = (DWMWCP_ROUND.0, if light { 0xE0E0E0u32 } else { 0x424242 });
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, w, ht, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.visible.set(true);
        self.redraw();
    }

    pub fn redraw(&self) { if self.visible.get() { unsafe { let _ = InvalidateRect(Some(self.hwnd.get()), None, false); } } }

    pub fn hide(&self) { if self.visible.replace(false) { unsafe { let _ = ShowWindow(self.hwnd.get(), SW_HIDE); } } }

    /// Only while over the strip, the icon or (if it stays) the card itself, so it never lingers over other taskbar widgets.
    pub fn check(&self) {
        if !self.visible.get() { return }
        let (stays, c, mut r) = (app().settings.borrow().card_stays, win::cursor(), RECT::default());
        let _ = unsafe { GetWindowRect(self.hwnd.get(), &mut r) };
        if win::contains(self.anchor.get(), c) || stays && win::contains(r, c) { return self.away.set(0) }
        self.away.set(self.away.get() + 1);
        if !stays || self.away.get() > GRACE { self.hide() }
    }

    /// The device to disconnect when the button is at this point of the card.
    fn hit(&self, h: HWND, l: LPARAM) -> Option<String> {
        let s = unsafe { GetDpiForWindow(h) } as f32 / 96.0;
        let (px, py) = (l.0 as i16 as f32 / s, (l.0 >> 16) as i16 as f32 / s);
        let (devs, key) = (app().devices.borrow(), self.key.borrow());
        let (x, y, w, h) = button(devs.iter().find(|d| d.key == *key)?)?;
        (px >= x && px < x + w && py >= y && py < y + h).then(|| key.clone())
    }
}

extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => win::paint(h, |g, _, _| {
            let light = win::taskbar_light();
            g.clear(back(light));
            let (devs, key) = (app().devices.borrow(), app().card.key.borrow());
            if let Some(d) = devs.iter().find(|d| d.key == *key) { draw(g, d, unsafe { GetDpiForWindow(h) } as f32 / 96.0, light) }
        }),
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONUP => if let Some(k) = app().card.hit(h, l) { app().disconnect(&k) },
        WM_MOUSEMOVE => unsafe { SetCursor(LoadCursorW(None, if app().card.hit(h, l).is_some() { IDC_HAND } else { IDC_ARROW }).ok()); },
        WM_SETCURSOR => return LRESULT(1), // set by WM_MOUSEMOVE
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(0)
}

/// Card as a picture with rounded corners, for README screenshots.
pub fn snapshot(d: &Device, s: f32, light: bool) -> Bitmap {
    let b = Bitmap::new((W * s) as i32, (height(d) * s) as i32);
    let (g, w, h) = (b.graphics(), b.w as f32, b.h as f32);
    g.round(back(light), 0.5, 0.5, w - 1.0, h - 1.0, 8.0 * s);
    g.round_border(if light { gray(224) } else { gray(66) }, 0.5, 0.5, w - 1.0, h - 1.0, 8.0 * s);
    draw(&g, d, s, light);
    b
}

/// A bar of `n` segments, the last filled one in proportion.
pub fn level_bar(g: &G, pct: i32, n: i32, x: f32, y: f32, w: f32, h: f32, gap: f32, r: f32, track: Color, fill: Color) {
    let (sw, share) = ((w - (n - 1) as f32 * gap) / n as f32, 100.0 / n as f32);
    for i in 0..n {
        let (sx, part) = (x + i as f32 * (sw + gap), ((pct as f32 - i as f32 * share) / share).clamp(0.0, 1.0));
        g.round(track, sx, y, sw, h, r);
        if part > 0.0 {
            g.clip(sx, y, sw * part, h);
            g.round(fill, sx, y, sw, h, r);
            g.unclip();
        }
    }
}

/// The level over the last `back` hours up to `x_now`, then `ahead` hours of forecast at the learned rate.
/// Gaps over 30 min mean the app or the device was off: only a thin dotted line crosses those. Returns where "now" is.
pub fn chart(g: &G, d: &Device, color: Color, s: f32, (left, x_now, right): (f32, f32, f32), (top, bottom): (f32, f32), back: f64, ahead: f64) -> PointF {
    let now = now();
    let y = |p: f64| bottom - (bottom - top) * p.clamp(0.0, 100.0) as f32 / 100.0;
    let at = |t: Ticks, p: i32| pt(x_now + (hours(now, t) / back) as f32 * (x_now - left), y(p as f64));
    let recent: Vec<_> = d.hist.levels.iter().filter(|p| p.t >= now - (back * HOUR as f64) as Ticks).collect();
    let here = at(now, d.pct);
    let mut before: Option<PointF> = None;
    for run in recent.chunk_by(|a, b| b.t - a.t <= HOUR / 2) {
        let mut line: Vec<PointF> = run.iter().map(|p| at(p.t, p.pct)).collect();
        if run.last().zip(recent.last()).is_some_and(|(a, b)| a.t == b.t && now - a.t <= HOUR / 2) { line.push(here) }
        if let Some(p) = before { g.line(alpha(110, color), 1.0 * s, DashStyleDot, p, line[0]) }
        if line.len() > 1 { g.curve(color, 2.0 * s, &line, top, bottom) }
        before = line.last().copied();
    }
    if let (false, Some(l)) = (d.charging, d.hist.learned()) {
        let left = (l.left(d.pct) * l.pace.unwrap_or(1.0)).max(0.1);
        let t = ahead.min(left);
        g.line(alpha(200, color), 2.0 * s, DashStyleDash, here, pt(x_now + (t / ahead) as f32 * (right - x_now), y(d.pct as f64 * (1.0 - t / left))));
    }
    here
}

fn draw(g: &G, d: &Device, s: f32, light: bool) {
    let (fg, dim) = if light { (gray(26), gray(100)) } else { (WHITE, gray(160)) };
    let (tile, faint) = if light { (gray(238), gray(215)) } else { (gray(44), gray(70)) };
    let accent = accent(d, light);
    let (glyph, big) = (Font::new(ICONS, 20.0 * s, false), Font::new(DISPLAY, 30.0 * s, true));
    let (bold, small, tiny) = (Font::new(TEXT, 15.0 * s, true), Font::new(TEXT, 12.0 * s, false), Font::new(TEXT, 10.0 * s, true));
    let (pad, w) = (18.0 * s, (W - 36.0) * s);
    let mut y = pad;

    // header: tinted icon tile, name, connection and state; level on the right
    g.round(alpha(if light { 40 } else { 56 }, accent), pad, y, 40.0 * s, 40.0 * s, 10.0 * s);
    g.text_center(d.kind.glyph(), &glyph, accent, pad, y, 40.0 * s, 40.0 * s);
    let level = format!("{}%", d.pct);
    let room = w - 56.0 * s - g.width(&level, &big);
    g.text(&g.fit(&d.name, &bold, room), &bold, fg, pad + 52.0 * s, y + 2.0 * s);
    g.text(&g.fit(&d.subtitle(), &small, room), &small, dim, pad + 52.0 * s, y + 22.0 * s);
    g.text_right(&level, &big, fg, pad + w, y - s);
    y += 56.0 * s;
    level_bar(g, d.pct, 10, pad, y, w, 8.0 * s, 4.0 * s, 3.0 * s, faint, accent);
    y += 22.0 * s;

    // tiles: time left and full charge, learned from use
    let (left, full) = estimates(d);
    let tw = (w - 10.0 * s) / 2.0;
    for (x, label, (v, sub)) in [(pad, "TIME LEFT", left), (pad + tw + 10.0 * s, "FULL CHARGE", full)] {
        g.round(tile, x, y, tw, 58.0 * s, 8.0 * s);
        g.text(label, &tiny, dim, x + 10.0 * s, y + 8.0 * s);
        g.text(&g.fit(&v, &bold, tw - 20.0 * s), &bold, fg, x + 10.0 * s, y + 21.0 * s);
        g.text(&g.fit(&sub, &small, tw - 20.0 * s), &small, dim, x + 10.0 * s, y + 38.0 * s);
    }
    y += 70.0 * s;

    // chart: last 12 h | now | next 12 h
    g.text("Battery", &small, dim, pad, y);
    g.text_right("forecast", &small, dim, pad + w, y);
    y += 20.0 * s;
    let (ch, mid) = (74.0 * s, pad + w / 2.0);
    g.line(faint, 1.0, DashStyleSolid, pt(pad, y + ch), pt(pad + w, y + ch));
    g.line(faint, 1.0, DashStyleDot, pt(pad, y + ch / 2.0), pt(pad + w, y + ch / 2.0));
    g.line(faint, 1.0, DashStyleDot, pt(mid, y), pt(mid, y + ch));
    let here = chart(g, d, accent, s, (pad, mid, pad + w), (y, y + ch), 12.0, 12.0);
    g.dot(accent, here.X, here.Y, 4.5 * s);
    g.ring(back(light), 2.0 * s, here.X, here.Y, 4.5 * s);
    y += ch + 6.0 * s;
    g.text("−12 h", &small, dim, pad, y);
    g.text("now", &small, dim, mid - g.width("now", &small) / 2.0, y);
    g.text_right("+12 h", &small, dim, pad + w, y);
    y += 24.0 * s;

    // footer: the last complete charge cycle, as measured
    g.line(faint, 1.0, DashStyleSolid, pt(pad, y), pt(pad + w, y));
    g.text(&g.fit(&last_cycle_text(d), &small, w), &small, dim, pad, y + 9.0 * s);
    if let Some((x, y, w, h)) = button(d) {
        g.round(tile, x * s, y * s, w * s, h * s, 6.0 * s);
        g.round_border(faint, x * s, y * s, w * s, h * s, 6.0 * s);
        g.text_center("Disconnect", &small, fg, x * s, y * s, w * s, h * s);
    }
}

/// "Time left" and "Full charge", each as a value and a line under it.
pub fn estimates(d: &Device) -> ((String, String), (String, String)) {
    let learned = d.hist.learned();
    let left = match &learned {
        _ if d.charging => ("Charging".into(), if d.pct >= 100 { "full" } else { "" }.into()),
        Some(l) => (format!("{} of use", use_hours(l.left(d.pct))), match l.pace.map(|p| hours_text(l.left(d.pct) * p)) {
            None => "if used non-stop".into(),
            Some(t) if l.sure() => format!("≈ {t} from now"),
            Some(t) => format!("roughly {t}"),
        }),
        None => ("Learning…".into(), "after a 30 min drop".into()),
    };
    let full = match &learned {
        Some(l) => (format!("{} of use", use_hours(l.full())), match l.pace {
            Some(p) if l.sure() => format!("≈ {} per charge", hours_text(l.full() * p)),
            _ => "rough, still learning".into(),
        }),
        None => ("Learning…".into(), "improves every cycle".into()),
    };
    (left, full)
}

pub fn last_cycle_text(d: &Device) -> String {
    let Some(c) = d.hist.last_full_cycle() else { return "Full cycle: charge to 100% to measure one".into() };
    let used = if c.use_hours > 0.0 { format!(", {} of use", use_hours(c.use_hours)) } else { String::new() };
    format!("Last full charge: {}% → {}% in {}{used}", c.from, c.to, hours_text(c.hours))
}

/// Hours of use stay hours; clock time turns into days from 48 h.
pub fn use_hours(h: f64) -> String { if h >= 1.0 { format!("{} h", short(h)) } else { format!("{:.0} min", h * 60.0) } }
pub fn hours_text(h: f64) -> String { if h >= 48.0 { format!("{} days", short(h / 24.0)) } else { use_hours(h) } }
/// One decimal below 10, none when it is zero.
pub fn short(v: f64) -> String { if v >= 9.95 { format!("{v:.0}") } else { format!("{v:.1}").trim_end_matches(".0").into() } }
