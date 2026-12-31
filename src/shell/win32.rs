//! The window on Windows, with nothing but the system's own functions: the picture, keyboard and mouse,
//! the clipboard and dropped files.
//!
//! It has a thread of its own, because Windows delivers a window's messages where it was made, and stays
//! in there for as long as the user moves or resizes it. The browser goes on drawing meanwhile. `wndproc`
//! only passes on what happens; what has to be done in its thread comes there as a message (`DO_...`).
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use super::give::{names, Guest};
use super::notice::{Card, Deed};
use super::{Edge, Ev, WinEv, Window};
use crate::css::style::Cursor;
use crate::gfx::{image::encode_png, Bitmap, IRect};
use crate::page::input::{Key, Mods, MouseKind};
use std::cell::Cell;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

type HWND = *mut c_void;
type HDC = *mut c_void;
type HINSTANCE = *mut c_void;
type HCURSOR = *mut c_void;
type HMENU = *mut c_void;
type HMONITOR = *mut c_void;
type HGLOBAL = *mut c_void;
type HDROP = *mut c_void;

const NULL_HWND: HWND = std::ptr::null_mut();

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
struct RectW {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct WndClassExW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: Option<unsafe extern "system" fn(HWND, u32, usize, isize) -> isize>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: *mut c_void,
    hCursor: HCURSOR,
    hbrBackground: *mut c_void,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: *mut c_void,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Msg {
    hwnd: HWND,
    message: u32,
    wParam: usize,
    lParam: isize,
    time: u32,
    pt: Point,
    lPrivate: u32,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct PaintStruct {
    hdc: HDC,
    fErase: i32,
    rcPaint: RectW,
    fRestore: i32,
    fIncUpdate: i32,
    rgbReserved: [u8; 32],
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct TrackMouseEvent {
    cbSize: u32,
    dwFlags: u32,
    hwndTrack: HWND,
    dwHoverTime: u32,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct BitmapInfoHeader {
    biSize: u32,
    biWidth: i32,
    biHeight: i32,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: u32,
    biSizeImage: u32,
    biXPelsPerMeter: i32,
    biYPelsPerMeter: i32,
    biClrUsed: u32,
    biClrImportant: u32,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MonitorInfo {
    cbSize: u32,
    rcMonitor: RectW,
    rcWork: RectW,
    dwFlags: u32,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MinMaxInfo {
    ptReserved: Point,
    ptMaxSize: Point,
    ptMaxPosition: Point,
    ptMinTrackSize: Point,
    ptMaxTrackSize: Point,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    showCmd: u32,
    ptMinPosition: Point,
    ptMaxPosition: Point,
    rcNormalPosition: RectW,
}

/// `RAWINPUTDEVICE`.
#[repr(C)]
struct RawDevice {
    page: u16,
    usage: u16,
    flags: u32,
    to: HWND,
}
/// `RAWINPUT` of a mouse.
#[repr(C)]
struct RawInput {
    kind: u32,
    size: u32,
    device: *mut c_void,
    wparam: usize,
    flags: u16,
    buttons: [u32; 2],
    x: i32,
    y: i32,
    extra: u32,
}
impl Default for RawInput {
    fn default() -> Self {
        RawInput { kind: 0, size: 0, device: std::ptr::null_mut(), wparam: 0, flags: 0, buttons: [0; 2], x: 0, y: 0, extra: 0 }
    }
}
/// `COPYDATASTRUCT`.
#[repr(C)]
struct CopyData {
    what: usize,
    len: u32,
    at: *const u8,
}
/// `APPBARDATA`.
#[repr(C)]
#[derive(Default)]
struct AppBar {
    size: u32,
    hwnd: usize,
    callback: u32,
    edge: u32,
    rect: RectW,
    param: isize,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(c: *const WndClassExW) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HMENU, inst: HINSTANCE, param: *mut c_void) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn ShowWindowAsync(hwnd: HWND, cmd: i32) -> i32;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    fn SetWindowTextW(hwnd: HWND, s: *const u16) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn GetForegroundWindow() -> HWND;
    fn AllowSetForegroundWindow(pid: u32) -> i32;
    fn FindWindowExW(parent: HWND, after: HWND, class: *const u16, title: *const u16) -> HWND;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn SetPropW(hwnd: HWND, name: *const u16, v: *mut c_void) -> i32;
    fn GetPropW(hwnd: HWND, name: *const u16) -> *mut c_void;
    fn IsIconic(hwnd: HWND) -> i32;
    fn IsZoomed(hwnd: HWND) -> i32;
    fn GetClientRect(hwnd: HWND, r: *mut RectW) -> i32;
    fn GetWindowRect(hwnd: HWND, r: *mut RectW) -> i32;
    fn GetWindowPlacement(hwnd: HWND, wp: *mut WindowPlacement) -> i32;
    fn SetWindowPlacement(hwnd: HWND, wp: *const WindowPlacement) -> i32;
    fn ScreenToClient(hwnd: HWND, p: *mut Point) -> i32;
    fn GetCursorPos(p: *mut Point) -> i32;
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn ClipCursor(r: *const RectW) -> i32;
    fn RegisterRawInputDevices(d: *const RawDevice, n: u32, size: u32) -> i32;
    fn GetRawInputData(input: *mut c_void, what: u32, to: *mut c_void, size: *mut u32, head: u32) -> u32;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, dc: HDC) -> i32;
    fn BeginPaint(hwnd: HWND, ps: *mut PaintStruct) -> HDC;
    fn EndPaint(hwnd: HWND, ps: *const PaintStruct) -> i32;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn SendMessageW(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize;
    fn SendMessageTimeoutW(hwnd: HWND, msg: u32, w: usize, l: isize, how: u32, ms: u32, r: *mut usize) -> isize;
    fn PostMessageW(hwnd: HWND, msg: u32, w: usize, l: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn LoadImageW(inst: HINSTANCE, name: *const u16, kind: u32, w: i32, h: i32, how: u32) -> *mut c_void;
    fn SetWindowLongPtrW(hwnd: HWND, idx: i32, v: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, idx: i32) -> isize;
    fn LoadCursorW(inst: HINSTANCE, name: *const u16) -> HCURSOR;
    fn SetCursor(c: HCURSOR) -> HCURSOR;
    fn GetKeyState(vk: i32) -> i16;
    fn MapVirtualKeyW(code: u32, kind: u32) -> u32;
    fn TrackMouseEvent(t: *mut TrackMouseEvent) -> i32;
    fn GetMessageW(m: *mut Msg, hwnd: HWND, min: u32, max: u32) -> i32;
    fn PeekMessageW(m: *mut Msg, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(m: *const Msg) -> i32;
    fn DispatchMessageW(m: *const Msg) -> isize;
    fn GetSystemMetrics(idx: i32) -> i32;
    fn MonitorFromWindow(hwnd: HWND, flags: u32) -> HMONITOR;
    fn MonitorFromRect(r: *const RectW, flags: u32) -> HMONITOR;
    fn GetMonitorInfoW(m: HMONITOR, info: *mut MonitorInfo) -> i32;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn SetProcessDpiAwarenessContext(ctx: *mut c_void) -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn SetClipboardData(format: u32, h: *mut c_void) -> *mut c_void;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn CreateIconIndirect(i: *const IconInfo) -> *mut c_void;
    fn DestroyIcon(h: *mut c_void) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn StretchDIBits(dc: HDC, dx: i32, dy: i32, dw: i32, dh: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void, bmi: *const BitmapInfoHeader, usage: u32, rop: u32) -> i32;
    fn GdiFlush() -> i32;
    fn CreateBitmap(w: i32, h: i32, planes: u32, bits: u32, px: *const c_void) -> *mut c_void;
    fn DeleteObject(h: *mut c_void) -> i32;
    fn GetDIBits(dc: HDC, bitmap: *mut c_void, from: u32, rows: u32, bits: *mut c_void, bmi: *mut BitmapInfoHeader, usage: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GlobalAlloc(flags: u32, bytes: usize) -> HGLOBAL;
    fn GlobalFree(h: HGLOBAL) -> HGLOBAL;
    fn GlobalLock(h: HGLOBAL) -> *mut c_void;
    fn GlobalUnlock(h: HGLOBAL) -> i32;
    fn GlobalSize(h: HGLOBAL) -> usize;
}

#[link(name = "shell32")]
extern "system" {
    fn DragAcceptFiles(hwnd: HWND, accept: i32);
    fn DragQueryFileW(drop: HDROP, i: u32, name: *mut u16, cap: u32) -> u32;
    fn DragFinish(drop: HDROP);
    fn DragQueryPoint(drop: HDROP, p: *mut Point) -> i32;
    fn SHAppBarMessage(what: u32, d: *mut AppBar) -> usize;
    fn Shell_NotifyIconW(what: u32, d: *const TrayIcon) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const [i32; 4]) -> i32;
}

// Messages.
const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_ENDSESSION: u32 = 0x0016;
const WM_SETCURSOR: u32 = 0x0020;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_COPYDATA: u32 = 0x004A;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCACTIVATE: u32 = 0x0086;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_INPUT: u32 = 0x00FF;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_SYSCHAR: u32 = 0x0106;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_MBUTTONDOWN: u32 = 0x0207;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_XBUTTONDOWN: u32 = 0x020B;
const WM_XBUTTONUP: u32 = 0x020C;
const WM_MOUSEHWHEEL: u32 = 0x020E;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_DROPFILES: u32 = 0x0233;
const WM_IME_CHAR: u32 = 0x0286;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
// Our own, for what only the window's thread can do.
const DO_CURSOR: u32 = 0x8001;
const DO_GRAB: u32 = 0x8002;
const DO_LOCK: u32 = 0x8003;
const DO_FULL: u32 = 0x8004;
const DO_END: u32 = 0x8005;
/// Something has happened to an icon next to the clock.
const TRAY: u32 = 0x8010;
const HTCLIENT: isize = 1;
const GWLP_USERDATA: i32 = -21;
const GWL_STYLE: i32 = -16;

// Window styles and placement flags.
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const SW_SHOWNORMAL: u32 = 1;
const SW_MAXIMIZE: i32 = 3;
const SW_MINIMIZE: i32 = 6;
const SW_RESTORE: i32 = 9;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const PM_REMOVE: u32 = 1;
const TME_LEAVE: u32 = 2;

// Clipboard and pictures.
const CF_BITMAP: u32 = 2;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const GMEM_MOVEABLE: u32 = 2;
const SRCCOPY: u32 = 0x00CC_0020;

// Virtual keys that are looked at.
const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_ESCAPE: u32 = 0x1B;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_F1: u32 = 0x70;
const VK_F4: u32 = 0x73;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Intersects `parts` with a `w * h` buffer, dropping what falls outside it.
fn clip_parts(parts: &[IRect], w: i32, h: i32) -> Vec<IRect> {
    let all = IRect { x0: 0, y0: 0, x1: w.max(0), y1: h.max(0) };
    parts.iter().map(|r| r.and(&all)).filter(|r| !r.is_empty()).collect()
}

/// The name of the physical key, as in the DOM's `KeyboardEvent.code`: the layout does not matter.
fn code_of(scan: u32, extended: bool) -> &'static str {
    const MAIN: [&str; 0x59] = [
        "", "Escape", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "Digit0", "Minus", "Equal", "Backspace", "Tab",
        "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP", "BracketLeft", "BracketRight", "Enter", "ControlLeft", "KeyA", "KeyS",
        "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon", "Quote", "Backquote", "ShiftLeft", "Backslash", "KeyZ", "KeyX", "KeyC", "KeyV",
        "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash", "ShiftRight", "NumpadMultiply", "AltLeft", "Space", "CapsLock", "F1", "F2", "F3", "F4", "F5",
        "F6", "F7", "F8", "F9", "F10", "Pause", "ScrollLock", "Numpad7", "Numpad8", "Numpad9", "NumpadSubtract", "Numpad4", "Numpad5", "Numpad6", "NumpadAdd", "Numpad1",
        "Numpad2", "Numpad3", "Numpad0", "NumpadDecimal", "PrintScreen", "", "IntlBackslash", "F11", "F12",
    ];
    match (scan, extended) {
        (0x1c, true) => "NumpadEnter",
        (0x1d, true) => "ControlRight",
        (0x35, true) => "NumpadDivide",
        (0x37, true) => "PrintScreen",
        (0x38, true) => "AltRight",
        (0x45, true) => "NumLock",
        (0x47, true) => "Home",
        (0x48, true) => "ArrowUp",
        (0x49, true) => "PageUp",
        (0x4b, true) => "ArrowLeft",
        (0x4d, true) => "ArrowRight",
        (0x4f, true) => "End",
        (0x50, true) => "ArrowDown",
        (0x51, true) => "PageDown",
        (0x52, true) => "Insert",
        (0x53, true) => "Delete",
        (0x5b, true) => "MetaLeft",
        (0x5c, true) => "MetaRight",
        (0x5d, true) => "ContextMenu",
        (0x69, true) => "BrowserForward",
        (0x6a, true) => "BrowserBack",
        (_, true) => "",
        (0x73, _) => "IntlRo",
        (0x7d, _) => "IntlYen",
        _ => MAIN.get(scan as usize).copied().unwrap_or(""),
    }
}

/// The name of a key that does not write anything, as in the DOM's `KeyboardEvent.key`.
fn named_vk(vk: u32) -> Option<&'static str> {
    const F: [&str; 24] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24"];
    Some(match vk {
        VK_BACK => "Backspace",
        VK_TAB => "Tab",
        VK_RETURN => "Enter",
        VK_ESCAPE => "Escape",
        VK_SHIFT => "Shift",
        VK_CONTROL => "Control",
        VK_MENU => "Alt",
        VK_LWIN | VK_RWIN => "Meta",
        VK_F1..=0x87 => F[(vk - VK_F1) as usize],
        0x0c => "Clear",
        0x13 => "Pause",
        0x14 => "CapsLock",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "ArrowLeft",
        0x26 => "ArrowUp",
        0x27 => "ArrowRight",
        0x28 => "ArrowDown",
        0x2c => "PrintScreen",
        0x2d => "Insert",
        0x2e => "Delete",
        0x5d => "ContextMenu",
        0x90 => "NumLock",
        0x91 => "ScrollLock",
        0xa6 => "BrowserBack",
        0xa7 => "BrowserForward",
        _ => return None,
    })
}

/// The system's own cursor for a shape, or for an edge in the order of `_NET_WM_MOVERESIZE`; 0 for none.
fn cursor_id(c: Cursor, edge: Option<Edge>) -> usize {
    if let Some(e) = edge {
        return [32642, 32645, 32643, 32644, 32642, 32645, 32643, 32644, 32512][e.min(8) as usize];
    }
    match c {
        Cursor::Auto | Cursor::Default | Cursor::Other => 32512, // IDC_ARROW
        Cursor::Pointer | Cursor::Grab | Cursor::Grabbing => 32649, // IDC_HAND
        Cursor::Text => 32513,                                   // IDC_IBEAM
        Cursor::Move => 32646,                                   // IDC_SIZEALL
        Cursor::NotAllowed => 32648,                             // IDC_NO
        Cursor::ColResize => 32644,                              // IDC_SIZEWE
        Cursor::RowResize => 32645,                              // IDC_SIZENS
        Cursor::Wait => 32514,                                   // IDC_WAIT
        Cursor::Crosshair => 32515,                              // IDC_CROSS
        Cursor::Help => 32651,                                   // IDC_HELP
        Cursor::None => 0,
    }
}

fn pressed(vk: u32) -> bool {
    // SAFETY: only asks what this thread has heard of the keyboard.
    unsafe { GetKeyState(vk as i32) < 0 }
}
fn mods_now() -> Mods {
    Mods { shift: pressed(VK_SHIFT), ctrl: pressed(VK_CONTROL), alt: pressed(VK_MENU), meta: pressed(VK_LWIN) || pressed(VK_RWIN) }
}

/// What both threads need: the one of the window, where Windows calls `wndproc`, and the browser's own.
struct Shared {
    tx: Sender<Ev>,
    /// The cursor over the window; 0 hides it.
    cursor: AtomicUsize,
    /// The window belongs to a browser that has not ended yet.
    lives: Mutex<bool>,
    ended: Condvar,
    /// `GRAVITON_SCALE`, which the system does not change.
    scale: Option<f32>,
}
/// What only the window's thread needs.
struct WndState {
    s: Arc<Shared>,
    minimized: Cell<bool>,
    inside: Cell<bool>,
    /// Buttons that are held, one bit for each.
    buttons: Cell<u32>,
    /// The first half of a character that comes in two.
    half: Cell<u16>,
    /// Where the window was before it filled the screen.
    before_full: Cell<Option<WindowPlacement>>,
    /// While a page has the mouse: where that would be without any edges, and where it was.
    lock: Cell<Option<((f32, f32), Point)>>,
    /// The last place, if a device tells places instead of movements.
    last: Cell<Option<(i32, i32)>>,
}
impl WndState {
    fn send(&self, e: WinEv) {
        let _ = self.s.tx.send(Ev::Win(e));
    }
}

pub struct WinWindow {
    hwnd: HWND,
    s: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
    px: Vec<u32>,
    bw: i32,
    bh: i32,
    shown: Option<(Cursor, Option<Edge>)>,
    locked: bool,
    /// It is not shown before there is something to see.
    seen: bool,
}
impl WinWindow {
    /// Has the window's thread do something.
    fn tell(&self, what: u32, w: usize) {
        // SAFETY: the window lives as long as this.
        unsafe { PostMessageW(self.hwnd, what, w, 0) };
    }
}
impl Drop for WinWindow {
    fn drop(&mut self) {
        *self.s.lives.lock().unwrap() = false;
        self.s.ended.notify_all();
        self.tell(DO_END, 0);
        let _ = self.thread.take().map(|t| t.join());
    }
}

/// What an icon next to the clock is told, as `NOTIFYICONDATAW`.
#[repr(C)]
struct TrayIcon {
    cbSize: u32,
    hWnd: HWND,
    uID: u32,
    uFlags: u32,
    uCallbackMessage: u32,
    hIcon: *mut c_void,
    szTip: [u16; 128],
    dwState: u32,
    dwStateMask: u32,
    szInfo: [u16; 256],
    uVersion: u32,
    szInfoTitle: [u16; 64],
    dwInfoFlags: u32,
    guidItem: [u32; 4],
    hBalloonIcon: *mut c_void,
}
#[repr(C)]
struct IconInfo {
    fIcon: i32,
    xHotspot: u32,
    yHotspot: u32,
    hbmMask: *mut c_void,
    hbmColor: *mut c_void,
}
impl TrayIcon {
    fn new(hwnd: HWND, no: u16) -> TrayIcon {
        TrayIcon {
            cbSize: size_of::<TrayIcon>() as u32, hWnd: hwnd, uID: no as u32, uFlags: 0, uCallbackMessage: TRAY, hIcon: NULL_HWND, szTip: [0; 128], dwState: 0, dwStateMask: 0,
            szInfo: [0; 256], uVersion: 4, szInfoTitle: [0; 64], dwInfoFlags: 0, guidItem: [0; 4], hBalloonIcon: NULL_HWND,
        }
    }
}
/// Puts a text where there is room for so much of it, with a zero at the end and no half characters.
fn fill<const N: usize>(to: &mut [u16; N], t: &str) {
    let mut n = 0;
    for c in t.chars() {
        if n + c.len_utf16() >= N {
            break;
        }
        n += c.encode_utf16(&mut to[n..]).len();
    }
}
/// An icon of a picture with `SIDE` rows of as many RGBA pixels; 0 if there is none. `DestroyIcon` has to follow.
fn icon_of(rgba: &[u8]) -> *mut c_void {
    let side = crate::page::wish::SIDE;
    if rgba.len() != side * side * 4 {
        return NULL_HWND;
    }
    let px: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    // Rows of whole words, one bit for each pixel.
    let mask = vec![0u8; side.div_ceil(16) * 2 * side];
    // SAFETY: both bitmaps have as many bytes as they need, and are given back once the icon has its own.
    unsafe {
        let (c, m) = (CreateBitmap(side as i32, side as i32, 1, 32, px.as_ptr().cast()), CreateBitmap(side as i32, side as i32, 1, 1, mask.as_ptr().cast()));
        let h = CreateIconIndirect(&IconInfo { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: m, hbmColor: c });
        DeleteObject(c);
        DeleteObject(m);
        h
    }
}

impl Window for WinWindow {
    fn notice(&mut self, c: &Card) -> bool {
        const ADD: u32 = 0;
        const CHANGE: u32 = 1;
        const VERSION: u32 = 4;
        let mut i = TrayIcon::new(self.hwnd, c.no);
        fill(&mut i.szTip, &format!("Graviton: {}", c.from));
        // SAFETY: the icon is a resource of this program, which the system keeps, and `i` is what the system expects.
        unsafe {
            i.hIcon = LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as *const u16, 1, 16, 16, 0x8000);
            // Message, icon and tip, which is there without the pointer staying on it.
            i.uFlags = 1 | 2 | 4 | 0x80;
            if Shell_NotifyIconW(ADD, &i) == 0 {
                return false;
            }
            Shell_NotifyIconW(VERSION, &i);
            fill(&mut i.szInfoTitle, if c.what.title.is_empty() { "Graviton" } else { &c.what.title });
            // Who shows it comes first, so that nothing pushes it out.
            fill(&mut i.szInfo, &format!("{}{}{}", c.from, if c.what.body.is_empty() { "" } else { "\n" }, c.what.body));
            i.uFlags = 0x10;
            i.hBalloonIcon = icon_of(&c.what.icon);
            // The page's own icon, in the large size, and without a sound.
            i.dwInfoFlags = if i.hBalloonIcon.is_null() { 0 } else { 4 | 0x20 } | if c.what.silent { 0x10 } else { 0 };
            let ok = Shell_NotifyIconW(CHANGE, &i) != 0;
            if !i.hBalloonIcon.is_null() {
                DestroyIcon(i.hBalloonIcon);
            }
            if !ok {
                self.hide_notice(c.no);
            }
            ok
        }
    }
    fn hide_notice(&mut self, no: u16) {
        const DELETE: u32 = 2;
        // SAFETY: as above.
        unsafe { Shell_NotifyIconW(DELETE, &TrayIcon::new(self.hwnd, no)) };
    }
    fn buffer(&mut self, w: i32, h: i32) -> &mut [u32] {
        let (w, h) = (w.max(1), h.max(1));
        if (self.bw, self.bh) != (w, h) {
            self.px = vec![0; w as usize * h as usize];
            (self.bw, self.bh) = (w, h);
        }
        &mut self.px
    }
    fn present(&mut self, parts: &[IRect]) {
        let mut parts = clip_parts(parts, self.bw, self.bh);
        if parts.is_empty() {
            return;
        }
        // Rows from top to bottom, with the bytes of a pixel as they are in `px`.
        let how = BitmapInfoHeader { biSize: size_of::<BitmapInfoHeader>() as u32, biWidth: self.bw, biHeight: -self.bh, biPlanes: 1, biBitCount: 32, ..Default::default() };
        // SAFETY: `px` has all rows that `how` describes, and the parts are within them.
        unsafe {
            if !self.seen {
                self.seen = true;
                const SW_SHOWDEFAULT: i32 = 10;
                ShowWindow(self.hwnd, SW_SHOWDEFAULT);
                SetForegroundWindow(self.hwnd);
                parts = vec![IRect { x0: 0, y0: 0, x1: self.bw, y1: self.bh }];
            }
            let dc = GetDC(self.hwnd);
            for r in parts {
                // The rows are counted from the first one of the part, so only those are looked at.
                let how = BitmapInfoHeader { biHeight: -r.h(), ..how };
                StretchDIBits(dc, r.x0, r.y0, r.w(), r.h(), r.x0, 0, r.w(), r.h(), self.px[r.y0 as usize * self.bw as usize..].as_ptr().cast(), &how, 0, SRCCOPY);
            }
            GdiFlush();
            ReleaseDC(self.hwnd, dc);
        }
    }
    fn handle(&self) -> usize {
        self.hwnd as usize
    }
    fn title(&mut self, t: &str) {
        // SAFETY: the text ends with a zero.
        unsafe { SetWindowTextW(self.hwnd, wide(t).as_ptr()) };
    }
    fn cursor(&mut self, c: Cursor, edge: Option<Edge>) {
        let to = if self.locked { (Cursor::None, None) } else { (c, edge) };
        if self.shown != Some(to) {
            self.shown = Some(to);
            // SAFETY: cursors of the system, which are never freed.
            let h = match cursor_id(to.0, to.1) {
                0 => 0,
                id => unsafe { LoadCursorW(std::ptr::null_mut(), id as *const u16) as usize },
            };
            self.s.cursor.store(h, Ordering::Relaxed);
            self.tell(DO_CURSOR, 0);
        }
    }
    fn minimize(&mut self) {
        // SAFETY: only a call, like the next ones.
        unsafe { ShowWindowAsync(self.hwnd, SW_MINIMIZE) };
    }
    fn toggle_max(&mut self) {
        unsafe { ShowWindowAsync(self.hwnd, if IsZoomed(self.hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE }) };
    }
    fn fullscreen(&mut self, on: bool) {
        self.tell(DO_FULL, on as usize);
    }
    fn mouse_lock(&mut self, on: bool) {
        if on != self.locked {
            self.locked = on;
            self.tell(DO_LOCK, on as usize);
        }
        self.shown = None;
        self.cursor(Cursor::Default, None);
    }
    fn raise(&mut self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindowAsync(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
        }
    }
    fn grab(&mut self, e: Edge) {
        // HTTOPLEFT and so on; HTCAPTION moves the window.
        self.tell(DO_GRAB, [13, 12, 14, 11, 17, 15, 16, 10, 2][e.min(8) as usize]);
    }
    fn copy(&mut self, text: &str) {
        let u = wide(text);
        // SAFETY: the memory is as long as the text, and belongs to the clipboard once that has taken it.
        unsafe {
            if !open_clipboard(self.hwnd) {
                return;
            }
            EmptyClipboard();
            let mem = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2);
            let to = if mem.is_null() { mem } else { GlobalLock(mem) };
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(u.as_ptr(), to.cast(), u.len());
                GlobalUnlock(mem);
            }
            if to.is_null() || SetClipboardData(CF_UNICODETEXT, mem).is_null() {
                GlobalFree(mem);
            }
            CloseClipboard();
        }
    }
    fn paste(&mut self) {
        match read_clipboard(self.hwnd) {
            Some(Copied::Is(e)) => _ = self.s.tx.send(Ev::Win(e)),
            Some(Copied::Picture(b)) => {
                // That takes a moment for a whole screen.
                let tx = self.s.tx.clone();
                let _ = std::thread::Builder::new().name("clipboard".into()).spawn(move || tx.send(Ev::Win(WinEv::Clip { text: String::new(), uris: vec![], png: Some(encode_png(&b)) })));
            }
            None => {}
        }
    }
}

// ---------------------------------------------------------------- clipboard

/// Another program may have it for a moment.
unsafe fn open_clipboard(hwnd: HWND) -> bool {
    (0..20).any(|i| {
        std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 5 }));
        OpenClipboard(hwnd) != 0
    })
}

