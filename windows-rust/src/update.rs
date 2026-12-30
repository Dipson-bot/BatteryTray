//! Updates itself from this repository's GitHub releases: looks for a newer version, downloads the program over https, checks its
//! size and SHA-256, tries it out, and swaps it in. The old program closes only after the new one has shown that it works.
//! Checks and swaps run on their own thread; the UI thread decides when nothing is in use (App::update_tick).
use crate::settings;
use std::{env, fs, os::windows::io::AsRawHandle, path::{Path, PathBuf}, process::{Child, Command}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc::*}, time::{Duration, Instant}};
use windows::{core::*, Data::Json::JsonObject, Win32::{Foundation::*, Networking::WinHttp::*, Security::Cryptography::*, System::Threading::*, UI::WindowsAndMessaging::*}};

/// Only builds for the update test can have another version or ask another server.
macro_rules! test_env { ($name:literal) => { if cfg!(feature = "test-server") { env::var($name).ok() } else { None } } }
pub const VERSION: &str = if cfg!(feature = "test-server") { match option_env!("BATTERYTRAY_VERSION") { Some(v) => v, None => "0.0.0" } } else { env!("CARGO_PKG_VERSION") };
fn api() -> String { test_env!("BATTERYTRAY_TEST_API").unwrap_or("https://api.github.com/repos/Dipson-bot/BatteryTray/releases/latest".into()) }
fn downloads() -> String { test_env!("BATTERYTRAY_TEST_FILES").unwrap_or("https://github.com/Dipson-bot/BatteryTray/releases/download/".into()) }
const FILE: &str = "BatteryTray.exe"; // its name in every release

const EVERY: Duration = Duration::from_secs(2 * 3600); // GitHub allows 60 requests an hour per internet connection, shared by a whole office
const RETRY: Duration = Duration::from_secs(600);
fn first() -> Duration { Duration::from_secs(test_env!("BATTERYTRAY_TEST_START").and_then(|s| s.parse().ok()).unwrap_or(20)) }
const TRIES: u32 = 3; // for one version, then only by hand

pub static AUTO: AtomicBool = AtomicBool::new(true); // "Update by itself"

pub enum Ask { Check, Soon, Install { by_hand: bool } }
pub enum News { Checking(bool), Ready { version: String, now: bool }, Swapped { by_hand: bool }, Failed }

type Version = [u32; 3];
/// "v1.10.0" as numbers. Anything else, such as "1.2" or "1.2.3-beta", is no version of ours.
fn version(s: &str) -> Option<Version> {
    let s = s.strip_prefix('v').unwrap_or(s);
    if !s.bytes().all(|c| c.is_ascii_digit() || c == b'.') { return None }
    s.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>()?.try_into().ok()
}

#[derive(Debug, PartialEq)]
struct Offer { version: String, url: String, size: usize, sha256: String }
#[derive(Debug, PartialEq)]
enum Found { Newest, Update(Offer), Unusable(String) } // Unusable: a newer version without a file that can be checked

/// What GitHub's answer means for someone on version `mine`. None: not an answer about a release.
fn read_release(json: &str, mine: &str, downloads: &str) -> Option<Found> {
    let r = JsonObject::Parse(&HSTRING::from(json)).ok()?;
    let tag = r.GetNamedString(h!("tag_name")).ok()?.to_string();
    if r.GetNamedBoolean(h!("draft")).ok()? || r.GetNamedBoolean(h!("prerelease")).ok()? { return Some(Found::Newest) }
    let Some(new) = version(&tag) else { return Some(Found::Newest) };
    if new <= version(mine)? { return Some(Found::Newest) }
    let name = tag.trim_start_matches('v').to_string();
    let offer = || {
        let asset = r.GetNamedArray(h!("assets")).ok()?.into_iter().filter_map(|a| a.GetObject().ok()).find(|a| a.GetNamedString(h!("name")).is_ok_and(|n| n == *FILE))?;
        let url = asset.GetNamedString(h!("browser_download_url")).ok()?.to_string();
        let sha256 = asset.GetNamedString(h!("digest")).ok()?.to_string().strip_prefix("sha256:")?.to_lowercase();
        let size = asset.GetNamedNumber(h!("size")).ok()? as usize;
        (url == format!("{downloads}{tag}/{FILE}") && sha256.len() == 64 && (1..100 << 20).contains(&size)).then_some(Offer { version: name.clone(), url, size, sha256 })
    };
    Some(offer().map_or(Found::Unusable(name.clone()), Found::Update))
}

