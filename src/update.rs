//! Updates from the latest release of one GitHub repository, only when the person
//! presses the button. Nothing is sent but the requests themselves, over HTTPS,
//! to github.com and the hosts it serves release files from.
//!
//! A release holds `theatr.exe` and `theatr.exe.sha256`, and is tagged with its
//! version (`v1.2.3`). The checksum is checked before anything is touched. The
//! running exe is renamed, not overwritten, and put back if the new one does not
//! start. Only the folder of the exe is written to.
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIM_DELETE, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};

use crate::{app_win, download, platform};

/// "owner/name" on GitHub. Empty until a repository is chosen: then nothing
/// goes online and Settings says updates aren't set up.
const REPO: &str = "";
const ASSET: &str = "theatr.exe";
const HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
/// No release file is anywhere near this.
const LARGEST: u64 = 300_000_000;
/// The new version has this long to put its pill or setup window up.
const START_WITHIN: Duration = Duration::from_secs(90);

/// Where releases are. Only `official` exists outside tests.
#[derive(Clone)]
pub struct Source {
    base: String, // "https://github.com"
    repo: String,
    hosts: Vec<String>,
    protocols: &'static str, // what curl may speak
}

impl Source {
    pub fn official() -> Option<Source> {
        (!REPO.is_empty()).then(|| Source {
            base: "https://github.com".into(),
            repo: REPO.into(),
            hosts: HOSTS.map(String::from).to_vec(),
            protocols: "=https",
        })
    }

    fn allows(&self, url: &str) -> bool {
        let scheme = self.base.split("://").next().unwrap_or_default();
        let Some(rest) = url.strip_prefix(scheme).and_then(|u| u.strip_prefix("://")) else { return false };
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        self.hosts.iter().any(|h| h == host)
    }
}

/// "v1.2.3", "1.2" and the like. Anything else has no order, so is never offered.
pub fn version(tag: &str) -> Option<[u64; 3]> {
    let mut out = [0; 3];
    let parts: Vec<&str> = tag.strip_prefix('v').unwrap_or(tag).split('.').collect();
    if parts.len() > 3 {
        return None;
    }
    for (to, part) in out.iter_mut().zip(parts) {
        *to = part.parse().ok()?;
    }
    Some(out)
}

// ------------------------------------------------------------------- transfer

/// One request with curl, following nothing: the status code and where it points.
fn request(source: &Source, url: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Result<(u32, String), String> {
    if !source.allows(url) {
        return Err("The release pointed somewhere other than GitHub.".into());
    }
    let headers = with_suffix(to, ".headers");
    let _ = fs::remove_file(to);
    let _ = fs::remove_file(&headers);
    let mut child = app_win::quiet(app_win::system32("curl.exe"))
        // -q first: no config file of the person's adds anything to the request
        .args(["-q", "-sS", "--proto", source.protocols, "--connect-timeout", "15"])
        .args(["--speed-limit", "1", "--speed-time", "30", "--max-filesize", &LARGEST.to_string()])
        .args(["-w", "%{http_code} %{redirect_url}", "-D"])
        .arg(&headers)
        .arg("-o")
        .arg(to)
        .arg(url)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "Windows' download tool could not start.".to_string())?;
    platform::tie(&child);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(_) => return Err("The download stopped unexpectedly.".into()),
        }
        let head = fs::read_to_string(&headers).unwrap_or_default().to_lowercase();
        let size = head.lines().rev().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<u64>().ok());
        if let Some(size) = size.filter(|s| *s > 0) {
            progress(fs::metadata(to).map_or(0, |m| m.len()), size);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = fs::remove_file(&headers);
    if !status.success() {
        let why = match status.code() {
            Some(6 | 7) => "There is no internet connection.",
            Some(28) => "The connection timed out.",
            Some(18 | 52 | 56) => "The connection broke off.",
            Some(23) => "The file could not be written to disk.",
            Some(63) => "The file is larger than any release should be.",
            _ => "GitHub could not be reached securely.",
        };
        return Err(why.into());
    }
    let mut out = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut out);
    }
    let (code, target) = out.trim().split_once(' ').unwrap_or((out.trim(), ""));
    Ok((code.parse().unwrap_or(0), target.trim().to_string()))
}

/// Fetch a release file into `to`, checking every address it is sent to.
fn fetch(source: &Source, url: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    let mut url = url.to_string();
    for _ in 0..5 {
        match request(source, &url, to, progress)? {
            (200, _) => return Ok(()),
            (301 | 302 | 303 | 307 | 308, next) => url = next,
            (404, _) => return Err("The release is missing a file.".into()),
            (code, _) => return Err(format!("GitHub answered with error {code}.")),
        }
    }
    Err("GitHub sent the request round in circles.".into())
}

