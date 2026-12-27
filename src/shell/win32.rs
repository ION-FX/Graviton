//! The Win32 window: a frameless window with a persistent pixel buffer drawn with `StretchDIBits`,
//! keyboard and mouse input, clipboard and dropped files, all through plain Win32 FFI.
//!
//! Everything here lives on the thread that opens the window: Win32 runs a window's procedure on the
//! thread that created it, and `Browser` is not `Send` and stays on that thread too. The procedure
//! only writes into the channel and touches `Cell`/`RefCell` fields of `WndState`, never `WinWindow`.
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code)]

use super::give::{names, Guest};
use super::{Browser, Edge, Ev, Options, Start, WinEv, Window};
use crate::css::style::Cursor;
use crate::gfx::IRect;
use crate::page::input::{Key, Mods, MouseKind};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

type HWND = *mut c_void;
type HDC = *mut c_void;
type HINSTANCE = *mut c_void;
type HCURSOR = *mut c_void;
type HMENU = *mut c_void;
type HMONITOR = *mut c_void;
type HGLOBAL = *mut c_void;
type HDROP = *mut c_void;

const NULL_HWND: HWND = 0 as HWND;
const HWND_TOP: HWND = 0 as HWND;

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
    ptMinTrackSize: Point,
    ptMaxTrackSize: Point,
    ptMaxPosition: Point,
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

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(c: *const WndClassExW) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HMENU, inst: HINSTANCE, param: *mut c_void) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: HWND) -> i32;
    fn SetWindowPos(hwnd: HWND, after: HWND, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    fn SetWindowTextW(hwnd: HWND, s: *const u16) -> i32;
    fn SetForegroundWindow(hwnd: HWND) -> i32;
    fn BringWindowToTop(hwnd: HWND) -> i32;
    fn IsIconic(hwnd: HWND) -> i32;
    fn IsZoomed(hwnd: HWND) -> i32;
    fn GetClientRect(hwnd: HWND, r: *mut RectW) -> i32;
    fn GetWindowRect(hwnd: HWND, r: *mut RectW) -> i32;
    fn GetWindowPlacement(hwnd: HWND, wp: *mut WindowPlacement) -> i32;
    fn SetWindowPlacement(hwnd: HWND, wp: *const WindowPlacement) -> i32;
    fn ScreenToClient(hwnd: HWND, p: *mut Point) -> i32;
    fn GetCursorPos(p: *mut Point) -> i32;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, dc: HDC) -> i32;
    fn BeginPaint(hwnd: HWND, ps: *mut PaintStruct) -> HDC;
    fn EndPaint(hwnd: HWND, ps: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: HWND, r: *const RectW, erase: i32) -> i32;
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn GetCapture() -> HWND;
    fn SendMessageW(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize;
    fn SetWindowLongPtrW(hwnd: HWND, idx: i32, v: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, idx: i32) -> isize;
    fn LoadCursorW(inst: HINSTANCE, name: *const u16) -> HCURSOR;
    fn CreateCursor(inst: HINSTANCE, hx: i32, hy: i32, w: i32, h: i32, and_mask: *const c_void, xor_mask: *const c_void) -> HCURSOR;
    fn DestroyCursor(c: HCURSOR) -> i32;
    fn SetCursor(c: HCURSOR) -> HCURSOR;
    fn GetKeyState(vk: i32) -> i16;
    fn GetKeyboardState(state: *mut u8) -> i32;
    fn MapVirtualKeyW(code: u32, kind: u32) -> u32;
    fn ToUnicodeEx(vk: u32, scan: u32, state: *const u8, buf: *mut u16, cap: i32, flags: u32, layout: *mut c_void) -> i32;
    fn GetKeyboardLayout(thread: u32) -> *mut c_void;
    fn TrackMouseEvent(t: *mut TrackMouseEvent) -> i32;
    fn PeekMessageW(m: *mut Msg, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(m: *const Msg) -> i32;
    fn DispatchMessageW(m: *const Msg) -> isize;
    fn MsgWaitForMultipleObjectsEx(n: u32, handles: *const *mut c_void, ms: u32, mask: u32, flags: u32) -> u32;
    fn GetSystemMetrics(idx: i32) -> i32;
    fn MonitorFromWindow(hwnd: HWND, flags: u32) -> HMONITOR;
    fn GetMonitorInfoW(m: HMONITOR, info: *mut MonitorInfo) -> i32;
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn GetDpiForSystem() -> u32;
    fn SetProcessDPIAware() -> i32;
    fn SetProcessDpiAwarenessContext(ctx: *mut c_void) -> i32;
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn SetClipboardData(format: u32, h: *mut c_void) -> *mut c_void;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
}

#[link(name = "gdi32")]
extern "system" {
    fn StretchDIBits(dc: HDC, dx: i32, dy: i32, dw: i32, dh: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void, bmi: *const BitmapInfoHeader, usage: u32, rop: u32) -> i32;
    fn GetDeviceCaps(dc: HDC, index: i32) -> i32;
    fn GdiFlush() -> i32;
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
}

// Messages.
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_QUIT: u32 = 0x0012;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETCURSOR: u32 = 0x0020;
const WM_GETMINMAXINFO: u32 = 0x0024;
const WM_DESTROY: u32 = 0x0002;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_SIZE: u32 = 0x0005;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;
const WM_SYSCHAR: u32 = 0x0106;
const WM_IME_CHAR: u32 = 0x0286;
const WM_DROPFILES: u32 = 0x0233;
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
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
const SIZE_MINIMIZED: usize = 1;
const MA_ACTIVATE: isize = 1;
const HTCLIENT: isize = 1;
const HTCAPTION: usize = 2;
const GWLP_USERDATA: i32 = -21;
const WM_CREATE: u32 = 0x0001;

// Window styles and placement flags.
const WS_POPUP: u32 = 0x8000_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const CS_OWNDC: u32 = 0x0020;
const SW_SHOW: i32 = 5;
const SW_MINIMIZE: i32 = 6;
const SW_MAXIMIZE: i32 = 3;
const SW_SHOWNORMAL: u32 = 1;
const SW_RESTORE: i32 = 9;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const PM_REMOVE: u32 = 1;
const QS_ALLINPUT: u32 = 0x04BF;
const MWMO_INPUTAVAILABLE: u32 = 0x0004;
const LOGPIXELSX: i32 = 88;

// Mouse, clipboard and bitmap constants.
const WHEEL_DELTA: f32 = 120.0;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const GMEM_MOVEABLE: u32 = 2;
const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;
const TME_LEAVE: u32 = 1;

// Virtual key codes used directly.
const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_CAPITAL: u32 = 0x14;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_F4: u32 = 0x73;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_NUMLOCK: u32 = 0x90;
const VK_F1: u32 = 0x70;
const VK_NUMPAD0: u32 = 0x60;
const VK_MAPVK_VK_TO_CHAR: u32 = 2;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn low_word(v: isize) -> i16 {
    (v as usize & 0xffff) as u16 as i16
}
fn high_word(v: isize) -> i16 {
    ((v as usize >> 16) & 0xffff) as u16 as i16
}

/// `file:///C:/...` for a drive path, `file://server/share` for a network share, escaped for URLs.
pub fn file_uri(path: &str) -> String {
    let raw = path.strip_prefix(r"\\?\").unwrap_or(path);
    let norm = if let Some(rest) = raw.strip_prefix(r"UNC\") { format!(r"\\{rest}") } else { raw.to_string() };
    let body: String = norm.replace('\\', "/").chars().fold(String::new(), |mut s, c| {
        if c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '-' | '_' | '.' | '~' | '!' | '$' | '&' | '\'' | '(' | ')' | '*' | '+' | ',' | ';' | '=' | '@') {
            s.push(c);
        } else {
            let mut b = [0u8; 4];
            for byte in c.encode_utf8(&mut b).as_bytes() {
                s.push_str(&format!("%{byte:02X}"));
            }
        }
        s
    });
    if body.starts_with("//") {
        format!("file:{body}")
    } else if body.starts_with('/') {
        format!("file://{body}")
    } else {
        format!("file:///{body}")
    }
}

/// Intersects `parts` with a `w * h` buffer, dropping what falls outside it.
fn clip_parts(parts: &[IRect], w: i32, h: i32) -> Vec<IRect> {
    let all = IRect { x0: 0, y0: 0, x1: w.max(0), y1: h.max(0) };
    parts.iter().map(|r| r.and(&all)).filter(|r| !r.is_empty()).collect()
}

/// A complete 24-bit BMP file, bottom-up rows, from the window's premultiplied ARGB pixels.
pub fn bmp_bytes(w: i32, h: i32, px: &[u32]) -> Vec<u8> {
    let (w, h) = (w.max(0), h.max(0));
    let stride = (w as usize * 3 + 3) & !3;
    let size = stride * h as usize;
    let mut out = Vec::with_capacity(54 + size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + size) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..h).rev() {
        let row = &px[y as usize * w as usize..(y as usize + 1) * w as usize];
        for p in row {
            out.extend_from_slice(&[(*p & 255) as u8, (*p >> 8 & 255) as u8, (*p >> 16 & 255) as u8]);
        }
        out.resize(out.len() + stride - w as usize * 3, 0);
    }
    out
}

/// DOM `KeyboardEvent.code` for a Win32 virtual key.
fn vk_code(vk: u32, extended: bool, scan: u32) -> &'static str {
    const KEY: [&str; 26] = ["KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ"];
    const DIGIT: [&str; 10] = ["Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9"];
    const F: [&str; 12] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];
    const PAD: [&str; 10] = ["Numpad0", "Numpad1", "Numpad2", "Numpad3", "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9"];
    match vk {
        0x41..=0x5a => KEY[(vk - 0x41) as usize],
        0x30..=0x39 => DIGIT[(vk - 0x30) as usize],
        0x70..=0x7b => F[(vk - VK_F1) as usize],
        0x60..=0x69 => PAD[(vk - VK_NUMPAD0) as usize],
        VK_BACK => "Backspace",
        VK_TAB => "Tab",
        VK_RETURN if extended => "NumpadEnter",
        VK_RETURN => "Enter",
        VK_SHIFT if scan == 0x36 => "ShiftRight",
        VK_SHIFT => "ShiftLeft",
        VK_CONTROL if extended => "ControlRight",
        VK_CONTROL => "ControlLeft",
        VK_MENU if extended => "AltRight",
        VK_MENU => "AltLeft",
        VK_SPACE => "Space",
        VK_CAPITAL => "CapsLock",
        VK_ESCAPE => "Escape",
        VK_LWIN => "MetaLeft",
        VK_RWIN => "MetaRight",
        VK_NUMLOCK => "NumLock",
        0x91 => "ScrollLock",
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
        0x13 => "Pause",
        0x6a => "NumpadMultiply",
        0x6b => "NumpadAdd",
        0x6d => "NumpadSubtract",
        0x6e => "NumpadDecimal",
        0x6f => "NumpadDivide",
        0xba => "Semicolon",
        0xbb => "Equal",
        0xbc => "Comma",
        0xbd => "Minus",
        0xbe => "Period",
        0xbf => "Slash",
        0xc0 => "Backquote",
        0xdb => "BracketLeft",
        0xdc => "Backslash",
        0xdd => "BracketRight",
        0xde => "Quote",
        0xe2 => "IntlBackslash",
        0xa6 => "BrowserBack",
        0xa7 => "BrowserForward",
        _ => "",
    }
}

