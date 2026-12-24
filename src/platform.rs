//! Windows side: read controls, check they are still there, act, own child processes.
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::core::BOOL;
use windows::core::{Interface, Result, BSTR, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::JobObjects::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::tree::{self, Kind, Node, Raw, Tree};

/// A window handle that can cross threads.
pub type Window = isize;

/// What a window calls itself.
pub fn title_of(window: Window) -> String {
    title(HWND(window as *mut _))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub kind: &'static str,
    pub name: String,
    pub rect: [i32; 4],
}

impl Control {
    pub fn centre(&self) -> (i32, i32) {
        ((self.rect[0] + self.rect[2]) / 2, (self.rect[1] + self.rect[3]) / 2)
    }
}

#[allow(non_upper_case_globals)] // Windows names these constants
fn kind(id: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    Some(match id {
        UIA_ButtonControlTypeId => "button",
        UIA_EditControlTypeId | UIA_DocumentControlTypeId => "textbox",
        UIA_CheckBoxControlTypeId => "checkbox",
        UIA_RadioButtonControlTypeId => "radio",
        UIA_ComboBoxControlTypeId => "combobox",
        UIA_MenuItemControlTypeId => "menu",
        UIA_TabItemControlTypeId => "tab",
        UIA_ListItemControlTypeId => "listitem",
        UIA_HyperlinkControlTypeId => "link",
        UIA_SliderControlTypeId => "slider",
        _ => return None,
    })
}

/// One per thread that reads the screen.
pub struct Screen {
    uia: IUIAutomation,
    request: IUIAutomationCacheRequest,
}

impl Screen {
    pub fn new() -> Result<Self> {
        // Two threads setting up UI Automation at once can fail, so they take turns.
        static STARTING: Mutex<()> = Mutex::new(());
        let _turn = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            // A program that does not answer must not hold the agent up.
            if let Ok(limits) = uia.cast::<IUIAutomation2>() {
                let _ = limits.SetConnectionTimeout(2000);
                let _ = limits.SetTransactionTimeout(3000);
            }
            let request = uia.CreateCacheRequest()?;
            // The whole tree in one call.
            request.SetTreeScope(TreeScope_Subtree)?;
            for property in [
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_AriaRolePropertyId,
                UIA_LandmarkTypePropertyId,
                UIA_IsDialogPropertyId,
                UIA_PositionInSetPropertyId,
                UIA_IsTogglePatternAvailablePropertyId,
                UIA_ToggleToggleStatePropertyId,
                UIA_SelectionItemIsSelectedPropertyId,
                UIA_IsExpandCollapsePatternAvailablePropertyId,
                UIA_ExpandCollapseExpandCollapseStatePropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_ValueValuePropertyId,
                UIA_ValueIsReadOnlyPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_AcceleratorKeyPropertyId,
            ] {
                request.AddProperty(property)?;
            }
            Ok(Screen { uia, request })
        }
    }

    /// The window and any popup or menu it has open, as a tree.
    pub fn tree(&self, window: Window) -> Result<Tree> {
        // A page that changes while it is read can lose an element: read it again.
        let mut root = match self.read(window) {
            Ok(root) => root,
            Err(_) if unsafe { IsWindow(Some(hwnd(window))) }.as_bool() => {
                std::thread::sleep(Duration::from_millis(60));
                self.read(window)?
            }
            Err(e) => return Err(e),
        };
        for popup in popups(window) {
            // Popups can vanish at any moment.
            if let Ok(mut branch) = self.read(popup) {
                branch.node.kind = if class_of(popup) == "#32768" { Kind::Menu } else { Kind::Dialog };
                root.children.push(branch);
            }
        }
        let tree = Tree::build(root);
        // Chromium builds its tree only once asked: give it a moment, then ask again.
        if class_of(window).starts_with("Chrome_") && (tree.sparse() || !tree.has_page()) {
            std::thread::sleep(Duration::from_millis(350));
            return Ok(Tree::build(self.read(window)?));
        }
        Ok(tree)
    }

    fn read(&self, window: Window) -> Result<Raw> {
        let element = unsafe { self.uia.ElementFromHandleBuildCache(hwnd(window), &self.request)? };
        let mut budget = tree::MAX_NODES * 2;
        let mut root = raw(element, 0, &mut budget);
        root.node.rect = window_rect(window);
        Ok(root)
    }

    /// The visible controls of the window and of any popup or menu it has open.
    pub fn controls(&self, window: Window, limit: usize) -> Result<Vec<Control>> {
        Ok(self.tree(window)?.controls(limit))
    }

    /// Where the planned control is now: pages scroll and move while you speak.
    pub fn locate(&self, window: Window, control: &Control) -> Option<Control> {
        let tree = self.tree(window).ok()?;
        Some(tree.control(tree.node_of(control)?))
    }

    /// The same, for a control read earlier.
    pub fn activate_control(&self, window: Window, control: &Control) -> bool {
        let Ok(tree) = self.tree(window) else { return false };
        let element = tree.node_of(control).and_then(|at| tree.element(at));
        element.is_some_and(|e| self.activate(e, control.kind == "textbox"))
    }

    /// Is the element under this point the target, or inside it?
    pub fn hits(&self, target: &IUIAutomationElement, (x, y): (i32, i32)) -> bool {
        unsafe {
            let Ok(walker) = self.uia.RawViewWalker() else { return false };
            let mut element = self.uia.ElementFromPoint(POINT { x, y }).ok();
            for _ in 0..12 {
                let Some(current) = element else { return false };
                if self.uia.CompareElements(&current, target).is_ok_and(|same| same.as_bool()) {
                    return true;
                }
                element = walker.GetParentElement(&current).ok();
            }
        }
        false
    }

    /// Press, tick, select or open a control without the mouse. False if it
    /// offers no way to.
    pub fn activate(&self, element: &IUIAutomationElement, textbox: bool) -> bool {
        macro_rules! via {
            ($pattern:ident, $id:ident, $call:ident) => {
                if let Ok(p) = unsafe { element.GetCurrentPatternAs::<$pattern>($id) } {
                    if unsafe { p.$call() }.is_ok() {
                        return true;
                    }
                }
            };
        }
        // A text box is "activated" by giving it the keyboard.
        if textbox {
            return unsafe { element.SetFocus() }.is_ok();
        }
        via!(IUIAutomationInvokePattern, UIA_InvokePatternId, Invoke);
        via!(IUIAutomationTogglePattern, UIA_TogglePatternId, Toggle);
        via!(IUIAutomationSelectionItemPattern, UIA_SelectionItemPatternId, Select);
        via!(IUIAutomationExpandCollapsePattern, UIA_ExpandCollapsePatternId, Expand);
        false
    }

    /// Opens a menu, or shuts it again. It is never pressed, so nothing can be run.
    pub fn unfold(&self, element: &IUIAutomationElement, open: bool) -> bool {
        unsafe {
            element
                .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
                .is_ok_and(|p| if open { p.Expand() } else { p.Collapse() }.is_ok())
        }
    }

    /// For lookups that are about more than one window's controls.
    pub fn uia(&self) -> &IUIAutomation {
        &self.uia
    }

    /// Is the keyboard in a box that takes text?
    pub fn typing(&self) -> bool {
        unsafe {
            let Ok(element) = self.uia.GetFocusedElement() else { return false };
            let boxed = element.CurrentControlType().is_ok_and(|k| matches!(kind(k), Some("textbox" | "combobox")));
            // A whole web page is a document too, but a read-only one.
            let read_only = element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .and_then(|v| v.CurrentIsReadOnly())
                .is_ok_and(|r| r.as_bool());
            boxed && !read_only
        }
    }

    /// The text marked in the box that has the keyboard.
    pub fn selection(&self) -> Option<String> {
        unsafe {
            let element = self.uia.GetFocusedElement().ok()?;
            let text = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
            let ranges = text.GetSelection().ok()?;
            let mut out = String::new();
            for i in 0..ranges.Length().ok()? {
                out.push_str(&ranges.GetElement(i).ok()?.GetText(20_000).ok()?.to_string());
            }
            (!out.trim().is_empty()).then_some(out)
        }
    }

    /// Everything in the box that has the keyboard, where it can be read.
    pub fn focused_text(&self) -> Option<String> {
        unsafe {
            let element = self.uia.GetFocusedElement().ok()?;
            if let Ok(value) = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
                return Some(value.CurrentValue().ok()?.to_string());
            }
            let text = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()?;
            Some(text.DocumentRange().ok()?.GetText(-1).ok()?.to_string())
        }
    }
}

