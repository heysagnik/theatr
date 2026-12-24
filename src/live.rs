//! Real tasks on the real desktop, in windows opened here. Runs only after the person
//! has been away for a minute and stops at their first key or mouse movement.
//! THEATR_LIVE=1 cargo test live_tasks -- --ignored --nocapture   (RUNS, TASKS, WAIT_MIN)
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_MOUSE, LASTINPUTINFO, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::agent::{Agent, Options};
use crate::platform::{self, Screen};
use crate::{desktop, fence};

static TOUCHED: AtomicU64 = AtomicU64::new(0);
static AGENT: OnceLock<Arc<Agent>> = OnceLock::new();

fn touched() {
    TOUCHED.fetch_add(1, Ordering::SeqCst);
    if !fence::TRIPPED.swap(true, Ordering::SeqCst) {
        println!("the person is back: stopping");
        if let Some(agent) = AGENT.get() {
            agent.halt();
        }
    }
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let data = &*(l.0 as *const KBDLLHOOKSTRUCT);
        if code >= 0 && !data.flags.contains(LLKHF_INJECTED) {
            touched();
        }
        CallNextHookEx(None, code, w, l)
    }
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let data = &*(l.0 as *const MSLLHOOKSTRUCT);
        if code >= 0 && data.flags & 1 == 0 {
            touched();
        }
        CallNextHookEx(None, code, w, l)
    }
}

fn watch() {
    std::thread::spawn(|| unsafe {
        let _k = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0).expect("keyboard watch");
        let _m = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0).expect("mouse watch");
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
    });
}

fn idle_seconds() -> u32 {
    let mut last = LASTINPUTINFO { cbSize: 8, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut last);
        GetTickCount().wrapping_sub(last.dwTime) / 1000
    }
}

fn running(exe: &str) -> bool {
    let out = crate::app_win::quiet(crate::app_win::system32("tasklist.exe"))
        .args(["/FI", &format!("IMAGENAME eq {exe}")])
        .output();
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains(exe))
}

fn wait_for<T>(seconds: u64, mut ready: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) && !fence::TRIPPED.load(Ordering::SeqCst) {
        if let Some(found) = ready() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    None
}

struct Live {
    agent: Arc<Agent>,
    events: Receiver<Value>,
    screen: Screen,
    number: u64,
}

impl Live {
    /// Says it the way the typed box does, and waits for the agent to finish with it.
    fn say(&mut self, words: &str) -> String {
        while self.events.try_recv().is_ok() {}
        self.number += 1;
        self.agent.on_speech();
        std::thread::sleep(Duration::from_millis(300));
        self.agent.on_guess(self.number, words, true);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(45) && !fence::TRIPPED.load(Ordering::SeqCst) {
            let Ok(e) = self.events.recv_timeout(Duration::from_millis(200)) else { continue };
            let kind = e["event"].as_str().unwrap_or("");
            if ["done", "answer", "dropped", "ignored", "no-target-window", "error"].contains(&kind) {
                return format!(
                    "{kind} {}",
                    ["reason", "title"].iter().filter_map(|k| e[*k].as_str()).collect::<String>()
                );
            }
        }
        "no reply".into()
    }

    fn front(&self) -> Option<(isize, String)> {
        let window = platform::target_window(None).filter(|&w| fence::allows(w))?;
        Some((window, platform::title_of(window)))
    }

    fn names(&self) -> Vec<String> {
        let Some((window, _)) = self.front() else { return Vec::new() };
        self.screen.controls(window, 600).unwrap_or_default().into_iter().map(|c| c.name).collect()
    }

    /// Anything written in the front window, text included.
    fn shows(&self, want: &str) -> bool {
        let want = want.to_lowercase();
        let tree = self.front().and_then(|(w, _)| self.screen.tree(w).ok()).unwrap_or_default();
        tree.nodes.iter().any(|n| n.name.to_lowercase().contains(&want)) || self.text().to_lowercase().contains(&want)
    }

