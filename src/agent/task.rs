//! Carries out a task with the harness: the real screen behind `World`, what is
//! remembered between tasks, and the trace of each one.
use std::io::Write;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{now_ms, Agent, Field, Here};
use crate::cursor::Cursor;
use crate::harness::{self, End, Goal, Item, Model, View, World};
use crate::planner::{self, Action, Command};
use crate::platform::Window;
use crate::platform::{self, Control, Screen};
use crate::settle::Watch;
use crate::{app_win, config, desktop};

/// What one task leaves for the next: what "it" was, and a question waiting.
#[derive(Default)]
pub(super) struct Memory {
    it: Mutex<Option<(Instant, String)>>,
    question: Mutex<Option<(Instant, Goal, Vec<Control>)>>,
}

impl Memory {
    pub(super) fn goal(&self, text: &str, within: Duration) -> Goal {
        let refers = text.split(|c: char| !c.is_alphanumeric()).any(|w| ["it", "that", "them"].contains(&w));
        let it = self.it.lock().unwrap().clone().filter(|(when, _)| refers && when.elapsed() < within);
        Goal { text: text.into(), it: it.map(|(_, it)| it), ..Default::default() }
    }

    /// The task to go on with, if these words answer the question asked.
    pub(super) fn answer(&self, words: &str, within: Duration) -> Option<Goal> {
        let mut question = self.question.lock().unwrap();
        let (when, goal, options) = question.as_ref()?;
        if when.elapsed() > within {
            *question = None;
            return None;
        }
        let chosen = harness::pick(words, options)?;
        let goal = Goal { chosen: Some(chosen), ..goal.clone() };
        *question = None;
        Some(goal)
    }

    pub(super) fn waiting(&self, within: Duration) -> bool {
        self.question.lock().unwrap().as_ref().is_some_and(|(when, ..)| when.elapsed() <= within)
    }

    /// Keeps a question about which of these was meant.
    pub(super) fn ask(&self, words: &str, options: Vec<Control>) {
        let goal = Goal { text: words.into(), direct: true, ..Default::default() };
        *self.question.lock().unwrap() = Some((Instant::now(), goal, options));
    }

    pub(super) fn forget_question(&self) {
        *self.question.lock().unwrap() = None;
    }
}

struct Live<'a> {
    agent: &'a Agent,
    alive: &'a dyn Fn() -> bool,
    screen: &'a Screen,
    cursor: &'a Cursor,
    field: &'a mut Field,
    /// The one window this task works in: where it started, or what it opened.
    bound: Option<Window>,
    /// The window as it was before the last action.
    watch: Option<Watch>,
}

impl Live<'_> {
    /// The task's own window, if it is still the one in front.
    fn window(&mut self) -> Option<Window> {
        let front = self.agent.target()?;
        match self.bound {
            None => self.bound = Some(front),
            Some(own) if own != front => {
                return (desktop::bring_front(own) && self.agent.target() == Some(own)).then_some(own)
            }
            Some(_) => {}
        }
        Some(front)
    }

    fn act(&mut self, action: Action, target: Option<&Control>) -> Result<(), &'static str> {
        let window = self.window().ok_or("another window came forward, so I stopped")?;
        // Where it is now; if it has gone, stop rather than press something else.
        let target = match target {
            Some(t) => Some(self.screen.locate(window, t).ok_or("it moved or went away")?),
            None => None,
        };
        let here = Here { window, command: Command { action, target }, seen: None, opens: false };
        self.watch = Watch::new(window);
        self.agent.perform(&here, self.alive, self.screen, self.cursor, self.field).map(drop)
    }
}

