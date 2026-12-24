//! Drive mode: an action is done the way a person does it. The pointer travels to the
//! target where it can be seen, the wheel brings things into view, a click presses and
//! keys type. The person always wins: a moved mouse, a key or "stop" ends it at once.
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationScrollItemPattern, UIA_ScrollItemPatternId,
};

use crate::platform::{self, Screen, Window};

pub const TAKEN: &str = "you took over, so I stopped";
pub const STOPPED: &str = "called off";
pub const COVERED: &str = "something is covering it";

/// Where the pointer was last left: found elsewhere, the person has moved it.
static LEFT: Mutex<Option<(i32, i32)>> = Mutex::new(None);

/// Pixels the pointer may be nudged by before it counts as the person taking it: a
/// desk bump or a resting finger moves it several, a hand on the mouse far more.
const NUDGE: i32 = 16;

/// How far the person has moved it during this command, in moves since overwritten.
static DRIFT: AtomicI32 = AtomicI32::new(0);

fn taken(drifted: i32, off: i32) -> bool {
    drifted + off > NUDGE
}

/// How far the pointer is from where it was left.
fn off() -> i32 {
    LEFT.lock().unwrap().map_or(0, |(x, y)| {
        let (a, b) = platform::cursor();
        (a - x).abs() + (b - y).abs()
    })
}

/// A new command: what the person did before it does not count against it.
pub fn begin() {
    platform::watch_hands();
    *LEFT.lock().unwrap() = None;
    DRIFT.store(0, Ordering::SeqCst);
}

/// Why driving must end now, if it must.
fn interrupted(keep: &dyn Fn() -> bool) -> Result<(), &'static str> {
    if !keep() || platform::killed() {
        return Err(STOPPED);
    }
    let moved = taken(DRIFT.load(Ordering::SeqCst), off());
    #[cfg(test)]
    if moved {
        println!("    pointer left at {:?}, found at {:?}", *LEFT.lock().unwrap(), platform::cursor());
    }
    if moved || platform::hands_on() {
        return Err(TAKEN);
    }
    Ok(())
}

/// How long a move of this many pixels takes, in ms: long enough to be followed by eye.
fn duration(distance: f64) -> u64 {
    (250.0 + distance / 4.0).min(550.0) as u64
}

/// Where the pointer is, `t` (0 to 1) of the way along, slowing at the end.
fn along(from: (i32, i32), to: (i32, i32), t: f64) -> (i32, i32) {
    let eased = 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3);
    let at = |a: i32, b: i32| a + ((b - a) as f64 * eased).round() as i32;
    (at(from.0, to.0), at(from.1, to.1))
}

/// Moves the pointer there, visibly and quickly.
pub fn glide(to: (i32, i32), keep: &dyn Fn() -> bool) -> Result<(), &'static str> {
    if LEFT.lock().unwrap().is_none() && platform::user_moving() {
        #[cfg(test)]
        println!("    pointer already moving");
        return Err(TAKEN);
    }
    interrupted(keep)?;
    let from = platform::cursor();
    let time = duration(((to.0 - from.0) as f64).hypot((to.1 - from.1) as f64)) as f64;
    crate::cursor::lead(from, to, time as u64);
    let start = Instant::now();
    loop {
        let t = start.elapsed().as_millis() as f64 / time;
        let next = along(from, to, t);
        platform::move_pointer(next.0, next.1);
        // Read back: Windows may keep it inside the screens.
        *LEFT.lock().unwrap() = Some(platform::cursor());
        std::thread::sleep(Duration::from_millis(8));
        interrupted(keep)?;
        // The next move overwrites where the person put it: remember how far that was.
        DRIFT.fetch_add(off(), Ordering::SeqCst);
        if t >= 1.0 {
            return Ok(());
        }
    }
}

fn rect_of(element: &IUIAutomationElement) -> Option<[i32; 4]> {
    let r = unsafe { element.CurrentBoundingRectangle() }.ok()?;
    Some([r.left, r.top, r.right, r.bottom])
}

fn offscreen(element: &IUIAutomationElement) -> bool {
    unsafe { element.CurrentIsOffscreen() }.is_ok_and(|o| o.as_bool())
}

fn centre(r: [i32; 4]) -> (i32, i32) {
    ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2)
}

/// Near the left end of a row, past its icon.
fn row_start(r: [i32; 4]) -> (i32, i32) {
    let (width, height) = (r[2] - r[0], r[3] - r[1]);
    (r[0] + (height * 2).min(width / 2), (r[1] + r[3]) / 2)
}

fn within(r: [i32; 4], (x, y): (i32, i32)) -> bool {
    x > r[0] && x < r[2] && y > r[1] && y < r[3]
}