/// The addresses of dropped or copied files.
unsafe fn files_of(h: HDROP) -> Vec<String> {
    (0..DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0))
        .filter_map(|i| {
            let mut b = vec![0u16; DragQueryFileW(h, i, std::ptr::null_mut(), 0) as usize + 1];
            let n = DragQueryFileW(h, i, b.as_mut_ptr(), b.len() as u32) as usize;
            (n > 0).then(|| crate::net::url::of_windows_file(&String::from_utf16_lossy(&b[..n])))
        })
        .collect()
}

/// What was copied.
enum Copied {
    Is(WinEv),
    /// Only the pixels of a picture, as the key for a picture of the screen copies them.
    Picture(Bitmap),
}
/// The pixels of a picture in the clipboard. Windows makes them from whatever way of writing them another program has
/// chosen, and does not say which of them can be seen through: here, none.
unsafe fn pixels_of(h: *mut c_void) -> Option<Bitmap> {
    let mut how = BitmapInfoHeader { biSize: size_of::<BitmapInfoHeader>() as u32, ..Default::default() };
    let dc = Some(GetDC(NULL_HWND)).filter(|d| !d.is_null())?;
    // Without a place for the pixels, it only fills in the size. Room for colours that would be behind the header:
    let mut info = [how; 32];
    let ok = GetDIBits(dc, h, 0, 0, std::ptr::null_mut(), info.as_mut_ptr(), 0) != 0;
    (how.biWidth, how.biHeight) = (info[0].biWidth, info[0].biHeight.saturating_abs());
    let (w, rows) = (how.biWidth, how.biHeight);
    let b = (ok && w > 0 && rows > 0 && w < 32768 && rows < 32768 && w as u64 * (rows as u64) < 64_000_000).then(|| {
        let mut px = vec![0u32; w as usize * rows as usize];
        (how.biHeight, how.biPlanes, how.biBitCount) = (-rows, 1, 32);
        info[0] = how;
        let n = GetDIBits(dc, h, 0, rows as u32, px.as_mut_ptr().cast(), info.as_mut_ptr(), 0);
        px.iter_mut().for_each(|p| *p |= 0xff00_0000);
        (n == rows).then(|| Bitmap { w, h: rows, px: px.into(), solid: true })
    });
    ReleaseDC(NULL_HWND, dc);
    b.flatten()
}

