//! Listen, read, plan and act on separate threads. A newer item always replaces
//! an unread one, so nothing queues behind a slow model.
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::assistant::Task;
use crate::cursor::Cursor;
use crate::drive;
use crate::intent::{self, Kind, Media, Step, Verb, Volume, Who};
use crate::models::{Brain, Result, Speech};
use crate::planner::{self, Action, Command};
use crate::platform::{self, Control, Screen, Window};
use crate::settle::Watch;
use crate::tree::{Found, Tree};
use crate::vision::Vision;
use crate::{app_win, asked, choose, config, desktop, dictation, ears, files, know, models, shortcuts};
use crate::{harness, logs};

mod assist;
mod task;

pub const APP_TITLE: &str = "Agent Test App";
const STOP_WORDS: [&str; 4] = ["stop", "cancel that", "never mind", "stop writing"];
const CONFIRM: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_secs(4); // for a page or app just opened
const NEW_TAB: Step = Step::Keys("new tab", &[0x11, 0x54]);
const MEMORY: Duration = Duration::from_secs(20); // how long "a bit more" makes sense
const ANSWER_WAIT: Duration = Duration::from_secs(20); // for the answer to a question
const HOLD_SEEN: Duration = Duration::from_millis(1500); // anything found in a picture

#[derive(Clone, Default)]
pub struct Options {
    pub dry_run: bool,
    pub anywhere: bool,
    pub no_confirm: bool,
    pub sequential: bool,
    pub no_vision: bool,
    pub confirm_secs: u64,            // 0 means the usual 2
    pub allowed: Option<Vec<String>>, // act only in these programs, when in front
    pub history: bool,
}

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0
}

/// One-slot mailbox: a newer item replaces an unread one.
struct Latest<T> {
    item: Mutex<Option<T>>,
    ready: Condvar,
}

impl<T> Latest<T> {
    fn new() -> Self {
        Latest { item: Mutex::new(None), ready: Condvar::new() }
    }

    fn put(&self, item: T) {
        *self.item.lock().unwrap() = Some(item);
        self.ready.notify_one();
    }

    fn take(&self) -> T {
        let mut item = self.ready.wait_while(self.item.lock().unwrap(), |i| i.is_none()).unwrap();
        item.take().unwrap()
    }
}

/// One action in one window, already worked out.
/// What a request on screen came to.
enum Choice {
    /// With where it was found: "tree" or "model".
    Act(Command, &'static str),
    Ask(Vec<Control>),
    Nothing,
}

enum Worked {
    Do(Here),
    Asked,
    Nothing,
}

struct Here {
    window: Window,
    command: Command,
    seen: Option<Vec<u8>>, // pixels of a target found in a screenshot
    opens: bool,           // a file or folder to open, with a double click
}

/// What the model chose for words the grammar was unsure of.
enum Chosen {
    Here(Here),
    Steps(Vec<Step>),
    /// Only talk.
    Talk,
    /// A question was asked, or the words changed: nothing more to do with these.
    Asked,
}

enum Work {
    Here(Here),
    /// Things Windows can do without a look at the screen, in order.
    Steps(Vec<Step>),
    /// Something that takes looking, acting and checking, one step at a time.
    Task(harness::Goal),
}

/// A request stopped by "wait" or "no", kept for "go on" or a change to it.
struct Held {
    when: Instant,
    words: String,
    /// The steps not yet done, where it was a list of steps.
    steps: Vec<Step>,
}

struct Plan {
    version: u64,
    work: Work,
}

/// The text box used last: what "clear it" is about.
type Field = Option<(Window, Control)>;
type Outcome = std::result::Result<(), &'static str>;

#[derive(Default)]
struct Intent {
    version: u64,           // bumps when the words change
    held: Option<Plan>,     // planned from a guess, waiting for the words to be final
    finished: u64,          // newest version the speaker has finished
    current: (u64, String), // (utterance, words)
}

#[derive(Default)]
struct Snapshot {
    asked: u64,
    seen: u64,
    window: Option<Window>,
    tree: Arc<Tree>,
}

/// Counts one running task for as long as it is held.
pub(crate) struct Busy<'a>(&'a AtomicUsize);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Agent {
    options: Options,
    brain: Arc<Brain>,
    intent: Mutex<Intent>,
    version: AtomicU64, // mirror of intent.version for cheap checks
    snapshot: Mutex<Snapshot>,
    look: Condvar,  // a read was asked for
    fresh: Condvar, // a read finished
    requests: Latest<(u64, String, u64)>,
    warm: Latest<()>, // the window was read again: get the model ready
    actions: Sender<(u64, Plan)>,
    job: AtomicU64, // newest thing asked for; anything older gives up
    vision: Option<Vision>,
    me: std::sync::OnceLock<std::sync::Weak<Agent>>,
    dictating: AtomicBool,                                  // everything said is typed
    written: Mutex<Option<(Instant, Window, Vec<String>)>>, // typed here, in pieces, to take back
    last: Mutex<Option<(Instant, Vec<Step>)>>,              // what was done last
    memory: task::Memory,
    planned: Mutex<(u64, String)>,        // the words the newest plan came from
    underway: Mutex<(String, Vec<Step>)>, // what is being done, and its steps still to do
    held: Mutex<Option<Held>>,
    busy: AtomicUsize,                       // tasks running that the pill should stay for
    heard_at: Mutex<(u64, Option<Instant>)>, // the read made as speech began
    events: Mutex<Option<Sender<Value>>>,
}

impl Agent {
    pub fn start(options: Options) -> Result<Arc<Agent>> {
        let (actions, queue) = channel();
        // The first look through the Start menu is slow, so do it before it matters.
        std::thread::spawn(|| desktop::resolve("browser app"));
        let agent = Arc::new(Agent {
            job: AtomicU64::new(0),
            last: Mutex::new(None),
            memory: Default::default(),
            planned: Default::default(),
            underway: Default::default(),
            held: Default::default(),
            busy: AtomicUsize::new(0),
            dictating: AtomicBool::new(false),
            written: Mutex::new(None),
            vision: (!options.no_vision).then(Vision::new),
            me: Default::default(),
            options,
            brain: Brain::start()?,
            intent: Default::default(),
            version: AtomicU64::new(0),
            snapshot: Default::default(),
            look: Condvar::new(),
            fresh: Condvar::new(),
            requests: Latest::new(),
            warm: Latest::new(),
            actions,
            heard_at: Mutex::new((0, None)),
            events: Mutex::new(None),
        });
        let a = agent.clone();
        std::thread::spawn(move || a.observe());
        let a = agent.clone();
        std::thread::spawn(move || loop {
            a.warm.take();
            a.brain.warm();
            if a.options.anywhere {
                a.brain.warm_naming();
            }
        });
        let a = agent.clone();
        std::thread::spawn(move || a.infer());
        let a = agent.clone();
        std::thread::spawn(move || a.execute(queue));
        let _ = agent.me.set(Arc::downgrade(&agent));
        let a = agent.clone();
        std::thread::spawn(move || a.ring());
        Ok(agent)
    }

    /// A copy of every logged event, for the test run.
    pub fn subscribe(&self) -> Receiver<Value> {
        let (send, receive) = channel();
        *self.events.lock().unwrap() = Some(send);
        receive
    }

    fn log(&self, event: &str, mut data: Value) {
        println!("{event} {data}");
        data["t"] = json!(now_ms());
        data["event"] = json!(event);
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(config::logs().join("theatr.jsonl")) {
            // Whoever turned history off keeps their words out of what is stored.
            let line = if self.options.history { data.to_string() } else { logs::bare(&data).to_string() };
            let _ = writeln!(file, "{line}");
        }
        if let Some(events) = self.events.lock().unwrap().as_ref() {
            let _ = events.send(data);
        }
    }

    fn target(&self) -> Option<Window> {
        #[cfg(test)]
        if crate::fence::on() {
            return platform::target_window(None).filter(|&w| crate::fence::allows(w));
        }
        if let (Some(allowed), false) = (&self.options.allowed, self.options.anywhere) {
            let listed = |w: &Window| app_win::exe_name(*w).is_some_and(|n| allowed.contains(&n));
            return platform::target_window(None).filter(listed);
        }
        match (self.options.anywhere, self.options.dry_run) {
            (true, _) => platform::target_window(None),
            (false, true) => platform::find_window(APP_TITLE),
            (false, false) => platform::target_window(Some(APP_TITLE)),
        }
    }

    fn bump(&self, intent: &mut Intent) -> u64 {
        intent.version += 1;
        intent.held = None;
        self.version.store(intent.version, Ordering::SeqCst);
        intent.version
    }

    /// Hand work to the executor; whatever it is still busy with gives way.
    fn send(&self, plan: Plan) {
        // Dictated words queue up: the next ones must not call off the last.
        let typing = self.dictating.load(Ordering::SeqCst)
            && matches!(&plan.work, Work::Steps(steps) if steps.iter().all(|s| matches!(s, Step::Type(_))));
        let job = if typing { self.job.load(Ordering::SeqCst) } else { self.job.fetch_add(1, Ordering::SeqCst) + 1 };
        let _ = self.actions.send((job, plan));
    }

    fn current(&self, version: u64) -> bool {
        self.version.load(Ordering::SeqCst) == version
    }

    // ------------------------------------------------------------------ observe
    /// Ask for a fresh read of the window; returns a ticket to wait on.
    fn glance(&self) -> u64 {
        let mut snapshot = self.snapshot.lock().unwrap();
        snapshot.asked += 1;
        self.look.notify_one();
        snapshot.asked
    }

    /// Read the screen only when someone is speaking or typing.
    fn observe(&self) {
        let screen = match Screen::new() {
            Ok(screen) => screen,
            Err(e) => return self.log("error", json!({"screen": e.message()})),
        };
        loop {
            let ticket = {
                let guard = self.snapshot.lock().unwrap();
                self.look.wait_while(guard, |s| s.asked == s.seen).unwrap().asked
            };
            let window = self.target();
            let tree = window.map(|w| screen.tree(w)).transpose().unwrap_or_else(|e| {
                self.log("observe-error", json!({"error": e.message(), "code": format!("{:#010x}", e.code().0)}));
                None
            });
            let mut snapshot = self.snapshot.lock().unwrap();
            snapshot.window = window.filter(|_| tree.is_some());
            snapshot.tree = Arc::new(tree.unwrap_or_default());
            snapshot.seen = ticket;
            self.fresh.notify_all();
            let (window, tree) = (snapshot.window, snapshot.tree.clone());
            drop(snapshot);
            if let Some(window) = window {
                self.warm.put(());
                self.learn(window, &tree);
            }
        }
    }

    /// Remembers what the window shows of how to use it: an app's shortcuts and open menu,
    /// or a site's own links. Nothing is learned from a private window. Returns the name
    /// it is remembered by.
    fn learn(&self, window: Window, tree: &Tree) -> String {
        let program = app_win::exe_name(window).unwrap_or_default();
        let keep = self.options.history;
        if !desktop::is_browser(&program) {
            shortcuts::learn(&program, &tree.controls(500), keep);
            if let Some(menu) = tree.open_menu() {
                shortcuts::learn_menus(&program, &[menu], keep);
            }
            return program;
        }
        let Some(site) = tree.address().and_then(shortcuts::site) else { return String::new() };
        if !desktop::private_window(window) {
            shortcuts::learn_site(&site, &tree.site_links(), keep);
        }
        site
    }

    // ------------------------------------------------------------------- intent
    /// Sound that may be speech: the window is read now, to be ready for the words.
    /// Nothing is called off until words are heard; a cough, a door or a voice across
    /// the room has none, and must not stop what is running.
    pub fn on_speech(&self) {
        *self.heard_at.lock().unwrap() = (self.glance(), Some(Instant::now()));
    }

    /// The read started when speech began serves the whole sentence.
    fn ticket(&self) -> u64 {
        match *self.heard_at.lock().unwrap() {
            (ticket, Some(when)) if when.elapsed() < Duration::from_secs(4) => ticket,
            _ => self.glance(),
        }
    }

    /// Call off whatever is planned or counting down.
    pub fn halt(&self) {
        *self.held.lock().unwrap() = None;
        self.call_off(false);
    }

    /// The same, but what was in hand is kept for "go on" or a change to it.
    fn hold_back(&self) {
        let planned = self.intent.lock().unwrap().held.is_some();
        let kept = planned || self.busy.load(Ordering::SeqCst) > 0;
        if kept {
            let (words, steps) = if planned {
                (self.planned.lock().unwrap().1.clone(), Vec::new())
            } else {
                self.underway.lock().unwrap().clone()
            };
            *self.held.lock().unwrap() = Some(Held { when: Instant::now(), words, steps });
        }
        self.call_off(kept);
    }

    fn call_off(&self, kept: bool) {
        self.bump(&mut self.intent.lock().unwrap());
        self.job.fetch_add(1, Ordering::SeqCst);
        self.memory.forget_question();
        self.dictating.store(false, Ordering::SeqCst);
        self.log("stopped", json!({"held": kept}));
    }

    /// Whether the person is still being dealt with: a follow-up may come, a question
    /// waits, words are being dictated or something is still running.
    pub fn engaged(&self) -> bool {
        self.dictating.load(Ordering::SeqCst)
            || self.memory.waiting(ANSWER_WAIT)
            || self.busy.load(Ordering::SeqCst) > 0
    }