/// An element and everything under it, from the cache.
fn raw(element: IUIAutomationElement, depth: usize, budget: &mut usize) -> Raw {
    let value = |p| unsafe { element.GetCachedPropertyValue(p) }.ok();
    let text = |p| value(p).and_then(|v| BSTR::try_from(&v).ok()).map(|s| s.to_string()).unwrap_or_default();
    let number = |p| value(p).and_then(|v| i32::try_from(&v).ok()).unwrap_or(0);
    let is = |p| value(p).and_then(|v| bool::try_from(&v).ok()).unwrap_or(false);
    let type_of = unsafe { element.CachedControlType() }.unwrap_or_default();
    let mut children = Vec::new();
    if depth < 80 {
        if let Ok(list) = unsafe { element.GetCachedChildren() } {
            for i in 0..unsafe { list.Length() }.unwrap_or(0) {
                if *budget == 0 {
                    break;
                }
                *budget -= 1;
                if let Ok(child) = unsafe { list.GetElement(i) } {
                    children.push(raw(child, depth + 1, budget));
                }
            }
        }
    }
    let r = unsafe { element.CachedBoundingRectangle() }.unwrap_or_default();
    let writable = is(UIA_IsValuePatternAvailablePropertyId) && !is(UIA_ValueIsReadOnlyPropertyId);
    let role = text(UIA_AriaRolePropertyId);
    let dialog = is(UIA_IsDialogPropertyId);
    let kind_of = node_kind(type_of, &role, number(UIA_LandmarkTypePropertyId), dialog, writable, children.is_empty());
    let name = unsafe { element.CachedName() }.map(|n| n.to_string()).unwrap_or_default();
    let mut node = Node::new(kind_of, &name, [r.left, r.top, r.right, r.bottom]);
    node.visible =
        r.right > r.left && r.bottom > r.top && !unsafe { element.CachedIsOffscreen() }.is_ok_and(|o| o.as_bool());
    node.position = number(UIA_PositionInSetPropertyId).max(0) as u32;
    node.extra = match kind_of {
        Kind::Link | Kind::Document => text(UIA_ValueValuePropertyId),
        Kind::MenuItem | Kind::Button => text(UIA_AcceleratorKeyPropertyId),
        _ => String::new(),
    };
    // Half an address is no address.
    if node.extra.len() > 200 {
        node.extra.clear();
    }
    let boxed = matches!(kind_of, Kind::Textbox | Kind::Combobox) && is(UIA_IsValuePatternAvailablePropertyId);
    node.state = if is(UIA_IsTogglePatternAvailablePropertyId) {
        Some(if number(UIA_ToggleToggleStatePropertyId) == ToggleState_On.0 { "on" } else { "off" }.into())
    } else if boxed && !is(UIA_IsPasswordPropertyId) {
        Some(text(UIA_ValueValuePropertyId).chars().take(200).collect())
    } else if is(UIA_SelectionItemIsSelectedPropertyId) {
        Some("selected".into())
    } else if is(UIA_IsExpandCollapsePatternAvailablePropertyId) {
        match number(UIA_ExpandCollapseExpandCollapseStatePropertyId) {
            0 => Some("collapsed".into()),
            1 => Some("expanded".into()),
            _ => None,
        }
    } else {
        None
    };
    let mut out = Raw::new(node, children);
    out.element = Some(element);
    out
}