/// DOM `KeyboardEvent.key` for keys that never type a character.
fn named_vk(vk: u32, numlock: bool) -> Option<&'static str> {
    Some(match vk {
        VK_BACK => "Backspace",
        VK_TAB => "Tab",
        VK_RETURN => "Enter",
        VK_ESCAPE => "Escape",
        0x13 => "Pause",
        VK_CAPITAL => "CapsLock",
        0x91 => "ScrollLock",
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
        VK_NUMLOCK => "NumLock",
        VK_SHIFT => "Shift",
        VK_CONTROL => "Control",
        VK_MENU => "Alt",
        VK_LWIN | VK_RWIN => "Meta",
        VK_F1..=0x7b => F_NAME[(vk - VK_F1) as usize],
        0x0c => "Clear",
        0xa6 => "BrowserBack",
        0xa7 => "BrowserForward",
        0x60..=0x69 if !numlock => ["Insert", "End", "ArrowDown", "PageDown", "ArrowLeft", "Clear", "ArrowRight", "Home", "ArrowUp", "PageUp"][(vk - VK_NUMPAD0) as usize],
        0x6e if !numlock => "Delete",
        _ => return None,
    })
}
const F_NAME: [&str; 12] = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12"];

/// Stock cursor identifier for a shape and optional resize direction (`0`..`7` as in `_NET_WM_MOVERESIZE`).
fn cursor_id(c: Cursor, edge: Option<Edge>) -> u16 {
    if let Some(e) = edge {
        return [32642, 32645, 32643, 32644, 32642, 32645, 32643, 32644][e as usize % 8];
    }
    match c {
        Cursor::Auto | Cursor::Default => 32512, // IDC_ARROW
        Cursor::Pointer => 32649,               // IDC_HAND
        Cursor::Text => 32513,                  // IDC_IBEAM
        Cursor::Move => 32646,                  // IDC_SIZEALL
        Cursor::Grab | Cursor::Grabbing => 32649,
        Cursor::NotAllowed => 32648,            // IDC_NO
        Cursor::ColResize => 32644,             // IDC_SIZEWE
        Cursor::RowResize => 32645,             // IDC_SIZENS
        Cursor::Wait => 32514,                  // IDC_WAIT
        Cursor::Crosshair => 32515,             // IDC_CROSS
        Cursor::Help => 32651,                  // IDC_HELP
        Cursor::None => 0,
        Cursor::Other => 32512, // Arrow, as in `x11.rs`.
    }
}

