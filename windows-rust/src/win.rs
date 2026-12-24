//! Small window helpers shared by the strip, the card and the main window.
use crate::gfx::*;
use windows::{core::*, Win32::{Foundation::*, Graphics::Gdi::*, System::{LibraryLoader::GetModuleHandleW, Registry::*}, UI::{HiDpi::*, WindowsAndMessaging::*}}};

type Proc = extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

pub fn instance() -> Option<HINSTANCE> { unsafe { GetModuleHandleW(None).ok().map(Into::into) } }

/// Creates a hidden window (or a child of `parent`) of its own class.
pub fn create(class: PCWSTR, proc: Proc, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, parent: Option<HWND>) -> Option<HWND> {
    unsafe {
        let icon = LoadIconW(instance(), PCWSTR(1 as _)).unwrap_or_default();
        let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance().unwrap_or_default(), hIcon: icon, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&c); // fails harmlessly when the class exists already
        CreateWindowExW(ex, class, w!("BatteryTray"), style, 0, 0, 0, 0, parent, None, instance(), None).ok()
    }
}

/// Paints the window without flicker.
pub fn paint(h: HWND, draw: impl FnOnce(&G, i32, i32)) {
    unsafe {
        let (mut ps, mut r) = (PAINTSTRUCT::default(), RECT::default());
        let dc = BeginPaint(h, &mut ps);
        let _ = GetClientRect(h, &mut r);
        let b = Bitmap::new(r.right, r.bottom);
        draw(&b.graphics(), r.right, r.bottom);
        let bits = b.hbitmap();
        drop(b);
        let mem = CreateCompatibleDC(Some(dc));
        let old = SelectObject(mem, bits.into());
        let _ = BitBlt(dc, 0, 0, r.right, r.bottom, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old);
        let _ = DeleteDC(mem);
        let _ = DeleteObject(bits.into());
        let _ = EndPaint(h, &ps);
    }
}

pub fn cursor() -> POINT { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } p }
pub fn contains(r: RECT, p: POINT) -> bool { p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom }

fn monitor(r: RECT) -> HMONITOR { unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) } }
pub fn work_area(r: RECT) -> RECT {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(monitor(r), &mut i); }
    i.rcWork
}
pub fn scale_at(r: RECT) -> f32 {
    let (mut x, mut y) = (96, 96);
    unsafe { let _ = GetDpiForMonitor(monitor(r), MDT_EFFECTIVE_DPI, &mut x, &mut y); }
    x as f32 / 96.0
}

fn light(value: PCWSTR, default: u32) -> bool {
    let (mut v, mut n) = (default, 4u32);
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), value, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n));
    }
    v != 0
}
pub fn taskbar_light() -> bool { light(w!("SystemUsesLightTheme"), 0) }
pub fn apps_light() -> bool { light(w!("AppsUseLightTheme"), 1) }
