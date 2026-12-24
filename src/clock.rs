//! Timers in the Windows Clock app, driven through UI Automation. Only timers this app
//! made are ever touched: each has a name of its own, listed in `clock-timers.txt`.

use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::BSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::{app_win, assistant, desktop, platform, settings};

const LIST: &str = "clock-timers.txt";

struct Clock<'a> {
    screen: &'a platform::Screen,
    window: platform::Window,
    front: HWND,
    opened: bool,
}

fn wait<T>(seconds: u64, mut found: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(value) = found() {
            return Some(value);
        }
        if start.elapsed() > Duration::from_secs(seconds) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn id_of(e: &IUIAutomationElement) -> String {
    unsafe { e.CurrentAutomationId() }.map(|s| s.to_string()).unwrap_or_default()
}

fn name_of(e: &IUIAutomationElement) -> String {
    unsafe { e.CurrentName() }.map(|s| s.to_string()).unwrap_or_default()
}

fn press(e: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
            return p.Select().is_ok();
        }
        if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            return p.Invoke().is_ok();
        }
        e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).is_ok_and(|p| p.Toggle().is_ok())
    }
}

/// How Clock reads out a length: "1 minute 30 seconds" starts with "1 minute".
fn spoken(seconds: u64) -> Vec<String> {
    [(seconds / 3600, "hour"), (seconds / 60 % 60, "minute"), (seconds % 60, "second")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n} {unit}"))
        .collect()
}

impl<'a> Clock<'a> {
    fn open(screen: &'a platform::Screen) -> Option<Self> {
        // Tests must never reach the person's own Clock.
        #[cfg(test)]
        if !crate::fence::on() {
            return None;
        }
        let front = unsafe { GetForegroundWindow() };
        let shown = || desktop::windows().into_iter().find(|w| w.title == "Clock");
        let already = shown();
        let opened = already.is_none();
        if already.as_ref().is_none_or(|w| w.minimized) && !app_win::open("ms-clock:") {
            return None;
        }
        let window = wait(5, shown)?.window;
        desktop::bring_front(window);
        let clock = Clock { screen, window, front, opened };
        let page = clock.wait_id("TimerButton")?;
        press(&page);
        clock.wait_id("AddTimerButton")?;
        // Left in its edit mode, where nothing can be added.
        if let Some(done) = clock.all().into_iter().find(|e| id_of(e) == "DoneButton") {
            press(&done);
            wait(2, || clock.all().iter().all(|e| id_of(e) != "DoneButton").then_some(()))?;
        }
        Some(clock)
    }

    fn all(&self) -> Vec<IUIAutomationElement> {
        let found = || -> windows::core::Result<Vec<IUIAutomationElement>> {
            unsafe {
                let uia = self.screen.uia();
                let root = uia.ElementFromHandle(HWND(self.window as *mut _))?;
                let items = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
                (0..items.Length()?).map(|i| items.GetElement(i)).collect()
            }
        };
        found().unwrap_or_default()
    }

    fn under(&self, e: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
        let found = || -> windows::core::Result<Vec<IUIAutomationElement>> {
            unsafe {
                let items = e.FindAll(TreeScope_Descendants, &self.screen.uia().CreateTrueCondition()?)?;
                (0..items.Length()?).map(|i| items.GetElement(i)).collect()
            }
        };
        found().unwrap_or_default()
    }

    fn wait_id(&self, id: &str) -> Option<IUIAutomationElement> {
        wait(4, || self.all().into_iter().find(|e| id_of(e) == id))
    }

    fn card(&self, name: &str) -> Option<IUIAutomationElement> {
        let start = format!("Edit timer, {name}, ");
        self.all().into_iter().find(|e| id_of(e) == "TimerViewGrid" && name_of(e).starts_with(&start))
    }

    fn part(&self, name: &str, id: &str) -> Option<IUIAutomationElement> {
        self.under(&self.card(name)?).into_iter().find(|e| id_of(e) == id)
    }

