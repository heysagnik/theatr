//! The agent's own pointer: a click-through window that glides to whatever the
//! agent is using, along with the mouse when the agent moves that. It only shows.
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::glass::{self, Canvas, Colour};

const GLIDE: f32 = 0.18; // seconds to reach the target
const RIPPLE: f32 = 0.35;
const STAY: f32 = 3.0; // then fade over FADE
const FADE: f32 = 0.25;
const RECHECK: Duration = Duration::from_millis(90); // between looks for a window above
/// Outline of the arrow, tip first, in 96-dpi pixels.
const ARROW: [(f32, f32); 7] =
    [(0.0, 0.0), (0.0, 19.0), (4.6, 14.8), (7.8, 21.8), (11.4, 20.2), (8.3, 13.5), (14.2, 13.5)];

/// Where to go, from where if it is to be seen leaving there, and in how many seconds.
struct Move {
    from: Option<(i32, i32)>,
    to: (i32, i32),
    time: f32,
}

/// The pointer on show, for whatever moves the mouse.
static SHOWN: Mutex<Option<Sender<Move>>> = Mutex::new(None);

/// Goes along with the mouse as the agent moves it, so it is seen who is moving it.
pub fn lead(from: (i32, i32), to: (i32, i32), ms: u64) {
    if let Some(shown) = SHOWN.lock().unwrap().as_ref() {
        let _ = shown.send(Move { from: Some(from), to, time: ms.saturating_sub(40) as f32 / 1000.0 });
    }
}

pub struct Cursor(Sender<Move>);

impl Cursor {
    pub fn start() -> Cursor {
        let (send, targets) = channel::<Move>();
        *SHOWN.lock().unwrap() = Some(send.clone());
        std::thread::spawn(move || {
            let Ok(window) = window() else { return };
            let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
            let pad = 24.0 * scale;
            let motion = glass::motion_allowed();
            let accent: Colour = [10, 132, 255, 255];
            let (mut from, mut to, mut at) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32), (0.0f32, 0.0f32));
            let mut since: Option<Instant> = None; // None: hidden
            let mut glide = GLIDE;
            let mut checked = Instant::now();
            loop {
                let elapsed = since.map(|s| s.elapsed().as_secs_f32());
                // Sleep until the next frame, or until something changes.
                let wait = match elapsed {
                    None => Duration::from_secs(3600),
                    Some(t) if t < glide + RIPPLE || t > STAY => Duration::from_millis(12),
                    // Still, but other windows may open on top of it.
                    Some(t) => Duration::from_secs_f32((STAY - t + 0.001).min(0.1)),
                };
                match targets.recv_timeout(wait) {
                    Ok(next) => {
                        to = (next.to.0 as f32, next.to.1 as f32);
                        glide = next.time.max(0.01);
                        // First appearance starts a little below and right of the target.
                        from = match next.from {
                            Some((x, y)) => (x as f32, y as f32),
                            None if since.is_some() => at,
                            None => (to.0 + 90.0 * scale, to.1 + 70.0 * scale),
                        };
                        since = Some(Instant::now());
                        raise(window);
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                unsafe {
                    let mut message = MSG::default();
                    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&message);
                    }
                }
                let Some(t) = since.map(|s| s.elapsed().as_secs_f32()) else { continue };
                if t >= STAY + FADE {
                    since = None;
                    unsafe {
                        let _ = ShowWindow(window, SW_HIDE);
                    }
                    continue;
                }
                let p = if motion { (t / glide).min(1.0) } else { 1.0 };
                let ease = 1.0 - (1.0 - p).powi(3);
                at = (from.0 + (to.0 - from.0) * ease, from.1 + (to.1 - from.1) * ease);
                let ripple = motion.then_some((t - glide) / RIPPLE).filter(|r| (0.0..1.0).contains(r));
                let opacity = (1.0 - (t - STAY).max(0.0) / FADE).clamp(0.0, 1.0);
                let image = draw(scale, pad, accent, ripple);
                glass::paint(window, &image, (at.0 - pad) as i32, (at.1 - pad) as i32, (255.0 * opacity) as u8);
                unsafe {
                    let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                }
                if checked.elapsed() >= RECHECK {
                    checked = Instant::now();
                    if covered(window) {
                        raise(window);
                    }
                }
            }
        });
        Cursor(send)
    }

    pub fn point_at(&self, target: (i32, i32)) {
        let _ = self.0.send(Move { from: None, to: target, time: GLIDE });
    }
}

