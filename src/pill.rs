//! One glass pill that shows what the agent is doing (port of agent/ui.py).
//!
//! Click it to type, or just speak. Drag it to any corner or the top or bottom
//! centre. The global shortcut (Alt+Space), the tray icon, Esc in the empty box
//! or the right-click menu hide it, and Esc calls off a risky action. Hiding
//! leaves Theatr running in the tray; only the menu or Ctrl+Alt+Q end it. The
//! mouse in the top-left corner stops what is going on.
mod menu;

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::agent::{now_ms, Agent};
use crate::glass::{self, alpha, lucide, Canvas, Spring, Theme, Type};
use crate::settings::{self, shortcut_label, Settings, SHORTCUTS};
use crate::{app_win, audio, ears, icon, logs, platform};

const PLACEHOLDER: &str = "Say a command or type";
const REST_AFTER: f64 = 6.0; // seconds of quiet before the pill shrinks
const WIDE: f32 = 440.0;
const NARROW: f32 = 196.0;
const ROW: f32 = 48.0;
const TALL: f32 = 97.0;
const WAKE: u32 = WM_APP;
const LEAVE: u32 = 0x02A3; // WM_MOUSELEAVE
const LOUD: f32 = 0.015;

/// What the microphone callback and the pill share.
#[derive(Default)]
pub struct Mic {
    level: AtomicU64,
    voiced_ms: AtomicU64,
    pub muted: AtomicBool,
    pub loading: AtomicBool,
    /// The pill is hidden and nothing should be heard. Kept apart from `muted`,
    /// which is the person's own choice and survives hiding.
    pub asleep: AtomicBool,
    /// Audio is arriving: the microphone really is open.
    live: AtomicBool,
    failed: AtomicBool,
    /// Counts the openings, so nothing heard in one is acted on after it.
    opened: AtomicU64,
    /// When it was last asked to open, in milliseconds.
    asked: AtomicU64,
    opener: OnceLock<Thread>,
}

impl Mic {
    /// Note the loudness of a block; false if it should not be listened to.
    pub fn hear(&self, block: &[f32]) -> bool {
        let on = self.wanted();
        let level =
            if on { (block.iter().map(|s| s * s).sum::<f32>() / block.len().max(1) as f32).sqrt() } else { 0.0 };
        self.level.store(level.to_bits() as u64, Ordering::Relaxed);
        if level > LOUD {
            self.voiced_ms.store(now_ms() as u64, Ordering::Relaxed);
        }
        on
    }

    /// Whether the microphone should be open at all.
    fn wanted(&self) -> bool {
        let off = |flag: &AtomicBool| flag.load(Ordering::SeqCst);
        !off(&self.muted) && !off(&self.loading) && !off(&self.asleep)
    }

    /// Open or close without waiting for the next look.
    fn wake(&self) {
        if let Some(thread) = self.opener.get() {
            thread.unpark();
        }
    }

    /// Holds the microphone open only while it is wanted: otherwise it is closed, and
    /// Windows shows it as not in use. Runs for as long as the app does.
    pub fn capture(self: Arc<Self>, send: Sender<Vec<f32>>) {
        let _ = self.opener.set(std::thread::current());
        let mut stream = None;
        loop {
            if self.wanted() && stream.is_none() {
                self.opened.fetch_add(1, Ordering::SeqCst);
                crate::models::wake();
                let _ = send.send(Vec::new());
                let (mic, blocks) = (self.clone(), send.clone());
                let started = audio::microphone(move |block| {
                    if block.is_empty() || !mic.hear(block) {
                        return;
                    }
                    if !mic.live.swap(true, Ordering::SeqCst) {
                        let ms = (now_ms() as u64).saturating_sub(mic.asked.load(Ordering::SeqCst));
                        logs::note("mic-open", json!({"ms": ms}));
                    }
                    let _ = blocks.send(block.to_vec());
                });
                match started {
                    Ok(open) => stream = Some(open),
                    Err(e) => {
                        if !self.failed.swap(true, Ordering::SeqCst) {
                            eprintln!("microphone: {e}");
                        }
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                }
                self.failed.store(false, Ordering::SeqCst);
            } else if !self.wanted() && stream.is_some() {
                stream = None;
                self.live.store(false, Ordering::SeqCst);
                self.level.store(0, Ordering::Relaxed);
                let _ = send.send(Vec::new());
                logs::note("mic-closed", json!({}));
            }
            std::thread::park_timeout(Duration::from_millis(100));
        }
    }

    fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed) as u32)
    }
}

/// The listener behind the microphone's switch: nothing from a closed or an earlier
/// opening is transcribed or acted on.
pub struct Gated<L> {
    inner: L,
    mic: Arc<Mic>,
    since: u64,
}

impl<L: ears::Listener> Gated<L> {
    pub fn new(inner: L, mic: Arc<Mic>) -> Self {
        Gated { inner, mic, since: 0 }
    }

    fn open(&self) -> bool {
        self.mic.wanted() && self.mic.opened.load(Ordering::SeqCst) == self.since
    }
}

impl<L: ears::Listener> ears::Listener for Gated<L> {
    fn transcribe(&mut self, audio: &[f32]) -> String {
        if self.open() {
            self.inner.transcribe(audio)
        } else {
            String::new()
        }
    }

    fn speech(&mut self, utterance: u64) {
        self.since = self.mic.opened.load(Ordering::SeqCst);
        if self.open() {
            self.inner.speech(utterance);
        }
    }

    fn patience(&self, words: &str) -> u32 {
        self.inner.patience(words)
    }

    fn guess(&mut self, utterance: u64, words: &str) {
        if self.open() {
            self.inner.guess(utterance, words);
        }
    }