/// Turns the wheel until the element is on screen, as a person scrolls to it.
fn bring_into_view(
    window: Window,
    element: &IUIAutomationElement,
    keep: &dyn Fn() -> bool,
) -> Result<[i32; 4], &'static str> {
    let view = platform::window_rect(window);
    let shown = |r: [i32; 4]| r[2] > r[0] && r[3] > r[1] && within(view, centre(r)) && !offscreen(element);
    let mut rect = rect_of(element).ok_or("it moved or closed")?;
    let mut stuck = 0;
    for _ in 0..40 {
        if shown(rect) {
            return Ok(rect);
        }
        interrupted(keep)?;
        // Over the column it is in, in the middle of the window.
        let x = centre(rect).0.clamp(view[0] + 40, (view[2] - 40).max(view[0] + 40));
        let y = (view[1] + view[3]) / 2;
        if LEFT.lock().unwrap().is_none_or(|at| at != (x, y)) {
            glide((x, y), keep)?;
        }
        let below = centre(rect).1 >= y;
        platform::scroll(!below);
        std::thread::sleep(Duration::from_millis(110));
        let now = rect_of(element).ok_or("it moved or closed")?;
        stuck = if now == rect { stuck + 1 } else { 0 };
        rect = now;
        if stuck >= 3 {
            break;
        }
    }
    if !shown(rect) {
        // It will not scroll that way: ask the app to show it.
        let pattern = unsafe { element.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId) };
        if pattern.is_ok_and(|p| unsafe { p.ScrollIntoView() }.is_ok()) {
            std::thread::sleep(Duration::from_millis(150));
            rect = rect_of(element).ok_or("it moved or closed")?;
        }
    }
    shown(rect).then_some(rect).ok_or("I could not scroll it into view")
}

/// Travels to the target and clicks it. The element under the point is checked just
/// before pressing; if it is something else, the target is found once more, else
/// nothing is pressed. Without an element (found in a picture), the window itself
/// must be on top there. `twice` is a double click.
pub fn click(
    screen: &Screen,
    window: Window,
    element: Option<&IUIAutomationElement>,
    rect: [i32; 4],
    twice: bool,
    keep: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    let mut rect = match element {
        Some(element) => bring_into_view(window, element, keep)?,
        None => rect,
    };
    for attempt in 0..2 {
        let hit = |p: (i32, i32)| platform::on_top(window, p) && element.is_none_or(|e| screen.hits(e, p));
        // In a wide row, as in a folder's details, only the name at its start may count.
        let point = [centre(rect), row_start(rect)].into_iter().find(|&p| hit(p)).unwrap_or(centre(rect));
        glide(point, keep)?;
        let there = hit(point);
        if there {
            interrupted(keep)?;
            platform::click(point.0, point.1);
            if twice {
                std::thread::sleep(Duration::from_millis(60));
                platform::click(point.0, point.1);
            }
            return Ok(());
        }
        #[cfg(test)]
        println!(
            "    not there: {point:?} of {rect:?}, window on top {}, found {}",
            platform::on_top(window, point),
            platform::what_is_at(point)
        );
        let Some(element) = element.filter(|_| attempt == 0) else { break };
        // A page still settling moves things: look again.
        std::thread::sleep(Duration::from_millis(150));
        rect = rect_of(element).ok_or("it moved or closed")?;
    }
    Err(COVERED)
}

/// Types with the keyboard, a few characters at a time so it can be stopped.
pub fn write(text: &str, keep: &dyn Fn() -> bool) -> Result<(), &'static str> {
    let letters: Vec<char> = text.chars().collect();
    for piece in letters.chunks(6) {
        interrupted(keep)?;
        if !platform::type_text(&piece.iter().collect::<String>()) {
            return Err("the typing was cut short");
        }
    }
    Ok(())
}

/// The wheel over the middle of the window, three notches.
pub fn wheel(window: Window, up: bool, keep: &dyn Fn() -> bool) -> Result<(), &'static str> {
    glide(platform::window_centre(window), keep)?;
    platform::scroll(up);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nudge_is_not_taking_over_but_a_moving_hand_is() {
        assert!(!taken(0, 9));
        assert!(taken(0, 40));
        // Slow but steady adds up.
        assert!(taken(14, 3));
    }

    #[test]
    fn a_wide_row_is_pressed_on_its_name() {
        assert_eq!(row_start([257, 210, 1004, 241]), (319, 225));
        assert_eq!(row_start([0, 0, 40, 40]), (20, 20));
    }

    #[test]
    fn quick_eased_and_ends_on_the_target() {
        assert_eq!(duration(0.0), 250);
        assert_eq!(duration(3000.0), 550);
        let (from, to) = ((0, 0), (1000, -500));
        assert_eq!(along(from, to, 0.0), from);
        assert_eq!(along(from, to, 1.0), to);
        assert_eq!(along(from, to, 2.0), to);
        let half = along(from, to, 0.5);
        assert!(half.0 > 500 && half.1 < -250, "slows at the end: {half:?}");
    }
}
