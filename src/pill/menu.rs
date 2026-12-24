//! The menu of the tray icon and the pill, drawn like the pill. It behaves as a
//! menu does: opens at the pointer inside the work area, takes the keyboard, and
//! closes on a choice, Esc, a click elsewhere or loss of focus.
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::glass::{self, alpha, Canvas, Theme, Type};
use crate::platform;

const WIDTH: f32 = 224.0;
const PAD: f32 = 6.0;
const HEADER: f32 = 28.0; // only when something is not as usual
const ROW: f32 = 32.0;
const ENTER: f32 = 0.14; // seconds
const LEAVE: f32 = 0.08;
const RULE: f32 = 9.0; // a divider and the air around it

pub struct Item {
    pub id: i32,
    pub label: &'static str,
    pub keys: &'static str,
    pub apart: bool, // a divider above
}

pub struct Menu {
    /// Said at the top only when the microphone is not listening as usual.
    pub state: Option<&'static str>,
    pub items: Vec<Item>,
}

/// How the menu was left.
pub enum Outcome {
    Picked(i32),
    Escaped,
    Elsewhere, // focus went to something else, which keeps it
}

impl Menu {
    /// The size of the panel and where each row sits in it.
    fn layout(&self, scale: f32) -> (usize, usize, Vec<[f32; 4]>) {
        let s = |v: f32| (v * scale).round();
        let mut y = s(PAD) + if self.state.is_some() { s(HEADER) } else { 0.0 };
        let rows = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                if item.apart && i > 0 {
                    y += s(RULE);
                }
                let row = [s(PAD), y, s(WIDTH) - s(PAD), y + s(ROW)];
                y += s(ROW);
                row
            })
            .collect();
        (s(WIDTH) as usize, (y + s(PAD)) as usize, rows)
    }

    /// The menu with its shadow, and the shadow's margin around the panel.
    pub fn draw(
        &self,
        text: &mut Type,
        theme: &Theme,
        scale: f32,
        lit: Option<usize>,
        held: bool,
        backdrop: Option<&Canvas>,
    ) -> (Canvas, i32) {
        let s = |v: f32| (v * scale).round();
        let (w, h, rows) = self.layout(scale);
        let radius = s(12.0);
        let (mut image, pad) = glass::shadow(w, h, radius, scale, theme.light);
        let mut pane = glass::surface(backdrop, w, h, radius, theme, scale);
        let (fw, rule) = (w as f32, s(1.0).max(1.0));
        let (big, small) = (s(13.0) as i32, s(12.0) as i32);
        let line = |pane: &mut Canvas, y: f32| {
            pane.rect([s(PAD) + s(8.0), y, fw - s(PAD) - s(8.0), y + rule], 0.0, theme.line)
        };

        if let Some(state) = self.state {
            text.draw(&mut pane, state, small, 400, s(16.0), s(PAD) + (s(HEADER) / 2.0).floor(), theme.muted);
            line(&mut pane, s(PAD) + s(HEADER) - rule);
        }
        for (i, (item, r)) in self.items.iter().zip(&rows).enumerate() {
            if item.apart && i > 0 {
                line(&mut pane, r[1] - (s(RULE) / 2.0).ceil());
            }
            if lit == Some(i) {
                pane.rect(
                    *r,
                    s(6.0),
                    if held {
                        alpha(theme.chip_hover, theme.chip_hover[3].saturating_add(24))
                    } else {
                        theme.chip_hover
                    },
                );
            }
            let cy = ((r[1] + r[3]) / 2.0).floor();
            text.draw(&mut pane, item.label, big, 400, r[0] + s(10.0), cy, theme.ink);
            if !item.keys.is_empty() {
                let length = text.width(item.keys, small, 400);
                text.draw(&mut pane, item.keys, small, 400, r[2] - s(10.0) - length, cy, theme.muted);
            }
        }
        image.over(&pane, pad, pad);
        (image, pad)
    }

    /// Show at the pointer and wait for the person.
    pub fn open(&self, text: &mut Type, theme: &Theme, scale: f32) -> Outcome {
        let (w, h, rows) = self.layout(scale);
        let at = platform::cursor();
        let work = work_area(at);
        // away from the edges: by the clock it opens upward and leftward
        let place = |p: i32, size: i32, low: i32, high: i32| {
            (if p + size > high { p - size } else { p }).clamp(low, (high - size).max(low))
        };
        let x = place(at.0, w as i32, work.left, work.right);
        let y = place(at.1, h as i32, work.top, work.bottom);
        let backdrop = if theme.glass { glass::capture(x, y, w, h) } else { None };
        let Ok(window) = create() else { return Outcome::Elsewhere };
        let mut lit: Option<usize> = None;
        let (mut image, pad) = self.draw(text, theme, scale, lit, false, backdrop.as_ref());
        // the menu grows out of the pointer: an edge when it fits, a corner when it flipped
        let origin = ((at.0 - x).clamp(0, w as i32) + pad, (at.1 - y).clamp(0, h as i32) + pad);
        let motion = glass::motion_allowed();
        // `t` is how much of the menu is there, from nothing to all of it
        let present = |image: &Canvas, t: f32| {
            let eased = 1.0 - (1.0 - t).powi(3);
            let opacity = (255.0 * eased) as u8;
            if t >= 1.0 {
                glass::paint(window, image, x - pad, y - pad, 255);
            } else {
                let grown = image.scaled(0.95 + 0.05 * eased, origin.0 as f32, origin.1 as f32);
                glass::paint(window, &grown, x - pad, y - pad, opacity);
            }
        };
        let born = Instant::now();
        let mut entering = motion;
        present(&image, if motion { 0.0 } else { 1.0 });
        unsafe {
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
            let _ = SetFocus(Some(window));
        }
        let focused = unsafe { GetForegroundWindow() } == window;
        let inside = |p: (i32, i32)| p.0 >= x && p.0 < x + w as i32 && p.1 >= y && p.1 < y + h as i32;
        // client coordinates of a mouse message, from the panel's corner
        let row_at = |l: LPARAM| {
            let (px, py) =
                (((l.0 & 0xFFFF) as i16 as i32 - pad) as f32, (((l.0 >> 16) & 0xFFFF) as i16 as i32 - pad) as f32);
            rows.iter().position(|r| px >= r[0] && px < r[2] && py >= r[1] && py < r[3])
        };
        let count = self.items.len();
        let mut held = false;
        let mut by_key = false; // keyboard choices leave at once
        let outcome = 'open: loop {
            let was = (lit, held);
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                if message.message == WM_QUIT {
                    unsafe { PostQuitMessage(message.wParam.0 as i32) };
                    break 'open Outcome::Elsewhere;
                }
                if message.hwnd == window {
                    match message.message {
                        WM_MOUSEMOVE => lit = row_at(message.lParam),
                        WM_LBUTTONDOWN | WM_RBUTTONDOWN => held = true, // answers on the way down
                        WM_LBUTTONUP | WM_RBUTTONUP => {
                            held = false;
                            if let Some(i) = row_at(message.lParam) {
                                break 'open Outcome::Picked(self.items[i].id);
                            }
                        }
                        WM_KEYDOWN | WM_SYSKEYDOWN => {
                            by_key = true;
                            match VIRTUAL_KEY(message.wParam.0 as u16) {
                                VK_ESCAPE | VK_MENU => break 'open Outcome::Escaped,
                                VK_DOWN | VK_TAB => lit = Some(lit.map_or(0, |i| (i + 1) % count)),
                                VK_UP => lit = Some(lit.map_or(count - 1, |i| (i + count - 1) % count)),
                                VK_HOME => lit = Some(0),
                                VK_END => lit = Some(count - 1),
                                VK_RETURN | VK_SPACE => {
                                    if let Some(i) = lit {
                                        break 'open Outcome::Picked(self.items[i].id);
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => unsafe {
                            DispatchMessageW(&message);
                        },
                    }
                    continue;
                }
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                // the global shortcut acts on the pill, not through an open menu
                if message.message == WM_HOTKEY {
                    break 'open Outcome::Elsewhere;
                }
            }
            let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) as u16 & 0x8000 != 0 };
            let clicked_away = (down(VK_LBUTTON) || down(VK_RBUTTON)) && !inside(platform::cursor());
            let lost = focused && unsafe { GetForegroundWindow() } != window;
            if clicked_away || lost || platform::killed() {
                break Outcome::Elsewhere;
            }
            let changed = (lit, held) != was;
            if changed {
                image = self.draw(text, theme, scale, lit, held, backdrop.as_ref()).0;
            }
            let t = born.elapsed().as_secs_f32() / ENTER;
            if entering || changed {
                entering &= t < 1.0;
                present(&image, if entering { t } else { 1.0 });
            }
            unsafe {
                MsgWaitForMultipleObjects(None, false, if entering { 8 } else { 30 }, QS_ALLINPUT);
            }
        };
        // a faster way out than in, and none at all from the keyboard
        if motion && !by_key {
            let from = Instant::now();
            loop {
                let t = from.elapsed().as_secs_f32() / LEAVE;
                if t >= 1.0 {
                    break;
                }
                present(&image, 1.0 - t);
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        unsafe {
            let _ = DestroyWindow(window);
        }
        outcome
    }
}

fn work_area((x, y): (i32, i32)) -> RECT {
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut info);
    }
    info.rcWork
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// A layered window of this process, so the agent never takes it for its target.
fn create() -> windows::core::Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("theatr-menu"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class); // a second registration just fails
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("theatr-menu"),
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
            let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        }
        Ok(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window of the menu being opened, pressed from another thread.
    fn press(keys: &'static [VIRTUAL_KEY]) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            for _ in 0..200 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                if let Ok(window) = unsafe { FindWindowW(w!("theatr-menu"), PCWSTR::null()) } {
                    for key in keys {
                        unsafe {
                            let _ = PostMessageW(Some(window), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(0));
                        }
                    }
                    return;
                }
            }
        })
    }

    #[test]
    #[ignore = "opens the menu at the pointer for a moment"]
    fn keyboard_chooses_and_escape_leaves() {
        let item = |id| Item { id, label: "Item", keys: "", apart: false };
        let menu = Menu { state: None, items: vec![item(1), item(2), item(3)] };
        let open = || menu.open(&mut Type::new(), &Theme::of(false, false), 1.0);
        let sent = press(&[VK_DOWN, VK_DOWN, VK_RETURN]);
        assert!(matches!(open(), Outcome::Picked(2)));
        sent.join().unwrap();
        let sent = press(&[VK_UP, VK_SPACE]);
        assert!(matches!(open(), Outcome::Picked(3)));
        sent.join().unwrap();
        let sent = press(&[VK_ESCAPE]);
        assert!(matches!(open(), Outcome::Escaped));
        sent.join().unwrap();
    }
}