fn mods_now() -> Mods {
    unsafe {
        Mods {
            shift: GetKeyState(VK_SHIFT as i32) < 0,
            ctrl: GetKeyState(VK_CONTROL as i32) < 0,
            alt: GetKeyState(VK_MENU as i32) < 0,
            meta: GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0,
        }
    }
}

/// What the keyboard remembers for `ToUnicodeEx`, refreshed from the system state of this thread.
struct Keys {
    kbd: [u8; 256],
}
impl Default for Keys {
    fn default() -> Self {
        let mut k = Keys { kbd: [0; 256] };
        unsafe { GetKeyboardState(k.kbd.as_mut_ptr()) };
        k
    }
}

/// State shared with the window procedure. It never holds `&mut WinWindow`, so synchronous Win32 calls
/// that dispatch messages (`SetWindowPos`, `SendMessageW`) cannot alias a borrow of `WinWindow`.
struct WndState {
    tx: Sender<Ev>,
    client: Cell<(i32, i32)>,
    minimized: Cell<bool>,
    inside: Cell<bool>,
    buttons: Cell<u32>,
    cursor: Cell<HCURSOR>,
    scale: Cell<f32>,
    keys: RefCell<Keys>,
}

impl WndState {
    fn send(&self, e: WinEv) {
        let _ = self.tx.send(Ev::Win(e));
    }
}

pub struct WinWindow {
    hwnd: HWND,
    dc: HDC,
    state: Box<WndState>,
    px: Vec<u32>,
    bw: i32,
    bh: i32,
    shown: Option<(Cursor, Option<Edge>)>,
    blank: HCURSOR,
    full: bool,
    before_full: Option<WindowPlacement>,
}

impl WinWindow {
    pub fn hwnd(&self) -> *mut c_void {
        self.hwnd
    }

    fn monitor_info(&self) -> MonitorInfo {
        let mut m = MonitorInfo { cbSize: std::mem::size_of::<MonitorInfo>() as u32, ..Default::default() };
        unsafe {
            let mon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if mon.is_null() || GetMonitorInfoW(mon, &mut m) == 0 {
                let (sw, sh) = (GetSystemMetrics(0), GetSystemMetrics(1));
                m.rcWork = RectW { left: 0, top: 0, right: sw, bottom: sh };
                m.rcMonitor = m.rcWork;
            }
        }
        m
    }

    /// Saves the visible pixels to a 24-bit BMP file.
    pub fn save_bmp(&self, path: &Path) -> Result<(), String> {
        let data = bmp_bytes(self.bw, self.bh, &self.px);
        std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn apply_cursor(&mut self, c: Cursor, edge: Option<Edge>) {
        if self.shown == Some((c, edge)) {
            return;
        }
        self.shown = Some((c, edge));
        let id = cursor_id(c, edge);
        let h = unsafe {
            if id == 0 {
                self.blank
            } else {
                LoadCursorW(std::ptr::null_mut(), id as usize as *const u16)
            }
        };
        self.state.cursor.set(h);
        unsafe { SetCursor(h) };
    }
}

impl Drop for WinWindow {
    fn drop(&mut self) {
        unsafe {
            // Stop the window procedure from touching `state` before `state` is freed.
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DragAcceptFiles(self.hwnd, 0);
            if !self.dc.is_null() {
                ReleaseDC(self.hwnd, self.dc);
            }
            DestroyWindow(self.hwnd);
            if !self.blank.is_null() {
                DestroyCursor(self.blank);
            }
        }
    }
}

impl Window for WinWindow {
    fn buffer(&mut self, w: i32, h: i32) -> &mut [u32] {
        let (w, h) = (w.max(1), h.max(1));
        let n = w as usize * h as usize;
        if (self.bw, self.bh) != (w, h) || self.px.len() != n {
            self.px = vec![0; n];
            (self.bw, self.bh) = (w, h);
        }
        &mut self.px
    }

