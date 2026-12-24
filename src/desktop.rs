//! Windows itself: finding, opening and moving windows, sound, media, the browser.
//! All calls come from one thread that has already called `Screen::new()`.
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, BSTR, GUID, HSTRING, PCWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Sessions,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoSetProxyBlanket, CoTaskMemFree, CLSCTX_ALL, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem, KF_FLAG_DEFAULT, SIGDN,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::drive;
use crate::intent::{Kind, Media, Verb, Volume, Which, Who};
use crate::know::How;
use crate::tree::Tree;
use crate::{app_win, platform};

pub struct Win {
    pub window: platform::Window,
    /// Lower case.
    pub exe: String,
    pub title: String,
    pub minimized: bool,
}

pub enum Place {
    Window(Win),
    Site { name: String, url: String },
    Program(PathBuf),
}

const BROWSERS: [&str; 7] =
    ["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe"];

const POLL: Duration = Duration::from_millis(50);

fn hwnd(window: platform::Window) -> HWND {
    HWND(window as *mut _)
}

// ---- windows ----

fn class(window: platform::Window) -> String {
    let mut buffer = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd(window), &mut buffer) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

/// Real app windows, front first.
pub fn windows() -> Vec<Win> {
    unsafe extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
        unsafe {
            let list = &mut *(list.0 as *mut Vec<Win>);
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            let tool = GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize != 0;
            if !IsWindowVisible(window).as_bool() || tool || cloaked != 0 || process == std::process::id() {
                return true.into();
            }
            // Asks the system, not the window, so a hung app cannot block this.
            let mut text = [0u16; 256];
            let n = InternalGetWindowText(window, &mut text);
            let title = String::from_utf16_lossy(&text[..n.max(0) as usize]);
            let handle = window.0 as platform::Window;
            if title.is_empty() || class(handle) == "Progman" {
                return true.into();
            }
            if let Some(exe) = app_win::exe_name(handle) {
                list.push(Win { window: handle, exe, title, minimized: IsIconic(window).as_bool() });
            }
        }
        true.into()
    }
    let mut list: Vec<Win> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut list as *mut _ as isize));
    }
    #[cfg(test)]
    list.retain(|w| crate::fence::allows(w.window));
    list
}

pub fn is_browser(exe: &str) -> bool {
    BROWSERS.contains(&exe)
}

// ---- names ----

/// Lower-case words with one space between and around: whole words can be matched.
fn spaced(text: &str) -> String {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    format!(" {} ", words.join(" "))
}

fn has_words(text: &str, wanted: &str) -> bool {
    let wanted = spaced(wanted);
    !wanted.trim().is_empty() && spaced(text).contains(&wanted)
}

/// Programs people call by another name than their file.
fn aliases(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "chrome" | "google chrome" => &["chrome.exe"],
        "edge" | "microsoft edge" => &["msedge.exe"],
        "firefox" => &["firefox.exe"],
        "brave" => &["brave.exe"],
        "opera" => &["opera.exe"],
        "file explorer" | "explorer" | "files" => &["explorer.exe"],
        "terminal" | "command prompt" | "windows terminal" => {
            &["windowsterminal.exe", "cmd.exe", "powershell.exe", "pwsh.exe"]
        }
        "powershell" => &["powershell.exe", "pwsh.exe", "windowsterminal.exe"],
        "notepad" => &["notepad.exe"],
        "vs code" | "vscode" | "visual studio code" | "code" => &["code.exe"],
        "word" | "microsoft word" => &["winword.exe"],
        "excel" => &["excel.exe"],
        "powerpoint" => &["powerpnt.exe"],
        "outlook" => &["outlook.exe", "olk.exe"],
        "teams" | "microsoft teams" => &["ms-teams.exe", "teams.exe"],
        "paint" => &["mspaint.exe"],
        "task manager" => &["taskmgr.exe"],
        _ => return None,
    })
}

/// The open window that `name` means. Front-most wins; minimized ones count.
pub fn find_app(name: &str) -> Option<Win> {
    find_program_window(name).or_else(|| {
        let name = spaced(name).trim().to_string();
        let named = aliases(&name).is_none() && name != "browser" && name != "web browser";
        windows().into_iter().find(|w| named && !BROWSERS.contains(&w.exe.as_str()) && has_words(&w.title, &name))
    })
}

/// A window of the program itself, not one that only has the name in its title.
fn find_program_window(name: &str) -> Option<Win> {
    let name = spaced(name).trim().to_string();
    let mut list = windows();
    let at = if name == "browser" || name == "web browser" {
        let default = default_browser().map(|(exe, _)| exe);
        list.iter()
            .position(|w| Some(&w.exe) == default.as_ref())
            .or_else(|| list.iter().position(|w| BROWSERS.contains(&w.exe.as_str())))
    } else if let Some(exes) = aliases(&name) {
        // Explorer also owns the taskbar and desktop; only folder windows count.
        list.iter().position(|w| {
            exes.contains(&w.exe.as_str()) && (w.exe != "explorer.exe" || class(w.window) == "CabinetWClass")
        })
    } else {
        list.iter().position(|w| has_words(w.exe.trim_end_matches(".exe"), &name))
    };
    at.map(|i| list.swap_remove(i))
}

// ---- the default browser ----

fn registry(root: HKEY, key: &str, value: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&buffer) as u32;
    let data = Some(buffer.as_mut_ptr() as *mut _);
    unsafe { RegGetValueW(root, &HSTRING::from(key), value, RRF_RT_REG_SZ, None, data, Some(&mut bytes)) }.ok().ok()?;
    let text = &buffer[..bytes as usize / 2];
    Some(String::from_utf16_lossy(text).trim_end_matches('\0').to_string())
}

/// The program of a command line such as `"C:\...\msedge.exe" -- "%1"`.
fn program_of(command: &str) -> Option<&str> {
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next();
    }
    let end = command.to_ascii_lowercase().find(".exe")? + 4;
    Some(&command[..end])
}

/// (exe name in lower case, full path).
pub fn default_browser() -> Option<(String, PathBuf)> {
    #[cfg(test)]
    if crate::fence::on() {
        return Some(("chrome.exe".into(), PathBuf::from(crate::fence::CHROME)));
    }
    static FOUND: OnceLock<Option<(String, PathBuf)>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let choice = r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice";
            let id = registry(HKEY_CURRENT_USER, choice, w!("ProgId"))?;
            let command = registry(HKEY_CLASSES_ROOT, &format!(r"{id}\shell\open\command"), PCWSTR::null())?;
            let path = PathBuf::from(program_of(&command)?);
            Some((path.file_name()?.to_string_lossy().to_lowercase(), path))
        })
        .clone()
}

// ---- private windows ----

/// Private windows whose title no longer says so: Chrome stops after the first page.
static PRIVATE: Mutex<Vec<platform::Window>> = Mutex::new(Vec::new());

fn private_flag(exe: &str) -> Option<&'static str> {
    Some(match exe {
        "msedge.exe" => "--inprivate",
        "firefox.exe" => "-private-window",
        "opera.exe" => "--private",
        "chrome.exe" | "brave.exe" | "vivaldi.exe" => "--incognito",
        _ => return None,
    })
}

/// The browser's own mark, not a page that is about private windows.
fn says_private(exe: &str, title: &str) -> bool {
    match exe {
        "msedge.exe" => title.contains(" - [InPrivate] - "),
        "firefox.exe" => title.ends_with("Private Browsing"),
        "chrome.exe" => title == "New Incognito Tab - Google Chrome",
        "brave.exe" => title == "New Private Tab - Brave",
        "opera.exe" => title.ends_with("(Private)"),
        _ => false,
    }
}

fn is_private(w: &Win) -> bool {
    let mut known = PRIVATE.lock().unwrap();
    if says_private(&w.exe, &w.title) && !known.contains(&w.window) {
        known.push(w.window);
    }
    is_browser(&w.exe) && known.contains(&w.window)
}

/// The private window being browsed in: the browser window used last, if it is one.
fn browsing_privately() -> Option<Win> {
    windows().into_iter().find(|w| is_browser(&w.exe) && !w.minimized).filter(is_private)
}

/// Is this a private window, from which nothing may be remembered? One that is not
/// listed counts as private.
pub fn private_window(window: platform::Window) -> bool {
    windows().iter().find(|w| w.window == window).is_none_or(is_private)
}

fn web_address(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Hand a web address to the browser as one argument, never through a shell. Someone
/// browsing privately stays private: it never lands in an ordinary window instead.
fn open_url(url: &str) -> bool {
    if !web_address(url) {
        return false;
    }
    #[cfg(test)]
    if crate::fence::on() {
        let (exe, args) = crate::fence::browser();
        return app_win::quiet(exe).args(args).arg(url).spawn().is_ok();
    }
    if let Some(w) = browsing_privately() {
        let (Some(path), Some(flag)) = (app_win::exe_path(w.window), private_flag(&w.exe)) else { return false };
        return app_win::launch_with(path, &[flag.as_ref(), url.as_ref()]);
    }
    match default_browser() {
        Some((_, path)) => app_win::launch(path, url),
        None => app_win::open(url),
    }
}

fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn search_web(query: &str) -> Result<(), &'static str> {
    let url = format!("https://www.google.com/search?q={}", percent_encode(query));
    open_url(&url).then_some(()).ok_or("the browser would not open")
}

/// The results page of a well-known site, or a web search limited to it.
pub fn search_site(site: &str, query: &str) -> Result<(), &'static str> {
    let q = percent_encode(query);
    let url = match site {
        "youtube" => format!("https://www.youtube.com/results?search_query={q}"),
        "amazon" => format!("https://www.amazon.com/s?k={q}"),
        "wikipedia" => format!("https://en.wikipedia.org/w/index.php?search={q}"),
        "github" => format!("https://github.com/search?q={q}"),
        "reddit" => format!("https://www.reddit.com/search/?q={q}"),
        "maps" | "google maps" => format!("https://www.google.com/maps/search/{q}"),
        "gmail" => format!("https://mail.google.com/mail/u/0/#search/{q}"),
        "news" if q.is_empty() => "https://news.google.com/home".into(),
        "news" => format!("https://news.google.com/search?q={q}"),
        "drive" | "google drive" => format!("https://drive.google.com/drive/search?q={q}"),
        "images" | "google images" => format!("https://www.google.com/search?tbm=isch&q={q}"),
        "netflix" => format!("https://www.netflix.com/search?q={q}"),
        "instagram" => format!("https://www.instagram.com/explore/search/keyword/?q={q}"),
        "facebook" => format!("https://www.facebook.com/search/top?q={q}"),
        "flipkart" => format!("https://www.flipkart.com/search?q={q}"),
        "stack overflow" => format!("https://stackoverflow.com/search?q={q}"),
        "linkedin" => format!("https://www.linkedin.com/search/results/all/?keywords={q}"),
        "x" | "twitter" => format!("https://x.com/search?q={q}"),
        _ => return search_web(&format!("{query} {site}")),
    };
    open_url(&url).then_some(()).ok_or("the browser would not open")
}

// ---- what a name stands for ----

const SPOTIFY: &str = "https://open.spotify.com/";

fn site(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "spotify" => ("spotify", SPOTIFY),
        "youtube" | "you tube" => ("youtube", "https://www.youtube.com/"),
        "gmail" => ("gmail", "https://mail.google.com/"),
        "google" => ("google", "https://www.google.com/"),
        "chatgpt" | "chat gpt" => ("chatgpt", "https://chatgpt.com/"),
        "whatsapp web" => ("whatsapp", "https://web.whatsapp.com/"),
        "github" | "git hub" => ("github", "https://github.com/"),
        "netflix" => ("netflix", "https://www.netflix.com/"),
        "facebook" => ("facebook", "https://www.facebook.com/"),
        "instagram" => ("instagram", "https://www.instagram.com/"),
        "twitter" | "x" => ("x", "https://x.com/"),
        "reddit" => ("reddit", "https://www.reddit.com/"),
        "linkedin" | "linked in" => ("linkedin", "https://www.linkedin.com/"),
        "amazon" => ("amazon", "https://www.amazon.com/"),
        "wikipedia" => ("wikipedia", "https://www.wikipedia.org/"),
        "google drive" => ("google drive", "https://drive.google.com/"),
        "google docs" => ("google docs", "https://docs.google.com/"),
        "google maps" => ("google maps", "https://maps.google.com/"),
        "google calendar" => ("google calendar", "https://calendar.google.com/"),
        "claude" => ("claude", "https://claude.ai/"),
        "gemini" => ("gemini", "https://gemini.google.com/"),
        "telegram" | "telegram web" => ("telegram", "https://web.telegram.org/"),
        "discord" => ("discord", "https://discord.com/app"),
        "slack" => ("slack", "https://app.slack.com/"),
        "notion" => ("notion", "https://www.notion.so/"),
        "prime video" | "amazon prime" | "amazon prime video" => ("prime video", "https://www.primevideo.com/"),
        "hotstar" | "jio hotstar" | "jiohotstar" => ("hotstar", "https://www.hotstar.com/"),
        "flipkart" => ("flipkart", "https://www.flipkart.com/"),
        "stack overflow" | "stackoverflow" => ("stack overflow", "https://stackoverflow.com/"),
        "leetcode" | "leet code" => ("leetcode", "https://leetcode.com/"),
        "canva" => ("canva", "https://www.canva.com/"),
        "figma" => ("figma", "https://www.figma.com/"),
        "google sheets" => ("google sheets", "https://docs.google.com/spreadsheets/"),
        "google photos" => ("google photos", "https://photos.google.com/"),
        "google translate" => ("google translate", "https://translate.google.com/"),
        "google news" => ("google news", "https://news.google.com/"),
        "microsoft teams" => ("microsoft teams", "https://teams.microsoft.com/"),
        "outlook mail" => ("outlook", "https://outlook.live.com/mail/"),
        "zoom" => ("zoom", "https://app.zoom.us/"),
        _ => return None,
    })
}

/// Is this just the name or address of a website?
pub fn is_site(name: &str) -> bool {
    let name = name.trim().to_lowercase();
    site(&name).is_some() || domain(&name).is_some()
}

/// "example.com" or "example dot com", as an address.
fn domain(name: &str) -> Option<String> {
    // New endings keep appearing, so only what is surely a file is turned away.
    const FILES: [&str; 34] = [
        "txt", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "md", "rs", "py", "js", "ts", "json", "toml",
        "yaml", "yml", "xml", "html", "htm", "css", "exe", "msi", "dll", "bat", "ps1", "png", "jpg", "jpeg", "gif",
        "mp3", "mp4", "zip",
    ];
    let text = name.to_lowercase().replace(" dot ", ".");
    let host = text.split('/').next()?;
    let labels: Vec<&str> = host.split('.').collect();
    let plain = |l: &&str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let last = *labels.last()?;
    let ending = last.len() >= 2 && last.chars().all(|c| c.is_ascii_alphabetic()) && !FILES.contains(&last);
    let fits = labels.len() > 1 && labels.iter().all(plain) && ending;
    (fits && !text.contains(' ')).then(|| format!("https://{text}"))
}

/// Pages of the Settings app and the person's own folders.
fn system_place(name: &str) -> Option<&'static str> {
    Some(match name {
        "settings" | "windows settings" => "ms-settings:",
        "clock" | "alarm" | "alarms" | "clock app" | "alarms and clock" => "ms-clock:",
        "camera" => "microsoft.windows.camera:",
        "photos" => "ms-photos:",
        "store" | "microsoft store" => "ms-windows-store:",
        "bluetooth settings" => "ms-settings:bluetooth",
        "wifi settings" | "wi-fi settings" | "wi fi settings" => "ms-settings:network-wifi",
        "display settings" => "ms-settings:display",
        "sound settings" => "ms-settings:sound",
        "network settings" | "internet settings" => "ms-settings:network",
        "battery settings" | "power settings" => "ms-settings:powersleep",
        "notification settings" | "notifications settings" => "ms-settings:notifications",
        "keyboard settings" => "ms-settings:typing",
        "mouse settings" => "ms-settings:mousetouchpad",
        "touchpad settings" => "ms-settings:devices-touchpad",
        "printer settings" | "printers" => "ms-settings:printers",
        "storage settings" => "ms-settings:storagesense",
        "privacy settings" => "ms-settings:privacy",
        "microphone settings" => "ms-settings:privacy-microphone",
        "default apps" | "default app settings" => "ms-settings:defaultapps",
        "installed apps" | "app settings" | "apps settings" => "ms-settings:appsfeatures",
        "startup apps" | "startup settings" => "ms-settings:startupapps",
        "taskbar settings" => "ms-settings:taskbar",
        "wallpaper settings" | "background settings" => "ms-settings:personalization-background",
        "theme settings" | "themes settings" => "ms-settings:themes",
        "lock screen settings" => "ms-settings:lockscreen",
        "date and time settings" | "time settings" => "ms-settings:dateandtime",
        "language settings" => "ms-settings:regionlanguage",
        "accessibility settings" => "ms-settings:easeofaccess",
        "account settings" | "accounts settings" => "ms-settings:yourinfo",
        "windows update" | "update settings" => "ms-settings:windowsupdate",
        "downloads" | "downloads folder" | "download folder" => "shell:Downloads",
        "documents" | "documents folder" => "shell:Personal",
        "pictures" | "pictures folder" => "shell:My Pictures",
        "desktop folder" => "shell:Desktop",
        _ => return None,
    })
}

/// What can be started by name: (lower-case name, what to open).
#[derive(Default)]
struct Apps {
    shortcuts: Vec<(String, PathBuf)>,
    /// Apps Windows lists that have no shortcut, as those from the Store.
    listed: Vec<(String, PathBuf)>,
}