fn read_clipboard(hwnd: HWND) -> Option<Copied> {
    // SAFETY: what the clipboard gives is only used until it is closed, and not beyond its size.
    unsafe {
        if !open_clipboard(hwnd) {
            return None;
        }
        let bytes = |format: u32| -> Option<Vec<u8>> {
            let h = Some(GetClipboardData(format)).filter(|h| !h.is_null())?;
            let p = Some(GlobalLock(h)).filter(|p| !p.is_null())?;
            let v = std::slice::from_raw_parts(p as *const u8, GlobalSize(h).min(64 << 20)).to_vec();
            GlobalUnlock(h);
            Some(v)
        };
        let text = bytes(CF_UNICODETEXT).unwrap_or_default();
        let text: Vec<u16> = text.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        let text = String::from_utf16_lossy(&text);
        let uris = Some(GetClipboardData(CF_HDROP)).filter(|h| !h.is_null()).map(|h| files_of(h)).unwrap_or_default();
        let png = bytes(RegisterClipboardFormatW(wide("PNG").as_ptr())).filter(|b| b.starts_with(b"\x89PNG"));
        // Spreadsheets have a picture of the copied text with it, which nobody means who pastes that.
        let only = text.is_empty() && uris.is_empty() && png.is_none();
        let picture = Some(GetClipboardData(if only { CF_BITMAP } else { 0 })).filter(|h| !h.is_null()).and_then(|h| pixels_of(h));
        CloseClipboard();
        if let Some(b) = picture {
            Some(Copied::Picture(b))
        } else if !uris.is_empty() || png.is_some() {
            Some(Copied::Is(WinEv::Clip { text, uris, png }))
        } else {
            (!text.is_empty()).then_some(Copied::Is(WinEv::Paste(text)))
        }
    }
}