    fn present(&mut self, parts: &[IRect]) {
        if parts.is_empty() || self.bw <= 0 || self.bh <= 0 || self.px.is_empty() {
            return;
        }
        let (cw, ch) = self.state.client.get();
        let rects = clip_parts(parts, self.bw.min(cw), self.bh.min(ch));
        if rects.is_empty() {
            return;
        }
        // A 32-bit BI_RGB DIB has bytes [B, G, R, X] on little-endian, which is the layout of `px`.
        // Negative height makes the bitmap top-down so window y and bitmap row y match.
        let bmi = BitmapInfoHeader {
            biSize: std::mem::size_of::<BitmapInfoHeader>() as u32,
            biWidth: self.bw,
            biHeight: -self.bh,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: (self.bw * self.bh * 4) as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        unsafe {
            for r in rects {
                StretchDIBits(self.dc, r.x0, r.y0, r.w(), r.h(), r.x0, r.y0, r.w(), r.h(), self.px.as_ptr().cast(), &bmi, DIB_RGB_COLORS, SRCCOPY);
            }
            GdiFlush();
        }
    }

    fn title(&mut self, t: &str) {
        let s = wide(t);
        unsafe { SetWindowTextW(self.hwnd, s.as_ptr()) };
    }

    fn name(&self) -> String {
        format!("win32:{:x}", self.hwnd as usize)
    }

    fn cursor(&mut self, c: Cursor, edge: Option<Edge>) {
        self.apply_cursor(c, edge);
    }

    fn minimize(&mut self) {
        unsafe { ShowWindow(self.hwnd, SW_MINIMIZE) };
    }

    fn toggle_max(&mut self) {
        unsafe {
            let next = if IsZoomed(self.hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE };
            ShowWindow(self.hwnd, next);
        }
    }

    fn fullscreen(&mut self, on: bool) {
        if on == self.full {
            return;
        }
        unsafe {
            if on {
                let mut wp = WindowPlacement { length: std::mem::size_of::<WindowPlacement>() as u32, ..Default::default() };
                GetWindowPlacement(self.hwnd, &mut wp);
                self.before_full = Some(wp);
                let m = self.monitor_info();
                let (rc, w, h) = (m.rcMonitor, m.rcMonitor.right - m.rcMonitor.left, m.rcMonitor.bottom - m.rcMonitor.top);
                SetWindowPos(self.hwnd, HWND_TOP, rc.left, rc.top, w, h, SWP_FRAMECHANGED | SWP_SHOWWINDOW);
                self.state.client.set((w, h));
                self.full = true;
                self.state.send(WinEv::Fullscreen(true));
                self.state.send(WinEv::Size(w, h));
            } else {
                if let Some(mut wp) = self.before_full.take() {
                    // Restore to the normal rect (or maximised state), not hidden/minimised.
                    if wp.showCmd != SW_MAXIMIZE as u32 {
                        wp.showCmd = SW_SHOWNORMAL;
                    }
                    SetWindowPlacement(self.hwnd, &wp);
                }
                self.full = false;
                let (w, h) = self.state.client.get();
                self.state.send(WinEv::Fullscreen(false));
                self.state.send(WinEv::Size(w, h));
            }
        }
    }

    fn raise(&mut self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            BringWindowToTop(self.hwnd);
            SetForegroundWindow(self.hwnd);
        }
    }

    fn grab(&mut self, e: Edge) {
        // Windows' own modal loop moves (`HTCAPTION`) or resizes the window until button release.
        unsafe {
            ReleaseCapture();
            self.state.buttons.set(0);
            let mut p = Point::default();
            GetCursorPos(&mut p);
            let code = if e >= 8 { HTCAPTION } else { [13, 12, 14, 11, 17, 15, 16, 10][e as usize % 8] };
            let l = (((p.y as u32) & 0xffff) << 16 | ((p.x as u32) & 0xffff)) as isize;
            SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, code, l);
        }
    }