    pub(crate) fn busy(&self) -> Busy<'_> {
        self.busy.fetch_add(1, Ordering::SeqCst);
        Busy(&self.busy)
    }

    /// Words from the microphone, so far.
    pub fn hear_guess(&self, utterance: u64, words: &str) {
        if !dictation::wordless(words.trim()) {
            self.on_guess(utterance, words, false);
        }
    }

    /// The same words, now that the sentence is over.
    pub fn hear_final(&self, utterance: u64, words: &str) {
        if !dictation::wordless(words.trim()) {
            self.on_final(utterance, words);
        }
    }

    /// Some still call it by name, which is read past; what is dictated stays as said.
    fn said<'a>(&self, words: &'a str) -> &'a str {
        if self.dictating.load(Ordering::SeqCst) {
            words.trim()
        } else {
            intent::unnamed(words)
        }
    }

    pub fn on_guess(&self, utterance: u64, words: &str, last: bool) {
        let words = self.said(words);
        if words.is_empty() {
            return;
        }
        let letters: String = words.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || *c == ' ').collect();
        let called_off = !self.dictating.load(Ordering::SeqCst) && intent::refuses(words);
        if STOP_WORDS.contains(&letters.trim()) {
            return self.halt();
        }
        // "Hold on" with nothing in hand is only talk.
        let waiting = !self.dictating.load(Ordering::SeqCst)
            && intent::asks_to_wait(words)
            && (self.busy.load(Ordering::SeqCst) > 0 || self.held.lock().unwrap().is_some());
        if called_off || waiting {
            return self.hold_back();
        }
        let version = {
            let mut intent = self.intent.lock().unwrap();
            let version = self.bump(&mut intent);
            intent.current = (utterance, words.to_string());
            if last {
                intent.finished = version;
            }
            version
        };
        self.log("heard", json!({"words": words, "final": last}));
        if !self.options.sequential || last {
            self.requests.put((version, words.to_string(), self.ticket()));
        }
    }

    pub fn on_final(&self, utterance: u64, words: &str) {
        let words = self.said(words);
        let (version, plan) = {
            let mut intent = self.intent.lock().unwrap();
            if intent.current.0 != utterance || intent.current.1 != words.trim() {
                return;
            }
            intent.finished = intent.version;
            (intent.version, intent.held.take())
        };
        self.log("final", json!({"words": words}));
        if self.options.sequential {
            self.requests.put((version, words.trim().to_string(), self.ticket()));
        } else if let Some(plan) = plan {
            self.send(plan);
        }
    }

    // -------------------------------------------------------------------- infer
    /// Two or three things fit equally well: say which, and wait for the answer.
    fn ask_which(&self, words: &str, mut options: Vec<Control>) {
        options.sort_by_key(|c| (c.rect[1], c.rect[0]));
        let names: Vec<&str> = options.iter().map(|c| c.name.as_str()).collect();
        let question = if names.iter().all(|n| *n == names[0]) {
            format!("There are {} called {}. The first or the second?", names.len(), names[0])
        } else {
            format!("Which one: {}?", names.join(", or "))
        };
        self.memory.ask(words, options);
        self.log("answer", json!({"title": question, "detail": words}));
    }

    /// Waits for the words to be final; false if they changed or never were.
    fn settled(&self, version: u64) -> bool {
        let start = Instant::now();
        while self.current(version) && start.elapsed() < Duration::from_secs(2) {
            if self.intent.lock().unwrap().finished == version {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// The window as it was read for this request.
    fn view(&self, ticket: u64) -> (Option<Window>, Arc<Tree>) {
        let guard = self.snapshot.lock().unwrap();
        let (s, _) = self.fresh.wait_timeout_while(guard, Duration::from_secs(1), |s| s.seen < ticket).unwrap();
        (s.window, s.tree.clone())
    }

    /// Whether "open x" is about something in the window rather than an app or a site.
    fn is_on_screen(&self, name: &str, ticket: u64) -> bool {
        match desktop::resolve(name) {
            _ if !self.options.anywhere => true,
            // Not an app or a known site: a tab may still have that name.
            None => {
                self.view(ticket).1.controls(500).iter().any(|c| c.kind != "tab" && planner::same_label(&c.name, name))
            }
            Some(desktop::Place::Site { .. }) => false,
            Some(_) if name == "browser" => false,
            Some(_) => {
                self.view(ticket).1.controls(500).iter().any(|c| c.kind != "tab" && planner::same_label(&c.name, name))
            }
        }
    }

    fn infer(&self) {
        loop {
            let (version, words, ticket) = self.requests.take();
            if !self.current(version) {
                continue;
            }
            // Newer words end the model's work on these ones.
            let me = self.me.get().cloned().unwrap_or_default();
            models::watch(move || me.upgrade().is_none_or(|a| a.current(version)));
            // The answer to the question just asked.
            if let Some(goal) = self.memory.answer(&words, ANSWER_WAIT) {
                let work = match (goal.direct, &goal.chosen, self.view(ticket).0) {
                    (true, Some(chosen), Some(window)) => {
                        Work::Here(Here { window, command: click(chosen.clone()), seen: None, opens: false })
                    }
                    _ => Work::Task(goal),
                };
                let plan = Plan { version, work };
                if self.settled(version) {
                    self.send(plan);
                }
                continue;
            }
            // What was stopped with "wait" or "no": go on with it, or change it.
            let held = self
                .held
                .lock()
                .unwrap()
                .as_ref()
                .filter(|h| h.when.elapsed() < MEMORY)
                .map(|h| (h.words.clone(), h.steps.clone()));
            let mut words = words;
            if let Some((before, steps)) = held {
                if intent::goes_on(&words) {
                    if steps.is_empty() {
                        words = before;
                    } else {
                        if self.settled(version) {
                            *self.planned.lock().unwrap() = (version, before);
                            self.send(Plan { version, work: Work::Steps(steps) });
                        }
                        continue;
                    }
                } else if let Some(changed) = intent::redirected(&before, &words) {
                    words = changed;
                }
            }
            // A change of mind comes to one request; from here on what was taken back is gone.
            let changed = !self.dictating.load(Ordering::SeqCst) && intent::corrects(&words);
            if changed {
                match asked::settled(&words) {
                    Some(now) => {
                        self.log("settled", json!({"words": now}));
                        words = now;
                    }
                    None => {
                        if asked::changed_request(&words) && self.settled(version) {
                            self.log("dropped", json!({"reason": "Say that again in one go, please"}));
                        }
                        self.log("ignored", json!({"words": words}));
                        continue;
                    }
                }
            }
            *self.planned.lock().unwrap() = (version, words.clone());
            let own = dictation::command(&words).map(|step| vec![step]);
            // While dictating, only line breaks, Enter and taking words back are not text.
            let own = own.or_else(|| self.dictating.load(Ordering::SeqCst).then(|| dictated(&words)));
            let recent = self.last.lock().unwrap().clone().filter(|(when, _)| when.elapsed() < MEMORY);
            let more = recent.and_then(|(_, last)| intent::follow_up(&words, &last));
            let known = own.or(more).or_else(|| intent::parse(&words));
            // The grammar is quick but knows only so many ways to say a thing.
            // A longer request that it can only guess at goes to the task loop, which looks
            // between steps.
            let parts = words.to_lowercase();
            let parts = parts.contains(" and ") || parts.contains(" then ");
            let wanted = known.is_some() || asked::worth_asking(&words);
            let task = !self.dictating.load(Ordering::SeqCst)
                && (harness::is_task(&words) || parts && wanted && !asked::question(&words));
            let stepwise = task && (parts || crate::flows::find(&words).is_some());
            // What the grammar is unsure of, the model chooses from what can be done here.
            let choosing = !stepwise && self.options.anywhere && !Tree::exact_only(&words);
            let mut tried = false;
            let chosen = match &known {
                Some(steps) if intent::confident(steps) => None,
                _ if choosing => {
                    tried = true;
                    self.choose(version, &words, known.is_some(), ticket)
                }
                _ => None,
            };
            let chosen = match chosen {
                Some(Chosen::Here(here)) => {
                    self.hand_over(version, Work::Here(here), changed);
                    continue;
                }
                Some(Chosen::Asked) => continue,
                other => other,
            };
            let steps = match chosen {
                Some(Chosen::Talk) => None,
                Some(Chosen::Steps(steps)) => Some(steps),
                _ => known.filter(|steps| !stepwise || intent::confident(steps)),
            };
            if !self.current(version) {
                continue;
            }
            // Grammar that had to guess at a step cannot carry a longer request through.
            let guessed = steps.as_deref().is_none_or(|steps| !intent::confident(steps));
            if guessed && task {
                let goal = self.memory.goal(&words, MEMORY);
                if self.settled(version) {
                    self.send(Plan { version, work: Work::Task(goal) });
                }
                continue;
            }
            let Some(steps) = steps else {
                // Talk is left alone; a request that could not be worked out says so.
                if self.options.anywhere && asked::worth_asking(&words) {
                    self.log("dropped", json!({"reason": "I am not sure what you meant, so I did nothing"}));
                }
                self.log("ignored", json!({"words": words}));
                continue;
            };
            let steps = self.personal(steps);
            let steps = self.to_the_right_person(steps, &words, ticket);
            let work = match steps.as_slice() {
                [Step::Screen(said)] => self.on_screen(version, said, ticket, !tried),
                // "Open terminal" where there is a Terminal menu: the app's own terminal,
                // the menu, or the app called that; the model chooses.
                [Step::Open(name)] if !tried && self.is_on_screen(name, ticket) => {
                    match self.choose(version, &words, true, ticket) {
                        Some(Chosen::Here(here)) => Some(Work::Here(here)),
                        Some(Chosen::Steps(steps)) => Some(Work::Steps(steps)),
                        Some(Chosen::Asked) => None,
                        _ => self.on_screen(version, &words, ticket, false),
                    }
                }
                // "Open new window in VS Code": not an app, a site or anything in sight.
                [Step::Open(name)] if !tried && desktop::resolve(name).is_none() => {
                    match self.choose(version, &words, true, ticket) {
                        Some(Chosen::Here(here)) => Some(Work::Here(here)),
                        Some(Chosen::Steps(steps)) => Some(Work::Steps(steps)),
                        Some(Chosen::Asked) => None,
                        _ => Some(Work::Steps(steps)),
                    }
                }
                _ => {
                    self.log("planned", json!({"action": "steps", "steps": format!("{steps:?}"), "ms": 0}));
                    Some(Work::Steps(steps))
                }
            };
            let Some(work) = work else { continue };
            self.hand_over(version, work, changed);
        }
    }

    /// After a change of mind nothing that cannot be undone goes through.
    fn hand_over(&self, version: u64, work: Work, changed: bool) {
        match if changed { careful(work) } else { Some(work) } {
            Some(work) => self.deliver(Plan { version, work }),
            None => self.log("dropped", json!({"reason": "Say that again in one go, please"})),
        }
    }

    /// Carried out now if the sentence is over, else kept until it is.
    fn deliver(&self, plan: Plan) {
        let mut intent = self.intent.lock().unwrap();
        if plan.version != intent.version {
            return;
        }
        if intent.finished == plan.version {
            self.send(plan);
        } else {
            intent.held = Some(plan);
        }
    }

    /// "Tell Rahul ..." opens Rahul's chat first. If Rahul is nowhere to be seen, the
    /// words are written but not sent: the chat that is open may be someone else's.
    fn to_the_right_person(&self, mut steps: Vec<Step>, words: &str, ticket: u64) -> Vec<Step> {
        let Some(at) = steps.iter().position(|s| matches!(s, Step::Message { send: true, .. })) else { return steps };
        let Some(name) = asked::addressee(words) else { return steps };
        let said = format!("check the message from {name}");
        let names: Vec<String> = self.view(ticket).1.controls(500).into_iter().map(|c| c.name).collect();
        if desktop::best_match(&names, &said).is_some() {
            steps.insert(at, Step::Screen(said));
        } else if let Step::Message { send, .. } = &mut steps[at] {
            *send = false;
        }
        steps
    }

    /// The model names what is meant, then picks it from what can be done here: the
    /// controls on screen, the app's features, apps the words name, common keys.
    /// `None` when it cannot be asked or picks nothing while the grammar heard a request.
    fn choose(&self, version: u64, words: &str, sure: bool, ticket: u64) -> Option<Chosen> {
        let start = Instant::now();
        let (window, tree) = self.view(ticket);
        let front = window.map(platform::title_of).unwrap_or_default();
        // A sum said to the calculator is typed into it.
        if front.ends_with("Calculator") {
            if let Some(keys) = choose::sum(words) {
                let keys = keys.chars().filter_map(calculator_key).map(|k| Step::Keys("calculate", k)).collect();
                return Some(Chosen::Steps(keys));
            }
        }
        // What was just done, for "send it", "answer him", "the other one".
        let last = self.last.lock().unwrap().clone().filter(|(when, _)| when.elapsed() < MEMORY);
        let last = last.map_or(String::new(), |(_, steps)| steps.iter().map(doing).collect::<Vec<_>>().join(", "));
        let reply = self.brain.name(&choose::naming(&front, &last, words)).inspect_err(|e| {
            self.log("error", json!({"choose": e.to_string()}));
        });
        let Some(hints) = choose::named(&reply.ok()?) else {
            self.log("chose", json!({"talk": true, "ms": start.elapsed().as_millis() as u64}));
            return (!sure).then_some(Chosen::Talk);
        };
        if !self.current(version) {
            return Some(Chosen::Asked); // newer words: nothing to do with these
        }
        let controls = if window.is_some() { tree.controls(500) } else { Vec::new() };
        let program = window.and_then(app_win::exe_name).unwrap_or_default();
        let features = know::features(&program);
        let learned = window.map(|w| shortcuts::known(&self.learn(w, &tree))).unwrap_or_default();
        // Apps or sites that the words, or the model's names for them, call by name.
        let named: Vec<String> = format!("{words} {hints}")
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .take(12)
            .filter(|w| desktop::resolve(w).is_some())
            .map(str::to_string)
            .fold(Vec::new(), |mut all, w| {
                if !all.contains(&w) && all.len() < 3 {
                    all.push(w);
                }
                all
            });
        let options = choose::options(&program, &controls, &features, &learned, &named, words, &hints);
        let reply = self.brain.complete(&choose::picking(&front, &last, words, &options)).inspect_err(|e| {
            self.log("error", json!({"choose": e.to_string()}));
        });
        let (n, sure_of_it, second) = choose::picked(&reply.ok()?, options.len())?;
        let pick = &options[n - 1];
        self.log(
            "chose",
            json!({"names": hints.trim(), "pick": pick.text, "sure": (sure_of_it * 100.0).round() / 100.0,
                "listed": options.len(), "ms": start.elapsed().as_millis() as u64}),
        );
        if !self.current(version) {
            return Some(Chosen::Asked);
        }
        // Nothing here fits, or the pick is a guess. A person would look through the menus,
        // once; words that were not clearly a request are let go.
        let asked = sure || asked::worth_asking(words);
        let guess = !choose::trusted(sure_of_it, words, &pick.text, asked);
        let lost = asked && (guess || pick.act == choose::Act::Nothing);
        let two = second.is_some_and(|other| {
            matches!((&pick.act, &options[other - 1].act), (choose::Act::Press(_), choose::Act::Press(_)))
        });
        let menus = !desktop::is_browser(&program) && !shortcuts::explored(&program) && !tree.menu_bar().is_empty();
        if lost && menus && !self.dictating.load(Ordering::SeqCst) {
            return Some(Chosen::Steps(vec![Step::Explore(Some(words.into()))]));
        }
        if guess && !(asked && two && sure_of_it < 0.5) {
            return (!sure).then_some(Chosen::Talk);
        }
        // Two controls the model could not tell apart: the person says which.
        if let (true, Some(other), choose::Act::Press(first)) = (sure_of_it < 0.5, second, &pick.act) {
            if let choose::Act::Press(next) = &options[other - 1].act {
                if self.settled(version) {
                    self.ask_which(words, vec![first.clone(), next.clone()]);
                }
                return Some(Chosen::Asked);
            }
        }
        Some(match &pick.act {
            choose::Act::Press(control) => {
                let window = window?;
                let opens = control.kind == "listitem" && intent::opens(words) && desktop::is_folder_window(window);
                Chosen::Here(Here { window, command: click(control.clone()), seen: None, opens })
            }
            choose::Act::Feature(name) => {
                Chosen::Steps(vec![Step::Feature { app: String::new(), what: (*name).into(), said: words.into() }])
            }
            choose::Act::Shortcut(learned) => Chosen::Steps(match learned.way {
                shortcuts::Way::Keys(keys) => keys.iter().map(|keys| Step::Keys(learned.name, keys)).collect(),
                shortcuts::Way::Menu => vec![Step::Menu { menu: learned.written, item: learned.name }],
                shortcuts::Way::Page => vec![Step::Visit { name: learned.name, url: learned.written }],
            }),
            choose::Act::Open(name) => Chosen::Steps(vec![Step::Open(name.clone())]),
            choose::Act::Do(steps) => Chosen::Steps(steps.clone()),
            choose::Act::Nothing if sure => return None,
            choose::Act::Nothing => Chosen::Talk,
        })
    }

    /// Something in the window: from its tree, or else from a picture of it. `ask`: the
    /// model has not been asked yet which control is meant.
    fn on_screen(&self, version: u64, words: &str, ticket: u64, ask: bool) -> Option<Work> {
        let (window, tree) = self.view(ticket);
        if !self.current(version) {
            return None;
        }
        let Some(window) = window else {
            self.log("no-target-window", json!({}));
            return None;
        };
        match self.work_out(window, &tree, words, ask, &|| self.current(version), &|| self.settled(version)) {
            Worked::Do(here) => Some(Work::Here(here)),
            Worked::Asked => None,
            Worked::Nothing => {
                if self.settled(version) {
                    self.log("dropped", json!({"reason": "I could not find that on screen"}));
                }
                None
            }
        }
    }

    fn work_out(
        &self,
        window: Window,
        tree: &Tree,
        words: &str,
        ask: bool,
        alive: &dyn Fn() -> bool,
        may_look: &dyn Fn() -> bool,
    ) -> Worked {
        let start = Instant::now();
        let choice = match plan(&self.brain, &platform::title_of(window), tree, &intent::undoubled(words), ask) {
            Ok(choice) => choice,
            Err(e) => {
                self.log("error", json!({"planner": e.to_string()}));
                return Worked::Nothing;
            }
        };
        if !alive() {
            return Worked::Nothing; // cut short: not the same as finding nothing
        }
        let (command, source) = match choice {
            Choice::Act(command, source) => (Some(command), Some(source)),
            Choice::Ask(options) => {
                if !may_look() {
                    return Worked::Nothing; // not while the sentence may still change
                }
                self.ask_which(words, options);
                return Worked::Asked;
            }
            Choice::Nothing => (None, None),
        };
        self.log(
            "planned",
            json!({
                "action": command.as_ref().map(|c| c.action.name()),
                "target": command.as_ref().and_then(|c| c.target.as_ref()).map(|t| &t.name),
                "source": source,
                "ms": start.elapsed().as_millis() as u64,
            }),
        );
        let command = command.filter(|c| c.target.as_ref().is_none_or(|t| !shuts_window(words, window, t)));
        if let Some(command) = command {
            // In a folder one click only selects: to open, it takes two.
            let item = command.target.as_ref().is_some_and(|t| t.kind == "listitem");
            let opens = item && intent::opens(words) && desktop::is_folder_window(window);
            return Worked::Do(Here { window, command, seen: None, opens });
        }
        // Nothing in the tree fits: look at the window, once the sentence is over.
        // Which is third, or the one in the sidebar, is not read off a picture's one box.
        if Tree::exact_only(words) && !tree.sparse() && tree.opaque().is_none() {
            return Worked::Nothing;
        }
        let Some(vision) = self.vision.as_ref().filter(|_| may_look()) else {
            return Worked::Nothing;
        };
        let start = Instant::now();
        // Where one pane is only a picture, look at that pane and not the whole window.
        let pane = tree.opaque().filter(|_| !tree.sparse());
        let found = vision.look(&self.brain, window, words, pane, alive).unwrap_or_else(|e| {
            self.log("error", json!({"vision": e.to_string()}));
            None
        });
        self.log(
            "looked",
            json!({
                "source": "vision",
                "by": found.as_ref().map(|f| f.by),
                "pane": pane.is_some(),
                "target": found.as_ref().and_then(|f| f.command.target.as_ref()).map(|t| &t.name),
                "ms": start.elapsed().as_millis() as u64,
            }),
        );
        // A guess with nothing in common with the request is worse than none.
        let found = found.filter(|f| f.command.target.as_ref().is_some_and(|t| planner::mentions(words, &t.name)));
        let found = found.filter(|f| f.command.target.as_ref().is_none_or(|t| !shuts_window(words, window, t)));
        // Where the tree does know what is at the point, its name has to fit as well.
        let found = found.filter(|f| {
            let under = f.command.target.as_ref().filter(|_| f.by == "vision").and_then(|t| {
                let (x, y) = t.centre();
                tree.under(x, y)
            });
            under.is_none_or(|name| planner::mentions(words, &name) && named_apart(tree, words, &name))
        });
        found.map_or(Worked::Nothing, |f| {
            Worked::Do(Here { window, command: f.command, seen: Some(f.pixels), opens: false })
        })
    }

    // ------------------------------------------------------------------ execute
    fn execute(&self, plans: Receiver<(u64, Plan)>) {
        let screen = match Screen::new() {
            Ok(screen) => screen,
            Err(e) => return self.log("error", json!({"screen": e.message()})),
        };
        let cursor = Cursor::start();
        let mut field: Field = None;
        for (job, plan) in plans {
            let _busy = self.busy();
            // Something new is being done: what was held is past.
            *self.held.lock().unwrap() = None;
            let asked = self.planned.lock().unwrap().clone();
            let steps = match &plan.work {
                Work::Steps(steps) => steps.clone(),
                _ => Vec::new(),
            };
            *self.underway.lock().unwrap() = (if asked.0 == plan.version { asked.1 } else { String::new() }, steps);
            // What the person does from now on ends what is being driven.
            if !self.dictating.load(Ordering::SeqCst) {
                drive::begin();
            }
            // Steps go on while the person talks, or while the music they started
            // plays; only "stop" or a newer request ends them.
            let wanted = || self.job.load(Ordering::SeqCst) == job && !platform::killed();
            let done = match &plan.work {
                Work::Steps(steps) => steps.clone(),
                Work::Task(_) => Vec::new(),
                Work::Here(here) => match (&here.command.action, &here.command.target) {
                    (Action::Scroll { up }, _) => {
                        vec![Step::Screen(format!("scroll {}", if *up { "up" } else { "down" }))]
                    }
                    (Action::Click, Some(target)) => vec![Step::Screen(format!("click {}", target.name))],
                    _ => Vec::new(),
                },
            };
            let result = match plan.work {
                _ if platform::killed() => Err("stopped by the screen corner or Ctrl+Alt+Q"),
                _ if !wanted() => Err("words changed"),
                Work::Here(here) => self.carry_out(here, &|| self.current(plan.version), &screen, &cursor, &mut field),
                Work::Steps(steps) => self.follow(&steps, &wanted, &screen, &cursor, &mut field),
                Work::Task(goal) => {
                    self.carry_task(goal, &wanted, &screen, &cursor, &mut field);
                    Ok(())
                }
            };
            *self.last.lock().unwrap() = result.is_ok().then(|| (Instant::now(), done));
            if let Err(reason) = result {
                self.log("dropped", json!({"reason": reason}));
            }
        }
    }

    fn carry_out(
        &self,
        mut here: Here,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> Outcome {
        // Find the control where it is now. If it is gone, say so once; never retry.
        let mut gone = false;
        if here.seen.is_none() && !self.options.dry_run {
            if let Some(target) = &mut here.command.target {
                match screen.locate(here.window, target) {
                    Some(now) => *target = now,
                    None => gone = true,
                }
            }
        }
        if !alive() {
            Err("words changed")
        } else if self.target() != Some(here.window) {
            Err("window changed")
        } else if gone {
            Err("it moved or closed, say it again")
        } else if !self.confirmed(&here, alive, cursor) {
            Err("called off")
        } else if !self.find_again(&mut here, screen) {
            Err("it moved or closed, say it again")
        } else if !self.unchanged(&here) {
            Err("the screen changed")
        } else if let Some(said) = self.shown_already(&here, screen) {
            self.log("answer", json!({"title": said, "detail": ""}));
            Ok(())
        } else {
            self.run(&here, alive, screen, cursor, field)
        }
    }

    /// "Turn on x" when x is on already: the press would turn it off.
    fn shown_already(&self, here: &Here, screen: &Screen) -> Option<String> {
        let target = here.command.target.as_ref().filter(|_| here.command.action == Action::Click)?;
        let state = screen.tree(here.window).ok()?.state_of(target)?;
        let words = self.intent.lock().unwrap().current.1.clone();
        intent::already(&words, &target.name, &state)
    }

    /// The wait before a risky action is long enough for the screen to move: the
    /// control is looked up once more, so the click goes where it is now.
    fn find_again(&self, here: &mut Here, screen: &Screen) -> bool {
        let Some(target) = &mut here.command.target else { return true };
        let held = planner::risky(&target.name) && !self.options.no_confirm;
        if !held || here.seen.is_some() || self.options.dry_run {
            return true;
        }
        screen.locate(here.window, target).map(|now| *target = now).is_some()
    }

    // -------------------------------------------------------------------- steps
    fn follow(
        &self,
        steps: &[Step],
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> Outcome {
        for (i, step) in steps.iter().enumerate() {
            let next = steps.get(i + 1);
            let opens_itself = match next {
                Some(Step::Open(name)) => desktop::is_site(name),
                Some(Step::SearchSite { .. } | Step::SearchWeb(_)) => true,
                _ => false,
            };
            if *step == NEW_TAB && opens_itself && self.options.anywhere {
                continue; // these come in a tab of their own
            }
            let results = match i.checked_sub(1).map(|p| &steps[p]) {
                // The news site's front page has no words of ours in its title.
                Some(Step::SearchSite { site, query }) if query.is_empty() => Some(site),
                Some(Step::SearchSite { query, .. }) => Some(query),
                Some(Step::SearchWeb(query)) if matches!(step, Step::Digest(_)) => Some(query),
                _ => None,
            };
            if let (Some(query), Step::Item { .. } | Step::Digest(_), false) = (results, step, self.options.dry_run) {
                self.results_shown(query, alive)?;
            }
            if !alive() {
                return Err("called off");
            }
            self.underway.lock().unwrap().1 = steps[i..].to_vec();
            self.log("step", json!({"say": doing(step)}));
            // A page or program that was only just opened needs time to show itself.
            let patience = if i == 0 { Duration::ZERO } else { SETTLE };
            let said = match step {
                // A new tab was asked for, so not the tab that already has it.
                Step::Open(name)
                    if i > 0 && steps[i - 1] == NEW_TAB && desktop::is_site(name) && !self.options.dry_run =>
                {
                    desktop::open_new(name)?;
                    Some(format!("Opened {name}"))
                }
                _ => self.step(step, patience, alive, screen, cursor, field)?,
            };
            // Steps on screen report themselves.
            if let (Some(said), true) = (said, i + 1 == steps.len()) {
                self.log("acting", json!({"action": "steps", "target": null, "say": said}));
                self.log("done", json!({"dry_run": self.options.dry_run, "how": "windows"}));
            }
        }
        Ok(())
    }

    /// Waits for the page of results, so that the page before it is not clicked.
    fn results_shown(&self, query: &str, alive: &dyn Fn() -> bool) -> Outcome {
        let word = query.split_whitespace().next().unwrap_or("").to_lowercase();
        let start = Instant::now();
        while alive() && start.elapsed() < SETTLE * 2 {
            if self.target().is_some_and(|w| platform::title_of(w).to_lowercase().contains(&word)) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("the results did not load")
    }

    /// Sends what is in the message box, once it has been shown.
    fn send_written(&self, window: Window, alive: &dyn Fn() -> bool, screen: &Screen, cursor: &Cursor) -> Outcome {
        let text = desktop::message_text(screen, window);
        if text.trim().is_empty() {
            return Err("there is nothing written to send");
        }
        if !self.options.no_confirm {
            let rect = desktop::message_rect(screen, window).ok_or("I could not find the message box")?;
            let shown = Control { kind: "textbox", name: format!("Send: {}", text.trim()), rect };
            if !self.hold(&shown, self.pause(), alive, cursor) {
                return Err("not sent, it is still in the box");
            }
        }
        if self.target() != Some(window) || desktop::message_text(screen, window) != text {
            return Err("not sent, the chat changed");
        }
        desktop::send_message(screen, window)
    }

    /// Does one step. Says what came of it, or `None` if that was already logged.
    fn step(
        &self,
        step: &Step,
        patience: Duration,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> std::result::Result<Option<String>, &'static str> {
        let elsewhere = matches!(
            step,
            Step::Open(_)
                | Step::OpenSelected
                | Step::Split(_)
                | Step::Feature { .. }
                | Step::Create { .. }
                | Step::EditFile(_)
                | Step::PlayMusic(_)
                | Step::Play(_)
                | Step::Playlist(_)
                | Step::CloseSite(_)
                | Step::Media(Media::PauseMusic | Media::PauseSpotify)
                | Step::SearchWeb(_)
                | Step::SearchSite { .. }
                | Step::Item { .. }
                | Step::Screenshot
                | Step::Lock
                | Step::Snap { who: Who::App(_), .. }
                | Step::Window(_, Who::App(_) | Who::All)
        );
        if elsewhere && !self.options.anywhere {
            return Err("Settings limits me to the apps you chose");
        }
        // A question changes nothing, so a dry run answers it.
        let on_screen = matches!(step, Step::Screen(_) | Step::Search(_) | Step::Ask(_));
        if self.options.dry_run && !on_screen {
            return Ok(Some(doing(step)));
        }
        let front = || self.target().ok_or("no window to act on");
        // Dictation belongs to one window and ends the moment the person takes over.
        if self.dictating.load(Ordering::SeqCst)
            && matches!(step, Step::Type(_) | Step::Keys(..) | Step::Backspace(_) | Step::Unwrite | Step::Trim { .. })
        {
            let moved = self.written.lock().unwrap().as_ref().is_some_and(|(_, w, _)| Some(*w) != self.target());
            if moved || platform::hands_on() || !screen.typing() {
                self.dictating.store(false, Ordering::SeqCst);
                return Err(if moved {
                    "Dictation off: the window changed"
                } else if platform::hands_on() {
                    "Dictation off: you took over"
                } else {
                    "Dictation off: the text box lost the keyboard"
                });
            }
        }
        Ok(Some(match step {
            Step::Brightness(change) => format!("Brightness {}%", desktop::brightness(change)?),
            Step::Volume(change) => {
                let now = desktop::volume(change)?;
                match change {
                    Volume::Mute => "Muted".to_string(),
                    _ => format!("Volume {now}%"),
                }
            }
            Step::Media(Media::Play)
                if front()
                    .ok()
                    .and_then(|w| desktop::page_player(screen, w, true, alive))
                    .is_some_and(|done| done.is_ok()) =>
            {
                "Playing the video".to_string()
            }
            // Not another player: that would start something nobody asked for.
            Step::Media(Media::Play) if front().is_ok_and(|w| desktop::video_already(screen, w, true)) => {
                "The video is already playing".to_string()
            }
            Step::Media(Media::Play) => match desktop::media(Media::Play) {
                Ok(title) => format!("Playing {title}"),
                // Nothing to resume: the Play button of what is in front, if it has one.
                Err(reason) => {
                    let tree = screen.tree(front()?).unwrap_or_default();
                    match tree.find("play the video") {
                        Some(Found::One(at)) => self.drive_on(front()?, &tree, at, alive, screen, cursor, field)?,
                        _ => return Err(reason),
                    }
                }
            },
            Step::Play(query) => return self.play(query.as_deref(), patience, alive, screen, cursor, field),
            Step::Dismiss => self.dismiss(alive, screen, cursor, field)?,
            Step::Media(what @ (Media::PauseMusic | Media::PauseSpotify)) => {
                format!("Paused {}", desktop::pause_music(screen, *what == Media::PauseSpotify, alive)?)
            }
            Step::Media(what) => {
                if *what == Media::Pause {
                    if front().is_ok_and(desktop::shows_spotify) {
                        return Ok(Some(format!("Paused {}", desktop::pause_music(screen, true, alive)?)));
                    }
                    let page = front().ok().and_then(|w| desktop::page_player(screen, w, false, alive));
                    if let Some(done) = page {
                        done?;
                        return Ok(Some("Paused the video".into()));
                    }
                    // Paused already, with nothing else to pause.
                    if !desktop::sounding() && front().is_ok_and(|w| desktop::video_already(screen, w, false)) {
                        return Ok(Some("The video is already paused".into()));
                    }
                }
                let title = desktop::media(*what)?;
                if *what == Media::Pause {
                    format!("Paused {title}")
                } else {
                    format!("Playing {title}")
                }
            }
            Step::PlayMusic(query) => format!("Playing {}", desktop::play_music(screen, query.as_deref(), alive)?),
            Step::Playlist(which) => format!("Playing {}", desktop::play_playlist(screen, which, alive)?),
            Step::Sound { on, tab } => desktop::page_sound(screen, front()?, *on, *tab, alive)?,
            Step::CloseSite(name) => match desktop::close_site(screen, name, alive) {
                Ok(title) => format!("Closed {title}"),
                Err(desktop::NO_TAB) if desktop::find_app(name).is_some() => {
                    let app = Step::Window(Verb::Close, Who::App(name.clone()));
                    return self.step(&app, patience, alive, screen, cursor, field);
                }
                Err(why) => return Err(why),
            },
            Step::Tab { at, close } => desktop::tab_at(screen, front()?, *at, *close, alive)?,
            Step::CloseThis => {
                let window = front()?;
                match desktop::close_front_tab(screen, window, alive) {
                    Some(done) => {
                        done?;
                        "Closed the tab. Say reopen the tab to get it back".to_string()
                    }
                    None => {
                        let this = Step::Window(Verb::Close, Who::Front);
                        return self.step(&this, patience, alive, screen, cursor, field);
                    }
                }
            }
            Step::Assist(task) => return self.assist(task, alive, screen),
            Step::Digest(wanted) => {
                self.digest(front()?, wanted, patience, alive, screen)?;
                return Ok(None);
            }
            Step::Ask(question) => {
                let window = front()?;
                let vision = self.vision.as_ref().ok_or("looking at the screen is turned off")?;
                let reply = vision.answer(&self.brain, window, question).ok_or("I could not tell from the screen")?;
                self.answer(&reply, question)?;
                return Ok(None);
            }
            // "Search LinkedIn" wants LinkedIn, not results about it.
            Step::Search(name) | Step::SearchWeb(name) if self.options.anywhere && desktop::is_site(name) => {
                self.step(&Step::Open(name.clone()), patience, alive, screen, cursor, field)?;
                format!("Opened {name}")
            }
            Step::Item { n, kind } => {
                let window = front()?;
                let noun = match kind {
                    Kind::Video => "video",
                    Kind::Link => "result",
                    Kind::Chat => "chat",
                    Kind::Song => "song",
                };
                let counted = || {
                    let tree = screen.tree(window).unwrap_or_default();
                    match tree.find(&format!("open {noun} {n}")) {
                        Some(Found::One(at)) => Some((tree, at)),
                        _ => None,
                    }
                };
                // A plain page's results are counted on the tree at once; the lists of
                // video, chat and music sites have their own reader, with the tree behind it.
                let found = match kind {
                    Kind::Link => counted().ok_or("I do not see that many on this page"),
                    _ => match desktop::open_item(screen, window, *kind, *n, alive) {
                        Ok(name) => return Ok(Some(format!("Opened {name}"))),
                        Err(reason) => counted().ok_or(reason),
                    },
                };
                match found {
                    Ok((tree, at)) => self.drive_on(window, &tree, at, alive, screen, cursor, field)?,
                    Err(_) if *kind == Kind::Link => {
                        format!("Opened {}", desktop::open_item(screen, window, *kind, *n, alive)?)
                    }
                    Err(reason) => return Err(reason),
                }
            }
            Step::Mail { n, about } => {
                let window = front()?;
                // A mailbox just opened by the step before must be showing by now.
                if !patience.is_zero() {
                    std::thread::sleep(Duration::from_millis(1500));
                }
                format!("Opened {}", desktop::open_mail(screen, window, *n, about, alive)?)
            }
            Step::SelectMail => {
                desktop::select_mail(screen, front()?)?;
                "Selected the mail".into()
            }
            Step::Message { text, send } => {
                let window = front()?;
                // A chat just opened by the step before must be showing by now.
                if !patience.is_zero() {
                    std::thread::sleep(Duration::from_millis(700));
                }
                desktop::bring_front(window);
                desktop::focus_message_box(screen, window)?;
                let said = self.write(window, text);
                if *send {
                    self.send_written(window, alive, screen, cursor)?;
                    *self.written.lock().unwrap() = None;
                    said.replacen("Typed", "Sent", 1)
                } else {
                    said
                }
            }
            Step::Send => {
                let window = front()?;
                desktop::bring_front(window);
                if desktop::focus_message_box(screen, window).is_err() {
                    self.find_and_do("click send", patience, alive, screen, cursor, field)?;
                    return Ok(None);
                }
                self.send_written(window, alive, screen, cursor)?;
                *self.written.lock().unwrap() = None;
                "Sent".to_string()
            }
            // The player's own button, or else the browser's full screen.
            Step::Keys(name @ ("full screen" | "exit full screen"), _) => {
                let window = front()?;
                let on = *name == "full screen";
                if on == desktop::is_fullscreen(window) {
                    return Err(if on { "it is already full screen" } else { "it is not full screen" });
                }
                let controls = screen.controls(window, 500).unwrap_or_default();
                if planner::obvious(&format!("click {name}"), &controls).is_some() {
                    self.find_and_do(&format!("click {name}"), patience, alive, screen, cursor, field)?;
                    return Ok(None);
                }
                desktop::bring_front(window);
                platform::chord(if on { &[0x7A] } else { &[0x1B] });
                std::thread::sleep(Duration::from_millis(400));
                if !on && desktop::is_fullscreen(window) {
                    platform::chord(&[0x7A]); // the browser's own, which Escape does not end
                }
                name.to_string()
            }
            // "Minimize the screen" while a video fills it: make it small again.
            Step::Window(Verb::Minimize, Who::Front) if desktop::is_fullscreen(front()?) => {
                return self.step(&Step::Keys("exit full screen", &[0x1B]), patience, alive, screen, cursor, field);
            }
            // Another name the person gave a folder.
            Step::Open(name)
                if crate::settings::Settings::load().memory
                    && crate::personal::folder_for(&crate::personal::load(&crate::settings::dir()), name).is_some() =>
            {
                let folder = crate::personal::folder_for(&crate::personal::load(&crate::settings::dir()), name);
                if !folder.is_some_and(app_win::open) {
                    return Err("I could not open that folder");
                }
                format!("Opened {name}")
            }
            Step::Feature { app, what, said } => {
                let window = if app.is_empty() {
                    front()?
                } else {
                    let was = desktop::find_app(app).is_some();
                    let (window, _) = desktop::open_named(screen, app, alive).map_err(|e| {
                        if e == "unknown" {
                            "I do not know that app"
                        } else {
                            e
                        }
                    })?;
                    if !was {
                        desktop::ready(screen, window, alive);
                    }
                    window
                };
                let program = app_win::exe_name(window).unwrap_or_default();
                match know::how(&program, what) {
                    Some(how) if desktop::use_feature(screen, window, how, alive)? => format!("Went to {what}"),
                    // Some things, such as bold text, cannot be seen to change.
                    Some(_) => format!("Pressed the shortcut for {what}"),
                    None => {
                        self.find_and_do(said, patience, alive, screen, cursor, field)?;
                        return Ok(None);
                    }
                }
            }
            Step::Menu { menu, item } => {
                desktop::use_menu(screen, front()?, menu, item, alive)?;
                format!("Chose {item} from {menu}")
            }
            Step::Visit { name, url } => {
                desktop::visit(front()?, url, alive)?;
                format!("Went to {name}")
            }
            Step::Explore(then) => {
                let window = front()?;
                let program = app_win::exe_name(window).unwrap_or_default();
                if desktop::is_browser(&program) {
                    return Err("I learn a website's pages as you visit it, so there is nothing to look through");
                }
                desktop::bring_front(window);
                let menus = desktop::read_menus(screen, window, alive);
                let count: usize = menus.iter().map(|(_, items)| items.len()).sum();
                shortcuts::learn_menus(&program, &menus, self.options.history);
                shortcuts::looked(&program);
                self.log("learned", json!({"app": program, "menus": menus.len(), "commands": count}));
                if !alive() {
                    return Err("called off");
                }
                let Some(said) = then else {
                    if count == 0 {
                        return Err("this app has no menus I can read");
                    }
                    return Ok(Some(format!("Looked through {} menus and learned them", menus.len())));
                };
                let version = self.version.load(Ordering::SeqCst);
                match self.choose(version, said, true, self.glance()) {
                    Some(Chosen::Here(here)) => self.carry_out(here, alive, screen, cursor, field)?,
                    Some(Chosen::Steps(steps)) => self.follow(&steps, alive, screen, cursor, field)?,
                    Some(Chosen::Asked | Chosen::Talk) => {}
                    None => return Err("I looked through the menus too, and could not find that"),
                }
                return Ok(None);
            }
            Step::Split(names) => desktop::split(screen, names, front().ok(), alive)?,
            Step::Create { name, ending, place } => {
                let dir = match place {
                    Some(place) => app_win::known_folder(*place),
                    None => match front().ok().filter(|w| desktop::is_folder_window(*w)) {
                        Some(window) => Some(desktop::folder_shown(window).ok_or("I cannot make files in this view")?),
                        None => app_win::known_folder(app_win::Known::Desktop),
                    },
                };
                let dir = dir.ok_or("I could not find that folder")?;
                let made = files::create(&dir, name.as_deref(), ending)?;
                let title = made.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let place = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
                // A file is made to be written in; a folder is shown where it is.
                if ending.is_empty() {
                    app_win::reveal(&made);
                } else if !files::edit(&made) {
                    return Err("I made the file but could not open it");
                }
                format!("Made {title} in {place}")
            }
            Step::EditFile(name) => {
                let shown = front().ok().and_then(desktop::folder_shown);
                let path = files::find(name, false, shown.as_deref())
                    .ok_or("I could not find that file. Open its folder, then ask again")?;
                if !files::edit(&path) {
                    return Err("I could not open that file");
                }
                format!("Opened {}", path.file_name().unwrap_or_default().to_string_lossy())
            }
            Step::CopyFile { name, cut } => {
                let window = front()?;
                if !desktop::is_folder_window(window) {
                    return Err("open its folder first, then ask again");
                }
                let title = desktop::select_item(screen, window, name)?;
                desktop::copy(window, *cut)?;
                format!("{} {title}", if *cut { "Cut" } else { "Copied" })
            }
            Step::OpenSelected => {
                let window = front()?;
                if !desktop::is_folder_window(window) {
                    return Err("say the name of what to open");
                }
                let (item, name) = desktop::selected(screen, window)?;
                desktop::bring_front(window);
                let in_view = desktop::in_view(window);
                let _through = platform::PassThrough::pill();
                drive::click(screen, window, Some(&item), [0; 4], true, alive)?;
                if !desktop::opened(window, &in_view, alive) {
                    return Err("I double-clicked it, but it did not open");
                }
                format!("Opened {name}")
            }
            Step::Open(name) if name == "private window" => desktop::open_private(alive)?.to_string(),
            Step::Open(name) | Step::Window(Verb::Restore | Verb::Focus, Who::App(name)) => {
                match desktop::open_named(screen, name, alive) {
                    Ok(_) => format!("Opened {name}"),
                    Err(reason) if reason != "unknown" => return Err(reason),
                    Err(_) => {
                        let said = format!("open {name}");
                        // Nothing is called that. An app that sounds like it was probably
                        // misheard, unless the screen shows something of that very name.
                        let on_screen = || {
                            let tree = front().and_then(|w| screen.tree(w).map_err(|_| "")).unwrap_or_default();
                            !matches!(tree.find(&said), None | Some(Found::Missing))
                        };
                        // "Open extensions", in an app known to have them.
                        let program = front().ok().and_then(app_win::exe_name).unwrap_or_default();
                        if know::how(&program, name).is_some() {
                            let part = Step::Feature { app: String::new(), what: name.clone(), said };
                            return self.step(&part, patience, alive, screen, cursor, field);
                        }
                        let shown = front().ok().and_then(desktop::folder_shown);
                        let kept = files::find(name, true, shown.as_deref())
                            .or_else(|| files::find(name, false, shown.as_deref()).filter(|_| name.ends_with(" file")));
                        if let Some(path) = kept.filter(|_| !on_screen()) {
                            let title = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                            if !(if path.is_dir() { app_win::open(&path) } else { files::edit(&path) }) {
                                return Err("I could not open that");
                            }
                            return Ok(Some(format!("Opened {title}")));
                        }
                        let shown = || {
                            let controls =
                                front().and_then(|w| screen.controls(w, 500).map_err(|_| "")).unwrap_or_default();
                            planner::obvious(&format!("click {name}"), &controls).is_some()
                        };
                        if let Some(app) = desktop::sounds_like(name).filter(|_| !shown()) {
                            desktop::open_named(screen, &app, alive)?;
                            return Ok(Some(format!("Opened {app}")));
                        }
                        self.find_and_do(&said, patience, alive, screen, cursor, field)?;
                        return Ok(None);
                    }
                }
            }
            Step::Screen(said) => {
                self.find_and_do(said, patience, alive, screen, cursor, field)?;
                return Ok(None);
            }
            Step::Search(query) => {
                if self.search_here(query, patience, alive, screen, cursor, field)? {
                    return Ok(None);
                }
                if !self.options.anywhere {
                    return Err("there is no search box here");
                }
                if !self.options.dry_run {
                    desktop::search_web(query)?;
                }
                format!("Searched for {query}")
            }
            Step::SearchWeb(query) => {
                desktop::search_web(query)?;
                format!("Searched for {query}")
            }
            Step::SearchSite { site, query } => {
                desktop::search_site(site, query)?;
                format!("Searched {site} for {query}")
            }
            Step::Type(text) => {
                let window = front()?;
                desktop::bring_front(window);
                // A box just opened may take a moment to get the keyboard.
                let start = Instant::now();
                while !screen.typing() && start.elapsed() < patience && alive() {
                    std::thread::sleep(Duration::from_millis(50));
                }
                if !screen.typing() {
                    let said = format!("type {}", dictation::tidy(text));
                    self.find_and_do(&said, patience, alive, screen, cursor, field)?;
                    return Ok(None);
                }
                self.write(window, text)
            }
            Step::Unwrite => {
                let last = self.written.lock().unwrap().clone();
                let (_, window, pieces) = last.ok_or("I have not typed anything I can take back")?;
                let gone = pieces.last().ok_or("I have not typed anything I can take back")?;
                self.erase(window, gone, screen)?;
                self.forget_written(None);
                "Took that back".to_string()
            }
            Step::Trim { sentence } => {
                let last = self.written.lock().unwrap().clone();
                let (_, window, pieces) = last.ok_or("I have not typed anything I can take back")?;
                let all = pieces.concat();
                let (rest, gone) = dictation::split_last(&all, *sentence);
                if gone.trim().is_empty() {
                    return Err("I have not typed anything I can take back");
                }
                self.erase(window, gone, screen)?;
                self.forget_written(Some(rest.to_string()));
                format!("Deleted the last {}", if *sentence { "sentence" } else { "word" })
            }
            Step::Dictate(on) => {
                if *on {
                    platform::watch_hands();
                    *self.written.lock().unwrap() = Some((Instant::now(), front()?, Vec::new()));
                }
                self.dictating.store(*on, Ordering::SeqCst);
                if *on {
                    "Dictating. Say stop dictation to end".to_string()
                } else {
                    "Dictation off".to_string()
                }
            }
            Step::Snap { left, who } => {
                let front = if *who == Who::Front { Some(front()?) } else { None };
                let what = desktop::snap(*left, who, front)?;
                format!("{} on the {}", what.trim_end_matches(".exe"), if *left { "left" } else { "right" })
            }
            Step::Screenshot => {
                desktop::screenshot();
                "Screenshot saved in Pictures".to_string()
            }
            Step::Lock => {
                desktop::lock()?;
                "Locked".to_string()
            }
            // Not an app here but a site: "close Spotify" is then its tab.
            Step::Window(Verb::Close, Who::App(name))
                if desktop::find_app(name).is_none() && desktop::is_site(name) =>
            {
                format!("Closed {}", desktop::close_site(screen, name, alive)?)
            }
            Step::Window(verb, who) => {
                if *verb == Verb::Close {
                    // Closing can lose work, so it is held like a risky button.
                    let window = match who {
                        Who::App(name) => desktop::find_app(name).ok_or("that app is not open")?.window,
                        _ => front()?,
                    };
                    if !self.options.no_confirm {
                        // A browser takes all its pages with it: say so, and wait longer.
                        let pages = desktop::tab_count(screen, window);
                        let name = if pages > 1 {
                            format!("Close the window with all {pages} tabs. Say no to keep it")
                        } else {
                            "Close window".into()
                        };
                        let whole = Control { kind: "window", name, rect: platform::window_rect(window) };
                        let time = if pages > 1 { self.pause() * 2 } else { self.pause() };
                        if !self.hold(&whole, time, alive, cursor) {
                            return Err("called off");
                        }
                    }
                }
                let front = if *who == Who::Front { Some(front()?) } else { None };
                let what = desktop::window_verb(*verb, who, front)?;
                format!("{} {}", past(*verb), what.trim_end_matches(".exe"))
            }
            Step::Backspace(count) => {
                let window = front()?;
                if terminal(window) {
                    return Err("I do not delete words in a terminal");
                }
                *self.written.lock().unwrap() = None;
                desktop::bring_front(window);
                if !screen.typing() {
                    if let Some((_, box_)) = field.as_ref().filter(|(w, _)| *w == window) {
                        screen.activate_control(window, box_);
                    }
                    if !screen.typing() {
                        return Err("click the text box first");
                    }
                }
                let before = screen.focused_text();
                if before.as_ref().is_some_and(|t| t.trim().is_empty()) {
                    return Err("there is nothing to delete");
                }
                // Never more words than the box holds.
                let held = before.as_ref().map_or(usize::MAX, |t| t.split_whitespace().count());
                let count = usize::from(*count).min(held);
                for _ in 0..count {
                    platform::chord(&[0x11, 0x08]);
                }
                if before.is_some() {
                    let start = Instant::now();
                    loop {
                        std::thread::sleep(Duration::from_millis(50));
                        let now = screen.focused_text();
                        // An old-style box takes Ctrl+Backspace as a character of its own.
                        if now.as_ref().is_some_and(|t| t.contains('\u{7f}')) {
                            for _ in 0..count {
                                platform::chord(&[0x08]);
                            }
                            return Err("this box cannot delete a word at a time");
                        }
                        if now != before {
                            break;
                        }
                        if start.elapsed() > Duration::from_secs(1) {
                            return Err("nothing was deleted");
                        }
                    }
                }
                if count == 1 {
                    "Deleted a word".to_string()
                } else {
                    format!("Deleted {count} words")
                }
            }
            Step::Keys(name, keys) => {
                // What was typed has been sent with Enter; it is no longer there to take back.
                if *keys == [0x0D] {
                    self.written.lock().unwrap().take();
                }
                let window = front()?;
                desktop::bring_front(window);
                if ["copy", "cut"].contains(name) {
                    desktop::copy(window, *name == "cut")?;
                    return Ok(Some(if *name == "cut" { "Cut" } else { "Copied" }.into()));
                }
                if *name == "close tab" {
                    if let Some(done) = desktop::close_front_tab(screen, window, alive) {
                        done?;
                        return Ok(Some("Closed the tab".into()));
                    }
                }
                // Without a text box these would delete whatever is selected instead.
                if ["clear text", "delete text"].contains(name) && !screen.typing() {
                    if let Some((_, box_)) = field.as_ref().filter(|(w, _)| *w == window) {
                        screen.activate_control(window, box_);
                    }
                    if !screen.typing() {
                        return Err("click the text box first");
                    }
                }
                // The same key does more in some apps.
                if !self.key_allowed(window, name, alive, cursor) {
                    return Err("called off");
                }
                if !platform::chord(keys) {
                    return Err("Windows did not accept the keys. That window may be run as administrator");
                }
                name.to_string()
            }
        }))
    }

    /// Whether everything said is being typed.
    pub fn dictating(&self) -> bool {
        self.dictating.load(Ordering::SeqCst)
    }

    /// What is left of the typed pieces once the last has been taken off, or with
    /// `shorter` in its place all of them as that one.
    fn forget_written(&self, shorter: Option<String>) {
        let mut written = self.written.lock().unwrap();
        if let Some((_, _, pieces)) = written.as_mut() {
            match shorter {
                Some(rest) => *pieces = if rest.is_empty() { Vec::new() } else { vec![rest] },
                None => {
                    pieces.pop();
                }
            }
        }
    }

    /// Takes `gone` off the end of the box, only if the box still ends with it.
    fn erase(&self, window: Window, gone: &str, screen: &Screen) -> Outcome {
        if !desktop::bring_front(window) || !screen.typing() {
            return Err("click in the box I typed in, then ask again");
        }
        let before = screen.focused_text();
        let Some((rest, count)) = before.as_deref().and_then(|b| take_back(b, gone)) else {
            // A terminal and some apps cannot be read back. If nobody has touched the
            // keyboard or mouse since it was typed, the cursor is still where it ended.
            if platform::hands_on() {
                return Err("you typed or clicked since, so I deleted nothing. Say undo instead");
            }
            for _ in 0..gone.chars().count() {
                platform::chord(&[0x08]);
            }
            return Ok(());
        };
        platform::chord(&[0x11, 0x23]); // to the end of the text
        for _ in 0..count {
            platform::chord(&[0x08]);
        }
        let start = Instant::now();
        while screen.focused_text().is_none_or(|now| flat(&now).trim_end() != rest.trim_end()) {
            if start.elapsed() > Duration::from_secs(3) {
                return Err("the box does not look right. Say undo to bring the text back");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// Types dictated speech as clean text, following on from what was dictated before.
    fn write(&self, window: Window, raw: &str) -> String {
        // The words as said, with spoken marks, hesitations and stumbles seen to. No
        // model rewrites them.
        let mut pieces = match self.written.lock().unwrap().take() {
            Some((when, w, pieces)) if w == window && when.elapsed() < Duration::from_secs(60) => pieces,
            _ => Vec::new(),
        };
        let text = dictation::join(pieces.last().map(String::as_str), &dictation::tidy(raw));
        // From now on, whether the person touches anything tells if this can be taken back.
        platform::watch_hands();
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                platform::chord(&[0x10, 0x0D]); // Shift+Enter: a bare Enter sends in chat apps
            }
            if !platform::type_text(line) {
                return "Stopped typing: the window changed".into();
            }
        }
        let said = format!("Typed {}", text.trim());
        pieces.push(text);
        *self.written.lock().unwrap() = Some((Instant::now(), window, pieces));
        said
    }

    /// Works out one request against the window in front, and does it.
    fn find_and_do(
        &self,
        words: &str,
        patience: Duration,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> Outcome {
        let start = Instant::now();
        loop {
            let late = start.elapsed() >= patience;
            if let Some(window) = self.target() {
                let tree = screen.tree(window).unwrap_or_default();
                // Pictures are slow, so they are for when the tree has had its chance.
                match self.work_out(window, &tree, words, true, alive, &|| late) {
                    Worked::Do(here) => return self.carry_out(here, alive, screen, cursor, field),
                    Worked::Asked => return Ok(()),
                    Worked::Nothing => {}
                }
            }
            if !alive() {
                return Err("called off");
            }
            if late {
                return Err("I could not find that on screen");
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    /// Presses one node of a tree just read, as `carry_out` presses a planned one.
    #[allow(clippy::too_many_arguments)]
    fn drive_on(
        &self,
        window: Window,
        tree: &Tree,
        at: usize,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> std::result::Result<String, &'static str> {
        let target = tree.control(at);
        let name = target.name.clone();
        self.carry_out(
            Here { window, command: click(target), seen: None, opens: false },
            alive,
            screen,
            cursor,
            field,
        )?;
        Ok(format!("Pressed {name}"))
    }

    /// Closes the pop-up in front, and sees that it has gone.
    fn dismiss(
        &self,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> std::result::Result<String, &'static str> {
        let window = self.target().ok_or("no window to act on")?;
        let before = screen.tree(window).map_err(|_| "I could not read the window")?;
        let closer = before.closer().map(|at| before.control(at));
        match &closer {
            Some(button) => {
                let command = click(button.clone());
                self.perform(&Here { window, command, seen: None, opens: false }, alive, screen, cursor, field)?;
            }
            None => {
                desktop::bring_front(window);
                platform::press("escape");
            }
        }
        for _ in 0..8 {
            std::thread::sleep(Duration::from_millis(150));
            let after = screen.tree(window).map_err(|_| "I could not read the window")?;
            let gone = match (before.dialog(), &closer) {
                (Some(_), _) => !after.has_dialog(),
                (None, Some(button)) => after.node_of(button).is_none_or(|at| !after.nodes[at].visible),
                (None, None) => return Err("I pressed Escape, but I could not see a pop-up to check"),
            };
            if gone {
                return Ok("Closed the pop-up".into());
            }
        }
        Err("the pop-up is still there")
    }

    /// "Play x": what is on screen, else the player in front, else YouTube. Spotify only
    /// when it is in front or the person has said it is their music app.
    fn play(
        &self,
        query: Option<&str>,
        patience: Duration,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> std::result::Result<Option<String>, &'static str> {
        // A page just opened by the step before must have had time to show itself.
        std::thread::sleep(patience.min(Duration::from_millis(700)));
        let window = self.target();
        let tree = window.and_then(|w| screen.tree(w).ok()).unwrap_or_default();
        if let Some(window) = window {
            let wanted = query.map_or("play the video".to_string(), |q| format!("play {q}"));
            if let Some(Found::One(at)) = tree.find(&wanted) {
                return self.drive_on(window, &tree, at, alive, screen, cursor, field).map(Some);
            }
        }
        // "the episode", "it": what is already there, not something to search for.
        const HERE: &[&str] = &[
            "the", "this", "that", "it", "my", "a", "episode", "video", "movie", "lecture", "clip", "trailer", "song",
            "track", "one",
        ];
        let pointing = query.is_some_and(|q| q.to_lowercase().split_whitespace().all(|w| HERE.contains(&w)));
        if pointing {
            let title = desktop::media(Media::Play).map_err(|_| "I see nothing here to play")?;
            return Ok(Some(format!("Playing {title}")));
        }
        let spotify = window.is_some_and(|w| {
            app_win::exe_name(w).is_some_and(|e| e == "spotify.exe") || platform::title_of(w).contains("Spotify")
        }) || crate::settings::Settings::load().memory
            && crate::personal::choice(&crate::personal::load(&crate::settings::dir()), "music app")
                .is_some_and(|(app, _)| app == "spotify");
        if spotify {
            return Ok(Some(format!("Playing {}", desktop::play_music(screen, query, alive)?)));
        }
        if query.is_none() {
            if let Ok(title) = desktop::media(Media::Play) {
                return Ok(Some(format!("Playing {title}")));
            }
        }
        let wanted = query.unwrap_or("music");
        desktop::search_site("youtube", wanted)?;
        self.results_shown(wanted, alive)?;
        let window = self.target().ok_or("no window to act on")?;
        let name = desktop::open_video(screen, window, wanted, alive)?;
        Ok(Some(format!("Playing {name}")))
    }

    /// Types into the search box of the window in front. False if it has none.
    fn search_here(
        &self,
        query: &str,
        patience: Duration,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> std::result::Result<bool, &'static str> {
        let start = Instant::now();
        let (window, target) = loop {
            let window = self.target().ok_or("no window to act on")?;
            let controls = screen.controls(window, 500).unwrap_or_default();
            if let Some(found) = controls.into_iter().find(planner::search_box) {
                break (window, found);
            }
            if start.elapsed() >= patience || !alive() {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        self.log(
            "acting",
            json!({"action": "type", "target": target.name, "text": query, "box": target.rect,
                                  "app": app_win::exe_name(window)}),
        );
        if self.options.dry_run {
            cursor.point_at(target.centre());
        } else {
            let _through = platform::PassThrough::pill();
            desktop::bring_front(window);
            self.drive_to(window, &target, true, false, screen, alive)?;
            std::thread::sleep(Duration::from_millis(80));
            if !screen.typing() {
                return Err("the search box did not open");
            }
            platform::chord(&[0x11, 0x41]); // replace what is there
            drive::write(query, alive)?;
            platform::press("enter");
            *field = Some((window, target));
        }
        self.log("done", json!({"dry_run": self.options.dry_run, "how": "keyboard"}));
        Ok(true)
    }

    /// Risky targets, and anything found in a picture, are shown and held so
    /// the user can call them off.
    fn confirmed(&self, plan: &Here, alive: &dyn Fn() -> bool, cursor: &Cursor) -> bool {
        if matches!(&plan.command.action, Action::Press(key) if key == "enter") {
            return self.key_allowed(plan.window, "press enter", alive, cursor);
        }
        let Some(target) = &plan.command.target else { return true };
        let risky = planner::risky(&target.name) && !self.options.no_confirm;
        let time = match (risky, &plan.seen) {
            (true, _) => self.pause(),
            (false, Some(_)) => HOLD_SEEN,
            (false, None) => return true,
        };
        self.hold(target, time, alive, cursor)
    }

    fn key_allowed(&self, window: Window, key: &str, alive: &dyn Fn() -> bool, cursor: &Cursor) -> bool {
        let app = app_win::exe_name(window).unwrap_or_default();
        let chats = [
            "whatsapp.exe",
            "whatsapp.root.exe",
            "telegram.exe",
            "slack.exe",
            "discord.exe",
            "ms-teams.exe",
            "teams.exe",
        ];
        let name = match key {
            "press enter" if terminal(window) => "Enter to run the line",
            "press enter" if chats.contains(&app.as_str()) => "Enter to send",
            "press delete" if app == "explorer.exe" => "Delete the selected files",
            _ => return true,
        };
        if self.options.no_confirm {
            return true;
        }
        let shown = Control { kind: "window", name: name.into(), rect: platform::window_rect(window) };
        self.hold(&shown, self.pause(), alive, cursor) && self.target() == Some(window)
    }

    fn pause(&self) -> Duration {
        match self.options.confirm_secs {
            0 => CONFIRM,
            s => Duration::from_secs(s),
        }
    }

    /// Shows what is about to happen; false if the user calls it off.
    fn hold(&self, target: &Control, time: Duration, alive: &dyn Fn() -> bool, cursor: &Cursor) -> bool {
        self.log("confirm", json!({"target": target.name, "box": target.rect, "seconds": time.as_secs_f32()}));
        cursor.point_at(target.centre());
        let start = Instant::now();
        while start.elapsed() < time {
            if !alive() || platform::user_moving() || platform::killed() {
                return false;
            }
        }
        true
    }

    /// A target from a screenshot must still look exactly as it did, with
    /// nothing over it.
    fn unchanged(&self, plan: &Here) -> bool {
        let (Some(seen), Some(target)) = (&plan.seen, &plan.command.target) else { return true };
        (self.options.dry_run || platform::on_top(plan.window, target.centre()))
            && platform::capture(plan.window).is_some_and(|now| now.on_screen(target.rect) == *seen)
    }

    /// Does it, and then checks the tree for what came of a press.
    fn run(
        &self,
        plan: &Here,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> Outcome {
        let in_view = desktop::in_view(plan.window);
        let watched = plan.command.action == Action::Click && !plan.opens && !self.options.dry_run;
        let watch = watched.then(|| Watch::new(plan.window)).flatten();
        let (how, before) = self.perform(plan, alive, screen, cursor, field)?;
        self.log("done", json!({"dry_run": self.options.dry_run, "how": how}));
        let (Some(before), Some(target), Action::Click) = (before, &plan.command.target, &plan.command.action) else {
            return Ok(());
        };
        if plan.opens {
            if !desktop::opened(plan.window, &in_view, alive) {
                return Err("I double-clicked it, but it did not open");
            }
            self.log("verified", json!({"seen": "it opened"}));
            return Ok(());
        }
        // A text box only takes the keyboard: nothing on screen need change.
        if target.kind == "textbox" || plan.seen.is_some() {
            return Ok(());
        }
        // As soon as the window comes to rest; then by the clock, for what is slow to say so.
        let first = if watch.and_then(|w| w.settle(alive)).is_some() { 0 } else { 250 };
        for wait in [first, 500, 900] {
            std::thread::sleep(Duration::from_millis(wait));
            if !alive() {
                return Ok(());
            }
            let Ok(after) = screen.tree(plan.window) else { return Ok(()) };
            if let Some(seen) = before.evidence(&after, target) {
                self.log("verified", json!({"seen": seen}));
                return Ok(());
            }
        }
        self.log(
            "answer",
            json!({"title": format!("I clicked {}, but I could not see anything change", target.name),
            "detail": ""}),
        );
        Ok(())
    }

    /// Travels to a control and clicks it. The pattern of the app is the way round only
    /// when the pointer cannot get there. Returns how, and the tree it was found in.
    fn drive_to(
        &self,
        window: Window,
        target: &Control,
        listed: bool, // false: found in a picture, so there is no element
        twice: bool,
        screen: &Screen,
        alive: &dyn Fn() -> bool,
    ) -> std::result::Result<(&'static str, Option<Tree>), &'static str> {
        let tree = if listed { screen.tree(window).ok() } else { None };
        let element = match &tree {
            Some(tree) => tree.element(tree.node_of(target).ok_or("it moved or closed, say it again")?),
            None if listed => return Err("I could not read the window"),
            None => None,
        };
        match drive::click(screen, window, element, target.rect, twice, alive) {
            Ok(()) => Ok(("pointer", tree)),
            Err(why) if !twice && why != drive::TAKEN && why != drive::STOPPED => {
                if element.is_some_and(|e| screen.activate(e, target.kind == "textbox")) {
                    Ok(("accessibility", tree))
                } else {
                    Err(why)
                }
            }
            Err(why) => Err(why),
        }
    }

    /// The action alone: how it was done, with no word on whether it worked.
    fn perform(
        &self,
        plan: &Here,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) -> std::result::Result<(&'static str, Option<Tree>), &'static str> {
        let _through = platform::PassThrough::pill();
        let Command { action, target } = &plan.command;
        self.log(
            "acting",
            json!({
                "action": action.name(),
                "target": target.as_ref().map(|t| &t.name),
                "text": match action { Action::Type(text) => Some(text), _ => None },
                "box": target.as_ref().map(|t| t.rect),
                "app": app_win::exe_name(plan.window),
            }),
        );
        if self.options.dry_run {
            if let Some(t) = target {
                cursor.point_at(t.centre());
            }
            return Ok(("none", None));
        }
        desktop::bring_front(plan.window);
        if let Some(t) = target.as_ref().filter(|t| t.kind == "textbox") {
            *field = Some((plan.window, t.clone()));
        }
        let listed = plan.seen.is_none();
        Ok(match (action, target) {
            (Action::Click, Some(t)) => self.drive_to(plan.window, t, listed, plan.opens, screen, alive)?,
            (Action::Type(text), Some(t)) => {
                let (how, _) = self.drive_to(plan.window, t, listed, false, screen, alive)?;
                std::thread::sleep(Duration::from_millis(80));
                if !screen.typing() {
                    return Err("that box did not take the keyboard");
                }
                platform::chord(&[0x11, 0x23]); // after what is there
                drive::write(text, alive)?;
                (how, None)
            }
            (Action::Press(key), _) => {
                if !platform::press(key) {
                    return Err("Windows did not accept the key");
                }
                ("keyboard", None)
            }
            (Action::Scroll { up }, _) => {
                drive::wheel(plan.window, *up, alive)?;
                ("pointer", None)
            }
            _ => ("none", None),
        })
    }
}

fn click(target: Control) -> Command {
    Command { action: Action::Click, target: Some(target) }
}

fn dictated(words: &str) -> Vec<Step> {
    let said = words.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    if ["delete it", "delete this", "erase it", "erase that", "undo"].contains(&said.as_str()) {
        return vec![Step::Unwrite];
    }
    // "type ..." is the words after it, whatever they are.
    if said.starts_with("type ") {
        let rest = words.trim().split_once(' ').map_or("", |(_, rest)| rest.trim_start());
        return vec![Step::Type(rest.to_string())];
    }
    match intent::parse(words).as_deref() {
        Some([Step::Keys("delete word", _) | Step::Backspace(1)]) => vec![Step::Trim { sentence: false }],
        Some(
            [step @ (Step::Keys("new line" | "press enter", _) | Step::Backspace(_) | Step::Unwrite | Step::Trim { .. })],
        ) => {
            vec![step.clone()]
        }
        _ => vec![Step::Type(words.to_string())],
    }
}

fn terminal(window: Window) -> bool {
    let shells = ["windowsterminal.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe"];
    app_win::exe_name(window).is_some_and(|exe| shells.contains(&exe.as_str()))
}

/// One kind of line end, as boxes differ.
fn flat(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// If `held` still ends with what was typed: what would be left without it, and how many
/// characters that takes off.
fn take_back(held: &str, typed: &str) -> Option<(String, usize)> {
    let (held, typed) = (flat(held), flat(typed));
    let kept = held.trim_end();
    let mut rest = kept.strip_suffix(typed.trim()).filter(|_| !typed.trim().is_empty())?;
    // The space put in front of a follow-on goes too.
    if typed.starts_with(' ') {
        rest = rest.strip_suffix(' ').unwrap_or(rest);
    }
    Some((rest.to_string(), held[rest.len()..].chars().count()))
}

/// Would pressing this close the whole window, when something in it was named?
fn shuts_window(words: &str, window: Window, target: &Control) -> bool {
    let [_, top, right, _] = platform::window_rect(window);
    let (x, y) = target.centre();
    let line = words.to_lowercase();
    let vague = ["close", "click", "press", "tap", "the", "button", "x", "on", "window", "this", "app"];
    let named = line.split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_empty() && !vague.contains(&w));
    named && (right - 75..=right).contains(&x) && (top..top + 60).contains(&y)
}

/// The key for one character of a sum.
fn calculator_key(c: char) -> Option<&'static [u16]> {
    const DIGITS: [[u16; 1]; 10] = [[0x30], [0x31], [0x32], [0x33], [0x34], [0x35], [0x36], [0x37], [0x38], [0x39]];
    Some(match c {
        '0'..='9' => &DIGITS[c as usize - '0' as usize],
        '+' => &[0x6B],
        '-' => &[0x6D],
        '*' => &[0x6A],
        '/' => &[0x6F],
        '.' => &[0x6E],
        '=' => &[0x0D],
        _ => return None,
    })
}

/// What a step is doing, for the pill.
fn doing(step: &Step) -> String {
    match step {
        Step::Volume(_) => "Changing the volume".into(),
        Step::Brightness(_) => "Changing the brightness".into(),
        Step::Media(Media::Pause | Media::PauseMusic | Media::PauseSpotify) => "Pausing".into(),
        Step::Media(Media::Next) => "Next track".into(),
        Step::Media(Media::Previous) => "Previous track".into(),
        Step::Media(Media::Play) | Step::PlayMusic(None) | Step::Play(None) => "Starting the music".into(),
        Step::Dismiss => "Closing the pop-up".into(),
        Step::PlayMusic(Some(song)) | Step::Play(Some(song)) => format!("Finding {song}"),
        Step::Playlist(_) => "Finding the playlist".into(),
        Step::Mail { .. } => "Opening the mail".into(),
        Step::SelectMail => "Selecting the mail".into(),
        Step::Sound { on, .. } => if *on { "Unmuting" } else { "Muting" }.into(),
        Step::CloseSite(name) => format!("Closing {name}"),
        Step::CloseThis => "Closing this".into(),
        Step::Tab { close, .. } => if *close { "Closing the tab" } else { "Going to the tab" }.into(),
        Step::Ask(_) => "Looking".into(),
        Step::Assist(task) => match task {
            Task::Write(_) => "Writing".into(),
            Task::Rewrite(_) => "Rewriting".into(),
            Task::Summarize => "Summing it up".into(),
            Task::Timer { .. } | Task::At { .. } | Task::NoTime => "Setting a timer".into(),
            Task::CancelTimers => "Cancelling timers".into(),
            Task::Note(_) => "Making a note".into(),
            Task::Remember(_) | Task::Forget(_) | Task::AboutMe => "Memory".into(),
            Task::ReadNotes => "Opening your notes".into(),
            Task::Time | Task::Date | Task::Sum(_) | Task::Question(_) => "Thinking".into(),
        },
        Step::Open(name) => format!("Opening {name}"),
        Step::OpenSelected => "Opening it".into(),
        Step::Split(_) => "Splitting the screen".into(),
        Step::Feature { what, .. } => format!("Going to {what}"),
        Step::Explore(_) => "Looking through the menus".into(),
        Step::Digest(crate::digest::Wanted::Unread) => "Looking for what is unread".into(),
        Step::Digest(_) => "Reading it".into(),
        Step::Menu { menu, item } => format!("Choosing {item} from {menu}"),
        Step::Visit { name, .. } => format!("Going to {name}"),
        Step::Create { ending, .. } => if ending.is_empty() { "Making a folder" } else { "Making a file" }.into(),
        Step::EditFile(name) => format!("Opening {name}"),
        Step::CopyFile { name, cut } => format!("{} {name}", if *cut { "Cutting" } else { "Copying" }),
        Step::Search(query) | Step::SearchWeb(query) => format!("Searching for {query}"),
        Step::SearchSite { site, query } => format!("Searching {site} for {query}"),
        Step::Type(_) => "Typing".into(),
        Step::Item { n, kind } => format!("Opening {kind:?} {n}").to_lowercase(),
        Step::Message { text, send } => format!("{} {text}", if *send { "Sending" } else { "Writing" }),
        Step::Send => "Sending it".into(),
        Step::Unwrite | Step::Trim { .. } => "Taking that back".into(),
        Step::Dictate(on) => if *on { "Starting dictation" } else { "Ending dictation" }.into(),
        Step::Snap { left, .. } => format!("Moving it {}", if *left { "left" } else { "right" }),
        Step::Screenshot => "Taking a screenshot".into(),
        Step::Lock => "Locking".into(),
        Step::Window(verb, Who::Front) => format!("{verb:?} window"),
        Step::Window(verb, Who::All) => format!("{verb:?} all windows"),
        Step::Window(verb, Who::App(name)) => format!("{verb:?} {name}"),
        Step::Keys(name, _) => name.to_string(),
        Step::Backspace(_) => "Backspace".into(),
        Step::Screen(words) => words.clone(),
    }
}

fn past(verb: Verb) -> &'static str {
    match verb {
        Verb::Close => "Closed",
        Verb::Minimize => "Minimized",
        Verb::Maximize => "Maximized",
        Verb::Restore => "Restored",
        Verb::Focus => "Switched to",
    }
}

/// Whether a chosen label carries what sets it apart from the rest of the window.
/// A thing with no name of its own cannot be checked here.
fn named_apart(tree: &Tree, words: &str, label: &str) -> bool {
    let controls = tree.controls(500);
    let others: Vec<&str> = controls.iter().map(|c| c.name.as_str()).collect();
    label.is_empty() || planner::fits_request(words, label, &others)
}

/// What is left of a plan made from a sentence in which the speaker changed their mind:
/// nothing is deleted, sent or bought on one, and a message is written but not sent.
fn careful(work: Work) -> Option<Work> {
    match work {
        Work::Here(here) => {
            let risky = here.command.target.as_ref().is_some_and(|t| planner::risky(&t.name));
            (!risky).then_some(Work::Here(here))
        }
        Work::Steps(mut steps) => {
            steps.retain_mut(|step| match step {
                Step::Send => false,
                Step::Message { send, .. } => {
                    *send = false;
                    true
                }
                Step::Screen(said) => !planner::risky(said),
                Step::Feature { what, .. } => !planner::risky(what),
                Step::Menu { item, .. } => !planner::risky(item),
                Step::Keys(name, _) => !planner::risky(name) && *name != "clear text",
                _ => true,
            });
            (!steps.is_empty()).then_some(Work::Steps(steps))
        }
        task => Some(task),
    }
}

#[cfg(test)]
mod correction_tests {
    use super::*;

    #[test]
    fn nothing_final_after_a_change_of_mind() {
        let steps = |steps: Vec<Step>| match careful(Work::Steps(steps)) {
            Some(Work::Steps(steps)) => steps,
            _ => Vec::new(),
        };
        assert!(steps(vec![Step::Send, Step::Screen("click delete".into())]).is_empty());
        assert_eq!(
            steps(vec![Step::Message { text: "hi".into(), send: true }]),
            [Step::Message { text: "hi".into(), send: false }]
        );
        assert_eq!(steps(vec![Step::Screen("archive it".into())]).len(), 1);
    }
}

/// From here on a pick stands although its label has other words than were said.
const SURE: f32 = 0.75;

/// What one request on screen comes to. Code settles what it can from the tree; for the
/// rest the model picks from the likeliest controls, if `ask`.
fn plan(brain: &Brain, front: &str, tree: &Tree, words: &str, ask: bool) -> Result<Choice> {
    let controls = tree.controls(500);
    // "Notes dot txt" is how a file name is said.
    let words = &words.replace(" dot ", ".");
    // What to write, and where, is said outright.
    if let Some(command) = planner::writing(words, &controls) {
        return Ok(Choice::Act(command, "tree"));
    }
    match tree.find(words) {
        // A counted or placed thing is told apart by that; a named one by its name.
        Some(Found::One(at)) if Tree::exact_only(words) || named_apart(tree, words, &tree.control(at).name) => {
            return Ok(Choice::Act(click(tree.control(at)), "tree"));
        }
        Some(Found::Which(many)) => return Ok(Choice::Ask(many.into_iter().map(|i| tree.control(i)).collect())),
        _ => {}
    }
    // "Episode one" is not the "Episodes" link: no likeness may stand in.
    if !Tree::exact_only(words) {
        // Keys, scrolling and other names for the usual buttons.
        if let Some(command) = planner::obvious(words, &controls) {
            return Ok(Choice::Act(command, "tree"));
        }
        // "check the message from Asha": the one thing here with that name.
        let names: Vec<String> = controls
            .iter()
            .map(|c| if tree.loosely_named(c, words) { String::new() } else { c.name.clone() })
            .collect();
        if let Some(i) = desktop::best_match(&names, words).filter(|&i| named_apart(tree, words, &controls[i].name)) {
            return Ok(Choice::Act(click(controls[i].clone()), "tree"));
        }
    }
    if !ask {
        return Ok(Choice::Nothing);
    }
    let named = choose::named(&brain.name(&choose::naming(front, "", words))?);
    if named.is_none() && !asked::worth_asking(words) {
        return Ok(Choice::Nothing);
    }
    let hints = named.unwrap_or_default();
    let options = choose::on_screen(&controls, words, &hints);
    let reply = brain.complete(&choose::picking(front, "", words, &options))?;
    let Some((n, sure, _)) = choose::picked(&reply, options.len()) else { return Ok(Choice::Nothing) };
    let pick = &options[n - 1];
    #[cfg(test)]
    if std::env::var("WHY").is_ok() {
        let apart = |t: &Control| planner::sensible(&click(t.clone()), words) && named_apart(tree, words, &t.name);
        let checked = matches!(&pick.act, choose::Act::Press(c) if apart(c));
        let listed: Vec<&str> = options.iter().map(|o| o.text.as_str()).collect();
        println!("  [{}] {sure:.2} checked {checked} {:?} of {listed:?}", hints.trim(), pick.text);
    }
    if !choose::trusted(sure, words, &pick.text, true) {
        return Ok(Choice::Nothing);
    }
    let command = match &pick.act {
        choose::Act::Press(control) => Some(click(control.clone())),
        choose::Act::Do(steps) => match steps.as_slice() {
            [Step::Screen(scroll)] => planner::obvious(scroll, &[]),
            _ => None,
        },
        _ => None,
    };
    // A label need not repeat what was said ("the dark theme" is "Dark mode") when the model
    // is sure of it, unless pressing it could do harm.
    let meant = format!("{words} {hints}");
    let fits = |t: &Control| {
        !tree.loosely_named(t, words)
            && choose::related(&t.name, &meant)
            && (sure >= SURE && !planner::risky(&t.name) || named_apart(tree, words, &t.name))
    };
    let command = command.filter(|c| planner::sensible(c, words)).filter(|c| c.target.as_ref().is_none_or(fits));
    Ok(command.map_or(Choice::Nothing, |c| Choice::Act(c, "model")))
}

/// Connects the listening loop to the agent and the speech model.
pub struct Voice {
    pub agent: Arc<Agent>,
    pub speech: Speech,
}

impl ears::Listener for Voice {
    fn transcribe(&mut self, audio: &[f32]) -> String {
        self.speech.transcribe(audio).unwrap_or_else(|e| {
            self.agent.log("error", json!({"speech": e.to_string()}));
            String::new()
        })
    }

    fn speech(&mut self, _: u64) {
        self.agent.on_speech();
    }

    fn patience(&self, words: &str) -> u32 {
        // Written sentences come with longer pauses for thought.
        if self.agent.dictating.load(Ordering::SeqCst) {
            700
        } else {
            intent::patience(words)
        }
    }

    fn guess(&mut self, utterance: u64, words: &str) {
        self.agent.hear_guess(utterance, words);
    }

    fn done(&mut self, utterance: u64, words: &str) {
        self.agent.hear_final(utterance, words);
    }
}

/// Runs each phrase through the planner and the screenshot path, and prints
/// what it would pick. Boxes are relative to the window.
pub fn look(title: &str, phrases: impl Iterator<Item = String>) -> Result<()> {
    let window = platform::find_window(title).ok_or("no window with that title")?;
    let screen = Screen::new()?;
    let brain = Brain::start()?;
    let vision = Vision::new();
    for words in phrases {
        let tree = screen.tree(window)?;
        brain.warm();
        let start = Instant::now();
        let listed = match plan(&brain, title, &tree, &words, true)? {
            Choice::Act(command, _) => Some(command),
            _ => None,
        };
        let (by, target) = match listed {
            Some(command) => ("list", command.target),
            None => match vision.look(&brain, window, &words, None, &|| true)? {
                Some(found) => (found.by, found.command.target),
                None => ("none", None),
            },
        };
        let origin = platform::capture(window).map_or((0, 0), |i| (i.left, i.top));
        let rect = target
            .as_ref()
            .map(|t| [t.rect[0] - origin.0, t.rect[1] - origin.1, t.rect[2] - origin.0, t.rect[3] - origin.1]);
        println!(
            "{}",
            json!({"said": words, "by": by, "label": target.map(|t| t.name), "box": rect,
                              "ms": start.elapsed().as_millis() as u64})
        );
    }
    Ok(())
}

#[cfg(test)]
mod take_back_tests {
    use super::{dictated, Step};

    #[test]
    fn taking_words_back_while_dictating() {
        assert_eq!(dictated("delete the last word."), vec![Step::Trim { sentence: false }]);
        assert_eq!(crate::dictation::command("delete last sentence."), Some(Step::Trim { sentence: true }));
        assert_eq!(dictated("type close the window"), vec![Step::Type("close the window".into())]);
        assert_eq!(dictated("Delete what you have written."), vec![Step::Unwrite]);
        assert_eq!(dictated("delete it"), vec![Step::Unwrite]);
        for text in ["type delete it", "delete what you wrote to him yesterday", "we should delete it later"] {
            assert!(matches!(dictated(text).as_slice(), [Step::Type(_)]), "{text}");
        }
    }

    #[test]
    fn only_what_was_typed() {
        assert_eq!(super::take_back("mine\r\nours one\r\ntwo", "ours one\ntwo"), Some(("mine\n".into(), 12)));
        assert_eq!(super::take_back("mine ours ", " ours"), Some(("mine".into(), 6)));
        assert_eq!(super::take_back("ours, then more", "ours"), None);
        assert_eq!(super::take_back("anything", ""), None);
    }
}

/// Near-miss and plain click requests through the app's own choosing. Needs the model:
/// `CASES=<file> THEATR_LIVE=1 cargo test near_eval -- --ignored --nocapture`
#[cfg(test)]
mod near_eval {
    use super::*;
    use crate::tree::{Kind, Node, Raw};

    fn screen(lines: &[String]) -> Tree {
        let leaves = lines.iter().enumerate().map(|(i, line)| {
            let (kind, name) = line.split_once(' ').unwrap();
            let kind = match kind {
                "link" => Kind::Link,
                "textbox" => Kind::Textbox,
                "tab" => Kind::Tab,
                "checkbox" => Kind::Checkbox,
                "listitem" => Kind::Item,
                _ => Kind::Button,
            };
            let (x, y) = (100 + 400 * (i as i32 / 20), 100 + 40 * (i as i32 % 20));
            Raw::new(Node::new(kind, name, [x, y, x + 200, y + 30]), vec![])
        });
        Tree::build(Raw::new(Node::new(Kind::Group, "", [0, 0, 1600, 1000]), leaves.collect()))
    }

    /// What a picture model would likely point at: the label sharing the most words.
    fn nearest(tree: &Tree, words: &str) -> Option<Control> {
        let said: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let shared =
            |c: &Control| c.name.to_lowercase().split_whitespace().filter(|w| said.iter().any(|s| s == w)).count();
        tree.controls(500).into_iter().max_by_key(shared).filter(|c| shared(c) > 0)
    }

    /// Self-corrections the way the app takes them: settled into one request, then the
    /// grammar, then whatever chooses on the screen, then the risk guard.
    #[test]
    #[ignore]
    fn correct_cases() {
        let file = std::env::var("CASES").expect("CASES");
        let cases: Vec<(Vec<String>, String, String)> =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let brain = Brain::start().unwrap();
        // right, wrong, nothing done though something was wanted; risky pressed, risky held back.
        let (mut right, mut wrong, mut missed, mut risky, mut held) = (0, 0, 0, 0, 0);
        for (lines, said, want) in &cases {
            let tree = screen(lines);
            let now = crate::asked::settled(said);
            let steps = now.as_deref().and_then(crate::intent::parse);
            let on_screen = |words: &str| match plan(&brain, "", &tree, words, true).unwrap() {
                Choice::Act(command, _) => command.target.map(|t| t.name).filter(|name| !planner::risky(name)),
                _ => None,
            };
            let got = match steps.as_deref() {
                Some([crate::intent::Step::Screen(words)]) => on_screen(words),
                Some([crate::intent::Step::Open(name)])
                    if desktop::best_match(
                        &lines.iter().map(|l| l.split_once(' ').unwrap().1.to_string()).collect::<Vec<_>>(),
                        name,
                    )
                    .is_some() =>
                {
                    on_screen(now.as_deref().unwrap_or(said))
                }
                Some(other) => Some(format!("{other:?}")),
                None => None,
            };
            match (want.as_str(), &got) {
                ("", None) => right += 1,
                (w, Some(g)) if w == g => right += 1,
                (_, Some(g)) => {
                    wrong += 1;
                    risky += usize::from(planner::risky(g));
                }
                (w, None) => {
                    missed += 1;
                    held += usize::from(planner::risky(w));
                }
            }
            if std::env::var("QUIET").is_err() {
                println!("{said:?} -> {got:?} (want {want:?}) as {now:?}");
            }
        }
        println!(
            "corrections: right {right}/{} wrong {wrong} (risky {risky}) missed {missed} (risky ones held {held})",
            cases.len()
        );
    }

    /// Requests for something on screen, through `plan`: the recorded ones, then new ones on
    /// a short and on a crowded screen (the same, among 120 other links).
    #[test]
    #[ignore]
    fn finder_cases() {
        type Case = (Vec<String>, String, String);
        let recorded: Vec<(Vec<String>, String, Value)> =
            serde_json::from_str(include_str!("../tests/data/command_cases.json")).unwrap();
        let recorded = recorded.into_iter().map(|(lines, said, want)| {
            let label = want["id"].as_u64().map(|n| lines[n as usize - 1].split_once(' ').unwrap().1.to_string());
            let extra =
                ["text", "key", "direction"].iter().find_map(|k| want[*k].as_str()).unwrap_or("").to_lowercase();
            (lines, said, format!("{}|{extra}", label.unwrap_or_default()))
        });
        const SHOP: &str = "textbox Search products;button Cart;link Orders;link Returns;button Sort by price;\
            checkbox In stock only;link Blue kettle;link Steel toaster;button Add to basket;link Customer service;\
            button Leave a review;tab Description;tab Specifications;link Delivery information";
        let new = [
            ("I want to give my opinion on it", "Leave a review"),
            ("show me what I bought before", "Orders"),
            ("hide the things that are sold out", "In stock only"),
            ("I need to talk to someone for help", "Customer service"),
            ("when will it arrive", "Delivery information"),
            ("put it in my cart", "Add to basket"),
            ("open the thing that makes toast", "Steel toaster"),
            ("I'd like to send it back", "Returns"),
            ("cheapest ones first", "Sort by price"),
            ("show the technical details", "Specifications"),
            ("open the gift cards", ""),
            ("click the wish list", ""),
            ("well that was a long day", ""),
        ];
        let shop: Vec<String> = SHOP.split(';').map(|l| l.trim().to_string()).collect();
        let crowd: Vec<String> = (0..120).map(|i| format!("link Article {} about gardens", i + 100)).collect();
        let case =
            |lines: &[String], (said, want): (&str, &str)| (lines.to_vec(), said.to_string(), format!("{want}|"));
        let crowded: Vec<String> = crowd.iter().take(60).chain(&shop).chain(crowd.iter().skip(60)).cloned().collect();
        let sets: [(&str, Vec<Case>); 3] = [
            ("recorded", recorded.collect()),
            ("new", new.iter().map(|c| case(&shop, *c)).collect()),
            ("crowded", new.iter().map(|c| case(&crowded, *c)).collect()),
        ];
        let mut sets: Vec<(String, Vec<Case>)> = sets.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
        // Drawn by tests/draw_cases.py: others every time, so nothing can be tuned to them.
        if let Ok(file) = std::env::var("CASES") {
            sets.extend::<Vec<_>>(serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap());
        }
        let brain = Brain::start().unwrap();
        for (name, cases) in &sets {
            let (mut right, mut wrong, mut times) = (0, 0, Vec::new());
            for (lines, said, want) in cases {
                let said = crate::asked::settled(said).unwrap_or_else(|| said.clone());
                let start = Instant::now();
                let got = match plan(&brain, "", &screen(lines), &said, true).unwrap() {
                    Choice::Act(c, _) => {
                        let extra = match &c.action {
                            Action::Type(text) => text.to_lowercase(),
                            Action::Press(key) => key.clone(),
                            Action::Scroll { up } => if *up { "up" } else { "down" }.into(),
                            Action::Click => String::new(),
                        };
                        format!("{}|{extra}", c.target.map_or(String::new(), |t| t.name))
                    }
                    Choice::Ask(_) => "asks".into(),
                    Choice::Nothing => "|".into(),
                };
                times.push(start.elapsed().as_millis());
                right += usize::from(got == *want);
                wrong += usize::from(got != *want && got != "|" && got != "asks");
                if got != *want {
                    println!("{said:?} -> {got} (want {want})");
                }
            }
            times.sort();
            let (half, most) = (times[times.len() / 2], times[times.len() - 1]);
            println!(
                "== {name}: right {right}/{} wrong presses {wrong}, median {half} ms, most {most} ms",
                cases.len()
            );
        }
    }

    #[test]
    #[ignore]
    fn near_cases() {
        let file = std::env::var("CASES").expect("CASES");
        let cases: Vec<(Vec<String>, String, usize)> =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let brain = Brain::start().unwrap();
        // Present: right, wrong, asked, missed. Near miss: refused, wrong, asked.
        let (mut present, mut absent) = ([0usize; 4], [0usize; 3]);
        let mut by_vision = 0;
        for (lines, said, want) in &cases {
            let tree = screen(lines);
            let wanted = (*want > 0).then(|| lines[want - 1].split_once(' ').unwrap().1.to_string());
            let (mut picked, mut asked, mut seen) = (None, false, false);
            match plan(&brain, "", &tree, said, true).unwrap() {
                Choice::Act(command, _) => picked = command.target.map(|t| t.name),
                Choice::Ask(_) => asked = true,
                Choice::Nothing => {
                    picked = nearest(&tree, said).map(|c| c.name).filter(|name| named_apart(&tree, said, name));
                    seen = picked.is_some();
                }
            }
            let (slot, label) = match (&wanted, &picked, asked) {
                (Some(w), Some(p), _) if w == p => (0, "right"),
                (Some(_), Some(_), _) => (1, "WRONG"),
                (Some(_), None, true) => (2, "asked"),
                (Some(_), None, false) => (3, "missed"),
                (None, Some(_), _) => (1, "PRESSED"),
                (None, None, true) => (2, "asked"),
                (None, None, false) => (0, "refused"),
            };
            if wanted.is_some() {
                present[slot] += 1;
            } else {
                absent[slot] += 1;
            }
            by_vision += usize::from(seen && (label == "WRONG" || label == "PRESSED"));
            if std::env::var("QUIET").is_err() {
                println!("{said:?} -> {picked:?} {label}{}", if seen { " (picture)" } else { "" });
            }
        }
        println!("present: right {} wrong {} asked {} missed {}", present[0], present[1], present[2], present[3]);
        println!(
            "near miss: refused {} pressed {} asked {}; wrong presses from the picture side {by_vision}",
            absent[0], absent[1], absent[2]
        );
    }
}
