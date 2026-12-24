//! Start Menu shortcut (so Windows search finds the app) and the optional Startup shortcut (start with Windows).
//! Both point at wherever the exe runs from, and are fixed up on every start if the folder was moved.
use std::{env, fs, path::PathBuf};
use windows::{core::*, Win32::{System::Com::*, UI::Shell::*}};

pub const BACKGROUND: &str = "--background"; // started at sign-in: taskbar only, no window

fn lnk(folder: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(folder, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        Some(PathBuf::from(s?).join("BatteryTray.lnk"))
    }
}

pub fn starts_with_windows() -> bool { lnk(&FOLDERID_Startup).is_some_and(|p| p.exists()) }

/// Shortcuts are a convenience: the strip works without them, so failures are ignored.
pub fn ensure() {
    if let Some(p) = lnk(&FOLDERID_Programs) { let _ = make(p, ""); }
    if starts_with_windows() { set_startup(true) }
}

pub fn set_startup(on: bool) {
    let Some(p) = lnk(&FOLDERID_Startup) else { return };
    if on { let _ = make(p, BACKGROUND); } else { let _ = fs::remove_file(p); }
}

/// Writes the shortcut unless it already starts this exe with these arguments.
fn make(path: PathBuf, args: &str) -> Result<()> {
    let exe = env::current_exe()?;
    let path = HSTRING::from(path.as_os_str());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        if file.Load(&path, STGM_READ).is_ok() {
            let (mut t, mut a) = ([0u16; 1024], [0u16; 1024]);
            link.GetPath(&mut t, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            link.GetArguments(&mut a)?;
            if crate::from_wide(&t).eq_ignore_ascii_case(&exe.to_string_lossy()) && crate::from_wide(&a) == args { return Ok(()) }
        }
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetArguments(&HSTRING::from(args))?;
        if let Some(d) = exe.parent() { link.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))? }
        link.SetDescription(w!("Battery levels of your wireless devices"))?;
        file.Save(&path, true)
    }
}
