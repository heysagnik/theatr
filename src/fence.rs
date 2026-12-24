//! Keeps a live test to the windows it opened itself. Test builds only; off unless
//! `THEATR_LIVE` is set. Once the person touches anything, every input is dropped.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextW, GetWindowThreadProcessId, IsWindow};

use crate::app_win;

pub static TRIPPED: AtomicBool = AtomicBool::new(false);
/// Processes the test started itself: their windows are its own.
pub static OWN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub const EDGE: &str = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";

/// The browser a live test sends addresses to: Chrome, or Edge when THEATR_EDGE is set.
pub fn browser() -> (&'static str, Vec<String>) {
    if std::env::var_os("THEATR_EDGE").is_none() {
        return (CHROME, chrome_args());
    }
    let profile = format!("--user-data-dir={}", scratch().join("edge").display());
    let args = [
        profile.as_str(),
        "--no-first-run",
        "--no-default-browser-check",
        "--mute-audio",
        "--disable-sync",
        "--disable-features=msEdgeFirstRunExperience,msImplicitSignin",
        "--window-size=1300,900",
        "--window-position=80,40",
    ];
    (EDGE, args.map(String::from).to_vec())
}

pub fn on() -> bool {
    std::env::var_os("THEATR_LIVE").is_some()
}

/// The person touched something during a live test: nothing more is done.
pub fn tripped() -> bool {
    on() && TRIPPED.load(Ordering::SeqCst)
}

/// Everything a live test writes goes here: browser profiles, pages, data.
pub fn scratch() -> PathBuf {
    std::env::temp_dir().join("theatr-live-tests")
}

/// Where the test keeps settings, notes, reminders and logs.
pub fn data() -> Option<PathBuf> {
    on().then(|| scratch().join("data"))
}

/// Only Chrome (the test starts only when none is running) and the test's own files.
pub fn allows(window: isize) -> bool {
    if !on() {
        return true;
    }
    let handle = HWND(window as *mut _);
    if TRIPPED.load(Ordering::SeqCst) || !unsafe { IsWindow(Some(handle)) }.as_bool() {
        return false;
    }
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(handle, Some(&mut process)) };
    if OWN.lock().unwrap().contains(&process) {
        return true;
    }
    let mut buffer = [0u16; 256];
    let n = unsafe { GetWindowTextW(handle, &mut buffer) };
    let title = String::from_utf16_lossy(&buffer[..n.max(0) as usize]);
    match app_win::exe_name(window).as_deref() {
        Some("chrome.exe") => true,
        // Edge only in the test's own profile, which its pages' titles mark.
        Some("msedge.exe") => title.contains("theatr-live"),
        Some("applicationframehost.exe" | "time.exe") => title == "Clock" || title == "Calculator",
        Some("calculatorapp.exe") => title == "Calculator",
        Some("notepad.exe") => title.contains("theatr-live") || title.contains("notes.md"),
        _ => false,
    }
}

pub const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

/// A profile of its own: no account, no history, no sound.
pub fn chrome_args() -> Vec<String> {
    let profile = format!("--user-data-dir={}", scratch().join("chrome").display());
    [
        profile.as_str(),
        "--no-first-run",
        "--no-default-browser-check",
        "--mute-audio",
        "--disable-sync",
        "--autoplay-policy=no-user-gesture-required",
        "--window-size=1300,900",
    ]
    .map(String::from)
    .to_vec()
}