    /// Puts a number in one column of the duration picker.
    fn set(&self, column: &str, value: u64) -> bool {
        let Some(part) = self.all().into_iter().find(|e| name_of(e) == column) else { return false };
        let inside = self.under(&part);
        for e in std::iter::once(&part).chain(&inside) {
            unsafe {
                if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId) {
                    if p.SetValue(value as f64).is_ok() {
                        return true;
                    }
                }
                if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                    if p.SetValue(&BSTR::from(format!("{value:02}"))).is_ok() {
                        return true;
                    }
                }
            }
        }
        // Typed, and only while Clock is in front. The result is checked on the card.
        if !desktop::bring_front(self.window) || unsafe { part.SetFocus() }.is_err() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(80));
        platform::type_text(&format!("{value:02}"));
        std::thread::sleep(Duration::from_millis(80));
        true
    }

    fn create(&self, name: &str, seconds: u64) -> Result<(), &'static str> {
        let add = self.wait_id("AddTimerButton").ok_or("Clock has no add button")?;
        press(&add);
        let save = self.wait_id("PrimaryButton").ok_or("Clock did not open a new timer")?;
        let named = self.all().into_iter().find(|e| name_of(e) == "Timer name").is_some_and(|e| unsafe {
            e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .is_ok_and(|p| p.SetValue(&BSTR::from(name)).is_ok())
        });
        let timed = named
            && self.set("hours", seconds / 3600)
            && self.set("minutes", seconds / 60 % 60)
            && self.set("seconds", seconds % 60);
        if !timed || !press(&save) {
            if let Some(cancel) = self.wait_id("CloseButton") {
                press(&cancel);
            }
            return Err("Clock would not take the time");
        }
        let card = wait(4, || self.card(name)).ok_or("Clock did not keep the timer")?;
        let shown = name_of(&card);
        let length = shown.rsplit(", ").next().unwrap_or("");
        let parts = spoken(seconds);
        let units =
            length.matches("hour").count() + length.matches("minute").count() + length.matches("second").count();
        let zeros = length.split(' ').filter(|w| *w == "0").count();
        if !parts.iter().all(|p| format!(" {length}").contains(&format!(" {p}"))) || units - zeros != parts.len() {
            return Err("Clock kept a different length");
        }
        Ok(())
    }

    /// Starts it and watches it count down.
    fn run(&self, name: &str) -> Result<(), &'static str> {
        let text = || self.part(name, "TimerValueText").map(|e| name_of(&e));
        let before = text().ok_or("the timer is not there")?;
        let start = self.part(name, "TimerPlayPauseButton").ok_or("the timer has no start button")?;
        press(&start);
        wait(4, || {
            let running = self.card(name).is_some_and(|c| name_of(&c).contains(", Running,"));
            (running && text().is_some_and(|now| now != before)).then_some(())
        })
        .ok_or("the timer did not start counting")
    }

    /// Stops one of our timers and, where Clock offers it, deletes it. True: it is gone.
    fn remove(&self, name: &str) -> bool {
        if let Some(reset) = self.part(name, "TimerResetButton") {
            press(&reset);
        }
        let Some(edit) = self.wait_id("EditTimersButton") else { return false };
        press(&edit);
        std::thread::sleep(Duration::from_millis(500));
        // Looked for inside our own card only.
        let delete = self.card(name).and_then(|card| {
            self.under(&card).into_iter().find(|e| {
                (id_of(e).contains("Delete") || name_of(e).starts_with("Delete"))
                    && unsafe { e.CurrentControlType() }.is_ok_and(|t| t == UIA_ButtonControlTypeId)
            })
        });
        if let Some(delete) = delete {
            press(&delete);
        }
        let gone = wait(2, || self.card(name).is_none().then_some(())).is_some();
        if let Some(done) = self.wait_id("DoneButton") {
            press(&done);
        }
        gone
    }
}

impl Drop for Clock<'_> {
    /// Out of the way again (not closed, so it still rings), and focus goes back.
    fn drop(&mut self) {
        unsafe {
            if self.opened {
                let _ = ShowWindow(HWND(self.window as *mut _), SW_MINIMIZE);
            }
            if !self.front.is_invalid() {
                desktop::bring_front(self.front.0 as platform::Window);
            }
        }
    }
}

fn listed(dir: &Path) -> Vec<(u64, String)> {
    std::fs::read_to_string(dir.join(LIST))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter_map(|(due, name)| Some((due.parse().ok()?, name.to_string())))
        .filter(|(due, _)| *due + 3600 > assistant::unix_now())
        .collect()
}

fn keep(dir: &Path, list: &[(u64, String)]) {
    let text: String = list.iter().map(|(due, name)| format!("{due}\t{name}\n")).collect();
    let _ = std::fs::write(dir.join(LIST), text);
}

/// A timer in the Clock app that has been seen to count down. On any failure nothing
/// of ours is left running there.
pub fn start(screen: &platform::Screen, seconds: u64, label: &str) -> Result<(), &'static str> {
    if seconds == 0 || seconds >= 100 * 3600 {
        return Err("Clock cannot time that");
    }
    let now = assistant::unix_now();
    let what: String = label.chars().filter(|c| !c.is_control() && *c != ',').take(30).collect();
    let name = format!("Theatr {} {}", if what.is_empty() { "timer" } else { &what }, now % 100_000);
    let clock = Clock::open(screen).ok_or("Clock is not available")?;
    if let Err(why) = clock.create(&name, seconds).and_then(|_| clock.run(&name)) {
        if clock.card(&name).is_some() {
            clock.remove(&name);
        }
        return Err(why);
    }
    let dir = settings::dir();
    let mut list = listed(&dir);
    list.push((now + seconds, name));
    keep(&dir, &list);
    Ok(())
}

/// Stops the timers this app made in Clock. Returns how many.
pub fn cancel(screen: &platform::Screen) -> Result<usize, &'static str> {
    let dir = settings::dir();
    let mut list = listed(&dir);
    let now = assistant::unix_now();
    if !list.iter().any(|(due, _)| *due > now) {
        return Ok(0);
    }
    let clock = Clock::open(screen).ok_or("Clock would not open")?;
    let mut stopped = 0;
    list.retain(|(due, name)| {
        if clock.card(name).is_none() {
            return false;
        }
        let gone = clock.remove(name);
        let idle = gone || clock.card(name).is_some_and(|c| !name_of(&c).contains(", Running,"));
        stopped += usize::from(idle && *due > now);
        !idle
    });
    keep(&dir, &list);
    Ok(stopped)
}

/// What is left of ours on Clock's timer page.
#[cfg(test)]
pub fn ours(screen: &platform::Screen) -> Option<Vec<String>> {
    let clock = Clock::open(screen)?;
    Some(
        clock
            .all()
            .iter()
            .filter(|e| id_of(e) == "TimerViewGrid")
            .map(name_of)
            .filter(|n| n.contains("Theatr"))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_as_clock_reads_them() {
        assert_eq!(spoken(90), ["1 minute", "30 second"]);
        assert_eq!(spoken(3600), ["1 hour"]);
    }
}