    fn has(&self, start: &str) -> bool {
        self.names().iter().any(|n| n.starts_with(start))
    }

    fn text(&self) -> String {
        self.screen.focused_text().unwrap_or_default().trim().to_string()
    }
}

fn step(passed: &mut bool, name: &str, said: &str, ok: bool) {
    println!("  {} {name}: {said}", if ok { "ok  " } else { "FAIL" });
    *passed &= ok;
}

struct Chrome(Child);

impl Drop for Chrome {
    fn drop(&mut self) {
        // Only the one started here, with its own children.
        let _ = crate::app_win::quiet(crate::app_win::system32("taskkill.exe"))
            .args(["/PID", &self.0.id().to_string(), "/T", "/F"])
            .output();
        let _ = self.0.wait();
    }
}

fn browser(live: &mut Live, run: usize) -> bool {
    const TOPICS: [&str; 5] =
        ["lofi beats", "rain sounds", "solar system documentary", "easy pasta recipe", "morning yoga"];
    let mut ok = true;
    let _ = std::fs::remove_dir_all(fence::scratch().join("chrome"));
    let Ok(child) = Command::new(fence::CHROME).args(fence::chrome_args()).arg("about:blank").spawn() else {
        return false;
    };
    let _chrome = Chrome(child);
    let up = wait_for(20, || {
        let w = desktop::windows().into_iter().find(|w| w.exe == "chrome.exe")?;
        desktop::bring_front(w.window);
        live.front()
    });
    if up.is_none() {
        step(&mut ok, "start", "the test browser did not come forward", false);
        return false;
    }
    std::thread::sleep(Duration::from_secs(1));
    let topic = TOPICS[run % TOPICS.len()];

    let said = live.say(&format!("search youtube for {topic}"));
    let results =
        wait_for(15, || live.front().filter(|(_, t)| t.to_lowercase().contains(topic) && t.contains("YouTube")));
    step(&mut ok, "search", &format!("{said} front {:?}", live.front().map(|f| f.1)), results.is_some());
    if !ok {
        return false;
    }
    std::thread::sleep(Duration::from_secs(2));

    let before = results.map(|r| r.1).unwrap_or_default();
    let said = live.say("play the first video");
    let playing = wait_for(20, || {
        let title = live.front()?.1;
        // The video's own page and its player, not a preview on the results page.
        let watching = title != before && !title.starts_with("YouTube") && live.has("Pause");
        watching.then_some(title)
    });
    step(&mut ok, "play", &format!("{said} -> {playing:?}"), playing.is_some());
    if !ok {
        println!("    front {:?}; controls {:?}", live.front(), live.names().into_iter().take(80).collect::<Vec<_>>());
        return false;
    }
    std::thread::sleep(Duration::from_secs(2));
    let sound = |live: &Live| {
        let names = live.names().into_iter().filter(|n| {
            let n = n.to_lowercase();
            ["mute", "pause", "play (", "volume", "skip"].iter().any(|w| n.contains(w))
        });
        println!("    front {:?}; sound controls {:?}", live.front().map(|f| f.1), names.collect::<Vec<_>>());
    };
    sound(live);

    let said = live.say("mute the video");
    let muted = wait_for(5, || live.has("Unmute").then_some(()));
    step(&mut ok, "mute", &said, muted.is_some());
    sound(live);
    let said = live.say("unmute the video");
    let unmuted = wait_for(5, || (live.has("Mute") && !live.has("Unmute")).then_some(()));
    step(&mut ok, "unmute", &said, unmuted.is_some());

    let said = live.say("close youtube");
    let closed = wait_for(8, || {
        let mine: Vec<_> = desktop::windows().into_iter().filter(|w| w.exe == "chrome.exe").collect();
        (mine.len() == 1 && mine[0].title.contains("about:blank")).then_some(())
    });
    step(&mut ok, "close tab", &said, closed.is_some());
    ok
}

fn close_tab(live: &Live, name: &str) {
    if live.front().is_some_and(|(_, t)| t.contains(name)) {
        platform::chord(&[0x11, 0x57]);
        std::thread::sleep(Duration::from_millis(700));
    }
}