#[allow(non_upper_case_globals)] // Windows names these constants
fn node_kind(type_of: UIA_CONTROLTYPE_ID, role: &str, landmark: i32, dialog: bool, writable: bool, leaf: bool) -> Kind {
    if dialog || matches!(role, "dialog" | "alertdialog") {
        return Kind::Dialog;
    }
    match role {
        "heading" => return Kind::Heading,
        "main" => return Kind::Main,
        "navigation" => return Kind::Navigation,
        "banner" => return Kind::Header,
        "contentinfo" => return Kind::Footer,
        "complementary" => return Kind::Sidebar,
        "search" => return Kind::Search,
        "article" | "listitem" => return Kind::Item,
        _ => {}
    }
    if landmark == UIA_MainLandmarkTypeId.0 {
        return Kind::Main;
    }
    if landmark == UIA_NavigationLandmarkTypeId.0 {
        return Kind::Navigation;
    }
    match type_of {
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => Kind::Button,
        UIA_EditControlTypeId => Kind::Textbox,
        // An editor's page takes text; a web page does not.
        UIA_DocumentControlTypeId if writable || leaf => Kind::Textbox,
        UIA_DocumentControlTypeId => Kind::Document,
        UIA_CheckBoxControlTypeId => Kind::Checkbox,
        UIA_RadioButtonControlTypeId => Kind::Radio,
        UIA_ComboBoxControlTypeId => Kind::Combobox,
        UIA_MenuItemControlTypeId => Kind::MenuItem,
        UIA_MenuControlTypeId | UIA_MenuBarControlTypeId => Kind::Menu,
        UIA_TabItemControlTypeId => Kind::Tab,
        UIA_TabControlTypeId => Kind::Tabs,
        UIA_ListItemControlTypeId | UIA_TreeItemControlTypeId | UIA_DataItemControlTypeId => Kind::Item,
        UIA_ListControlTypeId | UIA_TreeControlTypeId | UIA_DataGridControlTypeId => Kind::List,
        UIA_TableControlTypeId => Kind::Table,
        UIA_ToolBarControlTypeId => Kind::Toolbar,
        UIA_HyperlinkControlTypeId => Kind::Link,
        UIA_SliderControlTypeId => Kind::Slider,
        UIA_ImageControlTypeId => Kind::Image,
        UIA_TextControlTypeId => Kind::Text,
        // A window inside the window is a dialog.
        UIA_WindowControlTypeId => Kind::Dialog,
        _ => Kind::Group,
    }
}

