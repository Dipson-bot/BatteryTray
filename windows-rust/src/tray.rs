//! Devices hidden behind the ^ arrow: one notification-area icon each. An icon has a fixed GUID made from the device
//! and the app's path, so Windows remembers where the user dragged it across sleeps, reconnects and restarts.
//! Hover shows the device's card at the icon, click opens the window.
use crate::{app, card, devices::Device, gfx::*, win};
use std::cell::RefCell;
use windows::{core::*, Win32::{Foundation::*, Security::Cryptography::*, UI::{HiDpi::GetDpiForSystem, Shell::*, WindowsAndMessaging::*}}};

pub const CALLBACK: u32 = WM_APP + 77;

struct Icon { key: String, id: u32, guid: Option<GUID> } // no guid: Windows refused it, the id is used

#[derive(Default)]
pub struct Tray { shown: RefCell<Vec<Icon>>, low: RefCell<String> } // low: the device of the alert
const ALERT: Icon = Icon { key: String::new(), id: 0xFFFF, guid: None }; // above every id()

fn md5(s: &str) -> [u8; 16] {
    let mut h = [0; 16];
    unsafe { let _ = BCryptHash(BCRYPT_MD5_ALG_HANDLE, None, s.as_bytes(), &mut h); }
    h
}
/// Stable per device and per install folder: a GUID bound to another path would be refused by Windows.
fn guid(key: &str) -> GUID {
    let h = md5(&format!("BatteryTray|{key}|{}", std::env::current_exe().unwrap_or_default().to_string_lossy().to_lowercase()));
    let mut tail = [0; 8];
    tail.copy_from_slice(&h[8..]);
    GUID { data1: u32::from_le_bytes([h[0], h[1], h[2], h[3]]), data2: u16::from_le_bytes([h[4], h[5]]), data3: u16::from_le_bytes([h[6], h[7]]), data4: tail }
}
fn id(key: &str) -> u32 { let h = md5(key); (u16::from_le_bytes([h[0], h[1]]) & 0x7FFF) as u32 + 1 } // 16 bits: the callback carries only those

fn data(i: &Icon) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: app().host, uID: i.id, ..Default::default() };
    if let Some(g) = i.guid { d.guidItem = g; d.uFlags = NIF_GUID }
    d
}