/// Read once, and again at `fresh` when that was a while ago: an app may be new.
fn apps(fresh: bool) -> Arc<Apps> {
    static INDEX: Mutex<Option<(Instant, Arc<Apps>)>> = Mutex::new(None);
    let mut index = INDEX.lock().unwrap();
    if let Some((read, apps)) = index.as_ref() {
        if !fresh || read.elapsed() < Duration::from_secs(30) {
            return apps.clone();
        }
    }
    let shortcuts = shortcuts();
    let mut listed = listed_apps().unwrap_or_default();
    listed.retain(|(name, _)| !name.contains("uninstall") && !shortcuts.iter().any(|(n, _)| n == name));
    let apps = Arc::new(Apps { shortcuts, listed });
    *index = Some((Instant::now(), apps.clone()));
    apps
}

/// The Apps folder: everything the Start menu shows.
fn listed_apps() -> windows::core::Result<Vec<(String, PathBuf)>> {
    let text = |item: &IShellItem, form: SIGDN| unsafe {
        let raw = item.GetDisplayName(form).ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        text
    };
    let mut found = Vec::new();
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            if items.Next(&mut one, None).is_err() {
                break;
            }
            let [Some(item)] = one else { break };
            if let (Some(name), Some(id)) = (text(&item, SIGDN_NORMALDISPLAY), text(&item, SIGDN_PARENTRELATIVEPARSING))
            {
                found.push((name.to_lowercase(), format!(r"shell:AppsFolder\{id}").into()));
            }
        }
    }
    Ok(found)
}

fn shortcuts() -> Vec<(String, PathBuf)> {
    let mut folders: Vec<PathBuf> = ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join(r"Microsoft\Windows\Start Menu\Programs"))
        .collect();
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
                let name = path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
                if !name.contains("uninstall") {
                    found.push((name, path));
                }
            }
        }
    }
    found
}

/// "help" is a menu, not the app "Get Help": one word has to be the whole name.
fn names_listed(app: &str, wanted: &str) -> bool {
    let (app, wanted) = (spaced(app), spaced(wanted));
    app == wanted || (wanted.split_whitespace().count() > 1 && app.contains(&wanted))
}

/// How a word sounds, roughly: its consonants, with those easily confused made one.
fn sound(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        let c = match c {
            'c' | 'k' | 'q' => 'k',
            'd' | 't' => 't',
            'b' | 'p' => 'p',
            'f' | 'v' => 'f',
            's' | 'z' => 's',
            'g' | 'j' => 'g',
            'l' | 'm' | 'n' | 'r' | 'x' => c,
            'a' | 'e' | 'i' | 'o' | 'u' if out.is_empty() => 'a',
            _ => continue,
        };
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// The one app whose name sounds like what was heard ("cloud" for Claude).
fn best_sound(names: &[&str], heard: &str) -> Option<usize> {
    let wanted = sound(heard);
    if wanted.len() < 3 {
        return None;
    }
    let near = |n: &str| n.len().abs_diff(heard.len()) <= 2 && sound(n) == wanted;
    let found: Vec<usize> = (0..names.len()).filter(|&i| near(names[i])).collect();
    found.first().copied().filter(|&i| found.iter().all(|&j| names[j] == names[i]))
}

/// An installed app that sounds like `name`, when nothing is called that.
pub fn sounds_like(name: &str) -> Option<String> {
    let apps = apps(false);
    let names: Vec<&str> = apps.shortcuts.iter().chain(&apps.listed).map(|(n, _)| n.as_str()).collect();
    best_sound(&names, name).map(|i| names[i].to_string())
}

/// "claude c-l-a-u-d" is a name and its spelling; "c-l-a-u-d-e" alone is the name.
fn unspelled(name: &str) -> String {
    let spelled = |w: &str| w.split('-').count() > 2 && w.split('-').all(|p| p.chars().count() == 1);
    let rest: Vec<&str> = name.split_whitespace().filter(|w| !spelled(w)).collect();
    if rest.is_empty() {
        name.replace('-', "")
    } else {
        rest.join(" ")
    }
}

fn program(name: &str) -> Option<(String, PathBuf)> {
    if let Some(page) = system_place(name) {
        return Some((name.to_string(), page.into()));
    }
    let words: Vec<&str> = name.split_whitespace().filter(|w| !["app", "browser", "application"].contains(w)).collect();
    let mut wanted = words.join(" ");
    if wanted == "vs code" || wanted == "vscode" {
        wanted = "visual studio code".into();
    }
    if wanted.len() < 3 {
        return None;
    }
    // Whole words only: "code" must not start "Unicode". The shortest name wins.
    let find = |apps: &Apps| {
        let shortcut = apps.shortcuts.iter().filter(|(n, _)| has_words(n, &wanted));
        let listed = apps.listed.iter().filter(|(n, _)| names_listed(n, &wanted));
        shortcut.chain(listed).min_by_key(|(n, _)| n.len()).cloned()
    };
    let best = find(&apps(false));
    // Some of Windows' own apps have no shortcut to find.
    let builtin = match wanted.as_str() {
        "notepad" => Some("notepad.exe"),
        "calculator" => Some("calc.exe"),
        "paint" => Some("mspaint.exe"),
        "file explorer" | "explorer" => Some("explorer.exe"),
        "task manager" => Some("taskmgr.exe"),
        "terminal" => Some("wt.exe"),
        _ => None,
    };
    let known = best.or_else(|| builtin.map(|exe| (wanted.clone(), exe.into())));
    known.or_else(|| find(&apps(true)))
}

/// What `name` stands for. Only looks; changes nothing.
pub fn resolve(name: &str) -> Option<Place> {
    let name = name.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    if name == "browser" || name == "web browser" {
        return find_app(&name).map(Place::Window).or_else(|| default_browser().map(|(_, path)| Place::Program(path)));
    }
    if let Some((site_name, url)) = site(&name) {
        // Spotify is always the website, by the owner's wish.
        let app = (site_name != "spotify")
            .then(|| {
                let exes = aliases(site_name).unwrap_or_default();
                windows()
                    .into_iter()
                    .find(|w| w.exe.trim_end_matches(".exe") == site_name || exes.contains(&w.exe.as_str()))
            })
            .flatten();
        return Some(match app {
            Some(window) => Place::Window(window),
            None => Place::Site { name: site_name.into(), url: url.into() },
        });
    }
    if let Some(url) = domain(&name) {
        return Some(Place::Site { name: name.replace(" dot ", "."), url });
    }
    // An installed app called exactly that comes before a window that only mentions it.
    find_program_window(&name)
        .map(Place::Window)
        .or_else(|| program(&name).filter(|(n, _)| *n == name).map(|(_, path)| Place::Program(path)))
        .or_else(|| find_app(&name).map(Place::Window))
        .or_else(|| program(&name).map(|(_, path)| Place::Program(path)))
        // No Outlook on this computer: the web one.
        .or_else(|| (name == "outlook").then(|| resolve("outlook mail")).flatten())
}

// ---- bringing things forward ----

/// Windows takes a moment to change the window in front.
fn in_front(window: platform::Window) -> bool {
    for _ in 0..10 {
        if unsafe { GetForegroundWindow() } == hwnd(window) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Bring a window to the front, also when we are a background process.
pub fn bring_front(window: platform::Window) -> bool {
    #[cfg(test)]
    if !crate::fence::allows(window) {
        return false;
    }
    let target = hwnd(window);
    unsafe {
        if !IsWindow(Some(target)).as_bool() {
            return false;
        }
        if IsIconic(target).as_bool() {
            let _ = ShowWindowAsync(target, SW_RESTORE);
        }
        let _ = SetForegroundWindow(target);
        if in_front(window) {
            return true;
        }
        // Share the input queue of the window in front, unless it is hung.
        let front = GetForegroundWindow();
        let (theirs, ours) = (GetWindowThreadProcessId(front, None), GetCurrentThreadId());
        if theirs != 0 && !IsHungAppWindow(front).as_bool() && AttachThreadInput(ours, theirs, true).as_bool() {
            let _ = BringWindowToTop(target);
            let _ = SetForegroundWindow(target);
            let _ = AttachThreadInput(ours, theirs, false);
            if in_front(window) {
                return true;
            }
        }
        // Sending input lets us take the foreground. A key-up alone opens no menu.
        let ki = KEYBDINPUT { wVk: VK_MENU, dwFlags: KEYEVENTF_KEYUP, ..Default::default() };
        let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(target);
    }
    in_front(window)
}

// ---- reading a browser ----

/// Every element of one control type under `root`, with its name already read.
fn find_all(
    screen: &platform::Screen,
    root: &IUIAutomationElement,
    kind: UIA_CONTROLTYPE_ID,
) -> Vec<IUIAutomationElement> {
    let found = || -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let uia = screen.uia();
            let condition = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind.0.into())?;
            let request = uia.CreateCacheRequest()?;
            for property in [UIA_NamePropertyId, UIA_ClassNamePropertyId, UIA_BoundingRectanglePropertyId] {
                request.AddProperty(property)?;
            }
            let items = root.FindAllBuildCache(TreeScope_Descendants, &condition, &request)?;
            (0..items.Length()?).map(|i| items.GetElement(i)).collect()
        }
    };
    found().unwrap_or_default() // pages change under us: try again at the next poll
}

fn element(screen: &platform::Screen, window: platform::Window) -> Option<IUIAutomationElement> {
    unsafe { screen.uia().ElementFromHandle(hwnd(window)).ok() }
}

fn name_of(element: &IUIAutomationElement) -> String {
    unsafe { element.CachedName() }.map(|n| n.to_string()).unwrap_or_default()
}

/// The address of a web page element.
fn address(page: &IUIAutomationElement) -> String {
    unsafe {
        page.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|v| v.CurrentValue())
            .map(|a| a.to_string())
            .unwrap_or_default()
    }
}

/// Select, or else press.
fn choose(element: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(p) = element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            if p.Select().is_ok() {
                return true;
            }
        }
        element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok_and(|p| p.Invoke().is_ok())
    }
}

/// The browser's own tabs, not tab controls inside a web page.
fn tabs(screen: &platform::Screen, window: platform::Window) -> Vec<IUIAutomationElement> {
    let Some(root) = element(screen, window) else { return Vec::new() };
    let strip = |e: &IUIAutomationElement| {
        let class = unsafe { e.CachedClassName() }.map(|c| c.to_string()).unwrap_or_default();
        class.ends_with("Tab") || class.starts_with("tabbrowser-tab")
    };
    find_all(screen, &root, UIA_TabItemControlTypeId).into_iter().filter(strip).collect()
}

fn tab_matches(site: &str, tab: &str) -> bool {
    match site {
        // "Google Docs" is not Google.
        "google" => tab.to_lowercase() == "google" || has_words(tab, "google search"),
        "x" => tab == "X" || tab.contains(" / X"),
        // A search for Spotify or an article about it is not the player.
        "spotify" => tab.starts_with("Spotify") || tab.contains("| Spotify"),
        _ => has_words(tab, site),
    }
}

/// The window and tab that already show this site: a private one only while browsing privately.
fn site_tab(screen: &platform::Screen, site: &str) -> Option<(platform::Window, IUIAutomationElement)> {
    let private = browsing_privately();
    let exe = private.as_ref().map(|w| w.exe.clone()).or_else(|| default_browser().map(|(exe, _)| exe))?;
    // While a song plays, Spotify's tab is named "song • artist" and nothing else.
    let songs: Vec<String> = if site == "spotify" {
        sessions().iter().filter_map(|s| Some(format!("{} • {}", title(s)?, artist(s)?))).collect()
    } else {
        Vec::new()
    };
    for window in windows().into_iter().filter(|w| w.exe == exe && is_private(w) == private.is_some()) {
        for tab in tabs(screen, window.window) {
            let name = name_of(&tab);
            if tab_matches(site, tab_name(&name)) || songs.iter().any(|s| name.starts_with(s.as_str())) {
                return Some((window.window, tab));
            }
        }
    }
    None
}

/// A tab's title without its unread counter and what the browser adds to it.
fn tab_name(title: &str) -> &str {
    let title = title.split(" - Memory usage").next().unwrap_or(title).trim();
    let counted = title.strip_prefix('(').and_then(|rest| rest.split_once(") "));
    match counted {
        Some((n, rest)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit() || c == '+') => rest,
        _ => title,
    }
}

/// The tab called `name`: of those that have its words, the shortest.
fn best_tab(titles: &[String], name: &str) -> Option<usize> {
    (0..titles.len())
        .filter(|&i| has_words(tab_name(&titles[i]), name))
        .min_by_key(|&i| tab_name(&titles[i]).chars().count())
}

/// An open tab of any browser: the window in front first, the default browser next.
pub fn find_tab(screen: &platform::Screen, name: &str) -> Option<(platform::Window, IUIAutomationElement)> {
    let front = unsafe { GetForegroundWindow() };
    let default = default_browser().map(|(exe, _)| exe);
    let mut list: Vec<Win> = windows().into_iter().filter(|w| BROWSERS.contains(&w.exe.as_str())).collect();
    list.sort_by_key(|w| (hwnd(w.window) != front, Some(&w.exe) != default.as_ref()));
    list.iter().find_map(|w| {
        let mut tabs = tabs(screen, w.window);
        let titles: Vec<String> = tabs.iter().map(name_of).collect();
        best_tab(&titles, name).map(|i| (w.window, tabs.swap_remove(i)))
    })
}

/// Open what `name` stands for, or else the tab of that name. Err("unknown") if neither.
pub fn open_named(
    screen: &platform::Screen,
    name: &str,
    alive: &dyn Fn() -> bool,
) -> Result<(platform::Window, String), &'static str> {
    let name = unspelled(&name.trim().trim_end_matches(['.', '!', '?']).to_lowercase());
    if let Some(place) = resolve(&name) {
        return Ok((go(screen, &place, alive)?, name));
    }
    let (window, tab) = find_tab(screen, &name).ok_or("unknown")?;
    if !bring_front(window) || !choose(&tab) {
        return Err("I could not switch to that tab");
    }
    Ok((window, name))
}

/// A known site in a new tab, whether or not one already shows it.
pub fn open_new(name: &str) -> Result<(), &'static str> {
    let name = name.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let url = site(&name).map(|(_, url)| url.to_string()).or_else(|| domain(&name)).ok_or("I do not know that site")?;
    open_url(&url).then_some(()).ok_or("the browser would not open")
}

/// The private window there is, if it is behind another; else a new one of the default browser.
pub fn open_private(alive: &dyn Fn() -> bool) -> Result<&'static str, &'static str> {
    if browsing_privately().is_none() {
        if let Some(w) = windows().into_iter().find(is_private) {
            return bring_front(w.window)
                .then_some("Switched to your private window")
                .ok_or("your private window would not come forward");
        }
    }
    let (exe, path) = default_browser().ok_or("there is no default browser")?;
    let flag = private_flag(&exe).ok_or("I do not know how to open a private window in your browser")?;
    let before: Vec<platform::Window> = windows().iter().map(|w| w.window).collect();
    if !app_win::launch(path, flag) {
        return Err("the browser would not open");
    }
    // Seen to open, so that what is asked next goes there.
    let start = Instant::now();
    while alive() && start.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(POLL);
        if let Some(w) = windows().into_iter().find(|w| w.exe == exe && !before.contains(&w.window)) {
            PRIVATE.lock().unwrap().push(w.window);
            bring_front(w.window);
            return Ok("Opened a private window");
        }
    }
    Err("the private window did not open in time")
}

// ---- going there ----

pub fn go(
    screen: &platform::Screen,
    place: &Place,
    alive: &dyn Fn() -> bool,
) -> Result<platform::Window, &'static str> {
    let deadline = Instant::now() + Duration::from_secs(6);
    let waiting = || alive() && Instant::now() < deadline;
    match place {
        Place::Window(w) => bring_front(w.window).then_some(w.window).ok_or("that window would not come forward"),
        Place::Site { name, url } => {
            if let Some((window, tab)) = site_tab(screen, name) {
                if !bring_front(window) || !choose(&tab) {
                    return Err("I could not switch to that tab");
                }
                return Ok(window);
            }
            let exe = browsing_privately()
                .map(|w| w.exe)
                .or_else(|| default_browser().map(|(exe, _)| exe))
                .ok_or("there is no default browser")?;
            let browser = || windows().into_iter().filter(|w| w.exe == exe);
            let before: Vec<(platform::Window, String)> = browser().map(|w| (w.window, w.title)).collect();
            if !open_url(url) {
                return Err("the browser would not open");
            }
            while waiting() {
                std::thread::sleep(POLL);
                // A new window, or an old one now showing another tab.
                if let Some(w) = browser().find(|w| !before.iter().any(|(h, t)| *h == w.window && *t == w.title)) {
                    bring_front(w.window);
                    return Ok(w.window);
                }
            }
            Err("the page did not open in time")
        }
        Place::Program(path) => {
            let before: Vec<platform::Window> = windows().iter().map(|w| w.window).collect();
            let front = unsafe { GetForegroundWindow() };
            if !app_win::open(path) {
                return Err("it would not start");
            }
            while waiting() {
                std::thread::sleep(POLL);
                let list = windows();
                if let Some(new) = list.iter().find(|w| !before.contains(&w.window)) {
                    bring_front(new.window);
                    return Ok(new.window);
                }
                // A program that only shows its old window again.
                let now = unsafe { GetForegroundWindow() };
                if now != front && list.iter().any(|w| hwnd(w.window) == now) {
                    return Ok(now.0 as platform::Window);
                }
            }
            Err("it did not open in time")
        }
    }
}