fn is_genuine(data: &[u8], o: &Offer) -> bool {
    let mut h = [0u8; 32];
    data.len() == o.size && unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut h) }.is_ok() && h.iter().map(|b| format!("{b:02x}")).collect::<String>() == o.sha256
}

struct Net(*mut core::ffi::c_void);
impl Drop for Net { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

/// Fetches an https address; None without a complete, normal answer or when it is longer than `max`.
/// Redirects are followed, but never from https to http (WinHTTP's own rule).
fn get(url: &str, max: usize) -> Option<Vec<u8>> {
    let (secure, rest) = match url.strip_prefix("https://") { Some(r) => (true, r), None if cfg!(feature = "test-server") => (false, url.strip_prefix("http://")?), None => return None };
    let (host, path) = rest.split_once('/')?;
    let (host, port) = host.split_once(':').map_or((host, if secure { 443 } else { 80 }), |(h, p)| (h, p.parse().unwrap_or(0)));
    unsafe {
        let session = Net(WinHttpOpen(w!("BatteryTray"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() { return None }
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 30_000, 30_000).ok()?;
        let server = Net(WinHttpConnect(session.0, &HSTRING::from(host), port, 0));
        if server.0.is_null() { return None }
        let r = Net(WinHttpOpenRequest(server.0, w!("GET"), &HSTRING::from(format!("/{path}")), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), if secure { WINHTTP_FLAG_SECURE } else { Default::default() }));
        if r.0.is_null() { return None }
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).ok()?;
        let (mut status, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as _), &mut n, std::ptr::null_mut()).ok()?;
        if status != 200 { return None }
        let (mut out, mut part) = (vec![], vec![0u8; 64 << 10]);
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, part.as_mut_ptr() as _, part.len() as u32, &mut n).ok()?;
            if n == 0 { return Some(out) }
            out.extend_from_slice(&part[..n as usize]);
            if out.len() > max { return None }
        }
    }
}

// ---- failed tries, kept over restarts --------------------------------------------------------------------

fn fails_file() -> PathBuf { settings::dir().join("update-failed.txt") }
fn fails_in(text: &str, v: &str) -> u32 { text.split_once(' ').filter(|(k, _)| *k == v).and_then(|(_, n)| n.trim().parse().ok()).unwrap_or(0) }
fn fails(v: &str) -> u32 { fails_in(&fs::read_to_string(fails_file()).unwrap_or_default(), v) }
fn failed(v: &str) {
    let _ = fs::create_dir_all(settings::dir());
    let _ = fs::write(fails_file(), format!("{v} {}", fails(v) + 1));
}

// ---- trying out and swapping -----------------------------------------------------------------------------

fn old_of(exe: &Path) -> PathBuf { let mut p = exe.as_os_str().to_owned(); p.push(".old"); p.into() }
fn new_of(exe: &Path) -> PathBuf { exe.with_file_name("BatteryTray-new.exe") }

fn wait(p: &mut Child, seconds: u64) -> Option<bool> {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        match p.try_wait() { Ok(Some(s)) => return Some(s.success()), Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)), _ => { let _ = p.kill(); let _ = p.wait(); return None } }
    }
}

/// Starts the new program once in a mode that exits by itself: it must run on this computer and be the version it should be.
fn runs(new: &Path, v: &str) -> bool { Command::new(new).args(["--self-test", v]).spawn().is_ok_and(|mut p| wait(&mut p, 30) == Some(true)) }