impl Tray {
    /// One icon for each of these devices, and none for the others.
    pub fn show(&self, devs: &[&Device]) {
        let mut shown = self.shown.borrow_mut();
        shown.retain(|i| {
            let keep = devs.iter().any(|d| d.key == i.key);
            if !keep { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(i)); } } // the GUID keeps its place for when it is back
            keep
        });
        for d in devs {
            let icon = render(d);
            let fill = |i: &Icon| {
                let mut n = data(i);
                n.uFlags |= NIF_MESSAGE | NIF_ICON | NIF_TIP; // no SHOWTIP: hover opens our card instead
                n.uCallbackMessage = CALLBACK;
                n.hIcon = icon;
                n.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let state = if d.charging { ", charging" } else if d.asleep { ", asleep" } else { "" };
                let tip: Vec<u16> = format!("{}: {}%{state}", d.name, d.pct).encode_utf16().take(127).collect();
                n.szTip[..tip.len()].copy_from_slice(&tip);
                n
            };
            unsafe {
                if let Some(i) = shown.iter().find(|i| i.key == d.key) {
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &fill(i));
                } else {
                    for guid in [Some(guid(&d.key)), None] { // a GUID can be refused, e.g. left over from a copy in another folder
                        let i = Icon { key: d.key.clone(), id: id(&d.key), guid };
                        if Shell_NotifyIconW(NIM_ADD, &fill(&i)).as_bool() {
                            let _ = Shell_NotifyIconW(NIM_SETVERSION, &fill(&i)); // hover/click/menu events with coordinates
                            shown.push(i);
                            break;
                        }
                    }
                }
                let _ = DestroyIcon(icon);
            }
        }
    }

    /// A Windows notification needs an icon: this one is there only as long as its notification.
    pub fn alert(&self, key: &str, text: &str) {
        self.end_alert();
        *self.low.borrow_mut() = key.into();
        let mut n = data(&ALERT);
        n.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        n.uCallbackMessage = CALLBACK;
        n.hIcon = unsafe { LoadIconW(win::instance(), PCWSTR(1 as _)) }.unwrap_or_default();
        n.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        n.dwInfoFlags = NIIF_WARNING;
        let put = |to: &mut [u16], s: &str| { let s: Vec<u16> = s.encode_utf16().take(to.len() - 1).collect(); to[..s.len()].copy_from_slice(&s) };
        put(&mut n.szTip, "BatteryTray: low battery");
        put(&mut n.szInfoTitle, "Low battery");
        put(&mut n.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &n);
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &n);
            n.uFlags = NIF_INFO;
            let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
        }
    }
    pub fn end_alert(&self) { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &data(&ALERT)); } }

    /// Explorer restarted: its notification area is empty again.
    pub fn forget(&self) { self.shown.borrow_mut().clear() }

    pub fn message(&self, l: LPARAM) {
        let (event, id) = (l.0 as u32 & 0xFFFF, (l.0 >> 16) as u32 & 0xFFFF);
        if id == ALERT.id {
            match event {
                NIN_BALLOONUSERCLICK | NIN_SELECT | NIN_KEYSELECT => {
                    self.end_alert();
                    let key = self.low.borrow().clone();
                    app().open_window(Some(&key))
                }
                NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => self.end_alert(),
                WM_CONTEXTMENU => app().menu(),
                _ => {}
            }
            return
        }
        let Ok(shown) = self.shown.try_borrow() else { return }; // Windows can call in while the icons are being updated
        let Some((key, ident)) = shown.iter().find(|i| i.id == id).map(|i| (i.key.clone(), NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: if i.guid.is_some() { HWND::default() } else { app().host },
            uID: if i.guid.is_some() { 0 } else { i.id },
            guidItem: i.guid.unwrap_or_default(),
        })) else { return };
        drop(shown);
        match event {
            // popup open, or a mouse move (the hidden-icons panel may not send the first)
            NIN_POPUPOPEN | WM_MOUSEMOVE => {
                let card = &app().card;
                if app().menu_open.get() || card.visible.get() && *card.key.borrow() == key { return }
                // the icon's own rectangle, or a box around the cursor when Windows does not give it
                let (c, half) = (win::cursor(), unsafe { GetDpiForSystem() } as i32 * 14 / 96);
                let r = unsafe { Shell_NotifyIconGetRect(&ident) }.ok().filter(|r| win::contains(*r, c))
                    .unwrap_or(RECT { left: c.x - half, top: c.y - half, right: c.x + half, bottom: c.y + half });
                card.show(&key, r, r);
            }
            NIN_SELECT | NIN_KEYSELECT => app().open_window(Some(&key)),
            WM_CONTEXTMENU => app().menu(),
            _ => {}
        }
    }
}
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// The level as a number filling a small icon: white or black like the taskbar, red when low, grey asleep.
fn render(d: &Device) -> HICON {
    let (size, light) = (16 * unsafe { GetDpiForSystem() } as i32 / 96, win::taskbar_light());
    let b = Bitmap::new(size, size);
    let (g, s) = (b.graphics(), size as f32);
    let text = if d.pct >= 100 { "F".into() } else { d.pct.to_string() };
    let color = if d.charging || d.pct <= card::LOW { card::accent(d, light) } else if light { BLACK } else { WHITE };
    let color = if d.asleep { alpha(150, color) } else { color };
    g.text_center(&text, &Font::new(TEXT, s * if text.len() > 1 { 0.72 } else { 0.9 }, true), color, 0.0, 0.0, s, s);
    // a thin bar under the number, as long as the level, so several icons are told apart at a glance
    let bar = (size / 10).max(2) as f32;
    g.rect(color, 1.0, s - bar, (s - 2.0) * d.pct.clamp(5, 100) as f32 / 100.0, bar);
    b.hicon()
}