// ---- File Explorer ----

/// A folder shown by File Explorer, where one click only selects.
pub fn is_folder_window(window: platform::Window) -> bool {
    class(window) == "CabinetWClass"
}

/// The one thing selected in a folder, with its name.
pub fn selected(
    screen: &platform::Screen,
    window: platform::Window,
) -> Result<(IUIAutomationElement, String), &'static str> {
    let root = element(screen, window).ok_or("I could not read the window")?;
    let mut items: Vec<IUIAutomationElement> =
        find_all(screen, &root, UIA_ListItemControlTypeId).into_iter().filter(is_selected).collect();
    match items.len() {
        0 => Err("nothing is selected. Say open and its name"),
        1 => {
            let item = items.remove(0);
            let name = name_of(&item);
            Ok((item, name))
        }
        _ => Err("several things are selected. Say open and a name"),
    }
}

/// Picks out the item of this name in a folder, and nothing else with it.
pub fn select_item(screen: &platform::Screen, window: platform::Window, wanted: &str) -> Result<String, &'static str> {
    let root = element(screen, window).ok_or("I could not read the window")?;
    let items = find_all(screen, &root, UIA_ListItemControlTypeId);
    let names: Vec<String> = items.iter().map(name_of).collect();
    let words = |name: &str| spaced(&name.to_lowercase()).split_whitespace().collect::<Vec<_>>().join(" ");
    let wanted = words(wanted);
    let same = |name: &String| words(name) == wanted;
    let stem = |name: &String| name.rsplit_once('.').is_some_and(|(stem, _)| words(stem) == wanted);
    let at = names
        .iter()
        .position(same)
        .or_else(|| names.iter().position(stem))
        .ok_or("I do not see that in this folder")?;
    // Select drops whatever else was picked.
    // The keyboard goes there first: taking it can undo a selection.
    let _ = bring_front(window) && unsafe { items[at].SetFocus() }.is_ok();
    std::thread::sleep(Duration::from_millis(80));
    if !choose(&items[at]) {
        return Err("I could not select it");
    }
    std::thread::sleep(Duration::from_millis(80));
    if !is_selected(&items[at]) {
        return Err("I could not select it");
    }
    Ok(names[at].clone())
}

/// Copies or cuts what is selected, and checks that the clipboard took it.
pub fn copy(window: platform::Window, cut: bool) -> Result<(), &'static str> {
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    if !bring_front(window) {
        return Err("that window would not come forward");
    }
    let before = unsafe { GetClipboardSequenceNumber() };
    let terminals = ["windowsterminal.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe"];
    let terminal = app_win::exe_name(window).is_some_and(|exe| terminals.contains(&exe.as_str()));
    // In a terminal Ctrl+C would stop what is running.
    let keys: &[u16] = match (cut, terminal) {
        (true, _) => &[VK_CONTROL.0, b'X' as u16],
        (false, true) => &[VK_CONTROL.0, VK_SHIFT.0, b'C' as u16],
        (false, false) => &[VK_CONTROL.0, b'C' as u16],
    };
    // Twice if need be: a key can be lost while the window comes forward.
    for _ in 0..2 {
        if !in_front(window) {
            return Err("that window went behind another");
        }
        if !platform::chord(keys) {
            return Err("Windows did not accept the keys. That window may be run as administrator");
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(700) {
            std::thread::sleep(Duration::from_millis(40));
            if unsafe { GetClipboardSequenceNumber() } != before {
                return Ok(());
            }
        }
    }
    Err("nothing was copied. Select something first")
}

/// The folder a File Explorer window shows. `None`: not a real folder, such as "This PC".
pub fn folder_shown(window: platform::Window) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    if !is_folder_window(window) {
        return None;
    }
    // Explorer answers these only to a thread with an apartment of its own.
    let ask = std::thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let path = folder_of(window);
        CoUninitialize();
        path
    });
    ask.join().ok().flatten()
}

fn folder_of(window: platform::Window) -> Option<PathBuf> {
    use windows::core::Interface;
    use windows::Win32::System::Com::IServiceProvider;
    use windows::Win32::UI::Shell::{
        IFolderView, IPersistFolder2, IShellBrowser, IShellWindows, SHGetPathFromIDListW, SID_STopLevelBrowser,
        ShellWindows,
    };
    // Each tab is a browser of its own; only the one in front is visible.
    let path = |i: i32, list: &IShellWindows| -> windows::core::Result<Option<PathBuf>> {
        unsafe {
            let tab = list.Item(&VARIANT::from(i))?.cast::<IServiceProvider>()?;
            let browser: IShellBrowser = tab.QueryService(&SID_STopLevelBrowser)?;
            let own = browser.GetWindow()?;
            if GetAncestor(own, GA_ROOT) != hwnd(window) || !IsWindowVisible(own).as_bool() {
                return Ok(None);
            }
            let folder: IPersistFolder2 = browser.QueryActiveShellView()?.cast::<IFolderView>()?.GetFolder()?;
            let item = folder.GetCurFolder()?;
            let mut text = [0u16; 260];
            let real = SHGetPathFromIDListW(item, &mut text).as_bool();
            CoTaskMemFree(Some(item as *const _));
            let end = text.iter().position(|c| *c == 0).unwrap_or(0);
            Ok((real && end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&text[..end]))))
        }
    };
    let list: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;
    (0..unsafe { list.Count() }.ok()?).find_map(|i| path(i, &list).ok().flatten())
}

/// What is in front, to tell afterwards whether something opened.
pub fn in_view(window: platform::Window) -> (isize, String) {
    (unsafe { GetForegroundWindow() }.0 as isize, platform::title_of(window))
}

/// Waits for the folder to change or another window to come forward.
pub fn opened(window: platform::Window, before: &(isize, String), alive: &dyn Fn() -> bool) -> bool {
    let start = Instant::now();
    while alive() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(POLL);
        if in_view(window) != *before {
            return true;
        }
    }
    false
}

// ---- what apps can do ----

/// Waits for an app that has just been started to show more than an empty frame.
pub fn ready(screen: &platform::Screen, window: platform::Window, alive: &dyn Fn() -> bool) {
    let start = Instant::now();
    while alive() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(300));
        if screen.tree(window).is_ok_and(|t| !t.sparse()) {
            std::thread::sleep(Duration::from_millis(500));
            return;
        }
    }
}

/// Goes to a part of an app the way its own shortcut does. True if the screen was seen
/// to change.
pub fn use_feature(
    screen: &platform::Screen,
    window: platform::Window,
    how: How,
    alive: &dyn Fn() -> bool,
) -> Result<bool, &'static str> {
    const NO: &str = "Windows did not accept the keys. That window may be run as administrator";
    if !bring_front(window) {
        return Err("that window would not come forward");
    }
    let names =
        || -> Vec<String> { screen.controls(window, 600).unwrap_or_default().into_iter().map(|c| c.name).collect() };
    let before = (platform::title_of(window), names());
    let front = in_view(window).0;
    match how {
        How::Keys(groups) => {
            for keys in groups {
                if !platform::chord(keys) {
                    return Err(NO);
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
        How::Page(page) => {
            let exe = app_win::exe_name(window).unwrap_or_default();
            let scheme = if exe == "msedge.exe" { "edge" } else { exe.trim_end_matches(".exe") };
            if !platform::chord(&[VK_CONTROL.0, b'T' as u16]) {
                return Err(NO);
            }
            std::thread::sleep(Duration::from_millis(400));
            drive::write(&format!("{scheme}://{page}"), alive)?;
            platform::chord(&[VK_RETURN.0]);
        }
    }
    let start = Instant::now();
    while alive() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(200));
        // A window of its own, such as a file's properties, comes in front.
        if in_view(window).0 != front || (platform::title_of(window), names()) != before {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Opens a menu and waits for what it holds.
fn open_menu(
    screen: &platform::Screen,
    window: platform::Window,
    before: &Tree,
    menu: usize,
    alive: &dyn Fn() -> bool,
) -> Option<Tree> {
    if !screen.unfold(before.element(menu)?, true) {
        return None;
    }
    let start = Instant::now();
    while alive() && start.elapsed() < Duration::from_millis(1200) {
        std::thread::sleep(Duration::from_millis(80));
        if let Some(now) = screen.tree(window).ok().filter(|t| !t.commands_since(before).is_empty()) {
            return Some(now);
        }
    }
    None
}

fn shut_menu(screen: &platform::Screen, window: platform::Window, before: &Tree, menu: usize) {
    if let Some(element) = before.element(menu) {
        screen.unfold(element, false);
    }
    std::thread::sleep(Duration::from_millis(80));
    // Escape goes to whatever is in front, so only when that is this window.
    if in_front(window) && screen.tree(window).is_ok_and(|t| !t.commands_since(before).is_empty()) {
        platform::chord(&[VK_ESCAPE.0]);
        std::thread::sleep(Duration::from_millis(80));
    }
}

/// A menu's name and what it holds, as (name, shortcut).
pub type Menu = (String, Vec<(String, String)>);

/// Looks through an app's menus as a person new to it would: opens each, reads it and
/// shuts it. Nothing in them is pressed. Ends when the person takes over.
pub fn read_menus(screen: &platform::Screen, window: platform::Window, alive: &dyn Fn() -> bool) -> Vec<Menu> {
    let mut found = Vec::new();
    let Ok(before) = screen.tree(window) else { return found };
    for menu in before.menu_bar().into_iter().take(14) {
        if !alive() || platform::hands_on() {
            break;
        }
        if let Some(now) = open_menu(screen, window, &before, menu, alive) {
            found.push((before.nodes[menu].name.clone(), now.commands_since(&before)));
        }
        shut_menu(screen, window, &before, menu);
    }
    found
}

/// Runs a command from the menu it was learned to be in.
pub fn use_menu(
    screen: &platform::Screen,
    window: platform::Window,
    menu: &str,
    item: &str,
    alive: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    if !bring_front(window) {
        return Err("that window would not come forward");
    }
    let before = screen.tree(window).map_err(|_| "I cannot read that window")?;
    let at = before.menu_bar().into_iter().find(|&i| before.nodes[i].name == menu).ok_or("I cannot see that menu")?;
    let now = open_menu(screen, window, &before, at, alive).ok_or("that menu would not open")?;
    let wanted = (1..now.nodes.len()).find(|&i| {
        now.nodes[i].kind == crate::tree::Kind::MenuItem && crate::shortcuts::names(&now.nodes[i].name, item)
    });
    let pressed = alive() && wanted.and_then(|i| now.element(i)).is_some_and(|element| screen.activate(element, false));
    if !pressed {
        shut_menu(screen, window, &before, at);
        return Err("that is not in the menu any more");
    }
    Ok(())
}

/// Goes to an address in the tab that is open, through the address bar.
pub fn visit(window: platform::Window, url: &str, alive: &dyn Fn() -> bool) -> Result<(), &'static str> {
    if !web_address(url) || !bring_front(window) {
        return Err("I could not go to that page");
    }
    if !platform::chord(&[VK_CONTROL.0, b'L' as u16]) {
        return Err("Windows did not accept the keys");
    }
    std::thread::sleep(Duration::from_millis(150));
    drive::write(url, alive)?;
    // The browser may have finished the address with one visited before.
    platform::chord(&[VK_DELETE.0]);
    platform::chord(&[VK_RETURN.0]);
    Ok(())
}

// ---- window verbs ----

/// Posted and async calls only: a hung app cannot block us.
fn act(verb: Verb, window: platform::Window) -> bool {
    let target = hwnd(window);
    unsafe {
        match verb {
            Verb::Close => PostMessageW(Some(target), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok(),
            // ShowWindowAsync reports the old state, not success.
            Verb::Minimize => {
                let _ = ShowWindowAsync(target, SW_MINIMIZE);
                true
            }
            Verb::Maximize => {
                let front = bring_front(window);
                let _ = ShowWindowAsync(target, SW_MAXIMIZE);
                front
            }
            Verb::Restore => {
                let _ = ShowWindowAsync(target, SW_RESTORE);
                bring_front(window)
            }
            Verb::Focus => bring_front(window),
        }
    }
}

pub fn window_verb(verb: Verb, who: &Who, front: Option<platform::Window>) -> Result<String, &'static str> {
    let window = match who {
        Who::All if verb == Verb::Minimize => {
            for w in windows() {
                act(verb, w.window);
            }
            return Ok("all windows".into());
        }
        Who::All => return Err("I can only do that to one window at a time"),
        // A site shown in a browser counts too, but never to close: that takes every tab.
        Who::App(name) => {
            find_app(name)
                .or_else(|| windows().into_iter().find(|w| verb != Verb::Close && has_words(&w.title, name)))
                .ok_or("that app is not open")?
                .window
        }
        // Closing the desktop or taskbar would ask to shut Windows down.
        Who::Front => front
            .filter(|&w| !["Progman", "WorkerW", "Shell_TrayWnd"].contains(&class(w).as_str()))
            .ok_or("there is no window in front")?,
    };
    let exe = app_win::exe_name(window).unwrap_or_default();
    act(verb, window).then_some(exe).ok_or("the window did not respond")
}

/// Half the screen, as Windows does it, so it also offers what to put beside it.
pub fn snap(left: bool, who: &Who, front: Option<platform::Window>) -> Result<String, &'static str> {
    let window = match who {
        Who::App(name) => find_app(name).ok_or("that app is not open")?.window,
        Who::Front => front.ok_or("there is no window in front")?,
        Who::All => return Err("I can only do that to one window at a time"),
    };
    if !bring_front(window) {
        return Err("that window would not come forward");
    }
    platform::chord(&[VK_LWIN.0, if left { VK_LEFT.0 } else { VK_RIGHT.0 }]);
    Ok(app_win::exe_name(window).unwrap_or_default())
}

/// Where a window is seen to be, without the invisible edge Windows gives it.
fn seen_rect(window: platform::Window) -> Option<RECT> {
    let mut seen = RECT::default();
    let size = std::mem::size_of::<RECT>() as u32;
    unsafe { DwmGetWindowAttribute(hwnd(window), DWMWA_EXTENDED_FRAME_BOUNDS, &mut seen as *mut _ as *mut _, size) }
        .ok()?;
    Some(seen)
}

/// Fits a window to the left or right half of this screen.
fn halve(window: platform::Window, left: bool, area: RECT) -> Result<(), &'static str> {
    const NO: &str = "one of those windows would not move";
    let target = hwnd(window);
    let start = Instant::now();
    unsafe {
        if IsIconic(target).as_bool() || IsZoomed(target).as_bool() {
            let _ = ShowWindowAsync(target, SW_RESTORE);
        }
        while IsIconic(target).as_bool() || IsZoomed(target).as_bool() {
            if start.elapsed() > Duration::from_secs(2) {
                return Err(NO);
            }
            std::thread::sleep(POLL);
        }
    }
    let middle = (area.left + area.right) / 2;
    let (from, to) = if left { (area.left, middle) } else { (middle, area.right) };
    // Twice: a window that crosses to another screen may change its size on the way.
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(150));
        let mut whole = RECT::default();
        unsafe { GetWindowRect(target, &mut whole) }.map_err(|_| NO)?;
        let seen = seen_rect(window).ok_or(NO)?;
        let (l, t) = (seen.left - whole.left, seen.top - whole.top);
        let (r, b) = (whole.right - seen.right, whole.bottom - seen.bottom);
        let size = (to - from + l + r, area.bottom - area.top + t + b);
        let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        unsafe { SetWindowPos(target, None, from - l, area.top - t, size.0, size.1, how) }.map_err(|_| NO)?;
    }
    std::thread::sleep(Duration::from_millis(200));
    // Some apps have a smallest width, so only the edge it starts from is checked.
    let seen = seen_rect(window).ok_or(NO)?;
    ((seen.left - from).abs() <= 12 && (seen.top - area.top).abs() <= 12).then_some(()).ok_or(NO)
}

/// Two windows side by side, left then right. An empty name is the window in front; with
/// no names, the window in front goes beside the one used before it.
pub fn split(
    screen: &platform::Screen,
    names: &[String],
    front: Option<platform::Window>,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let ours = |w: &Win| w.exe == "theatr.exe";
    let front = front.filter(|&w| windows().iter().any(|x| x.window == w && !ours(x)));
    let open = |name: &String| {
        if name.is_empty() {
            return front.ok_or("there is no window to put it beside");
        }
        match open_named(screen, name, alive) {
            Err("unknown") => Err("I do not know one of those apps"),
            done => done.map(|(window, _)| window),
        }
    };
    let (left, right) = match names {
        [] => {
            let left = front.ok_or("there is no window to split with")?;
            let next = windows().into_iter().find(|w| w.window != left && !w.minimized && !ours(w));
            let next = next.ok_or("only one window is open. Say open, an app, and in split screen")?;
            (left, next.window)
        }
        [first, second, ..] => (open(first)?, open(second)?),
        [_] => return Err("say which two windows"),
    };
    if left == right {
        return Err("those are in the same window");
    }
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd(left), MONITOR_DEFAULTTONEAREST), &mut info) }.as_bool() {
        return Err("I could not read the screen's size");
    }
    halve(right, false, info.rcWork)?;
    halve(left, true, info.rcWork)?;
    bring_front(right);
    bring_front(left);
    Ok("Split the screen".into())
}

/// The whole screen, saved by Windows in Pictures\Screenshots.
pub fn screenshot() {
    platform::chord(&[VK_LWIN.0, VK_SNAPSHOT.0]);
}