    fn done(&mut self, utterance: u64, words: &str) {
        if self.open() {
            self.inner.done(utterance, words);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Kind {
    #[default]
    Idle,
    Hearing,
    Working,
    Done,
    Confirm,
    Notice,
}

#[derive(Clone, Default)]
struct State {
    kind: Kind,
    title: String,
    detail: String,
    icon: &'static str,
    meta: String,
    seconds: f64,
    born: f64,
    until: Option<f64>,
}

#[derive(Clone, Copy, PartialEq)]
enum Button {
    Mic,
    Cancel,
}

enum Input {
    Down,
    Move,
    Up,
    Leave,
    Char(char),
    Blur,
    Toggle,
    Show,
    Menu,
    Tray,
    Taskbar,
}

thread_local!(static INPUTS: RefCell<Vec<Input>> = const { RefCell::new(Vec::new()) });

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let input = match message {
        WM_LBUTTONDOWN => Input::Down,
        WM_MOUSEMOVE => Input::Move,
        WM_LBUTTONUP => Input::Up,
        LEAVE => Input::Leave,
        WM_CHAR => match char::from_u32(wparam.0 as u32) {
            Some(c) => Input::Char(c),
            None => return LRESULT(0),
        },
        WM_KILLFOCUS => Input::Blur,
        WM_HOTKEY => Input::Toggle,
        SHOW => Input::Show,
        WM_RBUTTONUP => Input::Menu,
        TRAY => match lparam.0 as u32 {
            WM_LBUTTONUP => Input::Tray,
            WM_RBUTTONUP => Input::Menu,
            BALLOON_CLICK => Input::Show,
            _ => return LRESULT(0),
        },
        // Explorer restarted and forgot every tray icon
        m if m == taskbar_created() => Input::Taskbar,
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    };
    INPUTS.with(|q| q.borrow_mut().push(input));
    LRESULT(0)
}

fn taskbar_created() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// A layered, topmost window that never takes focus and is left out of captures.
fn window(extra: WINDOW_EX_STYLE) -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("theatr-pill"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class); // a second registration just fails
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | extra,
            w!("theatr-pill"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )?;
        if std::env::var_os("VOICE_CAPTURABLE").is_none() {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        Ok(hwnd)
    }
}

struct Drag {
    from: (i32, i32),
    at: (f32, f32),
    moved: bool,
    trail: Vec<(f64, i32, i32)>,
}

struct Mark {
    rect: [i32; 4],
    colour: glass::Colour,
    until: f64,
    grow: Spring,
    alpha: f32,
}

struct Material {
    key: (usize, usize, u32, bool, bool, u32),
    shadow: Canvas,
    pad: i32,
    body: Canvas,
}

struct Pill {
    agent: Option<Arc<Agent>>,
    mic: Arc<Mic>,
    hwnd: HWND,
    mark_hwnd: HWND,
    clock: Instant,
    scale: f32,
    theme: Theme,
    theme_at: f64,
    motion: bool,
    work: RECT,
    canvas: (usize, usize),
    px: Spring,
    py: Spring,
    at_bottom: bool,
    width: Spring,
    height: Spring,
    press: Spring, // thousandths
    state: State,
    mark: Option<Mark>,
    typed: String,
    typing: bool,
    words: String,
    spoke_at: Option<f64>,                                // ms
    acted: Option<(String, String, Option<f64>, String)>, // action, target, seconds, say
    pressed: Option<Button>,
    hover: Option<Button>,
    buttons: Vec<(Button, [f32; 4])>,
    over: bool,
    active_at: f64,
    drag: Option<Drag>,
    backdrop: Option<Canvas>,
    backdrop_key: [i32; 4],
    backdrop_at: f64,
    backdrop_generation: u32,
    material: Option<Material>,
    text: Type,
    dirty: bool,
    visible: bool,
    drawn_live: bool,
    last: f64,
    escape_down: bool,
    in_corner: bool,   // so that one visit to the corner stops once
    cancelled_at: f64, // the Esc that called something off must not also hide
    open: bool,
    peeking: bool,                             // shown by the agent while hidden: goes away again by itself
    wanted: String,                            // the shortcut in Settings
    bound: Option<&'static str>,               // the one that is registered
    settings_seen: Option<Option<SystemTime>>, // None until first read
    tray: Option<Tray>,
    tray_clicked: f64,
}

impl Pill {
    fn new(agent: Option<Arc<Agent>>, mic: Arc<Mic>, hwnd: HWND, mark_hwnd: HWND, theme: Theme, scale: f32) -> Pill {
        let mut work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut work as *mut RECT as *mut _),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        let s = |v: f32| (v * scale).round();
        Pill {
            agent,
            mic,
            hwnd,
            mark_hwnd,
            clock: Instant::now(),
            scale,
            theme,
            theme_at: 0.0,
            motion: glass::motion_allowed(),
            work,
            canvas: (s(560.0) as usize, s(260.0) as usize),
            px: Spring::new((work.left + work.right) as f32 / 2.0, 0.4, 0.3),
            py: Spring::new(work.top as f32 + s(12.0), 0.4, 0.3),
            at_bottom: false,
            width: Spring::new(s(WIDE), 0.34, 0.3),
            height: Spring::new(s(ROW), 0.34, 0.3),
            press: Spring::new(1000.0, 0.14, 0.5),
            state: State::default(),
            mark: None,
            typed: String::new(),
            typing: false,
            words: String::new(),
            spoke_at: None,
            acted: None,
            pressed: None,
            hover: None,
            buttons: Vec::new(),
            over: false,
            active_at: 0.0,
            drag: None,
            backdrop: None,
            backdrop_key: [0; 4],
            backdrop_at: 0.0,
            backdrop_generation: 0,
            material: None,
            text: Type::new(),
            dirty: true,
            visible: true,
            drawn_live: false,
            last: 0.0,
            escape_down: false,
            in_corner: false,
            cancelled_at: -1.0,
            open: true,
            peeking: false,
            wanted: SHORTCUTS[0].into(),
            bound: Some(SHORTCUTS[0]),
            settings_seen: None,
            tray: None,
            tray_clicked: -1.0,
        }
    }

    fn s(&self, v: f32) -> f32 {
        (v * self.scale).round()
    }

    fn now(&self) -> f64 {
        self.clock.elapsed().as_secs_f64()
    }

    // ------------------------------------------------------------------ states
    fn show(&mut self, mut state: State, lifetime: f64) {
        let now = self.now();
        state.born = now;
        let life = if lifetime > 0.0 { lifetime } else { state.seconds };
        state.until = (life > 0.0).then_some(now + life);
        // anything the agent is doing, above all a warning, must be on screen
        if state.kind != Kind::Idle && !self.visible {
            self.set_visible(true);
            self.peeking = true;
        }
        self.state = state;
        self.dirty = true;
        self.active_at = now;
        self.sync_mic();
    }

    fn say(&mut self, kind: Kind, title: impl Into<String>, detail: &str, icon: &'static str, lifetime: f64) {
        self.show(State { kind, title: title.into(), detail: detail.into(), icon, ..Default::default() }, lifetime);
    }

    fn handle(&mut self, data: &Value) {
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_string();
        let rect = || -> Option<[i32; 4]> { serde_json::from_value(data["box"].clone()).ok() };
        let t = data["t"].as_f64().unwrap_or_else(now_ms);
        let voiced = self.mic.voiced_ms.load(Ordering::Relaxed) as f64;
        let heard_at = if t - voiced < 10_000.0 { voiced } else { t };
        // Put away, it stays away: only a reminder coming due brings it up, and late
        // words from a task that was stopped do not.
        if !self.visible && self.tray.is_some() && text("event") != "notify" {
            return;
        }
        match text("event").as_str() {
            "heard" => {
                self.typing = false;
                self.words = text("words");
                if data["final"].as_bool() == Some(true) {
                    self.spoke_at = Some(t);
                    self.say(Kind::Working, self.words.clone(), "", "spin", 8.0);
                } else {
                    self.spoke_at = Some(heard_at);
                    self.say(Kind::Hearing, self.words.clone(), "", "wave", 6.0);
                }
            }
            "final" => {
                self.spoke_at = Some(heard_at);
                if self.state.kind == Kind::Hearing {
                    self.say(Kind::Working, self.words.clone(), "", "spin", 8.0);
                }
            }
            "step" => {
                let title = text("say");
                if !title.is_empty() {
                    self.say(Kind::Working, title, "", "spin", 16.0);
                }
            }
            "acting" => {
                let target = text("target");
                let took = self.spoke_at.map(|at| (t - at) / 1000.0);
                self.acted = Some((text("action"), target, took, text("say")));
                if let Some(rect) = rect() {
                    self.highlight(rect, self.theme.ring, 0.5);
                }
            }
            "done" => {
                let Some((action, target, took, said)) = self.acted.clone() else { return };
                let title = if data["dry_run"].as_bool() == Some(true) {
                    format!("Dry run: {action} {target}")
                } else if !said.is_empty() {
                    said
                } else {
                    let past = match action.as_str() {
                        "click" => "Clicked",
                        "type" => "Typed into",
                        "press" => "Pressed",
                        "scroll" => "Scrolled",
                        other => other,
                    };
                    format!("{past} {target}")
                };
                let meta = took.filter(|t| (0.0..30.0).contains(t)).map(|t| format!("{t:.1} s"));
                let state = State {
                    kind: Kind::Done,
                    title: title.trim().to_string(),
                    detail: format!("“{}”", self.words),
                    icon: "check",
                    meta: meta.unwrap_or_default(),
                    ..Default::default()
                };
                self.show(state, 2.4);
            }
            "confirm" => {
                let seconds = data["seconds"].as_f64().unwrap_or(2.0);
                let state = State {
                    kind: Kind::Confirm,
                    title: format!("Click {}?", text("target")),
                    detail: format!("“{}”", self.words),
                    icon: "countdown",
                    seconds,
                    ..Default::default()
                };
                self.show(state, 0.0);
                if let Some(rect) = rect() {
                    self.highlight(rect, self.theme.warn, seconds);
                }
            }
            "planned" if data["action"].is_null() => {
                self.say(Kind::Notice, "Not found on screen", "Nothing done", "search", 2.4)
            }
            "dropped" => {
                self.mark_off();
                let reason = text("reason");
                let mut letters = reason.chars();
                let capital: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
                let shown = match reason.as_str() {
                    "words changed" => "You said something else",
                    "window changed" => "The window changed",
                    "you are using the mouse" => "You have the mouse",
                    "called off" => "Cancelled",
                    "control moved or gone, replanning" => "It moved, looking again",
                    _ => &capital,
                };
                self.say(Kind::Notice, shown, "Nothing done", "stop", 2.4);
            }
            // Thinking aloud: nothing to answer.
            "ignored" if matches!(self.state.kind, Kind::Hearing | Kind::Working) => self.show(State::default(), 0.0),
            // A "stop" overheard with nothing going on brings nothing up.
            "stopped" if self.visible => {
                self.mark_off();
                if data["held"] == true {
                    self.say(Kind::Notice, "Waiting", "Say go on, or what instead", "stop", 4.0);
                } else {
                    self.say(Kind::Notice, "Stopped", "", "stop", 1.4);
                }
            }
            // Something asked for that has no control to show: a time, a sum, a report.
            "answer" => {
                let state = State {
                    kind: Kind::Done,
                    title: text("title"),
                    detail: text("detail"),
                    icon: "check",
                    ..Default::default()
                };
                self.show(state, 8.0);
            }
            // A timer or reminder: heard of even with the pill put away.
            "notify" => {
                let (title, what) = (text("title"), text("text"));
                if let Some(tray) = &self.tray {
                    tray.balloon(&title, if what.is_empty() { "Your timer has finished." } else { &what });
                }
                self.say(Kind::Notice, title, &what, "check", 8.0);
            }
            "no-target-window" => self.say(Kind::Notice, "No window to act on", "", "search", 2.8),
            _ => {}
        }
    }