fn class_of(window: Window) -> String {
    let mut class = [0u16; 32];
    let n = unsafe { GetClassNameW(hwnd(window), &mut class) }.max(0) as usize;
    String::from_utf16_lossy(&class[..n])
}

/// Menus and popups that belong to this window but are windows of their own.
fn popups(window: Window) -> Vec<Window> {
    unsafe extern "system" fn each(other: HWND, data: LPARAM) -> BOOL {
        unsafe {
            let (target, found) = &mut *(data.0 as *mut (HWND, Vec<Window>));
            if other != *target && IsWindowVisible(other).as_bool() {
                let mut class = [0u16; 16];
                let n = GetClassNameW(other, &mut class).max(0) as usize;
                let menu = String::from_utf16_lossy(&class[..n]) == "#32768";
                if menu || GetAncestor(other, GA_ROOTOWNER) == *target {
                    found.push(other.0 as Window);
                }
            }
        }
        true.into()
    }
    let mut state = (hwnd(window), Vec::new());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut state as *mut _ as isize));
    }
    state.1
}

pub fn window_rect(window: Window) -> [i32; 4] {
    let mut r = windows::Win32::Foundation::RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(window), &mut r);
    }
    [r.left, r.top, r.right, r.bottom]
}

/// Keys held together, such as Ctrl+W.
/// False if Windows did not take them all, as when the window in front runs as
/// administrator. Whatever went down is let up either way.
pub fn chord(keys: &[u16]) -> bool {
    let mut held = 0;
    for &k in keys {
        if !tap(k, false) {
            break;
        }
        held += 1;
    }
    let mut ok = held == keys.len();
    for &k in keys[..held].iter().rev() {
        ok &= tap(k, true);
    }
    ok
}

/// One key down or up, with the scan code a real keyboard would send.
fn tap(vk: u16, up: bool) -> bool {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    // Arrows, Home and its neighbours, the Windows keys and the right-hand modifiers.
    let extended = matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F | 0xA3 | 0xA5);
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    key(vk, scan, flags)
}

/// While held, our pill lets hit tests and clicks fall through to what is under
/// it. Without this, anything behind the pill or its shadow cannot be reached.
pub struct PassThrough(Vec<HWND>);

impl PassThrough {
    pub fn pill() -> PassThrough {
        let mut changed = Vec::new();
        let mut after = None;
        unsafe {
            while let Ok(window) = FindWindowExW(None, after, windows::core::w!("theatr-pill"), None) {
                let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
                if owned(window) && style & WS_EX_TRANSPARENT.0 as isize == 0 {
                    SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_TRANSPARENT.0 as isize);
                    changed.push(window);
                }
                after = Some(window);
            }
        }
        PassThrough(changed)
    }
}