pub fn lock() -> Result<(), &'static str> {
    // LockWorkStation by way of its own program: a pressed Win+L is ignored by Windows.
    let run = app_win::quiet(app_win::system32("rundll32.exe")).args(["user32.dll,LockWorkStation"]).spawn();
    run.map(|_| ()).map_err(|_| "Windows would not lock")
}

// ---- volume ----

fn speakers() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?.Activate(CLSCTX_ALL, None)
    }
}

/// The built-in screen's brightness. Returns the new percent, as Windows reports it.
pub fn brightness(change: &Volume) -> Result<u8, &'static str> {
    const NONE: &str = "this screen does not let Windows change its brightness";
    let connect = || -> windows::core::Result<IWbemServices> {
        unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_ALL)?;
            let empty = BSTR::new();
            let wmi = locator.ConnectServer(&BSTR::from("ROOT\\WMI"), &empty, &empty, &empty, 0, &empty, None)?;
            // 10: Windows sign-in; 0: no authorization service.
            CoSetProxyBlanket(&wmi, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
            Ok(wmi)
        }
    };
    let wmi = connect().map_err(|_| "I could not reach the screen's settings")?;
    let first = |class: &str| -> Option<IWbemClassObject> {
        unsafe {
            let query = BSTR::from(format!("SELECT * FROM {class} WHERE Active = TRUE"));
            let how = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
            let list = wmi.ExecQuery(&BSTR::from("WQL"), &query, how, None).ok()?;
            let mut row = [None];
            let mut count = 0;
            let _ = list.Next(3000, &mut row, &mut count);
            row[0].take()
        }
    };
    let get = |object: &IWbemClassObject, name: PCWSTR| -> Option<VARIANT> {
        let mut value = VARIANT::default();
        unsafe { object.Get(name, 0, &mut value, None, None) }.ok()?;
        Some(value)
    };
    let read = || {
        let now = get(&first("WmiMonitorBrightness")?, w!("CurrentBrightness"))?;
        i32::try_from(&now).ok().and_then(|n| u8::try_from(n).ok())
    };
    let now = read().ok_or(NONE)?;
    let level = match *change {
        Volume::Up(by) => now.saturating_add(by).min(100),
        Volume::Down(by) => now.saturating_sub(by),
        Volume::Set(to) => to.min(100),
        Volume::Mute | Volume::Unmute => now,
    };
    if level == now {
        return Ok(now);
    }
    let set = || -> Option<()> {
        unsafe {
            let class = BSTR::from("WmiMonitorBrightnessMethods");
            let method = BSTR::from("WmiSetBrightness");
            let path = BSTR::try_from(&get(&first("WmiMonitorBrightnessMethods")?, w!("__PATH"))?).ok()?;
            let mut kind = None;
            wmi.GetObject(&class, WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut kind), None).ok()?;
            let mut takes = None;
            kind?.GetMethod(PCWSTR(method.as_ptr()), 0, &mut takes, std::ptr::null_mut()).ok()?;
            let values = takes?.SpawnInstance(0).ok()?;
            values.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0).ok()?;
            values.Put(w!("Brightness"), 0, &VARIANT::from(level), 0).ok()?;
            wmi.ExecMethod(&path, &method, WBEM_GENERIC_FLAG_TYPE(0), None, &values, None, None).ok()
        }
    };
    set().ok_or(NONE)?;
    // The screen fades to it.
    let start = Instant::now();
    loop {
        let shown = read().unwrap_or(now);
        // Some screens have only a few levels, so near is enough.
        if shown == level || shown != now && start.elapsed() > Duration::from_secs(1) {
            return Ok(shown);
        }
        if start.elapsed() > Duration::from_secs(2) {
            return Err("the brightness did not change");
        }
        std::thread::sleep(POLL);
    }
}

/// The system's master volume. Returns the new percent.
pub fn volume(change: &Volume) -> Result<u8, &'static str> {
    let apply = || -> windows::core::Result<u8> {
        let speakers = speakers()?;
        let none: *const GUID = std::ptr::null();
        let percent = || unsafe { speakers.GetMasterVolumeLevelScalar() }.map(|v| (v * 100.0).round() as u8);
        let now = percent()?;
        let level = match *change {
            Volume::Up(by) => Some(now.saturating_add(by).min(100)),
            Volume::Down(by) => Some(now.saturating_sub(by)),
            Volume::Set(to) => Some(to.min(100)),
            Volume::Mute | Volume::Unmute => None,
        };
        unsafe {
            // Writing the same level back would still round it.
            if let Some(level) = level.filter(|&l| l != now) {
                speakers.SetMasterVolumeLevelScalar(level as f32 / 100.0, none)?;
            }
            if matches!(change, Volume::Up(_) | Volume::Unmute) || level.is_some_and(|l| l > now) {
                speakers.SetMute(false, none)?;
            }
            if *change == Volume::Mute {
                speakers.SetMute(true, none)?;
            }
        }
        percent()
    };
    apply().map_err(|_| "I could not reach the speakers")
}

fn muted() -> bool {
    speakers().and_then(|s| unsafe { s.GetMute() }).is_ok_and(|m| m.as_bool())
}

/// The rows of a mail list, top first: wide lines, one under another.
fn mails(rows: &[Seen], page: [i32; 4]) -> Vec<(usize, String)> {
    let wide = (page[2] - page[0]) * 2 / 5;
    let mut fit: Vec<usize> = (0..rows.len())
        .filter(|&i| {
            let [left, top, right, bottom] = rows[i].rect;
            rows[i].visible
                && !rows[i].name.trim().is_empty()
                && (18..=130).contains(&(bottom - top))
                && right - left > wide
        })
        .collect();
    fit.sort_by_key(|&i| rows[i].rect[1]);
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut below = i32::MIN;
    for i in fit {
        let [_, top, _, bottom] = rows[i].rect;
        if (top + bottom) / 2 >= below {
            found.push((i, rows[i].name.clone()));
            below = bottom;
        }
    }
    found
}

/// Opens the `n`th mail that says every word of `about`.
pub fn open_mail(
    screen: &platform::Screen,
    window: platform::Window,
    n: usize,
    about: &str,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let wanted: Vec<String> = about.to_lowercase().split_whitespace().map(str::to_string).collect();
    // A mailbox just asked for takes a few seconds to show its list.
    let start = Instant::now();
    let (elements, found) = loop {
        if let Some((page, at)) = page_of(screen, window) {
            let kinds = [UIA_DataItemControlTypeId, UIA_ListItemControlTypeId];
            let (elements, seen): (Vec<_>, Vec<_>) = read_all(screen, &page, &kinds).into_iter().unzip();
            let found = mails(&seen, at.rect);
            if !found.is_empty() {
                break (elements, found);
            }
        }
        if start.elapsed() > Duration::from_secs(8) || !alive() {
            return Err("I see no list of mail here");
        }
        std::thread::sleep(Duration::from_millis(400));
    };
    let (i, name) = found
        .into_iter()
        .filter(|(_, name)| {
            let name = name.to_lowercase();
            wanted.iter().all(|w| name.contains(w.as_str()))
        })
        .nth(n.saturating_sub(1))
        .ok_or("I do not see that mail in the list")?;
    press(screen, window, &elements[i], alive)?;
    Ok(name.chars().take(60).collect())
}

/// The part of the page that holds what it is about.
fn main_of(screen: &platform::Screen, page: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    unsafe {
        screen
            .uia()
            .CreatePropertyCondition(UIA_LandmarkTypePropertyId, &UIA_MainLandmarkTypeId.0.into())
            .and_then(|c| page.FindFirst(TreeScope_Descendants, &c))
            .ok()
    }
}

/// The text of what a window shows: the main part of its page, or the words of its
/// controls. Waits until there is enough of it and it stops growing.
pub fn text_of(
    screen: &platform::Screen,
    window: platform::Window,
    patience: Duration,
    alive: &dyn Fn() -> bool,
) -> Option<String> {
    let read = || {
        let page = page_of(screen, window).and_then(|(page, _)| {
            let text = unsafe {
                page.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                    .and_then(|p| {
                        let main = main_of(screen, &page).and_then(|m| p.RangeFromChild(&m).ok());
                        main.map_or_else(|| p.DocumentRange(), Ok)?.GetText(60_000)
                    })
                    .ok()?
            };
            Some(text.to_string())
        });
        let enough = |t: &String| t.trim().chars().count() >= crate::digest::ENOUGH;
        page.filter(enough).or_else(|| Some(crate::digest::words_of(&screen.tree(window).ok()?)).filter(enough))
    };
    let start = Instant::now();
    let mut last = read();
    while alive() && start.elapsed() < patience {
        std::thread::sleep(Duration::from_millis(400));
        let now = read();
        let still = now.is_some() && now.as_ref().map(String::len) == last.as_ref().map(String::len);
        last = now;
        if still {
            break;
        }
    }
    last
}

/// Selects the text of the open mail, so that copying takes it and nothing around it.
pub fn select_mail(screen: &platform::Screen, window: platform::Window) -> Result<(), &'static str> {
    let (page, _) = page_of(screen, window).ok_or("I could not read the window")?;
    let main = main_of(screen, &page).ok_or("I could not find the mail on this page")?;
    bring_front(window);
    unsafe {
        page.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .and_then(|text| text.RangeFromChild(&main)?.Select())
    }
    .map_err(|_| "I could not select the text of the mail")
}

/// The mute button wanted, among these names: a video's, or with `tab` the browser's.
fn sound_button(names: &[String], verb: &str, tab: bool) -> Option<usize> {
    // Sites say it in their own ways; a muted conversation or notice is not sound.
    let others: &[&str] = if verb == "unmute" {
        &["tap to unmute", "click to unmute", "turn on sound", "turn sound on", "audio is muted", "video is muted"]
    } else {
        &["turn off sound", "turn sound off", "audio is playing"]
    };
    (0..names.len()).find(|&i| {
        let name = names[i].to_lowercase();
        let said = name.split_whitespace().next() == Some(verb) || others.iter().any(|o| name.starts_with(o));
        let quiet = ["notification", "conversation", "chat", "thread"].iter().any(|w| name.contains(w));
        said && !quiet && name.contains("tab") == tab
    })
}

/// A sound switch whose name does not say which way it is.
fn sound_toggle(names: &[String]) -> Option<usize> {
    names.iter().position(|n| n.eq_ignore_ascii_case("toggle audio") || n.eq_ignore_ascii_case("toggle sound"))
}

/// Turns the page's (or the tab's) sound on or off and checks that its button changed.
pub fn page_sound(
    screen: &platform::Screen,
    window: platform::Window,
    on: bool,
    tab: bool,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    if on && muted() {
        volume(&Volume::Unmute)?;
        return (!muted()).then(|| "Unmuted the computer".to_string()).ok_or("the computer stayed muted");
    }
    let (want, other) = if on { ("unmute", "mute") } else { ("mute", "unmute") };
    let read = || screen.controls(window, 600).unwrap_or_default();
    // A player still loading, or redrawing its controls, has no button for a moment.
    let start = Instant::now();
    let (controls, names, found) = loop {
        let controls = read();
        let names: Vec<String> = controls.iter().map(|c| c.name.clone()).collect();
        let found = sound_button(&names, want, tab);
        let settled = found.is_some() || sound_button(&names, other, tab).is_some();
        if settled || start.elapsed() > Duration::from_secs(3) || !alive() {
            break (controls, names, found);
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let unsure = found.is_none() && sound_button(&names, other, tab).is_none();
    let found = found.or_else(|| sound_toggle(&names).filter(|_| unsure && !tab));
    let Some(at) = found else {
        return Err(match sound_button(&names, other, tab) {
            Some(_) if on => "it is not muted",
            Some(_) => "it is already muted",
            None => "I found no mute button here",
        });
    };
    bring_front(window);
    // Under a tooltip the button cannot be reached by where it is, only by what it is.
    let tree = screen.tree(window).map_err(|_| "I could not read the window")?;
    let button = tree.node_of(&controls[at]).and_then(|at| tree.element(at)).ok_or("I found no mute button here")?;
    press(screen, window, button, alive)?;
    if unsure {
        return Ok("Pressed the sound button; I cannot tell which way it is now".into());
    }
    let start = Instant::now();
    while alive() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(150));
        let names: Vec<String> = read().into_iter().map(|c| c.name).collect();
        if sound_button(&names, other, tab).is_some() {
            let what = if tab { "tab" } else { "video" };
            return Ok(format!("{} the {what}", if on { "Unmuted" } else { "Muted" }));
        }
    }
    Err("I pressed it, but the sound did not change")
}

/// A video player's own play or pause button, among these names. A bare "Play" is on
/// every song and card, so only one with its shortcut or "video" counts.
fn video_button(names: &[String], verb: &str) -> Option<usize> {
    names.iter().position(|name| {
        let name = name.to_lowercase();
        let rest = name.strip_prefix(verb).map(str::trim);
        rest.is_some_and(|r| r == "(k)" || r == "video" || r.starts_with("keyboard shortcut"))
            || verb == "pause" && name == "pause"
    })
}

/// The page's video is already playing (`play`) or paused: its button offers the opposite.
pub fn video_already(screen: &platform::Screen, window: platform::Window, play: bool) -> bool {
    if !app_win::exe_name(window).is_some_and(|exe| is_browser(&exe)) {
        return false;
    }
    let controls = screen.controls(window, 600).unwrap_or_default();
    let names: Vec<String> = controls.iter().map(|c| c.name.clone()).collect();
    let (asked, other) = if play { ("play", "pause") } else { ("pause", "play") };
    // A bare "Pause" or "Play" is too common to prove anything; the shortcut is the video's.
    let own = |verb: &str| video_button(&names, verb).filter(|&at| !names[at].eq_ignore_ascii_case(verb));
    own(asked).is_none() && own(other).is_some()
}

/// Whether anything at all is playing, by what Windows is told.
pub fn sounding() -> bool {
    sessions().iter().any(playing)
}

/// Plays or pauses the video on the page in front, and checks that its button changed.
/// A browser gives Windows one player for all its tabs, which may be another tab's.
/// `None`: there is no such button here.
pub fn page_player(
    screen: &platform::Screen,
    window: platform::Window,
    play: bool,
    alive: &dyn Fn() -> bool,
) -> Option<Result<(), &'static str>> {
    if !app_win::exe_name(window).is_some_and(|exe| is_browser(&exe)) {
        return None;
    }
    let (verb, other) = if play { ("play", "pause") } else { ("pause", "play") };
    let find = |verb: &str| {
        let controls = screen.controls(window, 600).unwrap_or_default();
        let names: Vec<String> = controls.iter().map(|c| c.name.clone()).collect();
        video_button(&names, verb).map(|at| controls[at].clone())
    };
    let wanted = find(verb)?;
    let tree = screen.tree(window).ok()?;
    let button = tree.node_of(&wanted).and_then(|at| tree.element(at))?;
    if let Err(why) = press(screen, window, button, alive) {
        return Some(Err(why));
    }
    let changed = || {
        let start = Instant::now();
        while alive() && start.elapsed() < Duration::from_millis(2500) {
            std::thread::sleep(Duration::from_millis(150));
            // Hidden controls have neither button, which proves nothing.
            if find(other).is_some() {
                return true;
            }
        }
        false
    };
    // The player may take the first click only as a wish to see its buttons.
    if changed() || alive() && screen.activate(button, false) && changed() {
        return Some(Ok(()));
    }
    Some(Err(if play { "it did not start playing" } else { "I pressed pause, but it is still playing" }))
}

/// Is this the one picked out of its list?
fn is_selected(element: &IUIAutomationElement) -> bool {
    let pattern =
        unsafe { element.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) };
    pattern.is_ok_and(|p| unsafe { p.CurrentIsSelected() }.is_ok_and(|s| s.as_bool()))
}

/// Closes the tab in front of a browser window. `None`: its tabs cannot be read.
pub fn close_front_tab(
    screen: &platform::Screen,
    window: platform::Window,
    alive: &dyn Fn() -> bool,
) -> Option<Result<(), &'static str>> {
    if !app_win::exe_name(window).is_some_and(|exe| is_browser(&exe)) {
        return None;
    }
    let tab = tabs(screen, window).into_iter().find(is_selected)?;
    Some(shut(screen, window, &tab, alive))
}

/// Closes a tab that is already in front, and checks that there is one fewer.
fn shut(
    screen: &platform::Screen,
    window: platform::Window,
    tab: &IUIAutomationElement,
    alive: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    let before = tabs(screen, window).len();
    let closed = |limit: u64| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(limit) {
            std::thread::sleep(Duration::from_millis(100));
            if tabs(screen, window).len() < before {
                return true;
            }
        }
        false
    };
    // Its own button, as a person would; else the shortcut.
    let button = find_all(screen, tab, UIA_ButtonControlTypeId).pop();
    let pressed = button.map(|b| press(screen, window, &b, alive));
    if let Some(Err(why @ (drive::TAKEN | drive::STOPPED))) = pressed {
        return Err(why);
    }
    if pressed.is_some_and(|p| p.is_ok()) && closed(1500) {
        return Ok(());
    }
    if tabs(screen, window).len() == before && bring_front(window) {
        platform::chord(&[VK_CONTROL.0, b'W' as u16]);
    }
    closed(2000).then_some(()).ok_or("the tab did not close")
}

pub const NO_TAB: &str = "there is no tab or app open by that name";