    // ------------------------------------------------------------------- input
    fn cursor_in_window(&self) -> (f32, f32) {
        let (x, y) = platform::cursor();
        let origin = self.capsule().1;
        ((x - origin.0) as f32, (y - origin.1) as f32)
    }

    fn button_at(&self, (x, y): (f32, f32)) -> Option<Button> {
        self.buttons.iter().find(|(_, r)| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]).map(|b| b.0)
    }

    fn input(&mut self, input: Input) {
        let now = self.now();
        match input {
            Input::Down => {
                let at = self.cursor_in_window();
                let [x, y, w, h] = self.capsule().0;
                self.pressed = self.button_at(at);
                self.peeking = false; // in use: it stays
                self.active_at = now;
                if self.pressed.is_some() {
                    self.press.target = 950.0; // answers on the way down
                } else if at.0 >= x as f32 && at.0 <= (x + w) as f32 && at.1 >= y as f32 && at.1 <= (y + h) as f32 {
                    let from = platform::cursor();
                    self.drag =
                        Some(Drag { from, at: (self.px.value, self.py.value), moved: false, trail: Vec::new() });
                }
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.dirty = true;
            }
            Input::Move => {
                let cursor = platform::cursor();
                let slop = self.s(6.0) as i32;
                if let Some(g) = &mut self.drag {
                    let (dx, dy) = (cursor.0 - g.from.0, cursor.1 - g.from.1);
                    if !g.moved && dx.abs() + dy.abs() < slop {
                        return;
                    }
                    g.moved = true;
                    // stays under the pointer
                    for (spring, value) in [(&mut self.px, g.at.0 + dx as f32), (&mut self.py, g.at.1 + dy as f32)] {
                        spring.target = value;
                        spring.snap();
                    }
                    g.trail.push((now, cursor.0, cursor.1));
                    if g.trail.len() > 5 {
                        g.trail.remove(0);
                    }
                    self.dirty = true;
                } else {
                    let hover = self.button_at(self.cursor_in_window());
                    if !self.over {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            dwHoverTime: 0,
                        };
                        unsafe {
                            let _ = TrackMouseEvent(&mut track);
                        }
                    }
                    if hover != self.hover || !self.over {
                        (self.hover, self.over, self.dirty) = (hover, true, true);
                    }
                }
            }
            Input::Leave => {
                (self.hover, self.over, self.dirty) = (None, false, true);
                self.active_at = now;
            }
            Input::Up => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (drag, pressed) = (self.drag.take(), self.pressed.take());
                self.press.target = 1000.0;
                self.dirty = true;
                if let Some(drag) = drag {
                    if drag.moved {
                        self.settle(&drag.trail);
                    } else {
                        // the one time focus is taken: the user clicked to type.
                        // Note the window in front first; it stays the target.
                        platform::target_window(None);
                        unsafe {
                            let _ = SetForegroundWindow(self.hwnd);
                            let _ = SetFocus(Some(self.hwnd));
                        }
                        self.set_typing(true);
                    }
                } else if pressed.is_some() && pressed == self.button_at(self.cursor_in_window()) {
                    match pressed {
                        Some(Button::Mic) => self.toggle_mute(),
                        _ => self.halt(),
                    }
                }
            }
            Input::Char(c) => self.key(c),
            Input::Blur => self.set_typing(false),
            Input::Toggle => self.toggle(), // keyboard: no animation
            Input::Show => self.set_visible(true),
            Input::Menu => self.menu(),
            Input::Tray => {
                // the second half of a double click must not undo the first
                if now - self.tray_clicked > unsafe { GetDoubleClickTime() } as f64 / 1000.0 {
                    self.toggle();
                    self.tray_clicked = now;
                }
            }
            Input::Taskbar => {
                if let Some(tray) = &mut self.tray {
                    tray.add();
                }
            }
        }
    }

    /// Carry the flick's momentum to the nearest of six resting places.
    fn settle(&mut self, trail: &[(f64, i32, i32)]) {
        let (mut vx, mut vy) = (0.0, 0.0);
        if let (Some(first), Some(last)) = (trail.first(), trail.last()) {
            if trail.len() > 1 && self.now() - last.0 < 0.08 {
                let span = (last.0 - first.0).max(1e-3) as f32;
                (vx, vy) = ((last.1 - first.1) as f32 / span, (last.2 - first.2) as f32 / span);
            }
        }
        let w = self.work;
        let (edge, half) = (self.s(12.0), self.s(WIDE) / 2.0);
        let x = self.px.value + vx * 0.2;
        let y = self.py.value + vy * 0.2;
        let columns = [w.left as f32 + edge + half, (w.left + w.right) as f32 / 2.0, w.right as f32 - edge - half];
        self.at_bottom = y > (w.top + w.bottom) as f32 / 2.0;
        self.px.target = columns.into_iter().min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())).unwrap_or(x);
        self.py.target = if self.at_bottom { w.bottom as f32 - edge - self.s(ROW) } else { w.top as f32 + edge };
        (self.px.velocity, self.py.velocity) = (vx, vy);
    }

    fn set_typing(&mut self, on: bool) {
        self.typing = on;
        self.active_at = self.now();
        self.dirty = true;
    }

    /// Keyboard input is never animated.
    fn key(&mut self, c: char) {
        match c {
            '\r' if !self.typed.trim().is_empty() => {
                let words = std::mem::take(&mut self.typed);
                if let Some(agent) = &self.agent {
                    // counts down from the top, so it never collides with spoken ids
                    static NUMBER: AtomicU64 = AtomicU64::new(u64::MAX);
                    agent.on_speech();
                    agent.on_guess(NUMBER.fetch_sub(1, Ordering::Relaxed), words.trim(), true);
                }
            }
            '\u{8}' => {
                self.typed.pop();
            }
            '\u{1b}' if !self.typed.is_empty() => self.typed.clear(),
            // Esc in the empty box puts the pill away, unless that Esc had a job
            '\u{1b}' => {
                if self.state.kind == Kind::Idle && self.now() - self.cancelled_at > 0.5 {
                    return self.hide();
                }
            }
            c if !c.is_control() => {
                if self.state.kind != Kind::Idle {
                    self.state = State::default();
                }
                self.typed.push(c);
            }
            _ => {}
        }
        self.set_typing(true);
    }

    fn halt(&mut self) {
        match &self.agent {
            Some(agent) => agent.halt(),
            None => self.handle(&json!({"event": "dropped", "reason": "called off"})),
        }
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        self.peeking = false;
        self.dirty = true;
        self.active_at = self.now();
        if !visible {
            (self.typing, self.over) = (false, false);
            (self.hover, self.pressed, self.drag) = (None, None, None);
        }
        if visible {
            (self.width.target, self.height.target) = self.layout(self.active_at);
            self.width.snap();
            self.height.snap();
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
            if visible {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            }
        }
        self.sync_mic();
    }

    /// Put the pill away on the person's say-so. Everything else stays running.
    fn hide(&mut self) {
        if self.tray.is_none() {
            self.open = false; // the demo: there would be no way back
            return;
        }
        // hand the keyboard back to the window it was taken from
        if unsafe { GetForegroundWindow() } == self.hwnd {
            if let Some(before) = platform::target_window(None) {
                unsafe {
                    let _ = SetForegroundWindow(HWND(before as *mut _));
                }
            }
        }
        // Put away means stop: nothing goes on out of sight.
        self.set_visible(false);
        if let Some(agent) = &self.agent {
            agent.halt();
        }
        self.state = State::default();
        let told = settings::dir().join("hide-hint-shown");
        if !told.exists() {
            let how = match self.bound {
                Some(k) => format!("Press {} or click the tray icon to bring it back.", shortcut_label(k)),
                None => "Click the tray icon to bring it back.".to_string(),
            };
            if let Some(tray) = &self.tray {
                tray.balloon("Theatr is still running", &format!("{how} The microphone is closed meanwhile."));
            }
            let _ = std::fs::create_dir_all(settings::dir());
            let _ = std::fs::write(told, "");
        }
    }

    fn toggle(&mut self) {
        if self.visible && !self.peeking {
            self.hide();
        } else {
            self.set_visible(true);
        }
    }

    fn toggle_mute(&mut self) {
        if self.mic.muted.fetch_xor(true, Ordering::SeqCst) {
            self.mic.asked.store(now_ms() as u64, Ordering::SeqCst);
        }
        self.mic.wake();
        if self.visible {
            self.show(State::default(), 0.0);
        }
        self.dirty = true;
    }

    /// Listening is what the shortcut turns on: a pill that is hidden, or only shows
    /// itself to say something, leaves the microphone closed.
    fn sync_mic(&self) {
        let asleep = !self.visible || self.peeking;
        if self.mic.asleep.swap(asleep, Ordering::SeqCst) != asleep {
            if !asleep {
                self.mic.asked.store(now_ms() as u64, Ordering::SeqCst);
            }
            self.mic.wake();
        }
    }

    /// Register the shortcut from Settings, or else the first other one that is free.
    fn bind(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), 1);
        }
        let wanted = SHORTCUTS.into_iter().find(|k| *k == self.wanted).unwrap_or(SHORTCUTS[0]);
        self.bound = std::iter::once(wanted).chain(SHORTCUTS).find(|k| {
            let (modifiers, key) = hotkey(k);
            unsafe { RegisterHotKey(Some(self.hwnd), 1, modifiers | MOD_NOREPEAT, key) }.is_ok()
        });
        if self.bound != Some(wanted) {
            let taken = shortcut_label(wanted);
            let instead = match self.bound {
                Some(k) => format!("Use {} to show or hide Theatr.", shortcut_label(k)),
                None => "Use the tray icon to show or hide Theatr.".to_string(),
            };
            eprintln!("{taken} is taken by another program. {instead}");
            if let Some(tray) = &self.tray {
                tray.balloon(&format!("{taken} is taken"), &instead);
                // Notifications may be silenced: the pill says it too.
                self.say(Kind::Notice, format!("{taken} is taken"), &instead, "stop", 8.0);
            }
        }
    }

    /// Pick up a changed shortcut or listening choice without a restart.
    fn reload(&mut self) {
        let seen = std::fs::metadata(settings::dir().join("settings.json")).and_then(|m| m.modified()).ok();
        if self.settings_seen == Some(seen) {
            return;
        }
        let first = self.settings_seen.is_none();
        self.settings_seen = Some(seen);
        let new = Settings::load();
        if first || new.shortcut != self.wanted {
            self.wanted = new.shortcut;
            self.bind();
        }
        self.dirty = true;
    }

    /// Keep the tray icon and its tooltip true to what the microphone is doing.
    fn sync_tray(&mut self) {
        let muted = self.muted();
        let asleep = self.mic.asleep.load(Ordering::Relaxed);
        let state = if muted {
            "paused"
        } else if self.mic.loading.load(Ordering::Relaxed) {
            "loading speech"
        } else if asleep {
            "microphone closed"
        } else {
            "listening"
        };
        let key = self.bound.map(|k| format!(" · {}", shortcut_label(k))).unwrap_or_default();
        if let Some(tray) = &mut self.tray {
            tray.set(format!("Theatr: {state}{key}"), muted || asleep);
        }
    }

    fn keys(&mut self, now: f64) {
        let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) as u16 & 0x8000 != 0 };
        let escape = down(VK_ESCAPE);
        let quit = platform::quit_keys();
        // The corner is a stop, not a way out: it calls off what is going on.
        let corner = platform::in_corner(platform::cursor());
        let going = matches!(self.state.kind, Kind::Confirm | Kind::Working)
            || self.agent.as_ref().is_some_and(|a| a.engaged());
        if corner && !self.in_corner && going {
            self.halt();
        }
        self.in_corner = corner;
        // Esc is read from every program, so all it may do is call things off.
        if escape && !self.escape_down && self.state.kind == Kind::Confirm {
            self.cancelled_at = now;
            self.halt(); // one Esc calls off a risky action
        }
        self.escape_down = escape;
        if quit && self.open {
            logs::note("quit", json!({"by": "Ctrl+Alt+Q"}));
            self.open = false;
        }
    }

    // ----------------------------------------------------------------- drawing
    fn muted(&self) -> bool {
        self.mic.muted.load(Ordering::Relaxed)
    }

    fn resting(&self, now: f64) -> bool {
        self.state.kind == Kind::Idle
            && !self.typing
            && self.typed.is_empty()
            && !self.over
            && self.drag.is_none()
            && now - self.active_at > REST_AFTER
    }

    /// Size the pill wants to be for the current state.
    fn layout(&self, now: f64) -> (f32, f32) {
        if self.state.kind == Kind::Confirm {
            return (self.s(WIDE), self.s(TALL));
        }
        let narrow = self.resting(now) || (self.state.kind == Kind::Idle && self.muted() && !self.typing);
        (self.s(if narrow { NARROW } else { WIDE }), self.s(ROW))
    }

    /// Where the pill sits: [x, y, w, h] inside the window, and the window on screen.
    fn capsule(&self) -> ([i32; 4], (i32, i32)) {
        let cw = self.canvas.0 as i32;
        let row = self.s(ROW);
        let w = self.width.value.max(row) as i32;
        let h = self.height.value.max(row) as i32;
        let (x, y) = ((cw - w) / 2, self.s(64.0) as i32); // room above for the shadow
        let grow = if self.at_bottom { h as f32 - row } else { 0.0 }; // bottom grows upward
        ([x, y, w, h], (self.px.value as i32 - cw / 2, (self.py.value - grow) as i32 - y))
    }

    fn refresh_backdrop(&mut self, now: f64) {
        if !self.theme.glass {
            if self.backdrop.take().is_some() {
                self.dirty = true;
            }
            return;
        }
        let ([x, y, w, h], origin) = self.capsule();
        let key = [origin.0 + x, origin.1 + y, w, h];
        // a resting pill looks behind itself less often
        let every = if self.resting(now) { 0.5 } else { 0.25 };
        let near = key.iter().zip(&self.backdrop_key).all(|(a, b)| (a - b).abs() < 8);
        if self.backdrop.is_some() && now - self.backdrop_at < every && near {
            return;
        }
        let Some(shot) = glass::capture(key[0], key[1], w as usize, h as usize) else { return };
        if self.backdrop.as_ref().is_none_or(|b| b.w != shot.w || b.px != shot.px) {
            self.backdrop = Some(shot);
            self.backdrop_generation += 1;
            self.dirty = true;
        }
        (self.backdrop_key, self.backdrop_at) = (key, now);
    }

    fn status_icon(&mut self, c: &mut Canvas, cx: f32, cy: f32, now: f64) {
        let (st, t) = (self.state.clone(), self.theme.clone());
        match st.icon {
            "spin" => glass::spinner(c, cx, cy, self.s(20.0), t.muted, t.chip, if self.motion { now } else { 0.0 }),
            "check" => {
                let age = ((now - st.born) / 0.28).min(1.0) as f32;
                let p = if self.motion { 1.0 - (1.0 - age).powi(3) } else { 1.0 };
                glass::check(c, cx, cy, self.s(24.0), [0; 4], t.muted, p);
            }
            "countdown" => {
                let left = ((st.until.unwrap_or(now) - now) / st.seconds).max(0.0) as f32;
                glass::countdown(c, cx, cy, self.s(22.0), t.warn, t.chip_hover, left);
            }
            "search" | "stop" => {
                let glyph = if st.icon == "search" { lucide::SEARCH } else { lucide::SQUARE };
                self.text.icon(c, glyph, self.s(19.0) as i32, cx, cy, t.muted);
            }
            _ if self.muted() => glass::waveform(c, cx, cy, self.s(22.0), alpha(t.muted, 150), 0.0, false),
            _ => {
                let live = self.motion && (st.kind == Kind::Hearing || self.mic.level() > LOUD);
                glass::waveform(c, cx, cy, self.s(22.0), if live { t.accent } else { t.muted }, now, live);
            }
        }
    }

    /// The whole window as one image.
    fn compose(&mut self, now: f64) -> Canvas {
        let ([x, y, w, h], _) = self.capsule();
        let (fw, fh) = (w as f32, h as f32);
        let radius = if fh > self.s(ROW + 8.0) { self.s(16.0) } else { (fh / 2.0).floor().min(self.s(24.0)) };
        // shadow and glass are the costly part, so keep them until they change
        let key = (w as usize, h as usize, radius as u32, self.theme.glass, self.theme.light, self.backdrop_generation);
        if self.material.as_ref().is_none_or(|m| m.key != key) {
            let (shadow, pad) = glass::shadow(key.0, key.1, radius, self.scale, self.theme.light);
            let body = glass::surface(self.backdrop.as_ref(), key.0, key.1, radius, &self.theme, self.scale);
            self.material = Some(Material { key, shadow, pad, body });
        }

        let mut fixed = Canvas::new(key.0, key.1); // buttons: never fade
        let mut words = Canvas::new(key.0, key.1); // content: arrives softly
        let cy = (self.s(ROW) / 2.0).floor();
        self.status_icon(&mut words, self.s(26.0), cy, now);

        self.buttons.clear();
        let offset = (x as f32, y as f32);
        self.round_button(&mut fixed, Button::Mic, fw - self.s(26.0), cy, offset);

        let t = self.theme.clone();
        let mut right = fw - self.s(54.0);
        if !self.state.meta.is_empty() {
            let px = self.s(12.0) as i32;
            let length = self.text.width(&self.state.meta, px, 400);
            self.text.draw(&mut words, &self.state.meta, px, 400, right - length, cy, t.muted);
            right -= length + self.s(10.0);
        }
        let narrow = fw < self.s(WIDE - 80.0);
        if self.state.kind == Kind::Idle && !narrow && !self.muted() && self.hover.is_none() {
            let hint = match self.bound {
                _ if !self.typed.is_empty() => "Enter",
                Some(k) => shortcut_label(k),
                None => "",
            };
            right = self.hint(&mut words, hint, right - self.s(4.0), cy) - self.s(10.0);
        }
        self.draw_text(&mut words, self.s(48.0), right, cy, narrow);

        if self.state.kind == Kind::Confirm && fh > self.s(ROW + 8.0) {
            self.confirm_row(&mut words, fw, offset);
        }

        // content arrives through a short blur; the surface keeps moving under it
        let p = if self.motion && self.state.kind != Kind::Idle {
            ((now - self.state.born) / 0.18).min(1.0) as f32
        } else {
            1.0
        };
        if p < 1.0 {
            words.soften(self.s(4.0) * (1.0 - p), p);
        }
        let mut image = Canvas::new(self.canvas.0, self.canvas.1);
        let Some(material) = &self.material else { return image };
        let mut pane = material.body.clone();
        pane.over(&words, 0, 0);
        pane.over(&fixed, 0, 0);
        let whole = [0.0, 0.0, fw, fh];
        for (i, pixel) in pane.px.iter_mut().enumerate() {
            let (px, py) = ((i % key.0) as f32 + 0.5, (i / key.0) as f32 + 0.5);
            let cover = glass::coverage(glass::round_rect(px, py, whole, radius));
            if cover < 1.0 {
                *pixel = pixel.map(|v| (v as f32 * cover) as u8);
            }
        }
        image.over(&material.shadow, x - material.pad, y - material.pad);
        image.over(&pane, x, y);
        image
    }

    fn draw_text(&mut self, c: &mut Canvas, left: f32, right: f32, cy: f32, narrow: bool) {
        let t = self.theme.clone();
        let st = self.state.clone();
        let room = (right - left).max(self.s(20.0));
        let px = self.s(14.0) as i32;
        if st.kind == Kind::Idle {
            let end = if !self.typed.is_empty() {
                let shown = self.text.fit(&self.typed, px, 600, room - self.s(4.0), true);
                self.text.draw(c, &shown, px, 600, left, cy, t.ink);
                left + self.text.width(&shown, px, 600)
            } else {
                // the pill's own tooltip: say what the button under the pointer does
                let label = if self.hover == Some(Button::Mic) {
                    match (self.muted(), narrow) {
                        (true, true) => "Resume",
                        (false, true) => "Pause",
                        (true, false) => "Resume listening",
                        (false, false) => "Pause listening",
                    }
                } else if self.muted() {
                    "Paused"
                } else if self.mic.loading.load(Ordering::Relaxed) {
                    "Loading speech…"
                } else if self.mic.failed.load(Ordering::Relaxed) {
                    "No microphone"
                } else if !self.peeking && !self.mic.live.load(Ordering::Relaxed) && self.tray.is_some() {
                    "Opening…"
                } else if self.agent.as_ref().is_some_and(|a| a.dictating()) {
                    if narrow {
                        "Dictating"
                    } else {
                        "Dictating · say “stop typing”"
                    }
                } else if narrow {
                    "Listening"
                } else {
                    PLACEHOLDER
                };
                let shown = self.text.fit(label, px, 400, room, false);
                self.text.draw(c, &shown, px, 400, left, cy, t.muted);
                left - self.s(2.0)
            };
            if self.typing {
                c.rect(
                    [end + self.s(1.0), cy - self.s(8.0), end + self.s(2.0) + 1.0, cy + self.s(8.0) + 1.0],
                    0.0,
                    t.accent,
                );
            }
            return;
        }
        if st.kind == Kind::Hearing {
            let shown = self.text.fit(&st.title, px, 400, room, true);
            self.text.draw(c, &shown, px, 400, left, cy, t.muted);
            return;
        }
        let title = self.text.fit(&st.title, px, 600, room, st.kind == Kind::Working);
        self.text.draw(c, &title, px, 600, left, cy, t.ink);
        let after = left + self.text.width(&title, px, 600) + self.s(8.0);
        if !st.detail.is_empty() && right - after > self.s(40.0) {
            let shown = self.text.fit(&st.detail, px, 400, right - after, false);
            self.text.draw(c, &shown, px, 400, after, cy, t.muted);
        }
    }

    /// Small muted text ending at `right`; returns where it starts.
    fn hint(&mut self, c: &mut Canvas, label: &str, right: f32, cy: f32) -> f32 {
        let px = self.s(12.0) as i32;
        let length = self.text.width(label, px, 400);
        self.text.draw(c, label, px, 400, right - length, cy, self.theme.muted);
        right - length
    }

    fn confirm_row(&mut self, c: &mut Canvas, w: f32, offset: (f32, f32)) {
        let t = self.theme.clone();
        let top = self.s(ROW);
        let cy = top + ((self.s(TALL) - top) / 2.0).floor();
        c.rect([0.0, top, w, top + self.s(1.0).max(1.0)], 0.0, t.line);
        let px = self.s(12.0) as i32;
        self.text.draw(c, "Move the mouse or say “stop” to cancel", px, 400, self.s(14.0), cy, t.muted);
        let k = self.pressed_scale(Button::Cancel);
        let (bw, bh) = (self.s(100.0) * k, self.s(32.0) * k);
        let cx = w - self.s(58.0);
        let r = [cx - bw / 2.0, cy - bh / 2.0, cx + bw / 2.0, cy + bh / 2.0];
        let fill = if self.hover == Some(Button::Cancel) { t.chip_hover } else { t.chip };
        c.rect(r, self.s(8.0), fill);
        let px = self.s(13.0) as i32;
        let length = self.text.width("Cancel", px, 600);
        self.text.draw(c, "Cancel", px, 600, cx - self.s(16.0) - length / 2.0, cy, t.ink);
        self.hint(c, "Esc", (cx + bw / 2.0 - self.s(12.0)).floor(), cy);
        let (x, y) = (offset.0 + cx, offset.1 + cy);
        self.buttons.push((Button::Cancel, [x - self.s(50.0), y - self.s(20.0), x + self.s(50.0), y + self.s(20.0)]));
    }

    fn pressed_scale(&self, button: Button) -> f32 {
        if self.pressed == Some(button) {
            self.press.value / 1000.0
        } else {
            1.0
        }
    }

    fn round_button(&mut self, c: &mut Canvas, button: Button, cx: f32, cy: f32, offset: (f32, f32)) {
        let k = self.pressed_scale(button);
        let off = self.muted();
        let t = &self.theme;
        let fill = if self.pressed == Some(button) || self.hover == Some(button) {
            t.chip_hover
        } else if off {
            t.chip
        } else {
            [0; 4]
        };
        let ink = if off { t.danger } else { t.ink };
        let (size, g, hit) = ((self.s(34.0) * k).floor(), (self.s(17.0) * k).floor(), self.s(21.0));
        c.disc(cx, cy, size / 2.0, fill);
        self.text.icon(c, if off { lucide::MIC_OFF } else { lucide::MIC }, g as i32, cx, cy, ink);
        let (x, y) = (offset.0 + cx, offset.1 + cy);
        self.buttons.push((button, [x - hit, y - hit, x + hit, y + hit]));
    }

    // -------------------------------------------------------- target highlight
    fn highlight(&mut self, rect: [i32; 4], colour: glass::Colour, seconds: f64) {
        let mut grow = Spring::new(if self.motion { 1040.0 } else { 1000.0 }, 0.22, 0.3);
        grow.target = 1000.0;
        let until = self.now() + seconds;
        self.mark = Some(Mark { rect, colour, until, grow, alpha: 0.0 });
        unsafe {
            let _ = ShowWindow(self.mark_hwnd, SW_SHOWNA);
            // Above menus and popups. The pointer sees this and goes back on top of it.
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let _ = SetWindowPos(self.mark_hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
    }

    fn mark_off(&mut self) {
        self.mark = None;
        unsafe {
            let _ = ShowWindow(self.mark_hwnd, SW_HIDE);
        }
    }

    /// The ring around what is about to be used; the pill names it.
    fn mark_image(&mut self, m: &Mark) -> (Canvas, i32, i32) {
        let k = m.grow.value / 1000.0;
        let w = ((m.rect[2] - m.rect[0]) as f32 + self.s(6.0)) * k;
        let h = ((m.rect[3] - m.rect[1]) as f32 + self.s(6.0)) * k;
        let (ring, pad) = glass::ring(w as usize, h as usize, self.s(7.0), m.colour, self.scale);
        let x = (m.rect[0] + m.rect[2]) / 2 - w as i32 / 2 - pad;
        let y = (m.rect[1] + m.rect[3]) / 2 - h as i32 / 2 - pad;
        (ring, x, y)
    }

    fn draw_mark(&mut self, now: f64, dt: f32) {
        let Some(mut m) = self.mark.take() else { return };
        let leaving = now > m.until;
        let before = (m.alpha, m.grow.value);
        m.alpha = (m.alpha + dt / if leaving { -0.09 } else { 0.12 }).clamp(0.0, 1.0); // exits faster
        if leaving && m.alpha == 0.0 {
            return self.mark_off();
        }
        m.grow.step(dt);
        if before != (m.alpha, m.grow.value) {
            let (image, x, y) = self.mark_image(&m);
            glass::paint(self.mark_hwnd, &image, x, y, (255.0 * m.alpha) as u8);
        }
        self.mark = Some(m);
    }

    // -------------------------------------------------------------------- loop
    /// One frame. Returns how long it may sleep, in milliseconds.
    fn tick(&mut self) -> u32 {
        let now = self.now();
        let dt = (now - self.last).min(0.05) as f32;
        self.last = now;
        if self.state.until.is_some_and(|until| now > until) {
            self.show(State::default(), 0.0);
        }
        self.keys(now);
        let engaged = self.agent.as_ref().is_some_and(|a| a.engaged());
        if self.peeking
            && self.state.kind == Kind::Idle
            && !engaged
            && !self.typing
            && !self.over
            && self.drag.is_none()
        {
            self.set_visible(false);
        }
        if now - self.theme_at > 2.0 {
            // follows Windows settings live
            if self.tray.is_some() {
                self.reload();
            }
            let theme = Theme::system();
            self.theme_at = now;
            if theme != self.theme {
                (self.theme, self.dirty) = (theme, true);
            }
        }
        self.sync_mic();
        self.sync_tray();
        let live = self.mic.live.load(Ordering::Relaxed);
        if live != self.drawn_live {
            (self.drawn_live, self.dirty) = (live, true);
        }
        (self.width.target, self.height.target) = self.layout(now);
        let motion = self.motion;
        let mut moving = self.press.moving();
        self.press.step(dt);
        for spring in [&mut self.width, &mut self.height, &mut self.px, &mut self.py] {
            moving |= spring.moving();
            if motion {
                spring.step(dt);
            } else {
                spring.snap();
            }
        }
        let st = &self.state;
        // nothing is drawn while hidden, so nothing is worth waking up for
        moving &= self.visible;
        let live = self.visible
            && (matches!(st.kind, Kind::Working | Kind::Confirm | Kind::Hearing)
                || self.mic.level() > LOUD
                || (st.kind != Kind::Idle && now - st.born < 0.35));
        if self.visible {
            self.refresh_backdrop(now);
            if self.dirty || moving || live {
                let image = self.compose(now);
                let (x, y) = self.capsule().1;
                glass::paint(self.hwnd, &image, x, y, 255);
                self.dirty = false;
            }
        }
        self.draw_mark(now, dt);
        // rests when nothing moves; input and agent events wake it at once
        let marking = self.mark.as_ref().is_some_and(|m| m.alpha < 1.0 || m.grow.moving() || now > m.until);
        if moving || live || marking || self.drag.is_some() {
            14
        } else if self.visible {
            60
        } else {
            100 // still quick enough for Esc and the kill switch
        }
    }

    fn run(&mut self, events: Receiver<Value>, mut script: impl FnMut(&mut Pill) -> bool) {
        while self.open && script(self) {
            while let Ok(event) = events.try_recv() {
                self.handle(&event);
            }
            let wait = self.tick();
            unsafe {
                MsgWaitForMultipleObjects(None, false, wait, QS_ALLINPUT);
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            for input in INPUTS.take() {
                self.input(input);
            }
        }
        self.halt_quietly();
    }

    fn halt_quietly(&self) {
        if let Some(agent) = &self.agent {
            agent.halt();
        }
    }
}

fn open(agent: Option<Arc<Agent>>, mic: Arc<Mic>, hidden: bool) -> windows::core::Result<Pill> {
    let hwnd = window(WINDOW_EX_STYLE(0))?;
    let mark = window(WS_EX_TRANSPARENT)?;
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let mut pill = Pill::new(agent, mic, hwnd, mark, Theme::system(), scale);
    pill.visible = !hidden;
    if !hidden {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
    }
    Ok(pill)
}

/// Run the pill and tray icon for a live agent until the user quits.
/// It starts hidden in the tray.
pub fn run(agent: Arc<Agent>, mic: Arc<Mic>) -> windows::core::Result<()> {
    let source = agent.subscribe();
    // The pill stays away until it is called for.
    let mut pill = open(Some(agent), mic, true)?;
    let mut tray = Tray::new(pill.hwnd);
    tray.add();
    pill.tray = Some(tray);
    // Registered, not polled, so the window in front never gets the keystroke.
    pill.reload();
    pill.sync_mic();
    let (send, events) = channel();
    let target = pill.hwnd.0 as isize;
    std::thread::spawn(move || {
        for event in source {
            if send.send(event).is_err() {
                break;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), WAKE, WPARAM(0), LPARAM(0));
            }
        }
    });
    pill.run(events, |_| true);
    if let Some(tray) = &pill.tray {
        tray.remove();
    }
    Ok(())
}