/// To the top of the topmost windows: menus and popups made later go above it.
fn raise(window: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    unsafe {
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

/// Is any visible window above this one?
fn covered(window: HWND) -> bool {
    let above = |w| unsafe { GetWindow(w, GW_HWNDPREV) }.ok();
    std::iter::successors(above(window), |&w| above(w)).any(|w| unsafe { IsWindowVisible(w) }.as_bool())
}

/// The arrow with its tip at (pad, pad), and the ring that marks a press.
fn draw(scale: f32, pad: f32, accent: Colour, ripple: Option<f32>) -> Canvas {
    let size = (pad * 2.0 + 8.0 * scale) as usize;
    let mut image = Canvas::new(size, size);
    let bounds = [0.0, 0.0, size as f32, size as f32];
    if let Some(r) = ripple {
        let radius = (6.0 + 15.0 * r) * scale;
        let colour = [accent[0], accent[1], accent[2], (200.0 * (1.0 - r)) as u8];
        image.fill(bounds, colour, |x, y| ((x - pad).hypot(y - pad) - radius).abs() - scale);
    }
    let points: Vec<(f32, f32)> = ARROW.iter().map(|&(x, y)| (pad + x * scale, pad + y * scale)).collect();
    image.fill(bounds, [0, 0, 0, 70], |x, y| outside(&points, x, y - 1.5 * scale) - 2.0 * scale); // shadow
    image.fill(bounds, [255; 4], |x, y| outside(&points, x, y) - 1.6 * scale); // white rim
    image.fill(bounds, accent, |x, y| outside(&points, x, y));
    image
}

/// Signed distance to a closed outline, negative inside.
fn outside(points: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let (mut nearest, mut inside) = (f32::MAX, false);
    for (i, &(ax, ay)) in points.iter().enumerate() {
        let (bx, by) = points[(i + 1) % points.len()];
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        nearest = nearest.min((x - ax - dx * t).hypot(y - ay - dy * t));
        if (ay > y) != (by > y) && x < ax + dx * (y - ay) / dy {
            inside = !inside;
        }
    }
    if inside {
        -nearest
    } else {
        nearest
    }
}

fn window() -> windows::core::Result<HWND> {
    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> windows::Win32::Foundation::LRESULT {
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("theatr-cursor"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("theatr-cursor"),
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
        let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        Ok(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_distance_has_the_right_sign() {
        assert!(outside(&ARROW, 3.0, 10.0) < 0.0);
        assert!(outside(&ARROW, 14.0, 3.0) > 0.0);
    }

    /// The real window: shows for a moment and must not move the mouse.
    #[test]
    #[ignore]
    fn shows_without_touching_the_mouse() {
        let before = crate::platform::cursor();
        let cursor = Cursor::start();
        cursor.point_at((400, 300));
        std::thread::sleep(Duration::from_millis(600));
        cursor.point_at((700, 450));
        std::thread::sleep(Duration::from_millis(600));
        println!("mouse {before:?} -> {:?}", crate::platform::cursor());
        stays_above_a_later_topmost_window(&cursor);
    }

    fn stays_above_a_later_topmost_window(cursor: &Cursor) {
        cursor.point_at((400, 300));
        std::thread::sleep(Duration::from_millis(600));
        unsafe {
            // This process's pointer, not one of a running copy of the app.
            let mut pointer = None;
            loop {
                pointer = FindWindowExW(None, pointer, w!("theatr-cursor"), None).ok();
                let mut process = 0;
                GetWindowThreadProcessId(pointer.expect("no pointer window"), Some(&mut process));
                if process == std::process::id() {
                    break;
                }
            }
            let pointer = pointer.unwrap();
            let other = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP | WS_VISIBLE,
                350,
                250,
                120,
                120,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            raise(other);
            let above = |mut w: HWND| loop {
                match GetWindow(w, GW_HWNDPREV) {
                    Ok(previous) if previous == pointer => return true,
                    Ok(previous) => w = previous,
                    Err(_) => return false,
                }
            };
            assert!(!above(other), "the new window should start above the pointer");
            std::thread::sleep(Duration::from_millis(250));
            let restored = above(other);
            let _ = DestroyWindow(other);
            assert!(restored, "the pointer stayed underneath");
        }
    }
}
