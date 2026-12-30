//! Taskbar strip "<icon> 80%  <icon> 83%" next to the notification area: a layered child window of the taskbar with
//! per-pixel alpha, in the Windows 11 taskbar style, so other taskbar widgets make room for it.
use crate::{app, card, devices::Device, gfx::*, win};
use std::cell::{Cell, RefCell};
use windows::{core::*, Win32::{Foundation::*, Graphics::Gdi::*, UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}}};

const BOLT: &str = "\u{E945}";
type Item = (String, i32, i32); // device key, x and width in the strip

#[derive(Default)]
pub struct Strip {
    hwnd: Cell<HWND>,
    taskbar: Cell<HWND>,
    size: Cell<(i32, i32)>, // (0, 0) = nothing shown
    keys: RefCell<Vec<String>>,
    items: RefCell<Vec<Item>>,
    pressed: RefCell<Option<String>>, // device under the left button since it went down
    press_at: Cell<POINT>,
    dragging: Cell<bool>,
    moved: Cell<bool>,
    was_down: Cell<bool>,
    clicked: Cell<bool>, // no card over the window just opened, until the cursor leaves the strip
    hint: Cell<HWND>,
    hint_text: RefCell<String>,
}

/// Draws the strip; also used for README screenshots.
pub fn draw(devs: &[&Device], s: f32, light: bool) -> (Bitmap, Vec<Item>) {
    let (icons, bolt, text) = (Font::new(ICONS, 16.0 * s, false), Font::new(ICONS, 11.0 * s, false), Font::new(TEXT, 13.0 * s, false));
    let (pad, gap, between) = ((6.0 * s) as i32, (5.0 * s).floor(), (14.0 * s) as i32);
    let probe = Bitmap::new(1, 1);
    let g = probe.graphics();
    let (mut x, mut items, mut widths) = (pad, vec![], vec![]);
    for d in devs {
        let (iw, tw) = (g.width(d.kind.glyph(), &icons), g.width(&format!("{}%", d.pct), &text));
        let w = (iw + gap + tw + if d.charging { g.width(BOLT, &bolt) + 2.0 * s } else { 0.0 }).ceil() as i32;
        items.push((d.key.clone(), x, w));
        widths.push((iw, tw));
        x += w + between;
    }
    let b = Bitmap::new(x - between + pad, (32.0 * s) as i32);
    let g = b.graphics();
    g.clear(0x0100_0000); // almost invisible, but keeps the whole strip hoverable and right-clickable
    let cy = b.h as f32 / 2.0;
    for ((d, (_, x, _)), (iw, tw)) in devs.iter().zip(&items).zip(widths) {
        let fg = if d.pct <= card::LOW && !d.charging { card::low_color(light) } else if light { BLACK } else { WHITE };
        let (fg, x) = (alpha(if d.asleep { 120 } else { 255 }, fg), *x as f32);
        g.text(d.kind.glyph(), &icons, fg, x, cy - icons.height() / 2.0);
        g.text(&format!("{}%", d.pct), &text, fg, x + iw + gap, cy - text.height() / 2.0);
        if d.charging { g.text(BOLT, &bolt, fg, x + iw + gap + tw + 2.0 * s, cy - bolt.height() / 2.0) }
    }
    (b, items)
}

impl Strip {
    pub fn show(&self, keys: Vec<String>) {
        if self.pressed.borrow().is_some() { return } // keep the user's drag; the next poll redraws
        *self.keys.borrow_mut() = keys;
        self.render();
    }

    pub fn in_use(&self) -> bool { self.pressed.borrow().is_some() }

    pub fn remove(&self) {
        unsafe { let _ = DestroyWindow(self.hwnd.replace(HWND::default())); }
        self.size.set((0, 0));
    }

    fn scale(&self) -> f32 { unsafe { GetDpiForWindow(self.taskbar.get()) }.max(96) as f32 / 96.0 }

    /// The strip's window; made again after an explorer restart, which takes the taskbar's children with it.
    fn window(&self) -> Option<HWND> {
        unsafe {
            let bar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
            let h = self.hwnd.get();
            if bar == self.taskbar.get() && IsWindow(Some(h)).as_bool() { return Some(h) }
            let h = win::create(w!("BatteryTray.Strip"), wndproc, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS, WS_EX_LAYERED | WS_EX_NOACTIVATE, Some(bar))?;
            self.taskbar.set(bar);
            self.hwnd.set(h);
            Some(h)
        }
    }