/// The one tab that shares a telling word with `name`: "garden portal" is close enough to
/// "Garden Workbench", unless two tabs would do.
fn nearly_tab(titles: &[String], name: &str) -> Result<usize, &'static str> {
    const COMMON: &[&str] = &["portal", "page", "website", "site", "home", "search", "the", "and", "new", "tab"];
    let words: Vec<&str> = name.split(' ').filter(|w| w.len() > 3 && !COMMON.contains(w)).collect();
    let mut hits = (0..titles.len()).filter(|&i| words.iter().any(|w| has_words(tab_name(&titles[i]), w)));
    match (hits.next(), hits.next()) {
        (Some(at), None) => Ok(at),
        (Some(_), Some(_)) => Err("more than one tab is like that. Say more of its name"),
        _ => Err(NO_TAB),
    }
}

/// Closes the tab showing `name`, and nothing else. Returns the tab's own name.
pub fn close_site(screen: &platform::Screen, name: &str, alive: &dyn Fn() -> bool) -> Result<String, &'static str> {
    let (window, tab) = match site_tab(screen, name).or_else(|| find_tab(screen, name)) {
        Some(found) => found,
        None => {
            let browsers = windows().into_iter().filter(|w| BROWSERS.contains(&w.exe.as_str()));
            let mut all: Vec<_> =
                browsers.flat_map(|w| tabs(screen, w.window).into_iter().map(move |t| (w.window, t))).collect();
            let titles: Vec<String> = all.iter().map(|(_, t)| name_of(t)).collect();
            all.swap_remove(nearly_tab(&titles, name)?)
        }
    };
    close_tab(screen, window, &tab, alive)
}

/// Brings one tab forward, makes sure that it is, and closes it.
fn close_tab(
    screen: &platform::Screen,
    window: platform::Window,
    tab: &IUIAutomationElement,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let label = name_of(tab);
    if !bring_front(window) || !choose(tab) {
        return Err("I could not switch to that tab");
    }
    std::thread::sleep(Duration::from_millis(300));
    // Ctrl+W closes whatever is in front, so look before pressing it.
    if !in_front(window) || !is_selected(tab) {
        return Err("that tab did not come forward, so I left it");
    }
    shut(screen, window, tab, alive)?;
    Ok(tab_name(&label).chars().take(60).collect())
}

pub fn tab_count(screen: &platform::Screen, window: platform::Window) -> usize {
    if app_win::exe_name(window).is_some_and(|exe| is_browser(&exe)) {
        tabs(screen, window).len()
    } else {
        0
    }
}

/// Which of `count` tabs is meant: 1 is the first, -1 the last.
fn tab_index(at: i32, count: usize) -> Option<usize> {
    let index = if at > 0 { at - 1 } else { count as i32 + at };
    (at != 0 && (0..count as i32).contains(&index)).then_some(index as usize)
}

/// Goes to a tab by its place, or closes it. 0 is the empty "New tab", or else the one in front.
pub fn tab_at(
    screen: &platform::Screen,
    window: platform::Window,
    at: i32,
    close: bool,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let mut list = tabs(screen, window);
    if list.is_empty() {
        return Err("I cannot see any tabs in this window");
    }
    let index = if at == 0 {
        let fresh = |t: &IUIAutomationElement| tab_name(&name_of(t)).to_lowercase().starts_with("new tab");
        list.iter().rposition(fresh).or_else(|| list.iter().position(is_selected))
    } else {
        tab_index(at, list.len())
    };
    let tab = list.swap_remove(index.ok_or("there are not that many tabs")?);
    if close {
        return close_tab(screen, window, &tab, alive).map(|name| format!("Closed {name}"));
    }
    if !bring_front(window) || !choose(&tab) {
        return Err("I could not switch to that tab");
    }
    Ok(format!("Went to {}", tab_name(&name_of(&tab)).chars().take(60).collect::<String>()))
}

// ---- media ----

/// What is loaded in any player, the current one first.
fn sessions() -> Vec<Session> {
    #[cfg(test)]
    if crate::fence::on() {
        return Vec::new(); // the players running are the person's
    }
    let read = || -> windows::core::Result<Vec<Session>> {
        let manager = Sessions::RequestAsync()?.join()?;
        let mut list: Vec<Session> = manager.GetCurrentSession().into_iter().collect();
        let current = list.first().and_then(|s| s.SourceAppUserModelId().ok());
        for session in manager.GetSessions()? {
            if session.SourceAppUserModelId().ok() != current {
                list.push(session);
            }
        }
        Ok(list)
    };
    read().unwrap_or_default()
}

fn playing(session: &Session) -> bool {
    session.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|s| s == Status::Playing)
}

fn title(session: &Session) -> Option<String> {
    let title = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?.Title().ok()?.to_string();
    (!title.is_empty()).then_some(title)
}

fn artist(session: &Session) -> Option<String> {
    Some(session.TryGetMediaPropertiesAsync().ok()?.join().ok()?.Artist().ok()?.to_string())
}

fn resume(session: &Session) -> bool {
    session.TryPlayAsync().and_then(|a| a.join()).unwrap_or(false)
}

fn pause(session: &Session) -> bool {
    session.TryPauseAsync().and_then(|a| a.join()).unwrap_or(false)
}

/// While a song plays, Spotify's tab is named "song • artist" and nothing else.
fn is_song(title: &str) -> bool {
    let title = tab_name(title);
    title.contains(" • ") || title.starts_with("Spotify")
}

pub fn shows_spotify(window: platform::Window) -> bool {
    app_win::exe_name(window).is_some_and(|exe| is_browser(&exe)) && is_song(&platform::title_of(window))
}

/// Pauses the music and leaves a video alone. A browser tells Windows of only one of its
/// players, so Spotify may have to be paused in its own tab. Returns what was paused.
pub fn pause_music(screen: &platform::Screen, spotify: bool, alive: &dyn Fn() -> bool) -> Result<String, &'static str> {
    let browsers: Vec<Win> = windows().into_iter().filter(|w| BROWSERS.contains(&w.exe.as_str())).collect();
    let mut songs = Vec::new();
    for w in &browsers {
        songs.extend(tabs(screen, w.window).into_iter().filter(|t| is_song(&name_of(t))).map(|t| (w.window, t)));
    }
    let named = |session: &Session| {
        let source = session.SourceAppUserModelId().map(|s| s.to_string().to_lowercase()).unwrap_or_default();
        let song = format!("{} • {}", title(session).unwrap_or_default(), artist(session).unwrap_or_default());
        source.contains("spotify") || songs.iter().any(|(_, t)| tab_name(&name_of(t)).starts_with(&song))
    };
    if let Some(session) = sessions().iter().find(|s| playing(s) && named(s)) {
        let start = Instant::now();
        if pause(session) {
            while start.elapsed() < Duration::from_secs(2) {
                if !playing(session) {
                    return Ok(title(session).unwrap_or_else(|| "the music".into()));
                }
                std::thread::sleep(POLL);
            }
        }
        return Err("it is still playing");
    }
    // Its tab, and then back to the one that was in front.
    let front = platform::target_window(None);
    for (window, tab) in &songs {
        let before = tabs(screen, *window).into_iter().find(is_selected);
        if !bring_front(*window) || !choose(tab) {
            continue;
        }
        let paused = press_player(screen, *window, alive);
        if let Some(before) = before {
            choose(&before);
        }
        if let Some(front) = front {
            bring_front(front);
        }
        match paused {
            Some(done) => return done.map(|()| "Spotify".into()),
            None => continue,
        }
    }
    if spotify {
        return Err("Spotify is not playing");
    }
    media(Media::Pause)
}

/// Presses Pause in Spotify's own bar. `None`: nothing plays there.
fn press_player(
    screen: &platform::Screen,
    window: platform::Window,
    alive: &dyn Fn() -> bool,
) -> Option<Result<(), &'static str>> {
    let button = || {
        let controls = screen.controls(window, 600).unwrap_or_default();
        let names: Vec<String> = controls.iter().map(|c| c.name.clone()).collect();
        player_button(&names).map(|at| controls[at].clone())
    };
    let start = Instant::now();
    let found = loop {
        match button() {
            Some(found) => break found,
            None if alive() && start.elapsed() < Duration::from_secs(3) => {
                std::thread::sleep(Duration::from_millis(200));
            }
            None => return None,
        }
    };
    if found.name != "Pause" {
        return None;
    }
    let tree = screen.tree(window).ok()?;
    let element = tree.node_of(&found).and_then(|at| tree.element(at))?;
    if let Err(why) = press(screen, window, element, alive) {
        return Some(Err(why));
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(150));
        if button().is_some_and(|b| b.name == "Play") {
            return Some(Ok(()));
        }
    }
    Some(Err("I pressed pause, but it is still playing"))
}

/// Returns the track's title.
pub fn media(what: Media) -> Result<String, &'static str> {
    let list = sessions();
    let active = list.iter().find(|s| playing(s));
    let updated =
        |s: &&Session| s.GetTimelineProperties().and_then(|t| t.LastUpdatedTime()).map_or(0, |t| t.UniversalTime);
    // Nothing playing: the current session, or to play, the one used last.
    let idle = if what == Media::Play { list.iter().max_by_key(updated) } else { list.first() };
    let session = active.or(idle).ok_or("nothing is loaded to play")?;
    let done = match what {
        Media::Play => active.is_some() || resume(session),
        Media::Pause | Media::PauseMusic | Media::PauseSpotify => pause(session),
        Media::Next => session.TrySkipNextAsync().and_then(|a| a.join()).unwrap_or(false),
        Media::Previous => session.TrySkipPreviousAsync().and_then(|a| a.join()).unwrap_or(false),
    };
    if !done {
        return Err("the player did not respond");
    }
    // Accepting the request is not the same as doing it.
    if matches!(what, Media::Play | Media::Pause) {
        let start = Instant::now();
        while playing(session) != (what == Media::Play) {
            if start.elapsed() > Duration::from_secs(2) {
                return Err(if what == Media::Play { "it did not start playing" } else { "it is still playing" });
            }
            std::thread::sleep(POLL);
        }
    }
    Ok(title(session).unwrap_or_default())
}

// ---- Spotify ----

/// The song of a result's button, "Play <title> by <artist>" ("Pause ..." if it is on).
/// Playlist cards read the same but have no "More options" beside them; the player
/// bar's plain "Play" names nothing.
fn song_row(names: &[String], i: usize) -> Option<&str> {
    let song = names[i].strip_prefix("Play ").or_else(|| names[i].strip_prefix("Pause "))?;
    let more = format!("More options for {song}");
    (song.contains(" by ") && names[i + 1..].iter().take(4).any(|n| *n == more)).then_some(song)
}

/// The Spotify page shown in this window, if its address contains `part`.
fn spotify_page(screen: &platform::Screen, window: platform::Window, part: &str) -> Option<IUIAutomationElement> {
    let root = element(screen, window)?;
    find_all(screen, &root, UIA_DocumentControlTypeId).into_iter().find(|page| {
        let address = percent_decode(&address(page)).to_lowercase();
        address.contains("open.spotify.com") && address.contains(part)
    })
}

fn signed_out(screen: &platform::Screen, page: &IUIAutomationElement) -> bool {
    [UIA_ButtonControlTypeId, UIA_HyperlinkControlTypeId]
        .into_iter()
        .any(|kind| find_all(screen, page, kind).iter().any(|e| name_of(e) == "Log in"))
}

/// The result to play: one that is exactly the song and artist asked for, or else the
/// first. Copies such as "Fix You by Coldplay type of sad" often rank high.
fn best_result(names: &[String], query: &str) -> Option<usize> {
    let words = |text: &str| -> std::collections::BTreeSet<String> {
        spaced(text).split_whitespace().filter(|w| *w != "by").map(str::to_string).collect()
    };
    let wanted = words(query);
    let songs = || (0..names.len()).filter_map(|i| song_row(names, i).map(|song| (i, song)));
    let exact = |song: &str| words(song) == wanted;
    // The real artist is written with capitals; look-alikes often are not.
    let proper = |song: &str| song.rsplit(" by ").next().is_some_and(|a| a.starts_with(char::is_uppercase));
    songs()
        .find(|(_, song)| exact(song) && proper(song))
        .or_else(|| songs().find(|(_, song)| exact(song)))
        .or_else(|| songs().next())
        .map(|(i, _)| i)
}

/// Are most of the words asked for in this result?
fn fits(result: &str, query: &str) -> bool {
    let words = spaced(query);
    let words: Vec<&str> = words.split_whitespace().filter(|w| !["by", "the", "a"].contains(w)).collect();
    let hits = words.iter().filter(|w| has_words(result, w)).count();
    hits > 0 && hits * 3 >= words.len() * 2
}

/// The player bar's own button: the only "Play" between "Previous" and "Next".
fn player_button(names: &[String]) -> Option<usize> {
    let near = |i: usize, w: &str| names[i.saturating_sub(2)..(i + 3).min(names.len())].iter().any(|n| n == w);
    (0..names.len())
        .rev()
        .find(|&i| (names[i] == "Play" || names[i] == "Pause") && near(i, "Previous") && near(i, "Next"))
}

/// Show `url` in the Spotify tab there is, or else in a new one.
fn show_spotify(screen: &platform::Screen, url: &str) -> Result<(), &'static str> {
    if let Some((window, tab)) = site_tab(screen, "spotify") {
        if bring_front(window) && choose(&tab) {
            std::thread::sleep(Duration::from_millis(150));
            // Never type into anything but that browser window.
            if in_front(window) {
                platform::chord(&[VK_CONTROL.0, b'L' as u16]);
                std::thread::sleep(POLL);
                platform::type_text(url);
                platform::chord(&[VK_DELETE.0]); // drop what the address bar suggests
                platform::press("enter");
                return Ok(());
            }
        }
    }
    open_url(url).then_some(()).ok_or("the browser would not open")
}

/// Play on the Spotify website in the default browser. Returns what is playing.
pub fn play_music(
    screen: &platform::Screen,
    query: Option<&str>,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let waiting = || alive() && Instant::now() < deadline;
    let (exe, _) = default_browser().ok_or("there is no default browser")?;
    let start = Instant::now();
    let mut part = String::new();
    match query {
        // The songs-only view: the others mix in playlists that read like songs.
        // The page's own search box does not reliably notice text put in it.
        Some(q) => {
            part = format!("/search/{}/tracks", q.to_lowercase());
            show_spotify(screen, &format!("{SPOTIFY}search/{}/tracks", percent_encode(q)))?;
        }
        None => {
            go(screen, &Place::Site { name: "spotify".into(), url: SPOTIFY.into() }, alive)?;
        }
    }
    let before: Vec<String> = sessions().iter().filter(|s| playing(s)).filter_map(title).collect();
    let mut presses = 0;
    let mut steady: Option<String> = None; // the best result at the last look
    while waiting() && presses < 2 {
        std::thread::sleep(Duration::from_millis(100));
        let page = windows()
            .into_iter()
            .filter(|w| w.exe == exe && !w.minimized)
            .find_map(|w| spotify_page(screen, w.window, &part));
        let Some(page) = page else { continue };
        if signed_out(screen, &page) {
            return Err("sign in to Spotify first");
        }
        let buttons = find_all(screen, &page, UIA_ButtonControlTypeId);
        let names: Vec<String> = buttons.iter().map(name_of).collect();
        let at = match query {
            Some(q) => {
                let best =
                    best_result(&names, q).filter(|&i| fits(&names[i], q) || start.elapsed() > Duration::from_secs(5));
                // Rows shift while results come in, so press only what has stayed put.
                let now = best.map(|i| names[i].clone());
                let settled = now.is_some() && now == steady;
                steady = now;
                best.filter(|_| settled)
            }
            None => player_button(&names),
        };
        let Some(at) = at else { continue };
        let what = names[at].split_once(' ').map(|(_, rest)| rest.to_string());
        if names[at].starts_with("Pause") {
            let song = what.or_else(|| sessions().iter().find(|s| playing(s)).and_then(title));
            return Ok(song.unwrap_or_default());
        }
        let ok = choose(&buttons[at]);
        if !ok {
            continue;
        }
        presses += 1;
        let pressed = Instant::now();
        let confirm = Instant::now() + Duration::from_secs(4);
        while waiting() && Instant::now() < confirm {
            std::thread::sleep(Duration::from_millis(100));
            let songs: Vec<String> = sessions().iter().filter(|s| playing(s)).filter_map(title).collect();
            let asked = songs.iter().find(|t| what.as_ref().is_none_or(|w| w.starts_with(t.as_str())));
            if let Some(song) = asked {
                return Ok(what.unwrap_or(song.clone()));
            }
            // Something else came on (an advert, a neighbouring row): say what it is.
            if let Some(song) = songs.iter().find(|t| !before.contains(t)) {
                if pressed.elapsed() > Duration::from_secs(2) {
                    return Ok(song.clone());
                }
            }
        }
    }
    Err("Spotify did not start playing")
}

/// Playlist and album cards read "Play <name>" with no "More options" beside them,
/// which songs have; the player bar's plain "Play" names nothing.
fn cards(names: &[String]) -> Vec<usize> {
    (0..names.len())
        .filter(|&i| names[i].strip_prefix("Play ").is_some_and(|n| !n.is_empty()) && song_row(names, i).is_none())
        .collect()
}