const TRAY: u32 = WM_APP + 20;
const SHOW: u32 = WM_APP + 21;
const BALLOON_CLICK: u32 = WM_USER + 5; // NIN_BALLOONUSERCLICK

/// The shortcut's modifiers and key.
fn hotkey(shortcut: &str) -> (HOT_KEY_MODIFIERS, u32) {
    let modifiers = match shortcut {
        "ctrl+alt+space" => MOD_CONTROL | MOD_ALT,
        "ctrl+shift+space" => MOD_CONTROL | MOD_SHIFT,
        _ => MOD_ALT,
    };
    (modifiers, VK_SPACE.0 as u32)
}

/// Copy into a fixed, zero-terminated field.
fn put(to: &mut [u16], text: &str) {
    let room = to.len() - 1;
    to.fill(0);
    for (to, from) in to[..room].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

/// Our icon by the clock.
struct Tray {
    data: NOTIFYICONDATAW,
    icons: [HICON; 2], // listening, paused
}

impl Tray {
    fn new(hwnd: HWND) -> Tray {
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
        let icons = [icon::hicon(size, false), icon::hicon(size, true)];
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            hIcon: icons[0],
            ..Default::default()
        };
        put(&mut data.szTip, "Theatr");
        Tray { data, icons }
    }

    fn add(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &self.data);
        }
    }

    fn remove(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }

    /// Talks to Explorer only when something changed.
    fn set(&mut self, tip: String, paused: bool) {
        let mut next = self.data;
        put(&mut next.szTip, &tip);
        next.hIcon = self.icons[paused as usize];
        if next.szTip != self.data.szTip || next.hIcon != self.data.hIcon {
            self.data = next;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data);
            }
        }
    }

    fn balloon(&self, title: &str, text: &str) {
        let mut data = self.data;
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        put(&mut data.szInfoTitle, title);
        put(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

/// Is Theatr already running? If so, and `show`, bring its pill forward.
pub fn already_running(show: bool) -> bool {
    unsafe {
        // the handle is kept until the process ends
        let _ = CreateMutexW(None, false, w!("Local\\theatr-agent"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        let mut after = None;
        while let Ok(other) = FindWindowExW(None, after, w!("theatr-pill"), None) {
            if show {
                let _ = PostMessageW(Some(other), SHOW, WPARAM(0), LPARAM(0));
            }
            after = Some(other);
        }
    }
    true
}

impl Pill {
    /// Right click on the tray icon or the pill: the one place every screen is
    /// opened from, and where Theatr is quit.
    fn entries(&self) -> menu::Menu {
        let item = |id, label, keys, apart| menu::Item { id, label, keys, apart };
        let keys = self.bound.map_or("", shortcut_label);
        let show = if self.visible { "Hide pill" } else { "Show pill" };
        let listen = if self.muted() { "Resume listening" } else { "Pause listening" };
        // said only when it is not simply listening
        let state = if self.muted() {
            Some("Paused")
        } else if self.mic.loading.load(Ordering::Relaxed) {
            Some("Loading speech")
        } else if self.mic.asleep.load(Ordering::Relaxed) {
            Some("Microphone off")
        } else {
            None
        };
        menu::Menu {
            state,
            items: vec![
                item(1, show, keys, false),
                item(6, listen, "", false),
                item(2, "Settings", "", true),
                item(5, "Quit Theatr", "Ctrl+Alt+Q", true),
            ],
        }
    }

    fn menu(&mut self) {
        let before = platform::target_window(None); // remember what was in front
        let entries = self.entries();
        // give the keyboard back, unless it has already gone elsewhere
        let restore = || {
            if let Some(before) = before {
                unsafe {
                    let _ = SetForegroundWindow(HWND(before as *mut _));
                }
            }
        };
        match entries.open(&mut self.text, &Theme::system(), self.scale) {
            menu::Outcome::Picked(1) => {
                restore();
                if self.visible {
                    self.hide();
                } else {
                    self.set_visible(true);
                }
            }
            menu::Outcome::Picked(6) => {
                restore();
                self.toggle_mute();
            }
            menu::Outcome::Picked(2) => app_win::show_screen("settings", w!("Theatr settings")),
            menu::Outcome::Picked(5) => {
                logs::note("quit", json!({"by": "tray menu"}));
                self.open = false;
            }
            menu::Outcome::Escaped => restore(),
            _ => {}
        }
        self.dirty = true;
    }
}

// ------------------------------------------------------------------------ demo

const STEPS: [&str; 10] =
    ["ready", "typing", "hearing", "working", "done", "confirm", "notice", "rest", "paused", "hint"];

/// Put the pill into one of its states with made-up content.
fn pose(pill: &mut Pill, step: &str, target: [i32; 4]) {
    let now = now_ms();
    pill.typing = false;
    pill.typed.clear();
    pill.hover = None;
    pill.mic.muted.store(false, Ordering::Relaxed);
    pill.show(State::default(), 0.0);
    match step {
        "typing" => {
            pill.typed = "open settings".into();
            pill.typing = true;
        }
        "hearing" => pill.handle(&json!({"event": "heard", "words": "click the save", "final": false, "t": now})),
        "working" => pill.handle(&json!({"event": "heard", "words": "click the save button", "final": true, "t": now})),
        "done" => {
            pill.words = "click save".into();
            pill.spoke_at = Some(now - 400.0);
            pill.handle(&json!({"event": "acting", "action": "click", "target": "Save", "box": target, "t": now}));
            pill.handle(&json!({"event": "done", "dry_run": false, "t": now}));
        }
        "confirm" => {
            pill.words = "delete the file".into();
            pill.handle(&json!({"event": "confirm", "target": "Delete", "box": target, "seconds": 2, "t": now}));
        }
        "notice" => pill.handle(&json!({"event": "planned", "action": null, "t": now})),
        "rest" => pill.active_at = pill.now() - REST_AFTER - 1.0,
        "paused" => pill.mic.muted.store(true, Ordering::Relaxed),
        "hint" => pill.hover = Some(Button::Mic),
        _ => {}
    }
}

/// Every state in turn with no models loaded, then idle until closed or `limit`.
pub fn demo(limit: Option<f64>) -> windows::core::Result<()> {
    let mut pill = open(None, Arc::default(), false)?;
    let w = pill.work;
    let (cx, cy) = ((w.left + w.right) / 2, (w.top + w.bottom) / 2);
    let target = [cx - 50, cy - 16, cx + 50, cy + 16];
    let mut shown = 0;
    let (_keep, events) = channel();
    pill.run(events, move |pill| {
        let now = pill.now();
        if shown < STEPS.len() && now >= shown as f64 * 2.6 {
            println!("{}", STEPS[shown]);
            pose(pill, STEPS[shown], target);
            shown += 1;
        }
        limit.is_none_or(|limit| now < limit)
    });
    Ok(())
}

/// Save every state as a PNG over a fixed backdrop, without opening a window on screen.
pub fn snapshots(dir: &Path, light: bool, scale: f32) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    std::fs::create_dir_all(dir)?;
    let mut pill = Pill::new(None, Arc::default(), HWND::default(), HWND::default(), Theme::of(light, true), scale);
    pill.motion = false;
    for step in STEPS {
        pose(&mut pill, step, [0, 0, 100, 32]);
        let now = pill.now() + 0.6;
        pill.state.until = pill.state.until.map(|_| now + pill.state.seconds.max(1.0) * 0.7);
        (pill.width.target, pill.height.target) = pill.layout(now);
        pill.width.snap();
        pill.height.snap();
        let [x, y, w, h] = pill.capsule().0;
        // the same stripes the comparison script draws for the Python version
        let mut back = Canvas::new(pill.canvas.0, pill.canvas.1);
        for (i, p) in back.px.iter_mut().enumerate() {
            let bx = i % pill.canvas.0;
            *p = [[70, 110, 190, 255], [220, 150, 90, 255], [235, 235, 230, 255]][bx / 90 % 3];
        }
        let mut crop = Canvas::new(w as usize, h as usize);
        for row in 0..h as usize {
            let from = (y as usize + row) * back.w + x as usize;
            crop.px[row * crop.w..(row + 1) * crop.w].copy_from_slice(&back.px[from..from + crop.w]);
        }
        pill.backdrop = Some(crop);
        pill.backdrop_generation += 1;
        let image = pill.compose(now);
        back.over(&image, 0, 0);
        glass::save_png(&dir.join(format!("{step}.png")), &back)?;
        if let Some(mut m) = pill.mark.take() {
            (m.rect, m.grow.value) = ([40, 30, 140, 62], 1000.0);
            let (ring, ..) = pill.mark_image(&m);
            let mut back = Canvas::new(ring.w, ring.h);
            back.px.fill([60, 60, 66, 255]);
            back.over(&ring, 0, 0);
            glass::save_png(&dir.join(format!("{step}-mark.png")), &back)?;
        }
    }
    // the menu, as it opens beside the pointer: listening, then paused with Quit lit
    for (name, muted, lit) in [("menu", false, Some(0)), ("menu-paused", true, Some(4))] {
        pill.mic.muted.store(muted, Ordering::Relaxed);
        let menu = pill.entries();
        let (image, _) = menu.draw(&mut pill.text, &pill.theme, scale, lit, false, None);
        let mut back = Canvas::new(image.w, image.h);
        let ground = if light { [200, 206, 216, 255] } else { [52, 58, 70, 255] };
        back.px.fill(ground);
        back.over(&image, 0, 0);
        glass::save_png(&dir.join(format!("{name}.png")), &back)?;
    }
    println!("saved {}", dir.display());
    Ok(())
}

#[cfg(test)]
mod pass_through_tests {
    use super::*;
    use windows::Win32::Foundation::{COLORREF, POINT};

    #[test]
    fn every_shortcut_is_distinct() {
        let keys = SHORTCUTS.map(|k| hotkey(k).0 .0);
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
    }

    #[test]
    fn hidden_means_deaf_but_the_mute_choice_is_kept() {
        let mic = Mic::default();
        assert!(mic.hear(&[0.1]));
        mic.asleep.store(true, Ordering::SeqCst);
        assert!(!mic.hear(&[0.1]));
        assert!(!mic.muted.load(Ordering::Relaxed));
        mic.asleep.store(false, Ordering::Relaxed);
        assert!(mic.hear(&[0.1]));
    }

    #[test]
    #[ignore = "shows a small square on screen for a moment"]
    fn what_is_under_the_pill_can_be_reached() {
        let pill = window(WINDOW_EX_STYLE(0)).unwrap();
        let hit = || unsafe { WindowFromPoint(POINT { x: 350, y: 350 }) };
        unsafe {
            SetLayeredWindowAttributes(pill, COLORREF(0), 255, LWA_ALPHA).unwrap();
            SetWindowPos(pill, Some(HWND_TOPMOST), 300, 300, 100, 100, SWP_NOACTIVATE | SWP_SHOWWINDOW).unwrap();
        }
        assert_eq!(hit(), pill);
        {
            let _through = crate::platform::PassThrough::pill();
            assert_ne!(hit(), pill);
        }
        assert_eq!(hit(), pill);
        unsafe {
            let _ = DestroyWindow(pill);
        }
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;
    use crate::ears::Listener;

    #[derive(Default)]
    struct Heard(usize);

    impl Listener for Heard {
        fn transcribe(&mut self, _: &[f32]) -> String {
            self.0 += 1;
            "open notepad".into()
        }
        fn speech(&mut self, _: u64) {}
        fn patience(&self, _: &str) -> u32 {
            300
        }
        fn guess(&mut self, _: u64, _: &str) {
            self.0 += 1;
        }
        fn done(&mut self, _: u64, _: &str) {
            self.0 += 1;
        }
    }

    #[test]
    fn nothing_from_a_closed_or_earlier_opening_is_transcribed() {
        let mic = Arc::new(Mic::default());
        let mut gate = Gated::new(Heard::default(), mic.clone());
        mic.opened.store(1, Ordering::SeqCst);
        gate.speech(1);
        assert_eq!(gate.transcribe(&[0.0]), "open notepad");
        mic.asleep.store(true, Ordering::SeqCst);
        gate.speech(2);
        assert_eq!(gate.transcribe(&[0.0]), "");
        gate.done(2, "late");
        // Opened again: what was heard before still does not count.
        mic.asleep.store(false, Ordering::SeqCst);
        mic.opened.store(2, Ordering::SeqCst);
        assert_eq!(gate.transcribe(&[0.0]), "");
        gate.done(1, "late");
        assert_eq!(gate.inner.0, 1);
    }

    /// Whether the Windows audio system shows this process recording right now.
    fn in_use() -> bool {
        use windows::core::Interface;
        use windows::Win32::Media::Audio::*;
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole).unwrap();
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).unwrap();
            let sessions = manager.GetSessionEnumerator().unwrap();
            (0..sessions.GetCount().unwrap()).any(|i| {
                let session: IAudioSessionControl2 = sessions.GetSession(i).unwrap().cast().unwrap();
                session.GetProcessId().ok() == Some(std::process::id())
                    && session.GetState().ok() == Some(AudioSessionStateActive)
            })
        }
    }

    /// Opens the real microphone (nothing is kept) and shows the real pill.
    /// `THEATR_LIVE=1 cargo test --release shortcut_tests -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn the_shortcut_opens_and_closes_the_real_microphone() {
        assert!(crate::fence::on(), "set THEATR_LIVE");
        let mic = Arc::new(Mic::default());
        mic.asleep.store(true, Ordering::SeqCst);
        let (send, blocks) = channel();
        let held = mic.clone();
        std::thread::spawn(move || held.capture(send));
        let mut pill = open(None, mic.clone(), true).unwrap();
        pill.tray = Some(Tray::new(pill.hwnd));
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        let until_live = || {
            let start = Instant::now();
            while !mic.live.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(2));
            }
            (mic.live.load(Ordering::SeqCst), start.elapsed().as_millis())
        };

        // 20 quick presses end hidden, 21 end shown.
        for gap in [0, 5, 30, 120] {
            for _ in 0..20 {
                pill.input(Input::Toggle);
                wait(gap);
            }
            wait(600);
            let open = in_use();
            println!(
                "gap {gap} ms, 20 presses: visible {} live {} windows says recording {open}",
                pill.visible,
                mic.live.load(Ordering::SeqCst)
            );
            assert!(!pill.visible && !mic.live.load(Ordering::SeqCst) && !open);
        }
        pill.input(Input::Toggle);
        assert!(until_live().0 && pill.visible);
        wait(300);
        println!("shown: windows says recording {}", in_use());
        assert!(in_use());
        pill.input(Input::Toggle);
        wait(600);
        println!("hidden: windows says recording {}", in_use());
        assert!(!in_use());
        while blocks.try_recv().is_ok() {}
        wait(1000);
        let after = blocks.try_iter().count();
        println!("blocks in the second after hiding: {after}");
        assert_eq!(after, 0);

        let mut times = Vec::new();
        for _ in 0..12 {
            pill.input(Input::Toggle);
            let (live, ms) = until_live();
            assert!(live);
            times.push(ms);
            wait(150);
            pill.input(Input::Toggle);
            wait(400);
        }
        times.sort();
        println!("key to capturing: p50 {} ms, max {} ms", times[6], times[11]);

        // The person's Theatr holds Alt+Space while it runs: say so.
        pill.wanted = "alt+space".into();
        pill.bind();
        println!("bound {:?}, says {:?}", pill.bound, pill.state.title);
        unsafe {
            let _ = UnregisterHotKey(Some(pill.hwnd), 1);
        }
    }
}
