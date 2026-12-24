//! Small Windows helpers for the app windows and the settings they control.
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Profile,
    SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

const NO_WINDOW: u32 = 0x0800_0000;

/// A command that never flashes a console.
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    // Once the app has let go of its console it has no handles to pass on, and a
    // program told to inherit them does not start.
    command.creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// Starts a program and lets it be. The real reason is logged when it will not start.
pub fn launch(program: impl AsRef<std::ffi::OsStr>, arg: impl AsRef<std::ffi::OsStr>) -> bool {
    launch_with(program, &[arg.as_ref()])
}

pub fn launch_with(program: impl AsRef<std::ffi::OsStr>, args: &[&std::ffi::OsStr]) -> bool {
    let program = program.as_ref();
    match quiet(program).args(args).spawn() {
        Ok(_) => true,
        Err(e) => {
            let name = Path::new(program).file_name().unwrap_or(program).to_string_lossy().into_owned();
            crate::logs::note(
                "launch-error",
                serde_json::json!({"program": name, "error": e.to_string(), "code": e.raw_os_error()}),
            );
            false
        }
    }
}

pub fn system32(exe: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(exe)
}

/// Start another copy of ourselves with no console.
pub fn spawn_self(args: &[&str]) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = quiet(exe).args(args).spawn();
    }
}

/// Open one of our screens, or bring it forward if it is already open.
pub fn show_screen(page: &str, title: windows::core::PCWSTR) {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
    unsafe {
        match FindWindowW(None, title) {
            Ok(window) => {
                let _ = ShowWindow(window, SW_RESTORE);
                let _ = SetForegroundWindow(window);
            }
            Err(_) => spawn_self(&[page]),
        }
    }
}

/// Run from a terminal with a command that prints, print there. The app itself stays
/// apart from the terminal, so that closing it does not end Theatr.
pub fn use_terminal() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    if std::env::args().skip(1).any(|a| !["--background", "setup", "settings"].contains(&a.as_str())) {
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

/// Puts a test, which has a console, in the state the app runs in.
#[cfg(test)]
pub fn drop_own_console() {
    use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut ids = [0u32; 2];
    unsafe {
        if GetConsoleProcessList(&mut ids) == 1 {
            let _ = FreeConsole();
        }
    }
}

/// Open a program, folder or page the way a double click would. It does not
/// depend on a console, which the app no longer has.
pub fn open(what: impl AsRef<std::ffi::OsStr>) -> bool {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let what = HSTRING::from(what.as_ref());
    let done = unsafe { ShellExecuteW(None, w!("open"), &what, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    done.0 as usize > 32
}

/// Shows a file or folder picked out in its own folder.
pub fn reveal(path: &Path) -> bool {
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    unsafe {
        let item = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
        if item.is_null() {
            return false;
        }
        let done = SHOpenFolderAndSelectItems(item, None, 0).is_ok();
        ILFree(Some(item));
        done
    }
}

/// "notepad.exe" for a window, lower case.
pub fn exe_name(window: isize) -> Option<String> {
    Some(exe_path(window)?.rsplit('\\').next()?.to_lowercase())
}

/// The program file a window belongs to.
pub fn exe_path(window: isize) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(HWND(window as *mut _), Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut text = [0u16; 520];
        let mut length = text.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&text[..length as usize]))
    }
}

/// Free bytes on the drive that holds `path`, which need not exist yet.
pub fn free_space(path: &Path) -> Option<u64> {
    let existing = path.ancestors().find(|p| p.is_dir())?;
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(existing.as_os_str()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Where people keep their files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Known {
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Home,
}

impl Known {
    pub const ALL: &[Known] = &[Known::Desktop, Known::Documents, Known::Downloads, Known::Pictures, Known::Home];

    pub fn called(name: &str) -> Option<Known> {
        Some(match name {
            "desktop" => Known::Desktop,
            "documents" => Known::Documents,
            "downloads" => Known::Downloads,
            "pictures" | "photos" => Known::Pictures,
            _ => return None,
        })
    }
}

/// The person's Documents folder, wherever Windows has put it.
pub fn documents() -> PathBuf {
    known_folder(Known::Documents)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Documents"))
}

pub fn known_folder(place: Known) -> Option<PathBuf> {
    let id = match place {
        Known::Desktop => &FOLDERID_Desktop,
        Known::Documents => &FOLDERID_Documents,
        Known::Downloads => &FOLDERID_Downloads,
        Known::Pictures => &FOLDERID_Pictures,
        Known::Home => &FOLDERID_Profile,
    };
    let found = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) };
    let path = found.ok().and_then(|p| {
        let path = unsafe { p.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
        path
    });
    path.map(PathBuf::from)
}

/// Local time now: year, month, day, weekday (0 is Sunday), seconds after midnight.
pub fn local_time() -> (u16, u16, u16, u16, u32) {
    let t = unsafe { GetLocalTime() };
    (t.wYear, t.wMonth, t.wDay, t.wDayOfWeek, t.wHour as u32 * 3600 + t.wMinute as u32 * 60 + t.wSecond as u32)
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// What Windows runs at sign-in: straight to the tray.
fn run_entry(exe: &Path) -> String {
    format!("\"{}\" --background", exe.display())
}

/// Add or remove the per-user Run entry.
pub fn set_start_with_windows(on: bool) -> std::io::Result<()> {
    let mut command = quiet(system32("reg.exe"));
    if on {
        let entry = run_entry(&std::env::current_exe()?);
        command.args(["add", RUN_KEY, "/v", "theatr", "/t", "REG_SZ", "/d", &entry, "/f"]);
    } else {
        command.args(["delete", RUN_KEY, "/v", "theatr", "/f"]);
    }
    command.status().map(|_| ())
}

/// Entries written before `--background` existed open the pill at sign-in:
/// rewrite ours, and only if it points at this very program.
pub fn upgrade_start_with_windows() {
    let Ok(exe) = std::env::current_exe() else { return };
    let query = quiet(system32("reg.exe")).args(["query", RUN_KEY, "/v", "theatr"]).stdout(Stdio::piped()).output();
    let Ok(out) = query else { return };
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    if text.contains(&exe.display().to_string().to_lowercase()) && !text.contains("--background") {
        let _ = set_start_with_windows(true);
    }
}

/// The standard "choose a folder" dialog.
pub fn pick_folder() -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS).ok()?;
        dialog.Show(None).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sign_in_starts_in_the_background() {
        assert_eq!(super::run_entry(std::path::Path::new(r"C:\a b\theatr.exe")), r#""C:\a b\theatr.exe" --background"#);
    }

    /// Run from a console of its own, as the app is: `Start-Process <test exe>`.
    #[test]
    #[ignore]
    fn starts_programs_without_a_console() {
        super::drop_own_console();
        let run = super::quiet(super::system32("cmd.exe")).args(["/c", "exit 7"]).status();
        assert_eq!(run.unwrap().code(), Some(7));
    }
}