/// The tag of the latest release: where `releases/latest` points.
fn latest(source: &Source, scratch: &Path) -> Result<String, String> {
    let url = format!("{}/{}/releases/latest", source.base, source.repo);
    let reply = request(source, &url, scratch, &|_, _| {});
    let _ = fs::remove_file(scratch);
    match reply? {
        (301 | 302 | 303 | 307 | 308, to) => match to.split_once("/releases/tag/") {
            Some((_, tag)) if source.allows(&to) => Ok(tag.to_string()),
            _ => Err("No release has been published yet.".into()),
        },
        (404, _) => Err("No release has been published yet.".into()),
        (code, _) => Err(format!("GitHub answered with error {code}.")),
    }
}

/// The latest release, if it is newer than `current`.
pub fn check(source: &Source, current: &str) -> Result<Option<String>, String> {
    let scratch = std::env::temp_dir().join(format!("theatr-update-{}", std::process::id()));
    let tag = latest(source, &scratch)?;
    let found = version(&tag).ok_or("The latest release has no version number.")?;
    let ours = version(current).ok_or("This copy has no version number.")?;
    Ok((found > ours).then_some(tag))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// "theatr.exe" -> "theatr.new.exe", in the same folder.
fn beside(exe: &Path, word: &str) -> PathBuf {
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    exe.with_file_name(format!("{stem}.{word}.exe"))
}

const CANNOT_WRITE: &str = "Theatr can't write to its own folder, so it can't update itself.";

/// Fetch the release `tag` next to `exe` and verify it. Returns the new file and
/// its checksum; `exe` itself is not touched.
pub fn fetch_release(
    source: &Source,
    tag: &str,
    exe: &Path,
    progress: &dyn Fn(u64, u64),
) -> Result<(PathBuf, String), String> {
    let new = beside(exe, "new");
    let probe = beside(exe, "probe");
    fs::write(&probe, b"").map_err(|_| CANNOT_WRITE)?;
    let _ = fs::remove_file(probe);
    let from = format!("{}/{}/releases/download/{tag}/{ASSET}", source.base, source.repo);
    let listed = with_suffix(&new, ".sha256");
    let part = with_suffix(&new, ".part");
    let result = (|| {
        fetch(source, &format!("{from}.sha256"), &listed, &|_, _| {}).map_err(|why| {
            if why.contains("missing") {
                "The release has no checksum, so it was not installed.".into()
            } else {
                why
            }
        })?;
        let text = fs::read_to_string(&listed).unwrap_or_default();
        let sha = text.split_whitespace().next().unwrap_or_default().to_lowercase();
        if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("The release has no usable checksum, so it was not installed.".to_string());
        }
        fetch(source, &from, &part, progress)?;
        if !matches(&part, &sha) {
            return Err("The download did not match its checksum, so it was not installed.".into());
        }
        fs::rename(&part, &new).map_err(|_| CANNOT_WRITE.to_string())?;
        Ok((new.clone(), sha))
    })();
    let _ = fs::remove_file(listed);
    let _ = fs::remove_file(part);
    result
}

fn matches(path: &Path, sha: &str) -> bool {
    matches!(download::sha256(path, &|| false), Ok(Some(found)) if found == sha)
}

// ----------------------------------------------------------------------- swap

/// Put `new` where `exe` is and start it. The old one is kept beside it, and put
/// back and started again if the new one exits, or is not `ready` in time.
pub fn swap(
    exe: &Path,
    new: &Path,
    sha: &str,
    args: &[&str],
    stop_running: &dyn Fn(),
    ready: &dyn Fn(&Child) -> bool,
    within: Duration,
) -> Result<(), String> {
    if !matches(new, sha) {
        let _ = fs::remove_file(new);
        return Err("The downloaded file changed on disk, so it was not installed.".into());
    }
    let mut old = beside(exe, "old");
    if old.exists() && fs::remove_file(&old).is_err() {
        old = beside(exe, &format!("old-{}", std::process::id())); // still running
    }
    fs::rename(exe, &old).map_err(|_| CANNOT_WRITE)?;
    if fs::rename(new, exe).is_err() {
        let _ = fs::rename(&old, exe);
        return Err(CANNOT_WRITE.into());
    }
    stop_running();
    if starts(exe, args, ready, within) {
        return Ok(());
    }
    let failed = beside(exe, "failed");
    let _ = fs::remove_file(&failed);
    let back = fs::rename(exe, &failed).and_then(|_| fs::rename(&old, exe));
    if back.is_err() {
        return Err(format!("The new version did not start. The previous one is kept as {}.", old.display()));
    }
    let _ = fs::remove_file(failed);
    let _ = Command::new(exe).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    Err("The new version did not start, so the previous one was put back.".into())
}