/// Puts `new` in the place of `exe` and starts it with `start`; when that fails, everything is as before.
fn swap(exe: &Path, new: &Path, start: impl FnOnce(&Path) -> bool) -> bool {
    let old = old_of(exe);
    if fs::rename(exe, &old).is_err() { return false }
    if fs::rename(new, exe).is_ok() {
        if start(exe) { return true }
        let _ = fs::rename(exe, new); // works even while it is still closing
    }
    let _ = (0..50).any(|_| fs::rename(&old, exe).is_ok() || { std::thread::sleep(Duration::from_millis(100)); false }); // a virus scanner may hold it for a moment
    let _ = fs::remove_file(new);
    false
}

fn signal_name(pid: u32) -> HSTRING { format!("Local\\BatteryTray.Updated.{pid}").into() }

/// Starts the new version next to this one and waits until it says that it works. It then waits for this one to close.
/// Asked for by hand, it opens its window, to show that it is there.
fn start_new(exe: &Path, by_hand: bool) -> bool {
    let me = std::process::id();
    unsafe {
        let Ok(works) = CreateEventW(None, true, false, &signal_name(me)) else { return false };
        let ok = Command::new(exe).args(["--updated", &me.to_string()]).args((!by_hand).then_some(crate::shortcuts::BACKGROUND)).spawn().is_ok_and(|mut p| {
            let ok = WaitForMultipleObjects(&[works, HANDLE(p.as_raw_handle())], false, 60_000) == WAIT_OBJECT_0;
            if !ok { let _ = p.kill(); let _ = p.wait(); }
            ok
        });
        let _ = CloseHandle(works);
        ok
    }
}

/// In the new version, after it has read the devices once: tells the old one that it works, and waits until that has closed.
pub fn take_over(args: &[String]) {
    let Some(pid) = args.iter().position(|a| a == "--updated").and_then(|i| args.get(i + 1)?.parse().ok()) else { return };
    if test_env!("BATTERYTRAY_TEST_BREAK").is_some() { std::process::exit(1) }
    unsafe {
        let old = OpenProcess(PROCESS_SYNCHRONIZE, false, pid); // before the signal: afterwards it may be gone
        let Ok(works) = OpenEventW(EVENT_MODIFY_STATE, false, &signal_name(pid)) else { std::process::exit(1) };
        let _ = SetEvent(works);
        let _ = CloseHandle(works);
        if let Ok(old) = old { WaitForSingleObject(old, INFINITE); let _ = CloseHandle(old); }
    }
}

// ---- the updating thread ---------------------------------------------------------------------------------

fn say(text: &str, kind: MESSAGEBOX_STYLE) -> bool { unsafe { MessageBoxW(None, &HSTRING::from(text), w!("BatteryTray"), kind | MB_SETFOREGROUND) == IDYES } }

const NO_ANSWER: &str = "GitHub could not be reached, so BatteryTray cannot check for updates now.\n\nCheck your internet connection and try again later.";
fn not_installed(v: &str) -> String { format!("Version {v} could not be installed. You still have version {VERSION}, and it keeps working.\n\nYou can try again later, or download it yourself from github.com/Dipson-bot/BatteryTray/releases.") }