fn notepad(live: &mut Live, run: usize) -> bool {
    const TOPICS: [&str; 5] = [
        "watering the plants",
        "the team lunch on Friday",
        "buying new running shoes",
        "the weekend trip",
        "cleaning the kitchen",
    ];
    let mut ok = true;
    let name = format!("theatr-live-{run}");
    let path = fence::scratch().join(format!("{name}.txt"));
    if std::fs::write(&path, "").is_err() || Command::new("notepad.exe").arg(&path).spawn().is_err() {
        return false;
    }
    let up = wait_for(15, || {
        let w = desktop::windows().into_iter().find(|w| w.exe == "notepad.exe" && w.title.contains(&name))?;
        desktop::bring_front(w.window);
        live.front().filter(|(_, t)| t.contains(&name) && live.screen.typing())
    });
    if up.is_none() {
        step(&mut ok, "start", "notepad did not take the keyboard", false);
        return false;
    }
    let said = live.say(&format!("write a short note about {}", TOPICS[run % TOPICS.len()]));
    std::thread::sleep(Duration::from_millis(500));
    let first = live.text();
    let count = first.split_whitespace().count();
    step(&mut ok, "write", &format!("{said} -> {count} words"), said.starts_with("done") && count >= 8);

    let said = live.say("select all");
    std::thread::sleep(Duration::from_millis(400));
    let whole = || live.screen.selection().is_some_and(|s| s.trim().len() + 5 >= first.len());
    let selected = wait_for(3, || whole().then_some(())).is_some();
    if !selected {
        let focus = unsafe { live.screen.uia().GetFocusedElement() };
        let focus = focus.and_then(|e| unsafe { Ok((e.CurrentName()?.to_string(), e.CurrentControlType()?.0)) });
        println!(
            "    focus {focus:?}, selection {:?}, text {} characters, front {:?}",
            live.screen.selection().map(|s| s.len()),
            live.text().len(),
            live.front()
        );
    }
    step(&mut ok, "select", &said, selected);

    let said = live.say("make this shorter");
    std::thread::sleep(Duration::from_millis(500));
    let second = live.text();
    let shorter = !second.is_empty() && second.len() < first.len();
    let rewritten = said.starts_with("done") && shorter;
    step(&mut ok, "rewrite", &format!("{said} -> {} to {} characters", first.len(), second.len()), rewritten);

    if live.front().is_some_and(|(_, t)| t.contains(&name)) {
        platform::chord(&[0x11, 0x53]);
        std::thread::sleep(Duration::from_millis(900));
        let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        let saved = std::fs::read_to_string(&path).unwrap_or_default();
        let saved = saved.trim_start_matches('\u{feff}');
        step(&mut ok, "saved", "the file holds the rewritten text", !saved.is_empty() && flat(saved) == flat(&second));
        close_tab(live, &name);
    } else {
        step(&mut ok, "saved", "notepad lost the front", false);
    }
    println!("    wrote: {first:?}\n    now:   {second:?}");
    ok
}

fn timer_and_note(live: &mut Live, run: usize) -> bool {
    let mut ok = true;
    let data = fence::data().unwrap();
    let _ = std::fs::remove_file(data.join("reminders.json"));
    let _ = std::fs::remove_file(data.join("notes.md"));
    let note = format!("the plumber comes at {} on Friday", run + 1);

    let said = live.say("set a timer for 20 seconds");
    let kept = std::fs::read_to_string(data.join("reminders.json")).unwrap_or_default();
    step(&mut ok, "timer", &said, kept.contains("due"));
    let start = Instant::now();

    let said = live.say(&format!("note that {note}"));
    let notes = std::fs::read_to_string(data.join("notes.md")).unwrap_or_default();
    step(&mut ok, "note", &said, notes.contains(&note));

    let said = live.say("read my notes");
    let shown = wait_for(10, || {
        let w = desktop::windows().into_iter().find(|w| w.title.contains("notes.md"))?;
        desktop::bring_front(w.window);
        live.front().filter(|(_, t)| t.contains("notes.md") && live.text().contains(&note))
    });
    step(&mut ok, "read back", &said, shown.is_some());
    close_tab(live, "notes.md");

    let rang = wait_for(40, || live.events.try_iter().find(|e| e["event"] == "notify").map(drop));
    step(&mut ok, "rang", &format!("after {} s", start.elapsed().as_secs()), rang.is_some());
    ok
}