    fn copy(&mut self, text: &str) {
        let u: Vec<u16> = wide(text);
        let bytes = u.len() * 2;
        unsafe {
            let mut opened = false;
            for _ in 0..8 {
                if OpenClipboard(self.hwnd) != 0 {
                    opened = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if !opened {
                return;
            }
            EmptyClipboard();
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !mem.is_null() {
                let dst = GlobalLock(mem);
                if !dst.is_null() {
                    std::ptr::copy_nonoverlapping(u.as_ptr() as *const u8, dst as *mut u8, bytes);
                    GlobalUnlock(mem);
                    if SetClipboardData(CF_UNICODETEXT, mem).is_null() {
                        GlobalFree(mem);
                    }
                } else {
                    GlobalFree(mem);
                }
            }
            CloseClipboard();
        }
    }

    fn paste(&mut self) {
        unsafe { read_clipboard(self.hwnd, &self.state.tx) };
    }
}

// ---------------------------------------------------------------- clipboard

unsafe fn read_clipboard(hwnd: HWND, tx: &Sender<Ev>) {
    let mut opened = false;
    for _ in 0..8 {
        if OpenClipboard(hwnd) != 0 {
            opened = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if !opened {
        return;
    }
    let mut text = String::new();
    if IsClipboardFormatAvailable(CF_UNICODETEXT) != 0 {
        let h = GetClipboardData(CF_UNICODETEXT);
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let max = GlobalSize(h) / 2;
                let mut len = 0;
                while len < max && *p.add(len) != 0 {
                    len += 1;
                }
                text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                GlobalUnlock(h);
            }
        }
    }
    let mut uris = Vec::new();
    if IsClipboardFormatAvailable(CF_HDROP) != 0 {
        let h = GetClipboardData(CF_HDROP) as HDROP;
        if !h.is_null() {
            let count = DragQueryFileW(h, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..count {
                let n = DragQueryFileW(h, i, std::ptr::null_mut(), 0);
                let mut buf = vec![0u16; (n + 1) as usize];
                let got = DragQueryFileW(h, i, buf.as_mut_ptr(), n + 1);
                if got > 0 {
                    uris.push(file_uri(&String::from_utf16_lossy(&buf[..got as usize])));
                }
            }
        }
    }
    let mut png = None;
    let png_fmt = RegisterClipboardFormatW(wide("PNG").as_ptr());
    if png_fmt != 0 && IsClipboardFormatAvailable(png_fmt) != 0 {
        let h = GetClipboardData(png_fmt);
        if !h.is_null() {
            let p = GlobalLock(h);
            if !p.is_null() {
                let n = GlobalSize(h).min(64 << 20);
                let v = std::slice::from_raw_parts(p as *const u8, n).to_vec();
                GlobalUnlock(h);
                if v.starts_with(b"\x89PNG") {
                    png = Some(v);
                }
            }
        }
    }
    CloseClipboard();
    if !uris.is_empty() || png.is_some() {
        let _ = tx.send(Ev::Win(WinEv::Clip { text, uris, png }));
    } else if !text.is_empty() {
        let _ = tx.send(Ev::Win(WinEv::Paste(text)));
    }
}

// ---------------------------------------------------------------- keyboard

/// Builds the `WinEv::Key` events for a press or release, following X11's one-`Key`-per-key model:
/// Graviton turns a single down `Key` into both DOM `keydown` and inserted text (`input.rs`).
fn key_events(keys: &mut Keys, vk: u32, lparam: isize, down: bool) -> Vec<Key> {
    let extended = lparam as usize & 0x0100_0000 != 0;
    let scan = ((lparam as usize >> 16) & 0xff) as u32;
    let repeat = down && lparam as usize & 0x4000_0000 != 0;
    unsafe { GetKeyboardState(keys.kbd.as_mut_ptr()) };
    if down {
        keys.kbd[vk as usize & 255] |= 0x80;
        if vk == VK_SHIFT {
            let l = if scan == 0x36 { 0xa1 } else { 0xa0 };
            keys.kbd[l] = 0x80;
        }
    } else {
        keys.kbd[vk as usize & 255] &= !0x80;
        if vk == VK_SHIFT {
            keys.kbd[0xa0] = 0;
            keys.kbd[0xa1] = 0;
        }
    }
    let mut m = mods_now();
    let numlock = keys.kbd[VK_NUMLOCK as usize] & 1 != 0;
    let code = vk_code(vk, extended, scan).to_string();
    let make = |key: String, m: Mods| Key { down, key, code: code.clone(), mods: m, repeat };

    if let Some(n) = named_vk(vk, numlock) {
        match n {
            "Shift" => m.shift = down,
            "Control" => m.ctrl = down,
            "Alt" => m.alt = down,
            "Meta" => m.meta = down,
            _ => {}
        }
        return vec![make(n.to_string(), m)];
    }

    // AltGr arrives as Ctrl+Alt; its symbol types text without acting as a Ctrl shortcut.
    let altgr = m.ctrl && m.alt;
    unsafe {
        if vk == VK_SPACE {
            return vec![make(" ".into(), m)];
        }
        let layout = GetKeyboardLayout(0);
        if m.ctrl && !m.alt {
            // Shortcuts want the Latin letter (`ctrl+r` etc.), not a control character.
            let base = MapVirtualKeyW(vk, VK_MAPVK_VK_TO_CHAR) & 0xffff;
            let c = char::from_u32(base).filter(|c| *c >= ' ' && *c != '\u{7f}');
            if let Some(c) = c {
                let c = if c.is_ascii_alphabetic() { c.to_ascii_lowercase() } else { c };
                return vec![make(c.to_string(), m)];
            }
        }
        if down {
            let mut buf = [0u16; 16];
            let n = ToUnicodeEx(vk, scan, keys.kbd.as_ptr(), buf.as_mut_ptr(), 16, 0, layout);
            if n < 0 {
                return vec![make("Dead".into(), m)];
            }
            if n > 0 {
                if altgr {
                    m.ctrl = false;
                    m.alt = false;
                }
                // One event per scalar so each has `chars().count() == 1` and inserts cleanly.
                return char::decode_utf16(buf[..n as usize].iter().copied()).filter_map(|r| r.ok()).map(|c| make(c.to_string(), m)).collect();
            }
        } else {
            let base = MapVirtualKeyW(vk, VK_MAPVK_VK_TO_CHAR) & 0xffff;
            if let Some(c) = char::from_u32(base).filter(|c| *c >= ' ') {
                return vec![make(c.to_string(), m)];
            }
        }
    }
    vec![]
}

// ---------------------------------------------------------------- window procedure

unsafe fn wnd_state(hwnd: HWND) -> Option<&'static WndState> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WndState;
    p.as_ref()
}

unsafe fn mouse_xy(lparam: isize) -> (f32, f32) {
    (low_word(lparam) as f32, high_word(lparam) as f32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    match msg {
        WM_NCCALCSIZE => {
            // Client area is the whole window: the interface draws its own title bar and controls.
            if wparam != 0 {
                return 0;
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_CREATE => {
            // `CREATESTRUCTW.lpCreateParams` is the first field of `lParam`'s struct.
            let param = *(lparam as *const *mut c_void) as isize;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, param);
            return 0;
        }
        WM_NCHITTEST => return HTCLIENT,
        WM_ERASEBKGND => return 1,
        _ => {}
    }
    let Some(s) = wnd_state(hwnd) else { return DefWindowProcW(hwnd, msg, wparam, lparam) };

    match msg {
        WM_PAINT => {
            let mut ps = PaintStruct::default();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            s.send(WinEv::Expose);
            return 0;
        }
        WM_SIZE => {
            let (cw, ch) = (low_word(lparam) as i32, high_word(lparam) as i32);
            if cw > 0 && ch > 0 {
                s.client.set((cw, ch));
            }
            s.send(WinEv::Size(cw, ch));
            s.send(WinEv::Maximized(IsZoomed(hwnd) != 0));
            if wparam == SIZE_MINIMIZED && !s.minimized.replace(true) {
                s.send(WinEv::Hidden(true));
            } else if wparam != SIZE_MINIMIZED && s.minimized.replace(false) {
                s.send(WinEv::Hidden(false));
            }
            return 0;
        }
        _ => {}
    }

    match msg {
        WM_CLOSE => {
            s.send(WinEv::Close);
            return 0;
        }
        WM_SETFOCUS => {
            if let Ok(mut k) = s.keys.try_borrow_mut() {
                GetKeyboardState(k.kbd.as_mut_ptr());
            }
            s.send(WinEv::Focus(true));
            return 0;
        }
        WM_KILLFOCUS => {
            if s.buttons.get() != 0 && GetCapture() == hwnd {
                ReleaseCapture();
            }
            s.buttons.set(0);
            s.send(WinEv::Focus(false));
            return 0;
        }
        WM_DISPLAYCHANGE => {
            s.send(WinEv::Expose);
            return 0;
        }
        WM_GETMINMAXINFO => {
            // Without this a frameless window maximises over the taskbar.
            let mut info = *(lparam as *const MinMaxInfo);
            let m = monitor_info_for(hwnd);
            let k = s.scale.get().max(0.5);
            let work = m.rcWork;
            let (ww, wh) = (work.right - work.left, work.bottom - work.top);
            info.ptMinTrackSize = Point { x: ((640. * k) as i32).min(ww), y: ((420. * k) as i32).min(wh) };
            info.ptMaxTrackSize = Point { x: ww, y: wh };
            info.ptMaxSize = Point { x: ww, y: wh };
            info.ptMaxPosition = Point { x: work.left - m.rcMonitor.left, y: work.top - m.rcMonitor.top };
            *(lparam as *mut MinMaxInfo) = info;
            return 0;
        }
        WM_DPICHANGED => {
            s.scale.set(GetDpiForWindow(hwnd).max(1) as f32 / 96.0);
            let r = *(lparam as *const RectW);
            SetWindowPos(hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return 0;
        }
        WM_SETCURSOR => {
            if s.cursor.get() != std::ptr::null_mut() {
                SetCursor(s.cursor.get());
                return 1;
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_MOUSEMOVE => {
            if !s.inside.replace(true) {
                let mut t = TrackMouseEvent { cbSize: std::mem::size_of::<TrackMouseEvent>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut t);
            }
            let (x, y) = mouse_xy(lparam);
            s.send(WinEv::Mouse { kind: MouseKind::Move, x, y, button: 0, mods: mods_now() });
            return 0;
        }
        WM_MOUSELEAVE => {
            s.inside.set(false);
            s.send(WinEv::Mouse { kind: MouseKind::Leave, x: -1., y: -1., button: 0, mods: mods_now() });
            return 0;
        }
        WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_XBUTTONDOWN => {
            let bit: u32 = match msg {
                WM_LBUTTONDOWN => 1,
                WM_MBUTTONDOWN => 2,
                WM_RBUTTONDOWN => 4,
                _ if high_word(wparam as isize) == 2 => 16,
                _ => 8,
            };
            let button: u8 = match msg {
                WM_LBUTTONDOWN => 0,
                WM_MBUTTONDOWN => 1,
                WM_RBUTTONDOWN => 2,
                _ if high_word(wparam as isize) == 1 => 3,
                _ => 4,
            };
            s.buttons.set(s.buttons.get() | bit);
            SetCapture(hwnd);
            let (x, y) = mouse_xy(lparam);
            s.send(WinEv::Mouse { kind: MouseKind::Down, x, y, button, mods: mods_now() });
            return 0;
        }
        WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP | WM_XBUTTONUP => {
            let bit: u32 = match msg {
                WM_LBUTTONUP => 1,
                WM_MBUTTONUP => 2,
                WM_RBUTTONUP => 4,
                _ if high_word(wparam as isize) == 2 => 16,
                _ => 8,
            };
            let button: u8 = match msg {
                WM_LBUTTONUP => 0,
                WM_MBUTTONUP => 1,
                WM_RBUTTONUP => 2,
                _ if high_word(wparam as isize) == 1 => 3,
                _ => 4,
            };
            let left = s.buttons.get() & !bit;
            s.buttons.set(left);
            if left == 0 && GetCapture() == hwnd {
                ReleaseCapture();
            }
            let (x, y) = mouse_xy(lparam);
            s.send(WinEv::Mouse { kind: MouseKind::Up, x, y, button, mods: mods_now() });
            return 0;
        }
        WM_CAPTURECHANGED => {
            s.buttons.set(0);
            return 0;
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = high_word(wparam as isize) as f32;
            let (dx, dy) = if msg == WM_MOUSEWHEEL { (0., -(delta / WHEEL_DELTA) * 100.) } else { ((delta / WHEEL_DELTA) * 100., 0.) };
            let mut p = Point { x: low_word(lparam) as i32, y: high_word(lparam) as i32 };
            ScreenToClient(hwnd, &mut p);
            s.send(WinEv::Wheel { x: p.x as f32, y: p.y as f32, dx, dy, mods: mods_now() });
            return 0;
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Ok(mut k) = s.keys.try_borrow_mut() {
                for ev in key_events(&mut k, wparam as u32, lparam, true) {
                    s.send(WinEv::Key(ev));
                }
            }
            // Suppress the system menu and its beep; let Alt+F4 still close the window.
            if msg == WM_SYSKEYDOWN && wparam as u32 != VK_F4 {
                return 0;
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if let Ok(mut k) = s.keys.try_borrow_mut() {
                for ev in key_events(&mut k, wparam as u32, lparam, false) {
                    s.send(WinEv::Key(ev));
                }
            }
            if msg == WM_SYSKEYUP {
                return 0;
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        // Text characters already arrive through `ToUnicodeEx` on `WM_KEYDOWN`; never send them twice.
        WM_CHAR | WM_SYSCHAR => return 0,
        WM_IME_CHAR => {
            if let Some(c) = char::from_u32(wparam as u32).filter(|c| *c >= ' ') {
                for down in [true, false] {
                    s.send(WinEv::Key(Key { down, key: c.to_string(), code: String::new(), mods: Mods::default(), repeat: false }));
                }
            }
            return 0;
        }
        WM_DROPFILES => {
            let drop = wparam as HDROP;
            let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
            let mut uris = Vec::new();
            for i in 0..count {
                let n = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
                let mut buf = vec![0u16; (n + 1) as usize];
                let got = DragQueryFileW(drop, i, buf.as_mut_ptr(), n + 1);
                if got > 0 {
                    uris.push(file_uri(&String::from_utf16_lossy(&buf[..got as usize])));
                }
            }
            DragFinish(drop);
            if !uris.is_empty() {
                let mut p = Point::default();
                GetCursorPos(&mut p);
                ScreenToClient(hwnd, &mut p);
                s.send(WinEv::Drag(Guest::Over { x: p.x as f32, y: p.y as f32, names: names(&uris) }));
                s.send(WinEv::Drag(Guest::Drop { uris }));
            }
            return 0;
        }
        WM_DESTROY => return 0,
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------- opening and the loop

fn set_dpi_aware() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // Per-monitor v2 (`-4`), then per-monitor (`-2`), then Vista's process-wide call.
        if SetProcessDpiAwarenessContext((-4isize) as *mut c_void) == 0 && SetProcessDpiAwarenessContext((-2isize) as *mut c_void) == 0 {
            SetProcessDPIAware();
        }
    });
}

fn system_scale() -> f32 {
    unsafe {
        let dpi = GetDpiForSystem();
        let dpi = if dpi != 0 { dpi } else {
            let dc = GetDC(NULL_HWND);
            let d = if dc.is_null() { 96 } else { let d = GetDeviceCaps(dc, LOGPIXELSX); ReleaseDC(NULL_HWND, dc); d };
            if d > 0 { d as u32 } else { 96 }
        };
        (dpi as f32 / 96.0).clamp(0.5, 4.0)
    }
}

fn monitor_info_for(hwnd: HWND) -> MonitorInfo {
    let mut m = MonitorInfo { cbSize: std::mem::size_of::<MonitorInfo>() as u32, ..Default::default() };
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() || GetMonitorInfoW(mon, &mut m) == 0 {
            let (sw, sh) = (GetSystemMetrics(0), GetSystemMetrics(1));
            m.rcWork = RectW { left: 0, top: 0, right: sw, bottom: sh };
            m.rcMonitor = m.rcWork;
        }
    }
    m
}

fn monitor_work(hwnd: HWND) -> RectW {
    monitor_info_for(hwnd).rcWork
}

/// Opens a window and returns it with its client size in device pixels, the desktop scale, and the
/// monitor size in device pixels — the same shape as `x11::open`.
pub fn open(tx: Sender<Ev>) -> Result<(WinWindow, (i32, i32), f32, (i32, i32)), String> {
    set_dpi_aware();
    let env_scale = std::env::var("GRAVITON_SCALE").ok().and_then(|v| v.parse::<f32>().ok());
    let scale_hint = env_scale.unwrap_or_else(system_scale).clamp(0.5, 4.0);
    let inst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let arrow = unsafe { LoadCursorW(std::ptr::null_mut(), 32512usize as *const u16) };
    let class_name = wide("GravitonWindow");
    let wc = WndClassExW {
        cbSize: std::mem::size_of::<WndClassExW>() as u32,
        style: CS_OWNDC,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: inst,
        hIcon: std::ptr::null_mut(),
        hCursor: arrow,
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: std::ptr::null_mut(),
    };
    unsafe {
        let _ = RegisterClassExW(&wc); // An already-registered class from an earlier window is fine.
        // An invisible 32x32 monochrome cursor whose AND mask is all ones: fully transparent.
        let and_mask = [0xffu8; 128];
        let xor_mask = [0u8; 128];
        let blank = CreateCursor(inst, 0, 0, 32, 32, and_mask.as_ptr().cast(), xor_mask.as_ptr().cast());

        let state = Box::new(WndState {
            tx: tx.clone(),
            client: Cell::new((1400, 880)),
            minimized: Cell::new(false),
            inside: Cell::new(false),
            buttons: Cell::new(0),
            cursor: Cell::new(arrow),
            scale: Cell::new(scale_hint),
            keys: RefCell::new(Keys::default()),
        });
        let state_ptr = &*state as *const WndState as *mut c_void;
        let title = wide("Graviton");
        let style = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN;
        let w0 = ((1400. * scale_hint) as i32).max(320);
        let h0 = ((880. * scale_hint) as i32).max(240);
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, class_name.as_ptr(), title.as_ptr(), style, 0, 0, w0, h0, NULL_HWND, std::ptr::null_mut(), inst, state_ptr);
        if hwnd.is_null() {
            if !blank.is_null() {
                DestroyCursor(blank);
            }
            return Err("cannot open a window: CreateWindowEx failed".into());
        }

        let dpi = GetDpiForWindow(hwnd);
        let scale = env_scale.unwrap_or(if dpi == 0 { scale_hint } else { dpi as f32 / 96.0 }).clamp(0.5, 4.0);
        state.scale.set(scale);
        let work = monitor_work(hwnd);
        let (ww, wh) = (work.right - work.left, work.bottom - work.top);
        let mut w = ((1400. * scale) as i32).min(ww).max(320);
        let mut h = ((880. * scale) as i32).min(wh).max(240);
        let x = work.left + (ww - w) / 2;
        let y = work.top + (wh - h) / 2;
        SetWindowPos(hwnd, HWND_TOP, x, y, w, h, SWP_NOZORDER);
        DragAcceptFiles(hwnd, 1);
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut r = RectW::default();
        GetClientRect(hwnd, &mut r);
        (w, h) = (r.right - r.left, r.bottom - r.top);
        state.client.set((w, h));
        let dc = GetDC(hwnd);
        if dc.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DestroyWindow(hwnd);
            return Err("cannot open a window: GetDC failed".into());
        }
        let win = WinWindow {
            hwnd,
            dc,
            state,
            px: Vec::new(),
            bw: 0,
            bh: 0,
            shown: None,
            blank,
            full: false,
            before_full: None,
        };
        Ok((win, (w, h), scale, (ww, wh)))
    }
}

/// Dispatches all pending Win32 messages for this thread. Returns whether any were pumped.
/// `WM_QUIT` is dropped: the loop ends when `Browser` quits.
pub fn pump() -> bool {
    let mut any = false;
    unsafe {
        let mut m = Msg::default();
        while PeekMessageW(&mut m, NULL_HWND, 0, 0, PM_REMOVE) != 0 {
            any = true;
            if m.message == WM_QUIT {
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    any
}

/// Sleeps until a Win32 message arrives or `ms` elapses, so an idle window uses no CPU.
pub fn wait_input(ms: u32) {
    unsafe {
        MsgWaitForMultipleObjectsEx(0, std::ptr::null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
}

/// Runs `Browser` by alternating Win32 message pumps with short `Browser::run` slices. Each slice
/// drains queued window events from `rx` at once and paints, then sleeps on the channel or in Win32.
pub fn run_browser(b: &mut Browser) {
    while !b.quit {
        let busy = pump();
        b.run(Some(Instant::now() + Duration::from_millis(if busy { 8 } else { 16 })));
        if b.quit {
            break;
        }
        if !busy {
            wait_input(16);
        }
    }
}

/// Runs the browser with a real window on Windows. Stage 1 runs pages in threads (`apart: false`)
/// and without the Unix helper or sandbox lock.
pub fn run(s: Start) -> Result<(), String> {
    std::fs::create_dir_all(&s.dir).map_err(|e| format!("{}: {e}", s.dir.display()))?;
    let (tx, rx) = channel();
    let (win, size, scale, screen) = open(tx.clone())?;
    let mut b = Browser::new(Box::new(win), tx, rx, Options { dir: s.dir, size, scale, screen, urls: s.urls, headless: false, apart: false });
    run_browser(&mut b);
    b.shut_down();
    Ok(())
}

/// Opens `url` in a window for `seconds` seconds, saves a 24-bit BMP screenshot of the composed
/// pixels, and shuts down cleanly. One-command check on a Windows machine.
pub fn smoke(url: &str, seconds: u64, shot_bmp: &Path) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("graviton-win-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let (tx, rx) = channel();
    let (win, size, scale, screen) = open(tx.clone())?;
    let boxed = Box::new(win);
    // The Box allocation never moves, and is read only here before `b.shut_down()` consumes `b`.
    let back: *const WinWindow = &*boxed;
    let mut b = Browser::new(boxed, tx, rx, Options { dir: dir.clone(), size, scale, screen, urls: vec![url.to_string()], headless: false, apart: false });
    let end = Instant::now() + Duration::from_secs(seconds.max(1));
    while !b.quit && Instant::now() < end {
        let busy = pump();
        let now = Instant::now();
        let next = (now + Duration::from_millis(if busy { 8 } else { 16 })).min(end);
        b.run(Some(next));
        if !busy && !b.quit && Instant::now() < end {
            wait_input(16);
        }
    }
    let saved = unsafe { (*back).save_bmp(shot_bmp) };
    b.shut_down();
    saved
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
    fn uris_and_clip() {
        assert_eq!(file_uri(r"C:\Users\Alice\my file.html"), "file:///C:/Users/Alice/my%20file.html");
        assert_eq!(file_uri(r"\\NAS\share\файл.txt"), "file://NAS/share/%D1%84%D0%B0%D0%B9%D0%BB.txt");
        assert_eq!(file_uri(r"\\?\C:\a.txt"), "file:///C:/a.txt");
        assert_eq!(file_uri(r"\\?\UNC\NAS\share"), "file://NAS/share");
        assert_eq!(file_uri("/tmp/a b"), "file:///tmp/a%20b");
        let r = clip_parts(&[IRect { x0: -5, y0: 10, x1: 50, y1: 20 }, IRect { x0: 30, y0: 30, x1: 20, y1: 40 }], 40, 25);
        assert_eq!(r, vec![IRect { x0: 0, y0: 10, x1: 40, y1: 20 }]);
    }

    #[test]
    fn bmp_layout() {
        // 2x2 pixels: row 0 red then blue, row 1 green then white. Row stride = 8 (6 + 2 pad).
        let px = [0x00ff0000u32, 0x000000ff, 0x0000ff00, 0xffffffff];
        let b = bmp_bytes(2, 2, &px);
        assert_eq!(&b[..2], b"BM");
        assert_eq!(u32::from_le_bytes(b[2..6].try_into().unwrap()) as usize, b.len());
        assert_eq!(u32::from_le_bytes(b[18..22].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(b[22..26].try_into().unwrap()), 2);
        // Bottom row first: green then white then padding, then red then blue.
        assert_eq!(&b[54..62], &[0, 255, 0, 255, 255, 255, 0, 0]);
        assert_eq!(&b[62..68], &[0, 0, 255, 255, 0, 0]);
    }

    #[test]
    fn keys_and_cursors() {
        assert_eq!(named_vk(VK_RETURN, false), Some("Enter"));
        assert_eq!(named_vk(0x1b, false), Some("Escape"));
        assert_eq!(named_vk(0x7a, false), Some("F11"));
        assert_eq!(named_vk(VK_NUMPAD0 + 5, true), None);
        assert_eq!(named_vk(VK_NUMPAD0 + 1, false), Some("End"));
        assert_eq!(vk_code(0x54, false, 0), "KeyT");
        assert_eq!(vk_code(VK_RETURN, true, 0x1c), "NumpadEnter");
        assert_eq!(vk_code(VK_SHIFT, false, 0x36), "ShiftRight");
        assert_eq!(cursor_id(Cursor::Pointer, None), 32649);
        assert_eq!(cursor_id(Cursor::Default, Some(0)), 32642);
        assert_eq!(cursor_id(Cursor::Default, Some(3)), 32644);
        assert_eq!(cursor_id(Cursor::None, None), 0);
        assert_eq!(low_word((-20isize) as usize as isize), -20);
    }

    /// On a Windows desktop: `cargo test --target x86_64-pc-windows-gnu win_smoke -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn win_smoke() {
        let p = std::env::temp_dir().join("graviton-win32-smoke.bmp");
        smoke("data:text/html,<body style='background:%234a90d9;color:white;font-size:48px'>Graviton Win32</body>", 6, &p).unwrap();
        assert!(std::fs::metadata(&p).unwrap().len() > 54);
    }
}