    fn render(&self) {
        let Some(h) = self.window() else { return };
        let (b, items) = {
            let devs = app().devices.borrow();
            let list: Vec<&Device> = self.keys.borrow().iter().filter_map(|k| devs.iter().find(|d| d.key == *k)).collect();
            if list.is_empty() {
                self.size.set((0, 0));
                unsafe { let _ = ShowWindow(h, SW_HIDE); }
                return;
            }
            draw(&list, self.scale(), win::taskbar_light())
        };
        self.size.set((b.w, b.h));
        *self.items.borrow_mut() = items;
        unsafe {
            let (screen, bits) = (GetDC(None), b.hbitmap());
            let mem = CreateCompatibleDC(Some(screen));
            let old = SelectObject(mem, bits.into());
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = UpdateLayeredWindow(h, Some(screen), None, Some(&SIZE { cx: b.w, cy: b.h }), Some(mem), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
            SelectObject(mem, old);
            let _ = DeleteObject(bits.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
        }
        self.place();
    }

    /// Keeps the strip left of the notification area as it grows, moves or restarts.
    pub fn place(&self) {
        let before = self.hwnd.get();
        let Some(h) = self.window() else { return };
        if h != before { return self.render() }
        let (w, ht) = self.size.get();
        if w == 0 { return }
        unsafe {
            let bar = self.taskbar.get();
            let (mut r, mut client) = (RECT::default(), RECT::default());
            let Ok(tray) = FindWindowExW(Some(bar), None, w!("TrayNotifyWnd"), None) else { return };
            if GetWindowRect(tray, &mut r).is_err() || GetClientRect(bar, &mut client).is_err() { return }
            let mut p = POINT { x: r.left, y: r.top };
            let _ = ScreenToClient(bar, &mut p);
            // HWND_TOP: new children land under the taskbar's own content layer, which would hide the strip
            let _ = SetWindowPos(h, Some(HWND_TOP), p.x - w - (2.0 * self.scale()) as i32, (client.bottom - ht) / 2, w, ht, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// The taskbar does not pass mouse moves on, so hover and dragging are a cursor check (every 50 ms).
    pub fn check_mouse(&self) {
        let (mut r, c, s) = (RECT::default(), win::cursor(), self.scale());
        if self.size.get().0 == 0 || app().menu_open.get() || unsafe { GetWindowRect(self.hwnd.get(), &mut r) }.is_err() { return }
        let down = unsafe { GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON }.0 as i32) } < 0;
        let pressed_now = !self.was_down.replace(down) && down; // a drag starts only with a press over the strip, not one carried in
        let pressed = self.pressed.borrow().clone();
        if let Some(key) = pressed {
            // off the strip: to the right of it (where the ^ arrow is) or up above the taskbar
            let off = c.x > r.right + (8.0 * s) as i32 || c.y < r.top - (12.0 * s) as i32;
            if down { return self.drag(&key, off, c, r) }
            *self.pressed.borrow_mut() = None;
            self.hide_hint();
            if !self.dragging.replace(false) { // pressed and released in place
                self.clicked.set(true);
                app().open_window(Some(&key))
            }
            else if off { app().move_to_tray(&key, true) }
            else if self.moved.get() {
                let keys = self.keys.borrow().clone();
                app().settings.borrow_mut().remember(keys);
                app().show();
            }
            return;
        }
        if !win::contains(r, c) { return self.clicked.set(false) } // the card hides itself once the cursor leaves the strip
        let (x, half) = (c.x - r.left, (7.0 * s) as i32); // half the gap between items belongs to each neighbour
        let Some((key, ix, iw)) = self.items.borrow().iter().find(|i| x >= i.1 - half && x < i.1 + i.2 + half).cloned() else { return };
        if pressed_now {
            *self.pressed.borrow_mut() = Some(key);
            self.press_at.set(c);
            self.dragging.set(false);
            self.moved.set(false);
        } else if !down && !self.clicked.get() && !(app().card.visible.get() && *app().card.key.borrow() == key) {
            app().card.show(&key, RECT { left: r.left + ix, right: r.left + ix + iw, ..r }, r);
        }
    }

    fn drag(&self, key: &str, off: bool, c: POINT, r: RECT) {
        if !self.dragging.get() {
            // a drag starts once the cursor has moved a few pixels; less than that is a click
            let (p, dx, dy) = unsafe { (self.press_at.get(), GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
            if (c.x - p.x).abs() <= dx && (c.y - p.y).abs() <= dy { return }
            self.dragging.set(true);
            app().card.hide();
        }
        if off {
            let name = app().devices.borrow().iter().find(|d| d.key == key).map(|d| d.name.clone()).unwrap_or_default();
            return self.show_hint(c, format!("Release to hide {name} in the tray (^)"));
        }
        self.hide_hint();
        // move the device to the slot under the cursor
        let x = c.x - r.left;
        let to = self.items.borrow().iter().filter(|i| i.0 != key && x > i.1 + i.2 / 2).count();
        {
            let mut keys = self.keys.borrow_mut();
            let Some(from) = keys.iter().position(|k| k == key) else { return };
            if from == to { return }
            let k = keys.remove(from);
            let to = to.min(keys.len());
            keys.insert(to, k);
        }
        self.moved.set(true);
        self.render();
    }

    /// Small label next to the cursor while a device is dragged off the strip.
    fn show_hint(&self, c: POINT, text: String) {
        if self.hint.get().is_invalid() {
            let ex = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT;
            let Some(h) = win::create(w!("BatteryTray.Hint"), hint_proc, WS_POPUP, ex, None) else { return };
            self.hint.set(h);
        }
        let s = self.scale();
        let probe = Bitmap::new(1, 1);
        let (w, h) = probe.graphics().size(&text, &Font::new(TEXT, 13.0 * s, false), None);
        let (w, h) = ((w + 22.0 * s) as i32, (h + 14.0 * s) as i32);
        *self.hint_text.borrow_mut() = text;
        unsafe {
            let _ = SetWindowPos(self.hint.get(), Some(HWND_TOPMOST), c.x + 14, c.y - h - 10, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(self.hint.get()), None, false);
        }
    }
    fn hide_hint(&self) { unsafe { let _ = ShowWindow(self.hint.get(), SW_HIDE); } }
}

extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_RBUTTONUP {
        if app().strip.pressed.borrow().is_none() { app().menu() }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

extern "system" fn hint_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m != WM_PAINT { return unsafe { DefWindowProcW(h, m, w, l) } }
    win::paint(h, |g, w, ht| {
        let (light, s) = (win::taskbar_light(), app().strip.scale());
        g.clear(if light { gray(250) } else { gray(44) });
        g.text_center(&app().strip.hint_text.borrow(), &Font::new(TEXT, 13.0 * s, false), if light { BLACK } else { WHITE }, 0.0, 0.0, w as f32, ht as f32);
    });
    LRESULT(0)
}