/// Plays a playlist and says which was pressed. Only reports it once a new track is heard.
pub fn play_playlist(
    screen: &platform::Screen,
    which: &Which,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let waiting = || alive() && Instant::now() < deadline;
    let (exe, _) = default_browser().ok_or("there is no default browser")?;
    let mut part = String::new();
    match which {
        Which::Named(name) => {
            part = format!("/search/{}/playlists", name.to_lowercase());
            show_spotify(screen, &format!("{SPOTIFY}search/{}/playlists", percent_encode(name)))?;
        }
        Which::Nth(_) => {
            go(screen, &Place::Site { name: "spotify".into(), url: SPOTIFY.into() }, alive)?;
        }
    }
    let before: Vec<String> = sessions().iter().filter(|s| playing(s)).filter_map(title).collect();
    let n = match which {
        Which::Nth(n) => n.saturating_sub(1),
        Which::Named(_) => 0,
    };
    let mut steady: Option<String> = None;
    while waiting() {
        std::thread::sleep(Duration::from_millis(150));
        let page = windows()
            .into_iter()
            .filter(|w| w.exe == exe && !w.minimized)
            .find_map(|w| spotify_page(screen, w.window, &part));
        let Some(page) = page else { continue };
        if signed_out(screen, &page) {
            return Err("sign in to Spotify first");
        }
        let buttons = find_all(screen, &page, UIA_ButtonControlTypeId);
        let names: Vec<String> = buttons.iter().map(name_of).collect();
        let Some(&at) = cards(&names).get(n) else { continue };
        if steady.as_ref() != Some(&names[at]) {
            steady = Some(names[at].clone());
            continue;
        }
        if !choose(&buttons[at]) {
            continue;
        }
        let what = names[at].trim_start_matches("Play ").to_string();
        let confirm = Instant::now() + Duration::from_secs(5);
        while waiting() && Instant::now() < confirm {
            std::thread::sleep(Duration::from_millis(100));
            if sessions().iter().filter(|s| playing(s)).filter_map(title).any(|t| !before.contains(&t)) {
                return Ok(what);
            }
        }
        return Err("that playlist did not start playing");
    }
    Err("I could not find that playlist on Spotify")
}

// ---- things on a page ----

/// A control as read from a page.
#[derive(Clone, Default)]
struct Seen {
    name: String,
    address: String,
    rect: [i32; 4],
    visible: bool,
}

/// Every element of these kinds under `root`, in one walk, with its address.
fn read_all(
    screen: &platform::Screen,
    root: &IUIAutomationElement,
    kinds: &[UIA_CONTROLTYPE_ID],
) -> Vec<(IUIAutomationElement, Seen)> {
    let found = || -> windows::core::Result<Vec<(IUIAutomationElement, Seen)>> {
        unsafe {
            let uia = screen.uia();
            let is = |kind: &UIA_CONTROLTYPE_ID| uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind.0.into());
            let mut condition = is(&kinds[0])?;
            for kind in &kinds[1..] {
                condition = uia.CreateOrCondition(&condition, &is(kind)?)?;
            }
            let request = uia.CreateCacheRequest()?;
            for property in [
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_ClassNamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsKeyboardFocusablePropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_ValueValuePropertyId,
                UIA_ValueIsReadOnlyPropertyId,
            ] {
                request.AddProperty(property)?;
            }
            let items = root.FindAllBuildCache(TreeScope_Descendants, &condition, &request)?;
            let mut list = Vec::new();
            for i in 0..items.Length()? {
                let item = items.GetElement(i)?;
                let r = item.CachedBoundingRectangle().unwrap_or_default();
                let address = item
                    .GetCachedPropertyValue(UIA_ValueValuePropertyId)
                    .ok()
                    .and_then(|v| BSTR::try_from(&v).ok())
                    .map(|a| a.to_string())
                    .unwrap_or_default();
                let visible =
                    r.right > r.left && r.bottom > r.top && !item.CachedIsOffscreen().is_ok_and(|o| o.as_bool());
                let seen = Seen { name: name_of(&item), address, rect: [r.left, r.top, r.right, r.bottom], visible };
                list.push((item, seen));
            }
            Ok(list)
        }
    };
    found().unwrap_or_default()
}

fn flag(element: &IUIAutomationElement, property: UIA_PROPERTY_ID) -> bool {
    unsafe { element.GetCachedPropertyValue(property) }.ok().and_then(|v| bool::try_from(&v).ok()).unwrap_or(false)
}

/// The web page shown in the window: the biggest document on screen, a web one first.
fn page_of(screen: &platform::Screen, window: platform::Window) -> Option<(IUIAutomationElement, Seen)> {
    let root = element(screen, window)?;
    read_all(screen, &root, &[UIA_DocumentControlTypeId]).into_iter().filter(|(_, s)| s.visible).max_by_key(|(_, s)| {
        let [left, top, right, bottom] = s.rect;
        (web_address(&s.address), (right - left) as i64 * (bottom - top) as i64)
    })
}

/// Rows from the top, each from the left. Returns positions in `rects`.
fn reading_order(rects: &[[i32; 4]]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by_key(|&i| rects[i][1]);
    let mut start = 0;
    for at in 1..=order.len() {
        if at == order.len() || rects[order[at]][1] > rects[order[start]][1] + 30 {
            order[start..at].sort_by_key(|&i| rects[i][0]);
            start = at;
        }
    }
    order
}

/// Which video a link leads to, if it leads to one.
fn video_id(address: &str) -> Option<&str> {
    if address.contains("googleadservices") || address.contains("pagead") {
        return None;
    }
    let after = |mark: &str, ends: &[char]| {
        let id = address.split_once(mark)?.1.split(ends).next()?;
        (!id.is_empty()).then_some(id)
    };
    after("/watch?v=", &['&', '#'])
        .or_else(|| after("/shorts/", &['?', '&', '#', '/']))
        .or_else(|| after("vimeo.com/", &['?', '#']).filter(|id| id.starts_with(|c: char| c.is_ascii_digit())))
}

/// "12:34" and the like are not a title.
fn title_words(name: &str) -> usize {
    name.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)).count()
}

/// The videos on a page as (which link to press, its title): those on screen first.
fn videos(links: &[Seen], page: &str) -> Vec<(usize, String)> {
    let here = video_id(page);
    // Thumbnail and title are separate links to one video.
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, link) in links.iter().enumerate() {
        let Some(id) = video_id(&link.address).filter(|&id| Some(id) != here) else { continue };
        match groups.iter_mut().find(|g| g.0 == id) {
            Some(group) => group.1.push(i),
            None => groups.push((id, vec![i])),
        }
    }
    let mut shown = Vec::new();
    let mut hidden = Vec::new();
    for (_, members) in groups {
        let titled = members.iter().copied().filter(|&i| title_words(&links[i].name) > 0);
        let Some(title) = titled.max_by_key(|&i| title_words(&links[i].name)) else { continue };
        let seen: Vec<[i32; 4]> = members.iter().filter(|&&i| links[i].visible).map(|&i| links[i].rect).collect();
        let entry = (title, links[title].name.clone());
        match seen.iter().map(|r| r[1]).min() {
            Some(top) => {
                let left = seen.iter().map(|r| r[0]).min().unwrap_or_default();
                shown.push(([left, top, left, top], entry));
            }
            None => hidden.push(entry),
        }
    }
    let order = reading_order(&shown.iter().map(|s| s.0).collect::<Vec<_>>());
    order.into_iter().map(|i| shown[i].1.clone()).chain(hidden).collect()
}

fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host)
}

fn search_page(address: &str) -> bool {
    let h = host(address);
    let engine = ["google.", "bing.com", "duckduckgo.com", "search.yahoo.", "search.brave.com", "ecosia.org"]
        .iter()
        .any(|e| h.starts_with(e) || h == *e);
    engine && (address.contains("/search") || address.contains("?q="))
}

/// Results of a search page, or else the headline links on screen.
fn page_links(links: &[Seen], page: &str, top: i32) -> Vec<(usize, String)> {
    let search = search_page(page);
    let mut used: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    for (i, link) in links.iter().enumerate() {
        let address = link.address.split('#').next().unwrap_or_default();
        if !web_address(address) || link.name.trim().is_empty() || used.contains(&address) {
            continue;
        }
        let wanted = if search {
            let to = host(address);
            // Bing sends its results through an address of its own.
            (to != host(page) || address.contains("/ck/a"))
                && !["accounts.google.", "support.google.", "policies.google.", "maps.google.", "go.microsoft."]
                    .iter()
                    .any(|o| to.starts_with(o))
                && !address.contains("googleadservices")
                && !address.contains("pagead")
        } else {
            // The top strip is the site's own menu.
            link.visible && link.rect[1] >= top && title_words(&link.name) >= 2
        };
        if wanted {
            used.push(address);
            found.push((i, link.name.clone()));
        }
    }
    found
}

/// Conversations: the rows of the leftmost list of the page, from the top.
fn chats(rows: &[Seen], page: [i32; 4]) -> Vec<(usize, String)> {
    let middle = (page[0] + page[2]) / 2;
    let row = |r: &Seen| {
        let [left, top, right, bottom] = r.rect;
        r.visible
            && !r.name.trim().is_empty()
            && bottom - top > 40
            && bottom - top < 200
            && right - left > 150
            && left < middle
    };
    let fit: Vec<usize> = (0..rows.len()).filter(|&i| row(&rows[i])).collect();
    let near = |i: usize, left: i32| (rows[i].rect[0] - left).abs() <= 30;
    let lefts = fit.iter().map(|&i| rows[i].rect[0]);
    // One thing alone at the left is not a list.
    let Some(left) = lefts.filter(|&l| fit.iter().filter(|&&i| near(i, l)).count() >= 2).min() else {
        return Vec::new();
    };
    let mut column: Vec<usize> = fit.iter().copied().filter(|&i| near(i, left)).collect();
    column.sort_by_key(|&i| rows[i].rect[1]);
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut below = i32::MIN;
    for i in column {
        let [_, top, _, bottom] = rows[i].rect;
        // A row holds rows of its own (cell, link): count it once.
        if (top + bottom) / 2 >= below {
            found.push((i, rows[i].name.clone()));
            below = bottom;
        }
    }
    found
}

/// Chooses among what was seen: positions, each with the name to call it by.
type Choose<'a> = &'a dyn Fn(&[Seen]) -> Vec<(usize, String)>;

/// What there is of one kind, in the order a person counts them.
fn look(screen: &platform::Screen, window: platform::Window, kind: Kind) -> Vec<(IUIAutomationElement, String)> {
    let pick = |list: Vec<(IUIAutomationElement, Seen)>, choose: Choose| {
        let (elements, seen): (Vec<_>, Vec<_>) = list.into_iter().unzip();
        choose(&seen).into_iter().map(|(i, name)| (elements[i].clone(), name)).collect::<Vec<_>>()
    };
    if kind == Kind::Song {
        if let Some(page) = spotify_page(screen, window, "") {
            let buttons = find_all(screen, &page, UIA_ButtonControlTypeId);
            let names: Vec<String> = buttons.iter().map(name_of).collect();
            return (0..names.len())
                .filter_map(|i| song_row(&names, i).map(|song| (buttons[i].clone(), song.to_string())))
                .collect();
        }
    }
    let Some((page, at)) = page_of(screen, window) else { return Vec::new() };
    match kind {
        Kind::Video | Kind::Song => {
            pick(read_all(screen, &page, &[UIA_HyperlinkControlTypeId]), &|l| videos(l, &at.address))
        }
        Kind::Link => {
            let main = unsafe {
                screen
                    .uia()
                    .CreatePropertyCondition(UIA_LandmarkTypePropertyId, &UIA_MainLandmarkTypeId.0.into())
                    .and_then(|c| page.FindFirst(TreeScope_Descendants, &c))
                    .ok()
            };
            let (root, top) = match main.filter(|_| !search_page(&at.address)) {
                Some(main) => (main, i32::MIN),
                None => (page, at.rect[1] + 80),
            };
            pick(read_all(screen, &root, &[UIA_HyperlinkControlTypeId]), &|l| page_links(l, &at.address, top))
        }
        Kind::Chat => {
            let kinds = [
                UIA_ListItemControlTypeId,
                UIA_TreeItemControlTypeId,
                UIA_DataItemControlTypeId,
                UIA_HyperlinkControlTypeId,
            ];
            pick(read_all(screen, &page, &kinds), &|r| chats(r, at.rect))
        }
    }
}

/// Goes to an element and clicks it, as a person does. The app's own pattern is the
/// way round when the pointer cannot get there.
fn press(
    screen: &platform::Screen,
    window: platform::Window,
    element: &IUIAutomationElement,
    alive: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    if !bring_front(window) {
        return Err("that window would not come forward");
    }
    let _through = platform::PassThrough::pill();
    match drive::click(screen, window, Some(element), [0; 4], false, alive) {
        Err(why) if why != drive::TAKEN && why != drive::STOPPED => {
            let invoked = unsafe {
                element
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .is_ok_and(|p| p.Invoke().is_ok())
            };
            (invoked || choose(element)).then_some(()).ok_or(why)
        }
        done => done,
    }
}

/// Plays the result on screen that says most of what was asked for, the first of equals.
pub fn open_video(
    screen: &platform::Screen,
    window: platform::Window,
    wanted: &str,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    // A results page from cold, on a slow line, takes a while.
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut steady: Option<String> = None;
    while alive() && Instant::now() < deadline {
        let mut list = look(screen, window, Kind::Video);
        let names: Vec<String> = list.iter().take(6).map(|(_, name)| name.clone()).collect();
        let now = closest(&names, wanted).map(|at| (at, names[at].clone()));
        // The page may still be loading: the same answer twice.
        if let Some((at, name)) = &now {
            if steady.as_ref() == Some(name) {
                let (element, name) = list.swap_remove(*at);
                press(screen, window, &element, alive)?;
                return Ok(name);
            }
        }
        steady = now.map(|n| n.1);
        std::thread::sleep(Duration::from_millis(150));
    }
    Err("I found nothing to play")
}

/// The name with the most of the wanted words in it, the first of equals.
fn closest(names: &[String], wanted: &str) -> Option<usize> {
    let score =
        |name: &String| wanted.to_lowercase().split_whitespace().filter(|w| has_words(&name.to_lowercase(), w)).count();
    (0..names.len()).max_by_key(|&i| (score(&names[i]), std::cmp::Reverse(i)))
}

/// Press the nth video, link, chat or song of the page, 1 being the first. Returns its name.
pub fn open_item(
    screen: &platform::Screen,
    window: platform::Window,
    kind: Kind,
    n: usize,
    alive: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut steady: Option<String> = None;
    while alive() && Instant::now() < deadline {
        let mut list = look(screen, window, kind);
        let at = n.saturating_sub(1);
        let now = list.get(at).map(|(_, name)| name.clone());
        // The page may still be loading: the same answer twice.
        if now.is_some() && now == steady && alive() {
            let (element, name) = list.swap_remove(at);
            press(screen, window, &element, alive)?;
            return Ok(name);
        }
        steady = now;
        std::thread::sleep(Duration::from_millis(150));
    }
    Err("I do not see that many on this page")
}

// ---- writing a message ----

/// Which of these text boxes is for writing to someone: (name, rect).
fn pick_box(boxes: &[(String, [i32; 4])]) -> Option<usize> {
    let named = |name: &str, words: &[&str]| words.iter().any(|w| has_words(name, w));
    (0..boxes.len())
        .filter(|&i| {
            let (name, r) = &boxes[i];
            r[3] - r[1] < 400 && !named(name, &["search", "find", "address", "url"])
        })
        .max_by_key(|&i| {
            let (name, r) = &boxes[i];
            let asks =
                named(name, &["message", "type a message", "reply", "write", "ask", "chat", "comment", "prompt"]);
            (asks, r[3])
        })
}

/// The box to write in for the open chat or assistant.
pub fn message_box(screen: &platform::Screen, window: platform::Window) -> Option<IUIAutomationElement> {
    let root = element(screen, window)?;
    let mut elements = Vec::new();
    let mut boxes = Vec::new();
    let kinds = [UIA_EditControlTypeId, UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId];
    for (e, seen) in read_all(screen, &root, &kinds) {
        let value = flag(&e, UIA_IsValuePatternAvailablePropertyId);
        let read_only = value && flag(&e, UIA_ValueIsReadOnlyPropertyId);
        let class = unsafe { e.CachedClassName() }.map(|c| c.to_string()).unwrap_or_default();
        // A page is a document too, and a drop-down list is a combo box.
        let edit = unsafe { e.CachedControlType() }.is_ok_and(|k| k == UIA_EditControlTypeId);
        let writable = edit || (value && flag(&e, UIA_IsKeyboardFocusablePropertyId));
        if seen.visible && writable && !read_only && !class.contains("Omnibox") {
            elements.push(e);
            boxes.push((seen.name, seen.rect));
        }
    }
    pick_box(&boxes).map(|i| elements.swap_remove(i))
}

/// Where the message box is on screen.
pub fn message_rect(screen: &platform::Screen, window: platform::Window) -> Option<[i32; 4]> {
    let r = unsafe { message_box(screen, window)?.CurrentBoundingRectangle() }.ok()?;
    Some([r.left, r.top, r.right, r.bottom])
}

/// Does this box have the keyboard?
fn focused(screen: &platform::Screen, wanted: &IUIAutomationElement) -> bool {
    unsafe {
        let Ok(now) = screen.uia().GetFocusedElement() else { return false };
        if screen.uia().CompareElements(&now, wanted).is_ok_and(|same| same.as_bool()) {
            return true;
        }
        let what = |e: &IUIAutomationElement| {
            let r = e.CurrentBoundingRectangle().ok()?;
            Some((e.CurrentName().ok()?.to_string(), [r.left, r.top, r.right, r.bottom]))
        };
        what(&now).is_some_and(|w| Some(w) == what(wanted))
    }
}