impl Drop for PassThrough {
    fn drop(&mut self) {
        for &window in &self.0 {
            unsafe {
                let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
                SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_TRANSPARENT.0 as isize));
            }
        }
    }
}

fn hwnd(window: Window) -> HWND {
    HWND(window as *mut _)
}

pub fn dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn title(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

fn owned(window: HWND) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process == std::process::id()
}

/// The window the agent may act on: the foreground one, and only if its title
/// matches (`None` allows any window).
pub fn target_window(wanted: Option<&str>) -> Option<Window> {
    // Our own pill has focus while the user types in it: keep the window before it.
    static LAST: AtomicIsize = AtomicIsize::new(0);
    let mut window = unsafe { GetForegroundWindow() };
    // The taskbar and floating tool windows are not what the person is working in.
    if owned(window) || aside(window) {
        window = hwnd(LAST.load(Ordering::Relaxed));
        if !unsafe { IsWindow(Some(window)) }.as_bool() {
            return None;
        }
    } else {
        LAST.store(window.0 as isize, Ordering::Relaxed);
    }
    if window.is_invalid() || wanted.is_some_and(|w| title(window) != w) {
        return None;
    }
    Some(window.0 as Window)
}

fn aside(window: HWND) -> bool {
    let mut class = [0u16; 48];
    let n = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
    let taskbar =
        ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "TopLevelWindowForOverflowXamlIsland"]
            .contains(&String::from_utf16_lossy(&class[..n]).as_str());
    taskbar || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } & WS_EX_TOOLWINDOW.0 as isize != 0
}

/// Any window with this title, in front or not. For dry runs, which never click.
pub fn find_window(wanted: &str) -> Option<Window> {
    let wide: Vec<u16> = wanted.encode_utf16().chain([0]).collect();
    let window = unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }.ok()?;
    Some(window.0 as Window)
}

/// Where the pointer is. When Windows will not say (a secure screen, an app run as
/// administrator in front), somewhere that is never the stop corner.
pub fn cursor() -> (i32, i32) {
    let mut point = POINT::default();
    match unsafe { GetCursorPos(&mut point) } {
        Ok(()) => (point.x, point.y),
        Err(_) => (-1, -1),
    }
}

static HANDS: AtomicBool = AtomicBool::new(false);

/// Starts noticing whether the person presses a key or a mouse button (not which), for
/// what must stop when they take over. Input this program sends does not count.
pub fn watch_hands() {
    #[cfg(not(test))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        use windows::Win32::Foundation::{LRESULT, WPARAM};
        unsafe extern "system" fn key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
            let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
            if code >= 0 && [WM_KEYDOWN, WM_SYSKEYDOWN].contains(&(w.0 as u32)) && !k.flags.contains(LLKHF_INJECTED) {
                HANDS.store(true, Ordering::SeqCst);
            }
            unsafe { CallNextHookEx(None, code, w, l) }
        }
        unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
            let m = unsafe { &*(l.0 as *const MSLLHOOKSTRUCT) };
            if code >= 0 && [WM_LBUTTONDOWN, WM_RBUTTONDOWN].contains(&(w.0 as u32)) && m.flags & LLMHF_INJECTED == 0 {
                HANDS.store(true, Ordering::SeqCst);
            }
            unsafe { CallNextHookEx(None, code, w, l) }
        }
        ONCE.call_once(|| {
            std::thread::spawn(|| unsafe {
                let _keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), None, 0);
                let _mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0);
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {}
            });
        });
    }
    HANDS.store(false, Ordering::SeqCst);
}

pub fn hands_on() -> bool {
    HANDS.load(Ordering::SeqCst)
}

/// True while the person is moving the mouse: their input wins.
pub fn user_moving() -> bool {
    let before = cursor();
    std::thread::sleep(Duration::from_millis(40));
    let after = cursor();
    (after.0 - before.0).abs() + (after.1 - before.1).abs() > 3
}

pub fn window_centre(window: Window) -> (i32, i32) {
    let mut r = windows::Win32::Foundation::RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd(window), &mut r);
    }
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