// ---------------------------------------------------------------- keyboard

/// What a key writes. Windows has already put it in line behind the message for the key, with accents and
/// AltGr taken into account. `None` for an accent that waits for its letter.
unsafe fn typed(hwnd: HWND) -> Option<Vec<u16>> {
    let (mut m, mut text, mut dead) = (Msg::default(), vec![], false);
    for (from, to) in [(WM_CHAR, WM_CHAR + 1), (WM_SYSCHAR, WM_SYSCHAR + 1)] {
        while PeekMessageW(&mut m, hwnd, from, to, PM_REMOVE) != 0 {
            if m.message == from { text.push(m.wParam as u16) } else { dead = true }
        }
    }
    (!dead || !text.is_empty()).then_some(text)
}

/// One event for each character, since each writes just that.
fn written(text: &[u16], code: &str, mods: Mods, repeat: bool) -> Vec<Key> {
    char::decode_utf16(text.iter().copied()).filter_map(|c| c.ok()).filter(|c| !c.is_control()).map(|c| Key { down: true, key: c.into(), code: code.into(), mods, repeat }).collect()
}

fn key_events(hwnd: HWND, vk: u32, lparam: isize, down: bool) -> Vec<Key> {
    let (mut scan, mut extended, repeat) = (lparam as u32 >> 16 & 0xff, lparam & 1 << 24 != 0, down && lparam & 1 << 30 != 0);
    if scan == 0 {
        // From a program that only told which key it means.
        const VK_TO_VSC_EX: u32 = 4;
        // SAFETY: only asks the keyboard layout.
        let s = unsafe { MapVirtualKeyW(vk, VK_TO_VSC_EX) };
        (scan, extended) = (s & 0xff, s >> 8 == 0xe0);
    }
    let code = code_of(scan, extended);
    let mut mods = mods_now();
    // SAFETY: takes messages of this thread's own window.
    let text = if down { unsafe { typed(hwnd) } } else { Some(vec![]) };
    let one = |key: &str, mods: Mods| vec![Key { down, key: key.into(), code: code.into(), mods, repeat }];
    match vk {
        // An input method has it, or it is not a key at all but a character.
        0xe5 => return vec![],
        0xe7 => return written(&text.unwrap_or_default(), "", Mods::default(), repeat),
        _ => {}
    }
    if let Some(n) = named_vk(vk) {
        match n {
            "Shift" => mods.shift = down,
            "Control" => mods.ctrl = down,
            "Alt" => mods.alt = down,
            "Meta" => mods.meta = down,
            _ => {}
        }
        return one(n, mods);
    }
    let Some(text) = text else { return one("Dead", mods) };
    // The letter on the key. Shortcuts want it instead of the control character.
    // SAFETY: as above.
    let base = char::from_u32(unsafe { MapVirtualKeyW(vk, 2) } & 0xffff).filter(|c| !c.is_control());
    // AltGr is Ctrl and Alt for Windows.
    if mods.ctrl && mods.alt && text.iter().any(|c| *c >= 32) {
        (mods.ctrl, mods.alt) = (false, false);
    }
    if down && !mods.ctrl {
        let v = written(&text, code, mods, repeat);
        if !v.is_empty() {
            return v;
        }
    }
    base.map_or(vec![], |c| one(&if mods.shift { c.to_uppercase().to_string() } else { c.to_lowercase().to_string() }, mods))
}