fn focus_within(screen: &platform::Screen, wanted: &IUIAutomationElement) -> bool {
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        if focused(screen, wanted) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Give the message box the keyboard, and make sure it has it.
pub fn focus_message_box(screen: &platform::Screen, window: platform::Window) -> Result<(), &'static str> {
    if !bring_front(window) {
        return Err("that window would not come forward");
    }
    let target = message_box(screen, window).ok_or("I do not see a message box")?;
    let set = unsafe { target.SetFocus() }.is_ok();
    if set && focus_within(screen, &target) {
        return Ok(());
    }
    if press(screen, window, &target, &|| true).is_ok() && focus_within(screen, &target) {
        return Ok(());
    }
    Err("I could not get into the message box")
}

/// The words in a box, or nothing if it only shows its placeholder.
fn written(text: &str, hints: &[String]) -> String {
    // Empty editors often hold a line break or an invisible character.
    let plain = |t: &str| {
        t.trim_matches(|c: char| c.is_whitespace() || c == '\u{200b}' || c == '\u{feff}' || c == '.' || c == '\u{2026}')
            .to_lowercase()
    };
    let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\u{200b}' || c == '\u{feff}');
    let hint = hints.iter().any(|h| !h.trim().is_empty() && plain(h) == plain(trimmed));
    if hint {
        String::new()
    } else {
        trimmed.to_string()
    }
}

/// What is in a box; None if it cannot be read any more.
fn content(element: &IUIAutomationElement) -> Option<String> {
    let (text, hints) = unsafe {
        let text = match element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            Ok(value) => value.CurrentValue().ok()?.to_string(),
            Err(_) => element
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .and_then(|t| t.DocumentRange()?.GetText(-1))
                .ok()?
                .to_string(),
        };
        // A placeholder is also the box's name or its hint.
        let hints = [element.CurrentName(), element.CurrentHelpText()];
        (text, hints.into_iter().flatten().map(|h| h.to_string()).collect::<Vec<_>>())
    };
    Some(written(&text, &hints))
}

pub fn message_text(screen: &platform::Screen, window: platform::Window) -> String {
    message_box(screen, window).and_then(|b| content(&b)).unwrap_or_default()
}

/// Send what is in the message box, and see that it left.
pub fn send_message(screen: &platform::Screen, window: platform::Window) -> Result<(), &'static str> {
    if message_text(screen, window).is_empty() {
        return Err("there is nothing to send");
    }
    focus_message_box(screen, window)?;
    let target = message_box(screen, window).ok_or("I do not see a message box")?;
    if !in_front(window) || !focused(screen, &target) {
        return Err("I could not get into the message box");
    }
    let emptied = || {
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
            // Some pages make a new box after sending.
            let now = content(&target).or_else(|| message_box(screen, window).and_then(|b| content(&b)));
            if now.is_some_and(|t| t.is_empty()) {
                return true;
            }
        }
        false
    };
    platform::press("enter");
    if emptied() {
        return Ok(());
    }
    let near = unsafe { target.CurrentBoundingRectangle() }.map_err(|_| "it did not send")?;
    let button = element(screen, window).and_then(|root| {
        read_all(screen, &root, &[UIA_ButtonControlTypeId]).into_iter().find(|(_, s)| {
            let middle = (s.rect[1] + s.rect[3]) / 2;
            let name = s.name.to_lowercase();
            s.visible
                && (name == "send" || name.starts_with("send message"))
                && middle > near.top - 100
                && middle < near.bottom + 100
        })
    });
    let pressed = button.is_some_and(|(b, _)| choose(&b));
    (pressed && emptied()).then_some(()).ok_or("it did not send")
}

/// Covering its whole screen with no title bar: F11 or a video full screen.
pub fn is_fullscreen(window: platform::Window) -> bool {
    let [left, top, right, bottom] = platform::window_rect(window);
    let mut monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (found, style) = unsafe {
        let screen = MonitorFromWindow(hwnd(window), MONITOR_DEFAULTTONEAREST);
        (GetMonitorInfoW(screen, &mut monitor).as_bool(), GetWindowLongPtrW(hwnd(window), GWL_STYLE))
    };
    let m = monitor.rcMonitor;
    let covers = left <= m.left && top <= m.top && right >= m.right && bottom >= m.bottom;
    let caption = style & WS_CAPTION.0 as isize == WS_CAPTION.0 as isize;
    found && covers && !caption && !["Progman", "WorkerW"].contains(&class(window).as_str())
}

// ---- finding by words ----

/// Words of a request that say what to do, not which one.
const COMMON: &str = "a an and the this that these those it its my me i you your to of in on at by for from with about is \
are be can could would will please hey ok okay check open show see read look find click press tap select choose go back \
play watch start message messages msg chat chats conversation video videos song link result page tab button window \
item one thing post email mail notification first second third fourth fifth last next previous latest new recent top \
bottom sent send what who how there here up down";