fn send(input: INPUT) -> bool {
    // A live test types and clicks only into its own windows.
    #[cfg(test)]
    if !crate::fence::allows(unsafe { GetForegroundWindow() }.0 as isize) {
        return true;
    }
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) {
    let mi = MOUSEINPUT { mouseData: data as u32, dwFlags: flags, ..Default::default() };
    send(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
}

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> bool {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, ..Default::default() };
    send(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } })
}

pub fn move_pointer(x: i32, y: i32) {
    #[cfg(test)]
    if crate::fence::tripped() {
        return;
    }
    unsafe {
        let _ = SetCursorPos(x, y);
    }
}

pub fn click(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
    }
    mouse(MOUSEEVENTF_LEFTDOWN, 0);
    mouse(MOUSEEVENTF_LEFTUP, 0);
}

pub fn scroll(up: bool) {
    mouse(MOUSEEVENTF_WHEEL, if up { 360 } else { -360 });
}

pub fn press(name: &str) -> bool {
    let vk = match name {
        "enter" => VK_RETURN,
        "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        _ => return false,
    };
    chord(&[vk.0])
}

/// False if it stopped part way: another window came forward, the kill switch, or
/// Windows refused the keys.
pub fn type_text(text: &str) -> bool {
    let front = unsafe { GetForegroundWindow() };
    for (i, unit) in text.encode_utf16().enumerate() {
        if i % 16 == 15 && (unsafe { GetForegroundWindow() } != front || killed()) {
            return false;
        }
        let down = key(0, unit, KEYEVENTF_UNICODE);
        if !(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP) && down) {
            return false;
        }
    }
    true
}

/// Ctrl+Alt+Q: the one key press that closes Theatr.
pub fn quit_keys() -> bool {
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) as u16 & 0x8000 != 0 };
    down(VK_CONTROL) && down(VK_MENU) && down(VIRTUAL_KEY(b'Q' as u16))
}

/// The top-left corner of the main screen. A screen to the left of it or above it has
/// negative coordinates, which are not the corner.
pub fn in_corner((x, y): (i32, i32)) -> bool {
    (0..=2).contains(&x) && (0..=2).contains(&y)
}

/// Stop what is being done: the mouse pushed into the corner, or the quit keys.
pub fn killed() -> bool {
    in_corner(cursor()) || quit_keys()
}

/// Make Windows end this child when we end, even after a crash.
pub fn tie(child: &std::process::Child) {
    static JOB: OnceLock<isize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let Ok(job) = CreateJobObjectW(None, PCWSTR::null()) else { return 0 };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const _ as *const _,
            std::mem::size_of_val(&limits) as u32,
        );
        job.0 as isize
    });
    unsafe {
        let _ = AssignProcessToJobObject(HANDLE(job as *mut _), HANDLE(child.as_raw_handle()));
    }
}

pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// A window's pixels, BGRA, top row first.
pub struct Image {
    pub left: i32,
    pub top: i32,
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

impl Image {
    fn at(&self, x: usize, y: usize) -> &[u8] {
        &self.bgra[(y * self.width + x) * 4..][..4]
    }

    /// The part inside `rect` (picture coordinates, clipped to the picture).
    pub fn crop(&self, rect: [i32; 4]) -> Image {
        let x = |v: i32| v.clamp(0, self.width as i32) as usize;
        let y = |v: i32| v.clamp(0, self.height as i32) as usize;
        let (x0, y0, x1, y1) = (x(rect[0]), y(rect[1]), x(rect[2]), y(rect[3]));
        let mut bgra = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
        for row in y0..y1 {
            bgra.extend(&self.bgra[(row * self.width + x0) * 4..(row * self.width + x1) * 4]);
        }
        Image { left: self.left + x0 as i32, top: self.top + y0 as i32, width: x1 - x0, height: y1 - y0, bgra }
    }

    /// The pixels under a box given in screen coordinates.
    pub fn on_screen(&self, rect: [i32; 4]) -> Vec<u8> {
        self.crop([rect[0] - self.left, rect[1] - self.top, rect[2] - self.left, rect[3] - self.top]).bgra
    }

