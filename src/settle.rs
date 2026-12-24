//! Waits for a window to stop changing after something was done to it, instead of
//! sleeping for a fixed time. The window is compared in tiles; tiles that were already
//! changing before the action (a video, a spinner) are left out.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::{Duration, Instant};

use crate::platform::{self, Image, Window};

const ACROSS: usize = 32;
const DOWN: usize = 20;
const BETWEEN: Duration = Duration::from_millis(60);
/// No change for this long, after some change, is settled.
const QUIET: Duration = Duration::from_millis(200);
/// Nothing at all changed for this long: stop waiting.
const FIRST: Duration = Duration::from_millis(600);
/// Never wait longer, even while the window keeps changing.
const MOST: Duration = Duration::from_millis(1500);

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Seen {
    /// Something changed, and then it came to rest.
    Changed,
    /// Nothing changed.
    Still,
    /// It was still changing when the time ran out.
    Busy,
}

fn tiles(image: &Image) -> Vec<u64> {
    let (width, height) = (image.width, image.height);
    let mut out = Vec::with_capacity(ACROSS * DOWN);
    for ty in 0..DOWN {
        for tx in 0..ACROSS {
            let (x0, x1) = (tx * width / ACROSS, (tx + 1) * width / ACROSS);
            let mut hash = DefaultHasher::new();
            for y in ty * height / DOWN..(ty + 1) * height / DOWN {
                image.bgra[(y * width + x0) * 4..(y * width + x1) * 4].hash(&mut hash);
            }
            out.push(hash.finish());
        }
    }
    out
}

/// The rule alone: frames go in with the time since the action, an answer comes out.
struct Tracker {
    last: Vec<u64>,
    busy: Vec<bool>,
    changed_at: Option<Duration>,
}

impl Tracker {
    fn new(first: Vec<u64>, second: Vec<u64>) -> Tracker {
        let busy = first.iter().zip(&second).map(|(a, b)| a != b).collect();
        Tracker { last: second, busy, changed_at: None }
    }

    fn feed(&mut self, frame: Vec<u64>, at: Duration) -> Option<Seen> {
        let moved = frame.iter().zip(&self.last).zip(&self.busy).any(|((a, b), busy)| !busy && a != b);
        self.last = frame;
        if moved {
            self.changed_at = Some(at);
        }
        match self.changed_at {
            Some(when) if at.saturating_sub(when) >= QUIET => Some(Seen::Changed),
            None if at >= FIRST => Some(Seen::Still),
            _ if at >= MOST => Some(Seen::Busy),
            _ => None,
        }
    }
}

/// A window as it was just before something was done to it.
pub struct Watch {
    window: Window,
    tracker: Tracker,
}

fn look(window: Window) -> Option<Vec<u64>> {
    platform::capture(window).map(|image| tiles(&image))
}

impl Watch {
    /// `None`: the window cannot be pictured, so the caller waits by the clock.
    pub fn new(window: Window) -> Option<Watch> {
        let first = look(window)?;
        std::thread::sleep(BETWEEN);
        Some(Watch { window, tracker: Tracker::new(first, look(window)?) })
    }

    /// Returns as soon as the window has come to rest. `None`: it could not be told.
    pub fn settle(mut self, alive: &dyn Fn() -> bool) -> Option<Seen> {
        let start = Instant::now();
        while alive() {
            std::thread::sleep(BETWEEN);
            if let Some(seen) = self.tracker.feed(look(self.window)?, start.elapsed()) {
                return Some(seen);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn rests_after_a_change_and_gives_up_without_one() {
        let mut t = Tracker::new(vec![1, 1], vec![1, 1]);
        assert_eq!(t.feed(vec![2, 1], ms(60)), None);
        assert_eq!(t.feed(vec![2, 1], ms(200)), None);
        assert_eq!(t.feed(vec![2, 1], ms(270)), Some(Seen::Changed));

        let mut t = Tracker::new(vec![1, 1], vec![1, 1]);
        assert_eq!(t.feed(vec![1, 1], ms(300)), None);
        assert_eq!(t.feed(vec![1, 1], ms(600)), Some(Seen::Still));
    }

    #[test]
    fn what_was_already_moving_does_not_count() {
        let mut t = Tracker::new(vec![1, 1], vec![2, 1]);
        assert_eq!(t.feed(vec![3, 1], ms(600)), Some(Seen::Still));

        let mut t = Tracker::new(vec![1, 1], vec![1, 1]);
        for step in 1..15 {
            assert_eq!(t.feed(vec![step, 1], ms(step * 100)), None);
        }
        assert_eq!(t.feed(vec![99, 1], ms(1500)), Some(Seen::Busy));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// How long a look costs, and how a window that is left alone is judged. Reads pixels only.
    #[test]
    #[ignore]
    fn live_settle() {
        platform::dpi_aware();
        let window = platform::target_window(None).expect("a window in front");
        let start = Instant::now();
        let size = platform::capture(window).map(|i| (i.width, i.height));
        println!("one look: {size:?} in {:?}", start.elapsed());
        let start = Instant::now();
        let seen = Watch::new(window).and_then(|w| w.settle(&|| true));
        println!("left alone: {seen:?} after {:?}", start.elapsed());
    }
}