/// The label a request means, by its rarest telling words. None if nothing fits.
pub fn best_match(names: &[String], words: &str) -> Option<usize> {
    let common = |w: &str| COMMON.split_whitespace().any(|c| c == w);
    let said = spaced(words);
    let wanted: Vec<&str> = said.split_whitespace().filter(|w| !common(w)).collect();
    let capital: Vec<String> = words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.starts_with(char::is_uppercase))
        .map(str::to_lowercase)
        .filter(|w| !common(w))
        .collect();
    let labels: Vec<String> = names.iter().map(|n| spaced(n)).collect();
    let has = |label: &str, word: &str| label.contains(&format!(" {word} "));
    let rarity = |word: &str| 1.0 / labels.iter().filter(|l| has(l, word)).count().max(1) as f64;
    let score = |i: usize| -> f64 { wanted.iter().filter(|w| has(&labels[i], w)).map(|w| rarity(w)).sum() };
    (0..names.len())
        .filter(|&i| {
            !wanted.is_empty()
                && (wanted.iter().all(|w| has(&labels[i], w)) || capital.iter().any(|w| has(&labels[i], w)))
        })
        .min_by(|&a, &b| score(b).total_cmp(&score(a)).then(labels[a].len().cmp(&labels[b].len())))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_video_button_is_not_the_tabs() {
        let names: Vec<String> = ["Unmute tab", "Unmute (m)", "Mute notifications"].map(String::from).to_vec();
        assert_eq!(super::sound_button(&names, "unmute", false), Some(1));
        assert_eq!(super::sound_button(&names, "unmute", true), Some(0));
        assert_eq!(super::sound_button(&names[..1], "unmute", false), None);
    }

    #[test]
    fn playlist_cards_are_not_songs() {
        let names: Vec<String> = [
            "Play",
            "Play Chill Mix",
            "Play Yellow by Coldplay",
            "More options for Yellow by Coldplay",
            "Play Daily Drive",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(super::cards(&names), [1, 4]);
    }

    use super::*;

    #[test]
    fn addresses_are_encoded() {
        assert_eq!(percent_encode("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
        assert_eq!(percent_decode("a%20b%26%C3%A9%"), "a b&é%");
        assert!(web_address("https://a.com"));
        assert!(!web_address("file:///c:/x") && !web_address("--flag"));
    }

    #[test]
    fn names_match_whole_words() {
        assert!(has_words("Untitled - Notepad", "notepad"));
        assert!(!has_words("Unicode table", "code"));
        assert_eq!(aliases("command prompt").unwrap()[1], "cmd.exe");
        assert!(tab_matches("spotify", "Spotify – Search"));
        assert!(!tab_matches("spotify", "spotify - Google Search"));
        assert!(!tab_matches("google", "Report - Google Docs"));
        assert!(tab_matches("google", "cats - Google Search"));
        assert!(!tab_matches("x", "3 x 4 table"));
        assert_eq!(program_of(r#""C:\a b\msedge.exe" -- "%1""#), Some(r"C:\a b\msedge.exe"));
        assert_eq!(program_of(r"C:\a\b.EXE %1"), Some(r"C:\a\b.EXE"));
    }

    #[test]
    fn private_windows_are_told_by_the_browsers_own_mark() {
        assert!(says_private("msedge.exe", "New InPrivate tab - [InPrivate] - Microsoft Edge Beta"));
        assert!(says_private("msedge.exe", "YouTube and 1 more page - [InPrivate] - Microsoft Edge"));
        assert!(says_private("chrome.exe", "New Incognito Tab - Google Chrome"));
        assert!(!says_private("msedge.exe", "What is InPrivate browsing? - Profile 1 - Microsoft Edge"));
        assert!(!says_private("chrome.exe", "How to open an Incognito Tab - Google Chrome"));
        assert!(!says_private("code.exe", "a - [InPrivate] - b"));
    }

    #[test]
    fn apps_are_found_by_name_or_sound() {
        let names = ["claude", "calculator", "snipping tool", "slack", "code"];
        assert_eq!(best_sound(&names, "cloud"), Some(0));
        assert_eq!(best_sound(&names, "clawed"), Some(0));
        for other in ["clock", "close", "file", "help", "mail", "cat", "colander"] {
            assert_eq!(best_sound(&names, other), None, "{other}");
        }
        assert_eq!(best_sound(&["claude", "clouds", "cloud"], "clawed"), None, "two fit: neither");
        assert!(names_listed("claude", "claude") && names_listed("nvidia control panel", "control panel"));
        assert!(!names_listed("get help", "help") && !names_listed("windows tools", "tools"));
        assert_eq!(unspelled("claude c-l-a-u-d"), "claude");
        assert_eq!(unspelled("c-l-a-u-d-e"), "claude");
        assert_eq!(unspelled("wi-fi settings"), "wi-fi settings");
    }

    /// Opens a private window and a site in it, then closes that window only. Leaves the
    /// mouse and keyboard alone; does nothing if a private window is already open.
    #[test]
    #[ignore]
    fn live_private_stays_private() {
        let screen = platform::Screen::new().unwrap();
        if windows().iter().any(is_private) {
            println!("skipped: a private window is open already");
            return;
        }
        println!("{:?}", open_private(&|| true));
        let opened = browsing_privately().expect("the private window is the one in use").window;
        let went = open_named(&screen, "youtube", &|| true);
        std::thread::sleep(Duration::from_secs(3));
        let title = platform::title_of(opened);
        let again = open_private(&|| true);
        let one = windows().into_iter().filter(is_private).map(|w| w.window).collect::<Vec<_>>();
        for window in &one {
            unsafe { PostMessageW(Some(hwnd(*window)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        }
        println!(
            "went to {went:?}, opened {opened}, now titled {title:?}; asked again: {again:?}, {} private",
            one.len()
        );
        assert_eq!(went.unwrap().0, opened);
        assert!(title.contains("YouTube") && title.contains("[InPrivate]"));
    }

    /// Shows a folder of its own in File Explorer, opens a folder in it with a double click
    /// and closes it. Moves the mouse.
    #[test]
    #[ignore]
    fn live_folder_window() {
        platform::dpi_aware();
        let screen = platform::Screen::new().unwrap();
        let top = std::env::temp_dir().join(format!("theatr-folder-{}", std::process::id()));
        for name in ["Galileo", "Kepler"] {
            std::fs::create_dir_all(top.join(name)).unwrap();
        }
        let title = top.file_name().unwrap().to_string_lossy().into_owned();
        assert!(app_win::open(&top));
        let start = Instant::now();
        let window = loop {
            std::thread::sleep(Duration::from_millis(300));
            if let Some(w) = windows().into_iter().find(|w| w.title.starts_with(&title)) {
                break w.window;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
        };
        std::thread::sleep(Duration::from_secs(1));
        let tree = screen.tree(window).unwrap();
        let found = match tree.find("open the galileo folder") {
            Some(crate::tree::Found::One(at)) => Some(tree.control(at)),
            _ => None,
        };
        let none = selected(&screen, window).map(|(_, name)| name);
        let item = element(&screen, window)
            .map(|root| find_all(&screen, &root, UIA_ListItemControlTypeId))
            .and_then(|all| all.into_iter().find(|e| name_of(e) == "Galileo"));
        let chose = item.as_ref().is_some_and(choose);
        std::thread::sleep(Duration::from_millis(300));
        let one = selected(&screen, window).map(|(_, name)| name);
        let folder = is_folder_window(window);
        let shown = folder_shown(window);
        bring_front(window);
        let _ = unsafe { SetWindowPos(hwnd(window), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };
        std::thread::sleep(Duration::from_millis(300));
        let view = in_view(window);
        // With the agent's pointer on show: it must not be in the way of the click.
        let _cursor = crate::cursor::Cursor::start();
        std::thread::sleep(Duration::from_millis(200));
        platform::watch_hands();
        let pressed = item.as_ref().map(|e| drive::click(&screen, window, Some(e), [0; 4], true, &|| true));
        let entered = opened(window, &view, &|| true) && platform::title_of(window).starts_with("Galileo");
        println!("double click {pressed:?}; entered {entered}");
        let inside = folder_shown(window);
        println!("shows {shown:?}, then {inside:?}");
        let _ = std::fs::write(top.join("Galileo").join("Notes.txt"), "words");
        std::thread::sleep(Duration::from_millis(1200));
        let picked = select_item(&screen, window, "notes");
        println!("in front {}", in_front(window));
        let focus = unsafe { screen.uia().GetFocusedElement() }.map(|e| unsafe {
            (e.CurrentName().unwrap_or_default().to_string(), e.CurrentClassName().unwrap_or_default().to_string())
        });
        println!("keyboard at {focus:?}");
        let copied = copy(window, false);
        platform::chord(&[VK_CONTROL.0, b'V' as u16]);
        let count = || std::fs::read_dir(top.join("Galileo")).unwrap().count();
        let start = Instant::now();
        while count() < 2 && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let files = count();
        println!("picked {picked:?}, copied {copied:?}, files after pasting {files}");
        unsafe { PostMessageW(Some(hwnd(window)), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        std::thread::sleep(Duration::from_millis(700));
        let _ = std::fs::remove_dir_all(&top);
        println!("folder window {folder}; found {found:?}; before {none:?}; chose {chose}; after {one:?}");
        assert!(folder && found.is_some_and(|c| c.kind == "listitem" && c.name == "Galileo"));
        assert_eq!(one, Ok("Galileo".to_string()));
        assert!(entered);
        assert_eq!((shown.is_some(), inside.is_some_and(|p| p.ends_with("Galileo"))), (true, true));
        assert_eq!((picked, copied, files), (Ok("Notes.txt".to_string()), Ok(()), 2));
    }

    /// Counts what could be learned from the windows that are open. Touches nothing.
    #[test]
    #[ignore]
    fn live_learnable() {
        let screen = platform::Screen::new().unwrap();
        for w in windows().iter().filter(|w| !w.minimized) {
            let start = Instant::now();
            let Ok(tree) = screen.tree(w.window) else { continue };
            let ms = start.elapsed().as_millis();
            let (menus, links) = (tree.menu_bar().len(), tree.site_links().len());
            println!("{}: {menus} menus, {links} site links, page {}, {ms} ms", w.exe, tree.address().is_some());
        }
    }

    /// Reads the menus of a program opened here, uses one that was learned, and closes it.
    #[test]
    #[ignore]
    fn live_menus() {
        platform::dpi_aware();
        let screen = platform::Screen::new().unwrap();
        assert!(!windows().iter().any(|w| w.exe == "msinfo32.exe"), "already open: the person's");
        let mut child = std::process::Command::new("msinfo32.exe").spawn().unwrap();
        let start = Instant::now();
        let window = loop {
            if let Some(w) = windows().into_iter().find(|w| w.exe == "msinfo32.exe") {
                break w.window;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "did not open");
            std::thread::sleep(Duration::from_millis(100));
        };
        ready(&screen, window, &|| true);
        let front = bring_front(window);
        let start = Instant::now();
        let menus = read_menus(&screen, window, &|| true);
        println!("front {front}, {} ms: {menus:?}", start.elapsed().as_millis());
        crate::shortcuts::learn_menus("msinfo32.exe", &menus, false);
        let known = crate::shortcuts::known("msinfo32.exe");
        println!("learned {known:?}");
        let left = screen.tree(window).unwrap().commands_since(&Tree::default()).len();
        let by_menu = known.iter().find(|l| l.way == crate::shortcuts::Way::Menu && l.name.starts_with("About"));
        let used = by_menu.map(|l| use_menu(&screen, window, l.written, l.name, &|| true));
        std::thread::sleep(Duration::from_millis(500));
        let dialog = screen.tree(window).is_ok_and(|t| t.has_dialog());
        println!("open after {left}; used {used:?}; dialog {dialog}");
        let _ = child.kill();
        let _ = child.wait();
        assert!(!known.is_empty() && used == Some(Ok(())));
    }

    #[test]
    fn the_videos_own_button() {
        let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(video_button(&names(&["Home", "Pause (k)", "Mute (m)"]), "pause"), Some(1));
        assert_eq!(video_button(&names(&["Pause keyboard shortcut k"]), "pause"), Some(0));
        assert_eq!(video_button(&names(&["Play", "Play all", "Play (k)"]), "play"), Some(2));
        assert_eq!(video_button(&names(&["Pause for thought", "Play"]), "pause"), None);
    }

    /// Plays a video, silent, in a browser of its own, pauses it, plays it and closes it.
    #[test]
    #[ignore]
    fn live_video_pauses() {
        platform::dpi_aware();
        let (_, browser) = default_browser().unwrap();
        let profile = std::env::temp_dir().join(format!("theatr-browser-{}", std::process::id()));
        let before: Vec<_> = windows().iter().map(|w| w.window).collect();
        let mut child = std::process::Command::new(browser)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args([
                "--mute-audio",
                "--guest",
                "--no-first-run",
                "--autoplay-policy=no-user-gesture-required",
                "--new-window",
            ])
            .arg("https://www.youtube.com/watch?v=aqz-KE-bpKQ")
            .arg("data:text/html,<title>Zebra Crossing Plans</title>")
            .arg("data:text/html,<title>Heron Notes</title>")
            .spawn()
            .unwrap();
        let screen = platform::Screen::new().unwrap();
        let start = Instant::now();
        let mut done = Vec::new();
        let mut seen = Vec::new();
        let mut closed = None;
        let mut steady = 0;
        while done.is_empty() && start.elapsed() < Duration::from_secs(40) {
            std::thread::sleep(Duration::from_secs(1));
            let own = windows().into_iter().find(|w| !before.contains(&w.window) && w.title.contains("YouTube"));
            let Some(own) = own else { continue };
            // A page that is wholly covered is not drawn, nor described.
            if !in_front(own.window) {
                bring_front(own.window);
                let how = SWP_NOMOVE | SWP_NOSIZE;
                let _ = unsafe { SetWindowPos(hwnd(own.window), Some(HWND_TOPMOST), 0, 0, 0, 0, how) };
                continue;
            }
            // A new browser loads the page twice: wait until the video has played for a while.
            steady = if sessions().iter().any(playing) { steady + 1 } else { 0 };
            if steady < 7 {
                continue;
            }
            let controls = screen.controls(own.window, 600).unwrap_or_default();
            seen = controls.into_iter().map(|c| c.name).collect();
            if let Some(paused) = page_player(&screen, own.window, false, &|| true) {
                done.push(paused);
                std::thread::sleep(Duration::from_secs(1));
                done.push(page_player(&screen, own.window, true, &|| true).unwrap_or(Err("no play button")));
                let count = tabs(&screen, own.window).len();
                std::thread::sleep(Duration::from_millis(300));
                let last = tab_at(&screen, own.window, -1, true, &|| true);
                std::thread::sleep(Duration::from_millis(300));
                // Near enough to its name, as people say it.
                let near = close_site(&screen, "zebra portal", &|| true);
                closed = Some((last, near, count, tabs(&screen, own.window).len()));
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        std::thread::sleep(Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&profile);
        if done.is_empty() {
            println!("on the page: {seen:?}");
        }
        println!("paused, played: {done:?}; closed the named tab: {closed:?}");
        assert_eq!(done, [Ok(()), Ok(())]);
        let gone = |name: &str| Ok(name.to_string());
        assert_eq!(closed, Some((gone("Closed Heron Notes"), gone("Zebra Crossing Plans"), 3, 1)));
    }

    #[test]
    fn a_tab_is_picked_with_care() {
        let titles: Vec<String> = ["Garden Workbench", "Inbox", "River Maps", "River Tours"].map(String::from).into();
        assert_eq!(nearly_tab(&titles, "garden portal"), Ok(0));
        assert_eq!(nearly_tab(&titles, "lake portal"), Err(NO_TAB));
        assert!(nearly_tab(&titles, "river pictures").is_err_and(|e| e != NO_TAB));
        assert_eq!([tab_index(1, 4), tab_index(-1, 4), tab_index(-2, 4)], [Some(0), Some(3), Some(2)]);
        assert_eq!([tab_index(5, 4), tab_index(-5, 4), tab_index(0, 4)], [None; 3]);
        assert!(is_song("Some Song • Some Artist") && !is_song("Some Trailer - YouTube"));
    }

    /// Goes to parts of an app that is open: THEATR_PARTS="vs code:extensions,vs code:settings".
    #[test]
    #[ignore]
    fn live_parts() {
        let Ok(parts) = std::env::var("THEATR_PARTS") else { return };
        platform::dpi_aware();
        let screen = platform::Screen::new().unwrap();
        for part in parts.split(',') {
            let (app, what) = part.split_once(':').unwrap();
            let window = find_app(app).expect("open").window;
            let how = crate::know::how(&app_win::exe_name(window).unwrap(), what).expect("known");
            let done = use_feature(&screen, window, how, &|| true);
            println!("part {part}: {done:?}, now \"{}\"", platform::title_of(window));
            assert_eq!(done, Ok(true));
        }
    }

    /// Puts two real apps side by side and leaves them so: THEATR_SPLIT="notepad,file explorer".
    #[test]
    #[ignore]
    fn live_split_apps() {
        let Ok(names) = std::env::var("THEATR_SPLIT") else { return };
        platform::dpi_aware();
        let screen = platform::Screen::new().unwrap();
        let names: Vec<String> = names.split(',').map(String::from).collect();
        let done = split(&screen, &names, None, &|| true);
        let at = names.iter().map(|n| find_app(n).and_then(|w| seen_rect(w.window)));
        println!("split {done:?}: {:?}", at.collect::<Vec<_>>());
        assert!(done.is_ok());
    }

    /// Puts two folder windows of its own side by side and closes them.
    #[test]
    #[ignore]
    fn live_split() {
        platform::dpi_aware();
        let _screen = platform::Screen::new().unwrap();
        let top = std::env::temp_dir().join(format!("theatr-split-{}", std::process::id()));
        let mut own = Vec::new();
        for name in ["Halley", "Encke"] {
            std::fs::create_dir_all(top.join(name)).unwrap();
            assert!(app_win::open(top.join(name)));
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(8) {
                std::thread::sleep(Duration::from_millis(300));
                if let Some(w) = windows().into_iter().find(|w| w.title.starts_with(name)) {
                    own.push(w.window);
                    break;
                }
            }
        }
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd(own[0]), MONITOR_DEFAULTTONEAREST), &mut info) };
        act(Verb::Maximize, own[0]);
        std::thread::sleep(Duration::from_millis(500));
        let done: Vec<_> = own.iter().zip([true, false]).map(|(w, left)| halve(*w, left, info.rcWork)).collect();
        let seen: Vec<_> =
            own.iter().filter_map(|w| seen_rect(*w)).map(|r| [r.left, r.top, r.right, r.bottom]).collect();
        for w in &own {
            act(Verb::Close, *w);
        }
        std::thread::sleep(Duration::from_millis(700));
        let _ = std::fs::remove_dir_all(&top);
        println!("screen {:?}; done {done:?}; at {seen:?}", info.rcWork);
        assert_eq!(done, [Ok(()), Ok(())]);
    }

    /// Turns the brightness down by ten and back to where it was.
    #[test]
    #[ignore]
    fn live_brightness() {
        let _screen = platform::Screen::new().unwrap();
        let was = brightness(&Volume::Up(0)).unwrap();
        let lower = brightness(&Volume::Down(10));
        let back = brightness(&Volume::Set(was));
        println!("was {was}, lower {lower:?}, back {back:?}");
        assert!(lower.is_ok_and(|l| l < was) && back == Ok(was));
    }

    /// Reads the apps on this computer and starts none.
    #[test]
    #[ignore]
    fn live_apps_listed() {
        let _screen = platform::Screen::new().unwrap();
        let start = Instant::now();
        let all = apps(false);
        println!("{} shortcuts, {} more listed, {:?}", all.shortcuts.len(), all.listed.len(), start.elapsed());
        for name in ["microsoft store", "claude", "snipping tool", "media player", "calculator", "notepad"] {
            println!("{name}: {:?}", program(name));
            assert!(program(name).is_some(), "{name}");
        }
        println!("sounds like cloud: {:?}", sounds_like("cloud"));
        assert!(program("help").is_none_or(|(n, _)| n != "get help"));
    }

    #[test]
    fn domains_are_recognised() {
        assert_eq!(domain("example dot com").as_deref(), Some("https://example.com"));
        assert_eq!(domain("docs.rs.io/windows").as_deref(), Some("https://docs.rs.io/windows"));
        for no in ["notepad", "notepad.exe", "report.txt", "vs code", ".com", "a b.com"] {
            assert_eq!(domain(no), None, "{no}");
        }
    }

    #[test]
    fn the_right_song_is_chosen() {
        let page = |songs: &[&str]| -> Vec<String> {
            let row = |s: &&str| [format!("Play {s}"), format!("More options for {s}")];
            ["Play", "Log in", "Play fix you by coldplay type of sad"] // a playlist
                .map(String::from)
                .into_iter()
                .chain(songs.iter().flat_map(row))
                .collect()
        };
        let songs = page(&["Fix You by coldplay", "Fix You by Coldplay", "Halo by Beyoncé"]);
        assert_eq!(best_result(&songs, "fix you coldplay"), Some(5));
        assert_eq!(best_result(&songs, "halo"), Some(3));
        assert_eq!(best_result(&page(&[]), "fix you"), None);
        assert!(
            fits("Play Believer by Imagine Dragons", "believer")
                && !fits("Play Believer by Imagine Dragons", "hello adele")
        );
        let bar = ["Play", "Enable shuffle", "Previous", "Play", "Next", "Mute"].map(String::from);
        assert_eq!(player_button(&bar), Some(3));
    }

    fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let result = f();
        println!("{what}: {:?}", start.elapsed());
        result
    }

    /// Looks only.
    #[test]
    #[ignore]
    fn live_read() {
        let screen = platform::Screen::new().unwrap();
        println!("{:?}", timed("default_browser", default_browser));
        for w in timed("windows", windows) {
            println!("  {} min={} {}", w.exe, w.minimized, w.title);
        }
        for name in ["browser", "spotify", "notepad", "settings", "notepad"] {
            let place = timed(name, || resolve(name));
            println!(
                "  {}",
                match place {
                    Some(Place::Window(w)) => format!("window {} {}", w.exe, w.title),
                    Some(Place::Site { url, .. }) => format!("site {url}"),
                    Some(Place::Program(p)) => format!("program {}", p.display()),
                    None => "nothing".into(),
                }
            );
        }
        println!("{:?}", timed("volume", || volume(&Volume::Down(0))));
        println!("sessions: {}", timed("sessions", sessions).len());
        let (exe, _) = default_browser().unwrap();
        for w in windows().iter().filter(|w| w.exe == exe) {
            for tab in timed("tabs", || tabs(&screen, w.window)) {
                println!("  tab [{}] {}", unsafe { tab.CachedClassName() }.unwrap_or_default(), name_of(&tab));
            }
            if let Some(root) = element(&screen, w.window) {
                for page in timed("pages", || find_all(&screen, &root, UIA_DocumentControlTypeId)) {
                    println!("  page {}", address(&page).chars().take(60).collect::<String>());
                }
            }
        }
    }

    fn seen(name: &str, address: &str, left: i32, top: i32) -> Seen {
        Seen { name: name.into(), address: address.into(), rect: [left, top, left + 300, top + 60], visible: true }
    }

    fn names(found: Vec<(usize, String)>) -> Vec<String> {
        found.into_iter().map(|f| f.1).collect()
    }

    #[test]
    fn tabs_are_named() {
        assert_eq!(tab_name("(6) Telegram Web"), "Telegram Web");
        assert_eq!(tab_name("(draft) notes - Memory usage - 90 MB"), "(draft) notes");
        let titles = ["How to use Telegram bots", "(12) Telegram Web", "Telegrams of 1900"].map(String::from);
        assert_eq!(best_tab(&titles, "telegram"), Some(1));
        assert_eq!(best_tab(&titles, "gram"), None);
    }

    #[test]
    fn videos_are_counted_once() {
        let watch = |id: &str| format!("https://www.youtube.com/watch?v={id}&pp=x");
        let links = [
            seen("12:01", &watch("b"), 400, 100),
            seen("Second one here", &watch("b"), 400, 300),
            seen("The first one", &watch("a"), 50, 105),
            seen("A list", "https://www.youtube.com/playlist?list=1", 0, 0),
            seen("Buy this now", "https://www.googleadservices.com/watch?v=z", 0, 0),
            Seen { visible: false, ..seen("Scrolled away", &watch("c"), 0, 0) },
            seen("", &watch("d"), 0, 500),
        ];
        assert_eq!(
            names(videos(&links, "https://www.youtube.com/")),
            ["The first one", "Second one here", "Scrolled away"]
        );
        assert_eq!(names(videos(&links, &watch("a"))), ["Second one here", "Scrolled away"]);
    }

    #[test]
    fn links_and_results() {
        let links = [
            seen("Images", "https://www.google.com/search?tbm=isch", 0, 10),
            seen("The Rust language", "https://rust-lang.org/", 0, 200),
            seen("Rust again here", "https://rust-lang.org/#top", 0, 220),
            seen("Help pages", "https://support.google.com/x", 0, 900),
            seen("The Rust book", "https://doc.rust-lang.org/book/", 0, 300),
        ];
        let page = "https://www.google.com/search?q=rust";
        assert_eq!(names(page_links(&links, page, 80)), ["The Rust language", "The Rust book"]);
        assert_eq!(
            names(page_links(&links, "https://a.com/", 80)),
            ["The Rust language", "Help pages", "The Rust book"]
        );
    }

    #[test]
    fn chat_rows_and_message_box() {
        let rows = [
            seen("Beta", "", 10, 200),
            seen("Alpha", "", 10, 130),
            seen("Alpha cell", "", 30, 135),
            seen("A message", "", 700, 130),
        ];
        assert_eq!(names(chats(&rows, [0, 0, 1200, 800])), ["Alpha", "Beta"]);
        let at = |name: &str, top: i32, height: i32| (name.to_string(), [0, top, 500, top + height]);
        let boxes = [at("Search or start new chat", 100, 30), at("Type a message", 600, 40), at("Title", 700, 30)];
        assert_eq!(pick_box(&boxes), Some(1));
        assert_eq!(pick_box(&boxes[..1]), None);
        assert_eq!(pick_box(&[at("", 100, 30), at("", 500, 30), at("", 0, 900)]), Some(1));
        let hints = ["Type a message".to_string(), String::new()];
        assert_eq!(written("Type a message\n", &hints), "");
        assert_eq!(written("\u{200b}\n", &hints), "");
        assert_eq!(written("hi there.\n", &hints), "hi there.");
    }

    #[test]
    fn words_find_their_label() {
        let names = ["Zed: see you", "Instinct: the message is long", "Instinct", "Open chat"].map(String::from);
        assert_eq!(best_match(&names, "check the message from Instinct"), Some(2));
        assert_eq!(best_match(&names, "open the chat"), None);
        assert_eq!(best_match(&names, "open the purple elephant"), None);
    }

    /// Looks only: presses and focuses nothing. Prints no names in full.
    #[test]
    #[ignore]
    fn live_items() {
        let screen = platform::Screen::new().unwrap();
        let list = windows();
        let w = list.iter().find(|w| BROWSERS.contains(&w.exe.as_str()) && !w.minimized).expect("no browser window");
        let short = |s: &str| s.chars().take(24).collect::<String>();
        println!("{} fullscreen={}", w.exe, timed("is_fullscreen", || is_fullscreen(w.window)));
        let page = timed("page", || page_of(&screen, w.window));
        println!("  site {}", page.map_or(String::new(), |p| host(&p.1.address).to_string()));
        for kind in [Kind::Video, Kind::Link, Kind::Chat, Kind::Song] {
            let found = timed(&format!("{kind:?}"), || look(&screen, w.window, kind));
            println!("  {} found", found.len());
            for (_, name) in found.iter().take(3) {
                println!("    {}", short(name));
            }
        }
        match timed("message_box", || message_box(&screen, w.window)) {
            Some(b) => println!(
                "  box [{}] {:?} empty={}",
                short(&unsafe { b.CurrentName() }.unwrap_or_default().to_string()),
                timed("message_rect", || message_rect(&screen, w.window)),
                content(&b).is_none_or(|t| t.is_empty())
            ),
            None => println!("  no box"),
        }
    }

    /// Changes the volume by two points and puts the exact level back.
    #[test]
    #[ignore]
    fn live_volume() {
        let _screen = platform::Screen::new().unwrap();
        let speakers = speakers().unwrap();
        let (level, mute) = unsafe { (speakers.GetMasterVolumeLevelScalar().unwrap(), speakers.GetMute().unwrap()) };
        let change = if level > 0.5 { Volume::Down(2) } else { Volume::Up(2) };
        let result = timed("change", || volume(&change));
        unsafe {
            speakers.SetMasterVolumeLevelScalar(level, std::ptr::null()).unwrap();
            speakers.SetMute(mute.as_bool(), std::ptr::null()).unwrap();
        }
        println!("{level} -> {result:?}, back to {}", unsafe { speakers.GetMasterVolumeLevelScalar().unwrap() });
        assert!(result.is_ok());
    }

    /// The app has no console when it does this.
    #[test]
    #[ignore]
    fn live_open_site() {
        app_win::drop_own_console();
        let screen = platform::Screen::new().unwrap();
        go(&screen, &resolve("linkedin").unwrap(), &|| true).unwrap();
    }

    /// Opens, moves windows and plays sound: run only by hand.
    #[test]
    #[ignore]
    fn live_play() {
        let screen = platform::Screen::new().unwrap();
        let alive = || true;
        let song = timed("play query", || play_music(&screen, Some("hello adele"), &alive));
        println!("{song:?}");
        std::thread::sleep(Duration::from_secs(3));
        println!("{:?}", timed("pause", || media(Media::Pause)));
        println!("{:?}", timed("play another", || play_music(&screen, Some("fix you coldplay"), &alive)));
        println!("{:?}", timed("pause", || media(Media::Pause)));
        println!("{:?}", timed("play current", || play_music(&screen, None, &alive)));
        println!("{:?}", timed("minimize", || window_verb(Verb::Minimize, &Who::App("browser".into()), None)));
        std::thread::sleep(Duration::from_secs(1));
        println!("{:?}", timed("go", || go(&screen, &resolve("browser").unwrap(), &alive)));
        println!("{:?}", timed("pause", || media(Media::Pause)));
    }
}