    /// Shrunk to at most this wide, each pixel the average of those it covers.
    pub fn fit(&self, max: usize) -> Image {
        if self.width <= max {
            return self.crop([0, 0, self.width as i32, self.height as i32]);
        }
        let (width, height) = (max, (self.height * max / self.width).max(1));
        let mut bgra = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            let (y0, y1) = (y * self.height / height, (y + 1) * self.height / height);
            for x in 0..width {
                let (x0, x1) = (x * self.width / width, (x + 1) * self.width / width);
                let mut sum = [0usize; 4];
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        for (total, &v) in sum.iter_mut().zip(self.at(sx, sy)) {
                            *total += v as usize;
                        }
                    }
                }
                let n = (y1 - y0) * (x1 - x0);
                bgra.extend(sum.map(|v| (v / n) as u8));
            }
        }
        Image { left: self.left, top: self.top, width, height, bgra }
    }

    /// Enlarged by a whole factor, blending between pixels.
    pub fn scaled(&self, by: usize) -> Image {
        let (width, height) = (self.width * by, self.height * by);
        let mut bgra = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            let (y0, fy) = (y / by, y % by);
            let y1 = (y0 + 1).min(self.height - 1);
            for x in 0..width {
                let (x0, fx) = (x / by, x % by);
                let x1 = (x0 + 1).min(self.width - 1);
                let (a, b, c, d) = (self.at(x0, y0), self.at(x1, y0), self.at(x0, y1), self.at(x1, y1));
                for k in 0..4 {
                    let top = a[k] as usize * (by - fx) + b[k] as usize * fx;
                    let low = c[k] as usize * (by - fx) + d[k] as usize * fx;
                    bgra.push(((top * (by - fy) + low * fy) / (by * by)) as u8);
                }
            }
        }
        Image { left: self.left, top: self.top, width, height, bgra }
    }

    /// As a BMP, which needs no encoder and which llama-server reads.
    pub fn data_url(&self) -> String {
        let size = 54 + self.bgra.len() as u32;
        let mut bmp = b"BM".to_vec();
        for v in [size, 0, 54, 40, self.width as u32, (self.height as i32).wrapping_neg() as u32] {
            bmp.extend(v.to_le_bytes());
        }
        bmp.extend([1, 0, 32, 0]);
        bmp.extend([0u8; 24]);
        bmp.extend(&self.bgra);
        const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut url = String::from("data:image/bmp;base64,");
        for chunk in bmp.chunks(3) {
            let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
            for i in 0..4 {
                url.push(if i <= chunk.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        url
    }
}

/// Draw the inside of one window by itself, so neither its title bar nor anything
/// on top of it is ever in the picture.
pub fn capture(window: Window) -> Option<Image> {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(hwnd(window), &mut r).ok()?;
        let (width, height) = (r.right, r.bottom);
        let mut origin = POINT::default();
        let _ = ClientToScreen(hwnd(window), &mut origin);
        if width <= 0 || height <= 0 || IsIconic(hwnd(window)).as_bool() {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        let header = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let image = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok().and_then(|bitmap| {
            let old = SelectObject(dc, bitmap.into());
            const CLIENT_FULL_CONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(1 | 2);
            let drawn = PrintWindow(hwnd(window), dc, CLIENT_FULL_CONTENT).as_bool();
            let _ = GdiFlush();
            let bgra = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize).to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            drawn.then_some(Image {
                left: origin.x,
                top: origin.y,
                width: width as usize,
                height: height as usize,
                bgra,
            })
        });
        let _ = DeleteDC(dc);
        image
    }
}

/// Is this window the one a click at this point would reach?
#[cfg(test)]
pub fn what_is_at((x, y): (i32, i32)) -> String {
    let mut class = [0u16; 128];
    let window = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
    let n = unsafe { GetClassNameW(window, &mut class) };
    format!("{} \"{}\"", String::from_utf16_lossy(&class[..n as usize]), title_of(window.0 as Window))
}

pub fn on_top(window: Window, (x, y): (i32, i32)) -> bool {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) == hwnd(window) }
}

#[cfg(test)]
mod corner_tests {
    #[test]
    fn only_the_main_screens_corner() {
        assert!(super::in_corner((0, 0)) && super::in_corner((2, 2)));
        assert!(!super::in_corner((3, 0)) && !super::in_corner((-800, -20)) && !super::in_corner((-1, 0)));
    }
}