pub fn run(asks: Receiver<Ask>, tell: impl Fn(News)) {
    let Ok(exe) = env::current_exe() else { return };
    let new = new_of(&exe);
    for f in [&old_of(&exe), &new] { // left by the last update; the old program may still be closing
        for _ in 0..50 { if !f.exists() || fs::remove_file(f).is_ok() { break } std::thread::sleep(Duration::from_millis(100)) }
    }
    let mut next = Instant::now() + first();
    let mut ready: Option<Offer> = None;
    loop {
        let by_hand = match asks.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => false,
            Ok(Ask::Soon) => { next = Instant::now(); continue }
            Ok(Ask::Check) => true,
            Ok(Ask::Install { by_hand }) => {
                let Some(o) = ready.take() else { tell(News::Failed); continue };
                // checked again: it may have waited for hours
                if fs::read(&new).is_ok_and(|d| is_genuine(&d, &o)) && swap(&exe, &new, |exe| start_new(exe, by_hand)) {
                    let _ = fs::remove_file(fails_file());
                    tell(News::Swapped { by_hand });
                    return
                }
                let _ = fs::remove_file(&new);
                failed(&o.version);
                tell(News::Failed);
                if by_hand { say(&not_installed(&o.version), MB_ICONWARNING); }
                continue
            }
        };
        next = Instant::now() + EVERY;
        if !by_hand && !AUTO.load(Relaxed) { continue }
        tell(News::Checking(true));
        let found = get(&api(), 4 << 20).and_then(|b| read_release(&String::from_utf8_lossy(&b), VERSION, &downloads()));
        let note = match found {
            None => { next = Instant::now() + RETRY; Some(NO_ANSWER.into()) }
            Some(Found::Newest) => Some(format!("You have the newest version, {VERSION}.")),
            Some(Found::Update(o)) if ready.as_ref() == Some(&o) => None,
            Some(Found::Update(Offer { version: v, .. }) | Found::Unusable(v)) if !by_hand && fails(&v) >= TRIES => None,
            Some(Found::Unusable(v)) => { failed(&v); Some(not_installed(&v)) }
            Some(Found::Update(o)) => {
                if ready.take().is_some() { tell(News::Failed) } // an even newer one replaces it
                match get(&o.url, o.size) {
                    None => { next = Instant::now() + RETRY; Some(NO_ANSWER.into()) }
                    Some(d) if !is_genuine(&d, &o) => { failed(&o.version); Some(not_installed(&o.version)) } // never written to disk
                    Some(d) => if fs::write(&new, d).is_ok() && runs(&new, &o.version) { ready = Some(o); None } else {
                        let _ = fs::remove_file(&new);
                        failed(&o.version);
                        Some(not_installed(&o.version))
                    }
                }
            }
        };
        tell(News::Checking(false));
        if by_hand { if let Some(n) = &note { say(n, MB_ICONINFORMATION); } }
        if let (None, Some(o)) = (&note, &ready) {
            let now = by_hand && say(&format!("BatteryTray {} is ready to install. Update now?\n\nIt takes a few seconds. Your history and settings are kept.", o.version), MB_YESNO | MB_ICONQUESTION);
            tell(News::Ready { version: o.version.clone(), now });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SITE: &str = "https://github.com/Dipson-bot/BatteryTray/releases/download/";
    // SHA-256 of "abc", from the standard
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    fn json(tag: &str, draft: bool, pre: bool, asset: &str) -> String { format!(r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{pre},"assets":[{{"name":"BatteryTray-Windows-x64.zip"}}{asset}]}}"#) }
    fn asset(tag: &str) -> String { format!(r#",{{"name":"BatteryTray.exe","size":3,"digest":"sha256:{ABC}","browser_download_url":"{SITE}{tag}/BatteryTray.exe"}}"#) }
    fn read(j: &str) -> Option<Found> { read_release(j, "1.9.0", SITE) }
    fn offer() -> Offer { Offer { version: "1.10.0".into(), url: format!("{SITE}v1.10.0/BatteryTray.exe"), size: 3, sha256: ABC.into() } }

    #[test] fn versions_are_numbers() {
        assert!(version("v1.10.0") > version("1.9.0"));
        assert!(version(VERSION).is_some());
        for bad in ["", "1.2", "1.2.3.4", "1.2.3-beta", "v1.2.x", "+1.2.3", "latest"] { assert_eq!(version(bad), None, "{bad}") }
    }

    #[test] fn only_a_newer_real_release_counts() {
        assert_eq!(read(&json("v1.10.0", false, false, &asset("v1.10.0"))), Some(Found::Update(offer())));
        for old in ["v1.9.0", "v1.8.9", "v0.99.99", "nightly"] { assert_eq!(read(&json(old, false, false, &asset(old))), Some(Found::Newest), "{old}") }
        assert_eq!(read(&json("v1.10.0", true, false, &asset("v1.10.0"))), Some(Found::Newest)); // draft
        assert_eq!(read(&json("v1.10.0", false, true, &asset("v1.10.0"))), Some(Found::Newest)); // pre-release
        for not_a_release in ["", "<html>", "{}", "[]", r#"{"message":"API rate limit exceeded"}"#] { assert_eq!(read(not_a_release), None, "{not_a_release}") }
    }

    #[test] fn a_file_that_cannot_be_checked_is_not_used() {
        let good = asset("v1.10.0");
        for bad in [String::new(), good.replace("digest", "other"), good.replace("sha256:", "md5:"), good.replace(ABC, "ba78"), good.replace(SITE, "https://example.com/"), good.replace("https:", "http:"), good.replace(":3,", ":0,"), good.replace("BatteryTray.exe\",\"size", "batterytray.exe.zip\",\"size")] {
            assert_eq!(read(&json("v1.10.0", false, false, &bad)), Some(Found::Unusable("1.10.0".into())), "{bad}");
        }
        assert!(is_genuine(b"abc", &offer()));
        assert!(!is_genuine(b"abd", &offer())); // wrong SHA-256
        assert!(!is_genuine(b"abc", &Offer { size: 4, ..offer() })); // wrong size
    }

    #[test] fn no_internet_and_no_plain_http() {
        assert_eq!(get("https://127.0.0.1:9/x", 100), None);
        if !cfg!(feature = "test-server") { assert_eq!(get("http://127.0.0.1:9/x", 100), None) }
    }

    /// By hand: cargo test github -- --ignored
    #[test] #[ignore] fn github_answers_and_its_files_are_genuine() {
        let json = String::from_utf8(get("https://api.github.com/repos/Dipson-bot/BatteryTray/releases/latest", 4 << 20).unwrap()).unwrap();
        assert!(matches!(read_release(&json, "0.0.1", SITE), Some(Found::Update(_) | Found::Unusable(_))), "{json}");
        let zip = Offer { version: "2.1.0".into(), url: format!("{SITE}v2.1.0/BatteryTray-Windows-x64.zip"), size: 341924, sha256: "e8eece0662b459e6ed15ad3228cf3b6befb4dcaede8837b3901854f61fe42fc8".into() };
        assert!(is_genuine(&get(&zip.url, zip.size).unwrap(), &zip)); // through GitHub's redirect
        assert_eq!(get(&zip.url, 1000), None); // longer than announced
    }

    #[test] fn failures_are_counted_per_version() {
        assert_eq!((fails_in("1.2.3 2", "1.2.3"), fails_in("1.2.3 2", "1.2.4"), fails_in("", "1.2.3"), fails_in("junk", "junk")), (2, 0, 0, 0));
    }

    #[test] fn a_failed_install_goes_back() {
        let dir = env::temp_dir().join(format!("batterytray-swap-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (exe, new) = (dir.join("BatteryTray.exe"), dir.join("BatteryTray-new.exe"));
        let set = || { fs::write(&exe, "old").unwrap(); fs::write(&new, "new").unwrap() };
        let is = |p: &Path| fs::read_to_string(p).unwrap_or_default();
        set();
        assert!(!swap(&exe, &new, |p| { assert_eq!((is(p), is(&old_of(p))), ("new".into(), "old".into())); false }));
        assert_eq!((is(&exe), new.exists(), old_of(&exe).exists()), ("old".into(), false, false));
        assert!(!swap(&exe, &new, |_| panic!("nothing to start"))); // the new file has vanished
        assert_eq!(is(&exe), "old");
        set();
        assert!(swap(&exe, &new, |_| true));
        assert_eq!((is(&exe), is(&old_of(&exe))), ("new".into(), "old".into()));
        fs::remove_dir_all(&dir).unwrap();
    }
}