// ---------------------------------------------------------------- the window's thread

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    if msg == WM_CREATE {
        // `CREATESTRUCTW` begins with what `CreateWindowExW` was given for this.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, *(lparam as *const isize));
        return 0;
    }
    // SAFETY: the thread that made the window keeps this until the window is gone.
    let s = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WndState).as_ref();
    s.and_then(|s| message(s, hwnd, msg, wparam, lparam)).unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
}

/// `None` leaves it to the system.
unsafe fn message(s: &WndState, hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> Option<isize> {
    let (lo, hi) = (|v: isize| v as i16 as f32, |v: isize| (v >> 16) as i16 as f32);
    // Where the mouse is; without edges if a page has it.
    let at = |s: &WndState| s.lock.get().map_or((lo(lparam), hi(lparam)), |l| l.0);
    let mouse = |kind, (x, y): (f32, f32), button| s.send(WinEv::Mouse { kind, x, y, button, mods: mods_now() });
    match msg {
        // The interface draws its own title bar and edges: all of the window is for it.
        WM_NCCALCSIZE if wparam != 0 => {
            // A maximised window goes over the edges of the screen by the width of its border.
            let r = &mut *(lparam as *mut RectW);
            if IsZoomed(hwnd) != 0 && GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_THICKFRAME as isize != 0 {
                *r = monitor_info(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST)).rcWork;
                // A taskbar that hides itself comes back when the mouse touches the edge, so that must not be covered.
                if SHAppBarMessage(4, &mut AppBar { size: size_of::<AppBar>() as u32, ..Default::default() }) & 1 != 0 {
                    r.bottom -= 2;
                }
            }
        }
        WM_NCHITTEST => return Some(HTCLIENT),
        WM_NCACTIVATE => return Some(DefWindowProcW(hwnd, msg, wparam, -1)),
        WM_ERASEBKGND => return Some(1),
        WM_PAINT => {
            let mut ps = PaintStruct::default();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            s.send(WinEv::Expose);
        }
        WM_DISPLAYCHANGE => s.send(WinEv::Expose),
        WM_SIZE => {
            const SIZE_MINIMIZED: usize = 1;
            let min = wparam == SIZE_MINIMIZED;
            if !min {
                s.send(WinEv::Size((lparam & 0xffff) as i32, (lparam >> 16 & 0xffff) as i32));
                s.send(WinEv::Maximized(IsZoomed(hwnd) != 0));
            }
            if s.minimized.replace(min) != min {
                s.send(WinEv::Hidden(min));
            }
        }
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut MinMaxInfo);
            let m = monitor(hwnd);
            let (w, h) = (m.rcWork.right - m.rcWork.left, m.rcWork.bottom - m.rcWork.top);
            let k = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
            info.ptMinTrackSize = Point { x: ((640. * k) as i32).min(w), y: ((420. * k) as i32).min(h) };
            return Some(0);
        }
        WM_DPICHANGED => {
            if s.s.scale.is_none() {
                s.send(WinEv::Scale((wparam & 0xffff) as f32 / 96.));
            }
            let r = *(lparam as *const RectW);
            SetWindowPos(hwnd, NULL_HWND, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        WM_CLOSE => s.send(WinEv::Close),
        // The computer is about to be switched off, and waits only as long as this takes.
        WM_ENDSESSION if wparam != 0 => {
            s.send(WinEv::Close);
            let lives = s.s.lives.lock().unwrap();
            drop(s.s.ended.wait_timeout_while(lives, Duration::from_secs(4), |l| *l));
        }
        WM_SETFOCUS => s.send(WinEv::Focus(true)),
        WM_KILLFOCUS => {
            lock_mouse(s, hwnd, false);
            s.buttons.set(0);
            ReleaseCapture();
            s.send(WinEv::Focus(false));
        }
        WM_SETCURSOR => {
            SetCursor(s.s.cursor.load(Ordering::Relaxed) as HCURSOR);
            return Some(1);
        }
        WM_INPUT => {
            if let (Some((at, was)), Some((dx, dy))) = (s.lock.get(), moved(s, lparam)) {
                let to = (at.0 + dx, at.1 + dy);
                s.lock.set(Some((to, was)));
                mouse(MouseKind::Move, to, 0);
            }
            // The system frees it.
            return None;
        }
        WM_MOUSEMOVE => {
            if !s.inside.replace(true) {
                TrackMouseEvent(&mut TrackMouseEvent { cbSize: size_of::<TrackMouseEvent>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 });
            }
            if s.lock.get().is_none() {
                mouse(MouseKind::Move, at(s), 0);
            }
        }
        WM_MOUSELEAVE => {
            s.inside.set(false);
            if s.lock.get().is_none() {
                mouse(MouseKind::Leave, (-1., -1.), 0);
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let (button, down) = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONUP => (0, msg == WM_LBUTTONDOWN),
                WM_MBUTTONDOWN | WM_MBUTTONUP => (1, msg == WM_MBUTTONDOWN),
                WM_RBUTTONDOWN | WM_RBUTTONUP => (2, msg == WM_RBUTTONDOWN),
                _ => (if wparam >> 16 & 0xffff == 1 { 3 } else { 4 }, msg == WM_XBUTTONDOWN),
            };
            let held = if down { s.buttons.get() | 1 << button } else { s.buttons.get() & !(1 << button) };
            s.buttons.set(held);
            // Until the last button is up, the mouse also belongs to the window outside of it.
            if down {
                SetCapture(hwnd);
            } else if held == 0 {
                ReleaseCapture();
            }
            mouse(if down { MouseKind::Down } else { MouseKind::Up }, at(s), button);
        }
        WM_CAPTURECHANGED => s.buttons.set(0),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let by = hi(wparam as isize) / 120. * 100.;
            let mut p = Point { x: lo(lparam) as i32, y: hi(lparam) as i32 };
            ScreenToClient(hwnd, &mut p);
            let (dx, dy) = if msg == WM_MOUSEWHEEL { (0., -by) } else { (by, 0.) };
            s.send(WinEv::Wheel { x: p.x as f32, y: p.y as f32, dx, dy, mods: mods_now() });
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
            key_events(hwnd, wparam as u32, lparam, matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN)).into_iter().for_each(|k| s.send(WinEv::Key(k)));
            // Alt and F4 close the window. Nothing else must reach a menu that does not exist.
            if msg == WM_SYSKEYDOWN && wparam as u32 == VK_F4 {
                return None;
            }
        }
        // From input methods, the emoji window and programs that write into others.
        WM_CHAR | WM_IME_CHAR => {
            let c = wparam as u16;
            if (0xd800..0xdc00).contains(&c) {
                s.half.set(c);
            } else {
                let text = [s.half.take(), c];
                for k in written(if text[0] == 0 { &text[1..] } else { &text }, "", Mods::default(), false) {
                    s.send(WinEv::Key(k.clone()));
                    s.send(WinEv::Key(Key { down: false, ..k }));
                }
            }
        }
        WM_SYSCHAR => {}
        WM_DROPFILES => {
            let (drop, mut p) = (wparam as HDROP, Point::default());
            let uris = files_of(drop);
            DragQueryPoint(drop, &mut p);
            DragFinish(drop);
            if !uris.is_empty() {
                s.send(WinEv::Drag(Guest::Over { x: p.x as f32, y: p.y as f32, names: names(&uris) }));
                s.send(WinEv::Drag(Guest::Drop { uris }));
            }
        }
        // Another start of the program, see `hand_over`.
        WM_COPYDATA => {
            let d = &*(lparam as *const CopyData);
            if d.what != OPEN || d.len > 1 << 20 || d.at.is_null() {
                return Some(0);
            }
            let l = String::from_utf8_lossy(std::slice::from_raw_parts(d.at, d.len as usize)).into_owned();
            let _ = s.s.tx.send(Ev::Open(l.lines().filter(|l| !l.is_empty()).map(str::to_string).collect()));
            return Some(1);
        }
        DO_CURSOR => {
            if s.inside.get() || s.lock.get().is_some() {
                SetCursor(s.s.cursor.load(Ordering::Relaxed) as HCURSOR);
            }
        }
        DO_GRAB => {
            // The system moves or resizes the window until the button is up, and calls this meanwhile.
            ReleaseCapture();
            let mut p = Point::default();
            GetCursorPos(&mut p);
            SendMessageW(hwnd, WM_NCLBUTTONDOWN, wparam, (p.y as isize & 0xffff) << 16 | p.x as isize & 0xffff);
            // It has not told that the button went up.
            mouse(MouseKind::Up, (-1., -1.), 0);
        }
        DO_LOCK => lock_mouse(s, hwnd, wparam != 0),
        DO_FULL => {
            fill_screen(s, hwnd, wparam != 0);
            s.send(WinEv::Fullscreen(wparam != 0));
        }
        TRAY => {
            // The messages of version 4: what it is, and the number of the icon.
            let deed = match lparam as u32 & 0xffff {
                0x402 => Deed::Shown,
                0x405 => Deed::Clicked,
                // Its time is over, or the user has put it away.
                0x404 => Deed::Closed,
                _ => return Some(0),
            };
            s.send(WinEv::Notice((lparam >> 16) as u16, deed));
        }
        DO_END => {
            lock_mouse(s, hwnd, false);
            DestroyWindow(hwnd);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return None,
    }
    Some(0)
}