impl World for Live<'_> {
    fn look(&mut self, goal: &str) -> View {
        let Some(window) = self.window() else { return View::default() };
        let tree = self.screen.tree(window).unwrap_or_default();
        let all = tree.controls(500);
        let items = planner::select(&all, goal, 40)
            .into_iter()
            .map(|control| Item { state: tree.state_of(&control), control })
            .collect();
        View { title: platform::title_of(window), items }
    }

    fn click(&mut self, target: &Control) -> Result<(), &'static str> {
        self.act(Action::Click, Some(target))
    }

    fn type_into(&mut self, target: &Control, text: &str) -> Result<(), &'static str> {
        let exe = self.agent.target().and_then(app_win::exe_name).unwrap_or_default();
        if ["windowsterminal.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe"].contains(&exe.as_str()) {
            return Err("I do not type into a terminal");
        }
        self.act(Action::Type(text.into()), Some(target))
    }

    fn press(&mut self, key: &str) -> Result<(), &'static str> {
        let shells = ["windowsterminal.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe"];
        let in_shell =
            self.agent.target().and_then(app_win::exe_name).is_some_and(|exe| shells.contains(&exe.as_str()));
        if key == "enter" && in_shell {
            return Err("I do not press Enter in a terminal on my own");
        }
        self.act(Action::Press(key.into()), None)
    }

    fn scroll(&mut self, up: bool) -> Result<(), &'static str> {
        self.act(Action::Scroll { up }, None)
    }

    fn open(&mut self, name: &str) -> Result<(), &'static str> {
        if !self.agent.options.anywhere {
            return Err("Settings limits me to the apps you chose");
        }
        let (window, _) = desktop::open_named(self.screen, name, self.alive).map_err(|why| {
            if why == "unknown" {
                "I do not know that app"
            } else {
                why
            }
        })?;
        self.bound = Some(window);
        Ok(())
    }

    fn confirm(&mut self, target: &Control) -> bool {
        self.agent.options.no_confirm || self.agent.hold(target, self.agent.pause(), self.alive, self.cursor)
    }

    fn settle(&mut self) {
        // Until the window comes to rest; where it cannot be pictured, until the controls
        // stop changing, or a second and a half.
        if self.watch.take().and_then(|w| w.settle(self.alive)).is_some() {
            return;
        }
        let start = Instant::now();
        let mut last = Vec::new();
        while start.elapsed() < Duration::from_millis(1500) && (self.alive)() {
            std::thread::sleep(Duration::from_millis(200));
            let now = self.bound.map(|w| self.screen.controls(w, 500).unwrap_or_default()).unwrap_or_default();
            if now == last && !now.is_empty() {
                break;
            }
            last = now;
        }
    }

    fn alive(&self) -> bool {
        (self.alive)()
    }

    fn say(&mut self, doing: &str) {
        self.agent.log("step", json!({"say": doing}));
    }
}

impl Model for Agent {
    fn choose(&self, system: &str, user: &str, schema: &Value) -> Option<String> {
        self.brain.choose(harness::messages(system, user), schema).ok()
    }
}

impl Agent {
    pub(super) fn carry_task(
        &self,
        goal: Goal,
        alive: &dyn Fn() -> bool,
        screen: &Screen,
        cursor: &Cursor,
        field: &mut Field,
    ) {
        self.memory.forget_question();
        self.log("step", json!({"say": "Working on it"}));
        let mut world = Live { agent: self, alive, screen, cursor, field, bound: None, watch: None };
        // A task for the browser is carried out in the browser, whatever is in front.
        let named = goal
            .text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| ["browser", "chrome", "edge", "firefox", "brave"].contains(&w));
        let browsing = self.target().and_then(app_win::exe_name).is_some_and(|exe| desktop::is_browser(&exe));
        if named && !browsing && !self.options.dry_run {
            if let Err(why) = world.open("browser") {
                return self.log("dropped", json!({"reason": why}));
            }
        }
        let report = harness::run(&mut world, self, &goal, self.options.dry_run);
        if self.options.history {
            trace(&goal, &report);
        }
        if let Some(clicked) =
            report.trace.iter().rev().filter_map(|t| t["tool"].as_str()?.strip_prefix("click ")).next()
        {
            *self.memory.it.lock().unwrap() = Some((Instant::now(), clicked.to_string()));
        }
        let answer = |title: &str| self.log("answer", json!({"title": title, "detail": goal.text}));
        match report.end {
            End::Done(seen) => answer(&format!("Done: {seen}")),
            // Every step changed something, but the goal itself could not be read off the screen.
            End::Unchecked(did) if self.options.dry_run => answer(&format!("Rehearsed: {did}")),
            End::Unchecked(did) => answer(&format!("I could not confirm that it worked. I did: {did}")),
            End::Ask(question, options) => {
                *self.memory.question.lock().unwrap() = Some((Instant::now(), goal.clone(), options));
                answer(&question);
            }
            End::Failed(why) => self.log("dropped", json!({"reason": why})),
            End::Stopped => {}
        }
    }
}

/// One line for each task: what was asked, what was done and how it ended.
fn trace(goal: &Goal, report: &harness::Report) {
    let line = json!({"t": now_ms(), "goal": goal.text, "actions": report.steps, "steps": report.trace,
        "end": format!("{:?}", report.end).chars().take(200).collect::<String>()});
    let path = config::logs().join("traces.jsonl");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}