/// No windows and no input: only the memory file in the test's own folder.
fn memory(live: &mut Live, _: usize) -> bool {
    let mut ok = true;
    let data = fence::data().unwrap();
    let _ = std::fs::remove_file(data.join("memory.md"));
    let kept = || std::fs::read_to_string(data.join("memory.md")).unwrap_or_default();

    let said = live.say("remember that my name is Sam");
    step(&mut ok, "remember", &said, kept().contains("name: Sam"));
    let said = live.say("remember that my password is hunter2");
    step(&mut ok, "refuse secret", &said, said.starts_with("dropped") && !kept().contains("hunter2"));
    let said = live.say("what do you know about me");
    step(&mut ok, "tell", &said, said.contains("name: Sam"));
    let said = live.say("forget my name");
    step(&mut ok, "forget", &said, !kept().contains("Sam"));
    ok
}

#[test]
#[ignore]
fn live_tasks() {
    assert!(fence::on(), "set THEATR_LIVE=1");
    platform::dpi_aware();
    platform::init_com();
    let data = fence::data().unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let number = |key: &str, or: u64| std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let tasks = std::env::var("TASKS").unwrap_or_else(|_| "timer notepad browser".into());
    let (from, runs) = (number("FROM", 0) as usize, number("RUNS", 10) as usize);

    let start = Instant::now();
    while idle_seconds() < 60 {
        if start.elapsed() > Duration::from_secs(60 * number("WAIT_MIN", 30)) {
            println!("never idle for 60 s; nothing was sent");
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    println!("idle: starting after {} s of waiting", start.elapsed().as_secs());
    assert!(!running("chrome.exe"), "Chrome is already open: that could be the person's");
    let notepad_free = !running("notepad.exe");
    watch();

    let options = Options { anywhere: true, ..Default::default() };
    let agent = Agent::start(options).expect("agent");
    let _ = AGENT.set(agent.clone());
    let events = agent.subscribe();
    let mut live = Live { agent, events, screen: Screen::new().unwrap(), number: 0 };

    for task in tasks.split_whitespace() {
        if ["notepad", "timer"].contains(&task) && !notepad_free {
            println!("== {task}: skipped, Notepad was already open");
            continue;
        }
        let (mut won, mut done) = (0, 0);
        for run in from..runs {
            println!("{task} run {}", run + 1);
            let ok = match task {
                "browser" => browser(&mut live, run),
                "notepad" => notepad(&mut live, run),
                "memory" => memory(&mut live, run),
                _ => timer_and_note(&mut live, run),
            };
            if fence::TRIPPED.load(Ordering::SeqCst) {
                println!("== {task}: {won}/{done} before the person came back (run {} not counted)", run + 1);
                return;
            }
            done += 1;
            won += usize::from(ok);
            println!("{task} run {}: {}", run + 1, if ok { "PASS" } else { "FAIL" });
        }
        println!("== {task}: {won}/{done}");
    }
}

/// One short timer made, seen counting, and cancelled, in the real Clock app.
#[test]
#[ignore]
fn clock_timer() {
    assert!(fence::on());
    platform::dpi_aware();
    platform::init_com();
    let patient = std::env::var("WAIT_MIN").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(2);
    let runs: usize = std::env::var("RUNS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let start = Instant::now();
    while idle_seconds() < 60 {
        if start.elapsed() > Duration::from_secs(patient * 60) {
            println!("never idle");
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    watch();
    let screen = Screen::new().unwrap();
    for run in 1..=runs {
        let made = crate::clock::start(&screen, [90, 3725, 600][(run - 1) % 3], "test");
        println!("run {run} start: {made:?}");
        if made.is_err() {
            break;
        }
        println!("run {run} cancel: {:?}", crate::clock::cancel(&screen));
    }
    println!("in Clock: {:?}", crate::clock::ours(&screen));
    println!("left: {:?}", std::fs::read_to_string(fence::data().unwrap().join("clock-timers.txt")));
}

// ---------------------------------------------------------------- drive mode

/// A process started here; ended with its children when dropped.
struct Own(Child);

impl Own {
    fn start(program: &str, args: &[String]) -> Option<Own> {
        let child = Command::new(program).args(args).spawn().ok()?;
        fence::OWN.lock().unwrap().push(child.id());
        Some(Own(child))
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        let _ = crate::app_win::quiet(crate::app_win::system32("taskkill.exe"))
            .args(["/PID", &self.0.id().to_string(), "/T", "/F"])
            .output();
        let _ = self.0.wait();
    }
}

/// The test pages, copied by hand into `pages` in the scratch folder.
fn page(name: &str) -> String {
    format!("file:///{}/{name}.html", fence::scratch().join("pages").to_string_lossy().replace('\\', "/"))
}

/// Windows refuses the front to a background program while a flyout is open: a click
/// on an empty corner of the test's own window, where nothing lies over it, takes it.
fn click_own(window: isize) {
    let r = platform::window_rect(window);
    let (x, y) = (r[0] + 40, r[3] - 60);
    if fence::TRIPPED.load(Ordering::SeqCst) || !platform::on_top(window, (x, y)) {
        return;
    }
    platform::move_pointer(x, y);
    let button = |flags| {
        let mi = MOUSEINPUT { dwFlags: flags, ..Default::default() };
        let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
        unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    };
    button(MOUSEEVENTF_LEFTDOWN);
    button(MOUSEEVENTF_LEFTUP);
    std::thread::sleep(Duration::from_millis(300));
}

/// Shows a test page in a new window of the test's browser and brings it forward.
fn show_page(live: &mut Live, name: &str) -> bool {
    let (exe, args) = fence::browser();
    let _ = Command::new(exe).args(args).arg("--new-window").arg(page(name)).spawn();
    let title = format!("theatr-live {name}");
    let up = wait_for(20, || {
        let w = desktop::windows().into_iter().find(|w| w.title.starts_with(&title))?;
        if !desktop::bring_front(w.window) {
            click_own(w.window);
        }
        live.front().filter(|(_, t)| t.starts_with(&title))
    });
    std::thread::sleep(Duration::from_millis(900));
    if up.is_none() {
        // Only the test's own windows are named.
        for w in desktop::windows().into_iter().filter(|w| w.title.contains("theatr-live")) {
            println!(
                "    window {:?} exe {} allowed {} brought {}",
                w.title,
                w.exe,
                fence::allows(w.window),
                desktop::bring_front(w.window)
            );
        }
        let front = platform::target_window(None);
        println!("    front is ours: {:?}", front.map(fence::allows));
    }
    up.is_some()
}

/// Says it, then waits for the page title to say what was done.
fn drive(live: &mut Live, ok: &mut bool, said: &str, title: &str) {
    let start = Instant::now();
    let reply = live.say(said);
    let answered = start.elapsed().as_millis();
    let want = format!("theatr-live {title}");
    let seen = wait_for(4, || live.front().filter(|(_, t)| t.starts_with(&want)));
    step(ok, said, &format!("{reply} ({answered} ms) title {:?}", live.front().map(|f| f.1)), seen.is_some());
}

#[test]
#[ignore]
fn drive_live() {
    assert!(fence::on() && std::env::var_os("THEATR_EDGE").is_some(), "set THEATR_LIVE=1 THEATR_EDGE=1");
    platform::dpi_aware();
    platform::init_com();
    let data = fence::data().unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let _ = std::fs::remove_file(data.join("memory.md"));
    let number = |key: &str, or: u64| std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
    let tasks =
        std::env::var("TASKS").unwrap_or_else(|_| "episodes popup cards browse canvas interrupt youtube apps".into());
    let start = Instant::now();
    while idle_seconds() < 60 {
        if start.elapsed() > Duration::from_secs(60 * number("WAIT_MIN", 10)) {
            println!("never idle for 60 s; nothing was sent");
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    println!("idle: starting after {} s of waiting", start.elapsed().as_secs());
    watch();
    let _ = std::fs::remove_dir_all(fence::scratch().join("edge"));
    let (exe, mut args) = fence::browser();
    args.push("about:blank".into());
    let _edge = Own::start(exe, &args).expect("edge");
    std::thread::sleep(Duration::from_secs(3));

    let options = Options { anywhere: true, ..Default::default() };
    let agent = Agent::start(options).expect("agent");
    let _ = AGENT.set(agent.clone());
    let events = agent.subscribe();
    let mut live = Live { agent, events, screen: Screen::new().unwrap(), number: 0 };

    for task in tasks.split_whitespace() {
        if fence::TRIPPED.load(Ordering::SeqCst) {
            break;
        }
        let mut ok = true;
        println!("== {task}");
        match task {
            "episodes" => {
                if show_page(&mut live, "episodes") {
                    drive(&mut live, &mut ok, "please click episode one.", "opened 1");
                    drive(&mut live, &mut ok, "play episode one", "played 1");
                    drive(&mut live, &mut ok, "play episode three", "played 3");
                    drive(&mut live, &mut ok, "click the episode one on my screen.", "opened 1");
                    drive(&mut live, &mut ok, "Play the episode two", "played 2");
                } else {
                    ok = false;
                }
            }
            "popup" => {
                if show_page(&mut live, "popup") {
                    drive(&mut live, &mut ok, "close the pop-up", "popup closed");
                } else {
                    ok = false;
                }
            }
            "cards" => {
                if show_page(&mut live, "cards") {
                    drive(&mut live, &mut ok, "Open, uh, the first, uh, uh, card.", "card Aster");
                    drive(&mut live, &mut ok, "click the third card", "card Cedar");
                    drive(&mut live, &mut ok, "click the last card", "card Dahlia");
                } else {
                    ok = false;
                }
            }
            "browse" => {
                if show_page(&mut live, "search") {
                    drive(&mut live, &mut ok, "search for blue widgets", "results");
                    std::thread::sleep(Duration::from_millis(800));
                    drive(&mut live, &mut ok, "click the first result", "item");
                    std::thread::sleep(Duration::from_millis(800));
                    drive(&mut live, &mut ok, "scroll down", "item");
                    drive(&mut live, &mut ok, "click mark as read", "noted");
                } else {
                    ok = false;
                }
            }
            "canvas" => {
                if show_page(&mut live, "canvas") {
                    // Not there: nothing may be pressed.
                    for said in [
                        "click quit",
                        "click the shopping cart",
                        "click settings",
                        "click download report",
                        "click the pause button",
                        "click sign in",
                    ] {
                        let start = Instant::now();
                        let reply = live.say(said);
                        let still = live.front().is_some_and(|(_, t)| t.starts_with("theatr-live canvas"));
                        let shown = format!("{reply} ({} ms)", start.elapsed().as_millis());
                        step(&mut ok, said, &shown, reply.starts_with("dropped") && still);
                    }
                    drive(&mut live, &mut ok, "click start game", "game started");
                } else {
                    ok = false;
                }
            }
            "interrupt" => {
                if show_page(&mut live, "episodes") {
                    // The person's mouse moves while the pointer is on its way.
                    let at = std::thread::spawn(|| {
                        let from = platform::cursor();
                        let start = Instant::now();
                        while platform::cursor() == from && start.elapsed() < Duration::from_secs(10) {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        std::thread::sleep(Duration::from_millis(30));
                        platform::move_pointer(5 + platform::cursor().0 + 180, platform::cursor().1 + 140);
                    });
                    // Start far from the target, so there is a way to go.
                    platform::move_pointer(1500, 900);
                    std::thread::sleep(Duration::from_millis(300));
                    let reply = live.say("click Home");
                    let _ = at.join();
                    step(&mut ok, "interrupted", &reply, reply.contains("you took over"));
                } else {
                    ok = false;
                }
            }
            "youtube" => {
                // No player open: it must be found on YouTube, never on Spotify.
                if show_page(&mut live, "popup") {
                    let start = Instant::now();
                    let reply = live.say("play big buck bunny blender animation");
                    let title = wait_for(12, || {
                        live.front().filter(|(_, t)| t.to_lowercase().contains("bunny") && t.contains("YouTube"))
                    });
                    std::thread::sleep(Duration::from_secs(3));
                    let spotify =
                        desktop::windows().iter().any(|w| fence::allows(w.window) && w.title.contains("Spotify"));
                    let front = live.front().map(|f| f.1);
                    let shown = format!("{reply} ({} ms) front {front:?} first {title:?}", start.elapsed().as_millis());
                    if title.is_none() {
                        println!("    on the page: {:?}", live.names().into_iter().take(40).collect::<Vec<_>>());
                    }
                    step(&mut ok, "youtube", &shown, reply.starts_with("done") && title.is_some() && !spotify);
                } else {
                    ok = false;
                }
            }
            "apps" => apps(&mut live, &mut ok),
            _ => {}
        }
        println!("== {task}: {}", if ok { "PASS" } else { "FAIL" });
    }
}

/// Three other apps, each in a process started here.
fn apps(live: &mut Live, ok: &mut bool) {
    let mut run = |live: &mut Live, program: &str, args: &[String], title: &str, steps: &[(&str, &str)]| {
        if desktop::windows().iter().any(|w| w.title.contains(title)) {
            println!("  skipped {program}: a window named {title} is already open");
            return;
        }
        if program == "notepad.exe" && running("notepad.exe") {
            println!("  skipped {program}: already open, it could be the person's");
            return;
        }
        let Some(_own) = Own::start(program, args) else { return step(ok, program, "did not start", false) };
        let up = wait_for(15, || {
            let w = desktop::windows().into_iter().find(|w| w.title.contains(title))?;
            desktop::bring_front(w.window);
            live.front().filter(|(_, t)| t.contains(title))
        });
        if up.is_none() {
            return step(ok, program, "did not come forward", false);
        }
        std::thread::sleep(Duration::from_millis(900));
        for (said, want) in steps {
            let start = Instant::now();
            let reply = live.say(said);
            std::thread::sleep(Duration::from_millis(500));
            let seen = live.shows(want);
            let shown = format!("{reply} ({} ms)", start.elapsed().as_millis());
            step(ok, said, &shown, seen && !reply.starts_with("dropped"));
        }
        // These hand over to another process, which killing ours would not close.
        if live.front().is_some_and(|(_, t)| t.contains(title)) {
            match program {
                "notepad.exe" => platform::chord(&[0x11, 0x57]),
                "calc.exe" => platform::chord(&[0x12, 0x73]),
                _ => false,
            };
            std::thread::sleep(Duration::from_millis(700));
        }
    };
    let file = &fence::scratch().join("theatr-live-drive.txt").to_string_lossy().into_owned();
    let _ = std::fs::write(file, "");
    run(
        live,
        "notepad.exe",
        std::slice::from_ref(file),
        "theatr-live-drive",
        &[
            ("type hello from the test", "hello from the test"),
            ("click the File menu", "Save as"),
            ("press escape", "hello from the test"),
        ],
    );
    run(live, "charmap.exe", &[], "Character Map", &[("click advanced view", "Character set")]);
    run(
        live,
        "calc.exe",
        &[],
        "Calculator",
        &[
            ("click seven", "Display is 7"),
            ("click plus", "is 7 +"),
            ("click two", "Display is 2"),
            ("click equals", "Display is 9"),
        ],
    );
}