unsafe fn fill_screen(s: &WndState, hwnd: HWND, on: bool) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    // With these, it would be cut to the size of a maximised window.
    const FRAME: isize = (WS_CAPTION | WS_THICKFRAME) as isize;
    match (on, s.before_full.take()) {
        (true, None) => {
            let mut p = WindowPlacement { length: size_of::<WindowPlacement>() as u32, ..Default::default() };
            GetWindowPlacement(hwnd, &mut p);
            s.before_full.set(Some(p));
            SetWindowLongPtrW(hwnd, GWL_STYLE, style & !FRAME);
            let r = monitor(hwnd).rcMonitor;
            SetWindowPos(hwnd, NULL_HWND, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
        }
        (false, Some(p)) => {
            SetWindowLongPtrW(hwnd, GWL_STYLE, style | FRAME);
            // It still counts as maximised if it was, and only comes back to that from something else.
            if p.showCmd == SW_MAXIMIZE as u32 {
                SetWindowPlacement(hwnd, &WindowPlacement { showCmd: SW_SHOWNORMAL, ..p });
            }
            SetWindowPlacement(hwnd, &p);
            SetWindowPos(hwnd, NULL_HWND, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE);
        }
        (_, p) => s.before_full.set(p),
    }
}

/// For Pointer Lock: the cursor stays in the window, and only movements of the device count.
unsafe fn lock_mouse(s: &WndState, hwnd: HWND, on: bool) {
    let device = |flags: u32, to: HWND| RegisterRawInputDevices(&RawDevice { page: 1, usage: 2, flags, to }, 1, size_of::<RawDevice>() as u32);
    match (on, s.lock.get()) {
        (true, None) => {
            // Only for the window that the user is in. The cursor is held for the whole desktop, and what lets it go
            // again, losing the focus, never comes to a window that has none.
            if GetForegroundWindow() != hwnd {
                return;
            }
            let (mut p, mut r) = (Point::default(), RectW::default());
            GetCursorPos(&mut p);
            GetWindowRect(hwnd, &mut r);
            let mut inside = p;
            ScreenToClient(hwnd, &mut inside);
            s.last.set(None);
            s.lock.set(Some(((inside.x as f32, inside.y as f32), p)));
            // In the middle, and nowhere else, it cannot touch anything of the system.
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            ClipCursor(&RectW { left: x, top: y, right: x + 1, bottom: y + 1 });
            device(0, hwnd);
        }
        (false, Some((_, p))) => {
            const RIDEV_REMOVE: u32 = 1;
            s.lock.set(None);
            device(RIDEV_REMOVE, NULL_HWND);
            ClipCursor(std::ptr::null());
            SetCursorPos(p.x, p.y);
        }
        _ => {}
    }
}