fn starts(exe: &Path, args: &[&str], ready: &dyn Fn(&Child) -> bool, within: Duration) -> bool {
    let Ok(mut child) = app_win::quiet(exe).args(args).spawn() else { return false };
    let began = Instant::now();
    while began.elapsed() < within {
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        if ready(&child) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill(); // hung before showing anything
    let _ = child.wait();
    false
}

/// The pill windows of running copies of Theatr, with their process.
fn pills() -> Vec<(HWND, u32)> {
    let mut found = Vec::new();
    let mut after = None;
    while let Ok(window) = unsafe { FindWindowExW(None, after, w!("theatr-pill"), None) } {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        found.push((window, process));
        after = Some(window);
    }
    found
}

fn path_of(process: u32) -> Option<PathBuf> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut text = [0u16; 1024];
        let mut length = text.len() as u32;
        let done = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(text.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        done.ok()?;
        Some(String::from_utf16_lossy(&text[..length as usize]).into())
    }
}

/// End the agents in `running`: their icon is taken from the tray, and their
/// model servers go with them.
fn stop(running: &[(HWND, u32)]) {
    for &(window, process) in running {
        let data =
            NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if let Ok(handle) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, process) {
                let _ = TerminateProcess(handle, 0);
                WaitForSingleObject(handle, 10_000);
                let _ = CloseHandle(handle);
            }
        }
    }
}

/// Has this process put up its pill, or the setup window when models are missing?
fn shows_itself(child: &Child) -> bool {
    let setup = unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(None, w!("Theatr setup")) };
    let setup = setup.ok().map(|window| {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        process
    });
    setup == Some(child.id()) || pills().iter().any(|p| p.1 == child.id())
}

/// Swap this program for the verified `new` one and start it in the tray.
fn restart(new: &Path, sha: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| "Theatr could not find its own file.")?;
    let ours = exe.to_string_lossy().to_lowercase();
    let running = pills();
    // another copy holds the one-agent lock, and the new one would leave at once
    if running.iter().any(|p| path_of(p.1).is_none_or(|path| path.to_string_lossy().to_lowercase() != ours)) {
        return Err("Another copy of Theatr is running. Quit it from the tray, then try again.".into());
    }
    swap(&exe, new, sha, &["--background"], &|| stop(&running), &shows_itself, START_WITHIN)
}

// -------------------------------------------------------------------- the row

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    NotSetUp,
    Idle,
    Checking,
    UpToDate,
    Available(String), // the release's tag
    Downloading(u8),   // percent
    Ready { new: PathBuf, sha: String },
    Restarting,
    Restarted,
    CheckFailed(String),
    UpdateFailed(String),
}

/// What the Settings row holds. Work runs on a thread; the window reads `status`.
pub struct Updater {
    source: Option<Source>,
    status: Arc<Mutex<Status>>,
}

impl Updater {
    pub fn new() -> Self {
        Updater { source: Source::official(), status: Arc::new(Mutex::new(Status::Idle)) }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// For screenshots.
    pub fn pose(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    fn work(&self, now: Status, job: impl FnOnce(&Mutex<Status>) -> Status + Send + 'static) {
        self.pose(now);
        let status = self.status.clone();
        std::thread::spawn(move || {
            let done = job(&status);
            *status.lock().unwrap() = done;
        });
    }

    pub fn check(&self) {
        let Some(source) = self.source.clone() else { return self.pose(Status::NotSetUp) };
        self.work(Status::Checking, move |_| match check(&source, env!("CARGO_PKG_VERSION")) {
            Ok(Some(tag)) => Status::Available(tag),
            Ok(None) => Status::UpToDate,
            Err(why) => Status::CheckFailed(why),
        });
    }

    pub fn download(&self, tag: String) {
        let Some(source) = self.source.clone() else { return self.pose(Status::NotSetUp) };
        self.work(Status::Downloading(0), move |status| {
            let progress = |have: u64, size: u64| {
                *status.lock().unwrap() = Status::Downloading((have * 100 / size).min(100) as u8);
            };
            let exe = std::env::current_exe().map_err(|_| "Theatr could not find its own file.".to_string());
            match exe.and_then(|exe| fetch_release(&source, &tag, &exe, &progress)) {
                Ok((new, sha)) => Status::Ready { new, sha },
                Err(why) => Status::UpdateFailed(why),
            }
        });
    }

    pub fn restart(&self, new: PathBuf, sha: String) {
        self.work(Status::Restarting, move |_| match restart(&new, &sha) {
            Ok(()) => Status::Restarted,
            Err(why) => Status::UpdateFailed(why),
        });
    }
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