/// How far a mouse has moved, from what is behind `WM_INPUT`.
unsafe fn moved(s: &WndState, input: isize) -> Option<(f32, f32)> {
    const RID_INPUT: u32 = 0x1000_0003;
    let (mut r, mut size) = (RawInput::default(), size_of::<RawInput>() as u32);
    if GetRawInputData(input as *mut c_void, RID_INPUT, (&mut r as *mut RawInput).cast(), &mut size, 24) == u32::MAX || r.kind != 0 {
        return None;
    }
    // Remote desktops, tablets and virtual machines tell where it is, in 65536ths of the screen.
    let (dx, dy) = if r.flags & 1 != 0 {
        let of = |n: i32, metric: i32| (n as i64 * GetSystemMetrics(metric + if r.flags & 2 != 0 { 78 } else { 0 }) as i64 / 65536) as i32;
        let to = (of(r.x, 0), of(r.y, 1));
        let last = s.last.replace(Some(to)).unwrap_or(to);
        (to.0 - last.0, to.1 - last.1)
    } else {
        (r.x, r.y)
    };
    ((dx, dy) != (0, 0)).then_some((dx as f32, dy as f32))
}

fn monitor(hwnd: HWND) -> MonitorInfo {
    // SAFETY: only a call.
    monitor_info(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}
fn monitor_info(at: HMONITOR) -> MonitorInfo {
    let mut m = MonitorInfo { cbSize: size_of::<MonitorInfo>() as u32, ..Default::default() };
    // SAFETY: the structure has the size that it says.
    unsafe { GetMonitorInfoW(at, &mut m) };
    m
}

/// Makes the window and takes care of it until it ends. The rest hears of it once it is there.
fn window(s: Arc<Shared>, profile: usize, done: Sender<Result<Made, String>>) {
    let class = wide(CLASS);
    let state = WndState { s, minimized: false.into(), inside: false.into(), buttons: 0.into(), half: 0.into(), before_full: None.into(), lock: None.into(), last: None.into() };
    // SAFETY: plain Windows calls. `state` outlives the window, which is gone when the loop ends.
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let icon = |wide: i32| LoadImageW(inst, 1 as *const u16, 1, GetSystemMetrics(wide), GetSystemMetrics(wide + 1), 0x8000);
        RegisterClassExW(&WndClassExW {
            cbSize: size_of::<WndClassExW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: icon(11),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: icon(49),
        });
        const WHERE_IT_LIKES: i32 = i32::MIN;
        let style = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        let hwnd = CreateWindowExW(0, class.as_ptr(), wide("Graviton").as_ptr(), style, WHERE_IT_LIKES, 0, 800, 600, NULL_HWND, std::ptr::null_mut(), inst, &state as *const WndState as *mut c_void);
        if hwnd.is_null() {
            let _ = done.send(Err(format!("cannot open a window: {}", std::io::Error::last_os_error())));
            return;
        }
        let scale = state.s.scale.unwrap_or(GetDpiForWindow(hwnd).max(48) as f32 / 96.);
        let m = monitor(hwnd);
        let (ww, wh) = (m.rcWork.right - m.rcWork.left, m.rcWork.bottom - m.rcWork.top);
        let (w, h) = (((1400. * scale) as i32).min(ww * 19 / 20), ((880. * scale) as i32).min(wh * 19 / 20));
        SetWindowPos(hwnd, NULL_HWND, m.rcWork.left + (ww - w) / 2, m.rcWork.top + (wh - h) / 2, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        // The shadow around it.
        DwmExtendFrameIntoClientArea(hwnd, &[0, 0, 0, 1]);
        DragAcceptFiles(hwnd, 1);
        SetPropW(hwnd, wide(CLASS).as_ptr(), profile as *mut c_void);
        let mut r = RectW::default();
        GetClientRect(hwnd, &mut r);
        let screen = (m.rcMonitor.right - m.rcMonitor.left, m.rcMonitor.bottom - m.rcMonitor.top);
        let _ = done.send(Ok(Made { hwnd: hwnd as usize, size: (r.right, r.bottom), scale, screen }));
        let mut m = Msg::default();
        while GetMessageW(&mut m, NULL_HWND, 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
struct Made {
    hwnd: usize,
    size: (i32, i32),
    scale: f32,
    screen: (i32, i32),
}

/// Opens a window and returns it with its size, the scale of the desktop and the size of the screen, like
/// `x11::open`. `dir` is the profile, by which another start finds it.
pub fn open(dir: &Path, tx: Sender<Ev>) -> Result<(WinWindow, (i32, i32), f32, (i32, i32)), String> {
    // SAFETY: only calls; the second one is for old versions of Windows 10.
    unsafe {
        if SetProcessDpiAwarenessContext(-4isize as *mut c_void) == 0 {
            SetProcessDpiAwarenessContext(-3isize as *mut c_void);
        }
    }
    let scale = std::env::var("GRAVITON_SCALE").ok().and_then(|v| v.parse::<f32>().ok()).map(|k| k.clamp(0.5, 4.));
    let s = Arc::new(Shared { tx, cursor: AtomicUsize::new(0), lives: Mutex::new(true), ended: Condvar::new(), scale });
    let ((done, made), its, no) = (channel(), s.clone(), number(dir));
    let thread = std::thread::Builder::new().name("window".into()).spawn(move || window(its, no, done)).map_err(|e| e.to_string())?;
    let m = made.recv().unwrap_or_else(|_| Err("cannot open a window".into()))?;
    let mut w = WinWindow { hwnd: m.hwnd as HWND, s, thread: Some(thread), px: vec![], bw: 0, bh: 0, shown: None, locked: false, seen: false };
    w.cursor(Cursor::Default, None);
    Ok((w, m.size, m.scale, m.screen))
}

// ---------------------------------------------------------------- one browser for each profile

/// The name of the kind of window, and of what is noted on one: the number of its profile.
const CLASS: &str = "GravitonWindow";
/// Marks the addresses that another start has for the running browser.
const OPEN: usize = 0x4772_6176;

fn number(dir: &Path) -> usize {
    let p = dir.canonicalize().unwrap_or(dir.into());
    super::filters::hash(p.to_string_lossy().as_bytes()) as usize | 1
}

/// Gives the addresses to the browser that has this profile and comes to the front with them.
pub fn hand_over(dir: &Path, urls: &[String]) -> bool {
    let (class, no, text) = (wide(CLASS), number(dir), urls.join("\n"));
    let mut hwnd = NULL_HWND;
    // SAFETY: plain calls; `text` is there until the other program has read it.
    unsafe {
        loop {
            hwnd = FindWindowExW(NULL_HWND, hwnd, class.as_ptr(), std::ptr::null());
            if hwnd.is_null() {
                return false;
            }
            if GetPropW(hwnd, class.as_ptr()) as usize == no {
                break;
            }
        }
        let (mut pid, mut taken) = (0, 0);
        GetWindowThreadProcessId(hwnd, &mut pid);
        // The user has started this one, so only this one may put a window in front of the others.
        AllowSetForegroundWindow(pid);
        let d = CopyData { what: OPEN, len: text.len() as u32, at: text.as_ptr() };
        SendMessageTimeoutW(hwnd, WM_COPYDATA, 0, &d as *const CopyData as isize, 2, 5000, &mut taken);
        taken == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_roundtrip() {
        for s in ["", "Graviton", "Привет 世界 🦀"] {
            let w = wide(s);
            assert_eq!(w.last(), Some(&0));
            assert_eq!(String::from_utf16(&w[..w.len() - 1]).unwrap(), s);
        }
    }

    #[test]
    fn clipped_parts() {
        let r = clip_parts(&[IRect { x0: -5, y0: 10, x1: 50, y1: 20 }, IRect { x0: 30, y0: 30, x1: 20, y1: 40 }], 40, 25);
        assert_eq!(r, vec![IRect { x0: 0, y0: 10, x1: 40, y1: 20 }]);
    }

    #[test]
    fn keys_and_cursors() {
        assert_eq!([named_vk(VK_RETURN), named_vk(0x7a), named_vk(0x41), named_vk(0x60)], [Some("Enter"), Some("F11"), None, None]);
        // The key right of P writes å on a Swedish keyboard, but is still that key.
        assert_eq!([code_of(0x14, false), code_of(0x1a, false), code_of(0x27, false), code_of(0x56, false), code_of(0x58, false)], ["KeyT", "BracketLeft", "Semicolon", "IntlBackslash", "F12"]);
        assert_eq!([code_of(0x1c, true), code_of(0x1c, false), code_of(0x47, false), code_of(0x47, true), code_of(0xff, false)], ["NumpadEnter", "Enter", "Numpad7", "Home", ""]);
        assert_eq!([cursor_id(Cursor::Pointer, None), cursor_id(Cursor::Default, Some(0)), cursor_id(Cursor::Default, Some(3)), cursor_id(Cursor::None, None)], [32649, 32642, 32644, 0]);
        let keys = |t: &str| written(&t.encode_utf16().collect::<Vec<_>>(), "KeyE", Mods::default(), false).into_iter().map(|k| k.key).collect::<Vec<_>>();
        assert_eq!((keys("é"), keys("\u{8}"), keys("´x"), keys("\u{1f980}")), (vec!["é".to_string()], vec![], vec!["´".to_string(), "x".into()], vec!["\u{1f980}".to_string()]));
    }

    /// The pixels of a copied picture: from top to bottom, and none that can be seen through.
    #[test]
    fn a_copied_picture() {
        let px = [0x0011_2233u32, 0xff44_5566, 0x8000_00ff, 0, 0x00ff_ffff, 0x0000_ff00];
        // SAFETY: the bitmap has as many pixels as it says, and is given back once.
        unsafe {
            let h = CreateBitmap(3, 2, 1, 32, px.as_ptr().cast());
            let b = pixels_of(h).unwrap();
            assert!(DeleteObject(h) != 0);
            assert_eq!((b.w, b.h, b.px.to_vec()), (3, 2, px.iter().map(|p| p | 0xff00_0000).collect()));
            assert!(pixels_of(NULL_HWND).is_none());
        }
        assert_eq!(crate::gfx::image::decode_png(&encode_png(&Bitmap { w: 3, h: 2, px: px.map(|p| p | 0xff00_0000).to_vec().into(), solid: true })).unwrap().px[1], 0xff44_5566);
    }

    /// What there is of a picture of the screen in the clipboard, and of a table. This test starts itself in a place with a
    /// clipboard of its own, as nobody wants to lose what they have copied.
    #[test]
    fn a_picture_in_the_clipboard() {
        const ME: &str = "GRAVITON_TEST_CLIPBOARD";
        #[link(name = "user32")]
        extern "system" {
            fn CreateWindowStationW(name: *const u16, flags: u32, access: u32, who: *mut c_void) -> *mut c_void;
            fn SetProcessWindowStation(h: *mut c_void) -> i32;
            fn CreateDesktopW(name: *const u16, device: *const u16, mode: *mut c_void, flags: u32, access: u32, who: *mut c_void) -> *mut c_void;
            fn SetThreadDesktop(h: *mut c_void) -> i32;
        }
        if std::env::var_os(ME).is_none() {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            let o = c.args(["--exact", "shell::win32::tests::a_picture_in_the_clipboard", "--nocapture"]).env(ME, "1").stdin(std::process::Stdio::null()).output().unwrap();
            return assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        }
        // SAFETY: the memory is as long as what is put there, and belongs to the clipboard then.
        unsafe {
            let there = CreateWindowStationW(std::ptr::null(), 0, 0x37f, std::ptr::null_mut());
            if there.is_null() || SetProcessWindowStation(there) == 0 {
                return println!("no place of its own for a clipboard");
            }
            let d = CreateDesktopW(wide("test").as_ptr(), std::ptr::null(), std::ptr::null_mut(), 0, 0x1000_0000, std::ptr::null_mut());
            assert!(!d.is_null() && SetThreadDesktop(d) != 0);
            let hwnd = CreateWindowExW(0, wide("Static").as_ptr(), std::ptr::null(), 0, 0, 0, 1, 1, NULL_HWND, NULL_HWND, NULL_HWND, std::ptr::null_mut());
            let set = |format: u32, b: &[u8]| {
                let mem = GlobalAlloc(GMEM_MOVEABLE, b.len());
                std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(mem).cast(), b.len());
                GlobalUnlock(mem);
                assert!(!SetClipboardData(format, mem).is_null());
            };
            // `CF_DIB`: 2 x 2 pixels from bottom to top, with nothing in the fourth byte.
            let mut dib: Vec<u8> = [40u32, 2, 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|n| n.to_le_bytes()).collect();
            dib.extend([0x0000_00ffu32, 0x0000_ff00, 0x00ff_0000, 0x0012_3456].iter().flat_map(|n| n.to_le_bytes()));
            assert!(open_clipboard(hwnd));
            EmptyClipboard();
            set(8, &dib);
            CloseClipboard();
            let Some(Copied::Picture(b)) = read_clipboard(hwnd) else { panic!("no picture") };
            assert_eq!((b.w, b.h, b.px.to_vec()), (2, 2, vec![0xffff_0000, 0xff12_3456, 0xff00_00ff, 0xff00_ff00]));
            assert!(open_clipboard(hwnd));
            EmptyClipboard();
            set(8, &dib);
            set(CF_UNICODETEXT, &wide("å 1").iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>());
            CloseClipboard();
            assert!(matches!(read_clipboard(hwnd), Some(Copied::Is(WinEv::Paste(t))) if t == "å 1"));
            println!("it works");
        }
    }

    /// A real window: it is there with its size, another start finds it by its profile and nothing else, it
    /// fills the screen and comes back, and it ends together with its thread.
    #[test]
    fn a_window() {
        let dir = std::env::temp_dir().join(format!("graviton-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = channel();
        let (mut w, size, scale, screen) = open(&dir, tx).unwrap();
        assert!(size.0 >= 640 && size.1 >= 420 && scale >= 0.5 && size.0 <= screen.0 && size.1 <= screen.1, "{size:?} {scale} {screen:?}");
        let wait = |want: &dyn Fn(&Ev) -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let e = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())).expect("no such event");
                if want(&e) {
                    return e;
                }
            }
        };
        assert!(hand_over(&dir, &["https://a.example/".into(), "b".into()]) && !hand_over(&std::env::temp_dir(), &[]));
        assert!(matches!(wait(&|e| matches!(e, Ev::Open(_))), Ev::Open(l) if l == ["https://a.example/", "b"]));
        w.fullscreen(true);
        wait(&|e| matches!(e, Ev::Win(WinEv::Size(x, y)) if (*x, *y) == screen));
        wait(&|e| matches!(e, Ev::Win(WinEv::Fullscreen(true))));
        w.fullscreen(false);
        wait(&|e| matches!(e, Ev::Win(WinEv::Size(x, y)) if (*x, *y) == size));
        // Maximised, it leaves the taskbar free, and nothing of it is outside of the screen.
        let r = monitor(w.hwnd).rcWork;
        let most = |e: &Ev| matches!(e, Ev::Win(WinEv::Size(x, y)) if *x == r.right - r.left && (0..3).contains(&(r.bottom - r.top - y)));
        w.toggle_max();
        wait(&most);
        wait(&|e| matches!(e, Ev::Win(WinEv::Maximized(true))));
        w.fullscreen(true);
        wait(&|e| matches!(e, Ev::Win(WinEv::Size(x, y)) if (*x, *y) == screen));
        w.fullscreen(false);
        wait(&most);
        w.toggle_max();
        wait(&|e| matches!(e, Ev::Win(WinEv::Size(x, y)) if (*x, *y) == size));
        let s = w.s.clone();
        drop(w);
        assert!(!*s.lives.lock().unwrap() && !hand_over(&dir, &[]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
