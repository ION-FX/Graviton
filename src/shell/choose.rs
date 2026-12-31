//! Windows' own dialog for choosing files (`IFileOpenDialog`).
//!
//! It runs in the thread that asks for it, and belongs to the browser's window, which takes nothing else as long as
//! it is there. What the user chooses in it is theirs to give away, wherever it is.
use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub(super) type P = *mut c_void;
pub(super) type Hr = i32;
#[repr(C)]
pub(super) struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);
const DIALOG: Guid = Guid(0xdc1c_5a9c, 0xe88a, 0x4dde, [0xa5, 0xa1, 0x60, 0xf8, 0x2a, 0x20, 0xae, 0xf7]);
const OPEN_DIALOG: Guid = Guid(0xd57c_7288, 0xd4ad, 0x4768, [0xbe, 0x02, 0x9d, 0x96, 0x95, 0x32, 0xd9, 0x60]);
const SHELL_ITEM: Guid = Guid(0x4382_6d1e, 0xe718, 0x42ee, [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe]);
const OLE_WINDOW: Guid = Guid(0x0000_0114, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
/// The user does not want to: `HRESULT_FROM_WIN32(ERROR_CANCELLED)`.
const CANCELLED: Hr = 0x8007_04c7_u32 as Hr;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: P, how: u32) -> Hr;
    fn CoUninitialize();
    pub(super) fn CoCreateInstance(class: *const Guid, outer: P, context: u32, kind: *const Guid, to: *mut P) -> Hr;
    pub(super) fn CoTaskMemFree(p: P);
}
#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: *const u16, bind: P, kind: *const Guid, to: *mut P) -> Hr;
}
#[link(name = "user32")]
extern "system" {
    fn SetTimer(hwnd: P, id: usize, ms: u32, f: Option<unsafe extern "system" fn(P, u32, usize, u32)>) -> usize;
    fn KillTimer(hwnd: P, id: usize) -> i32;
    fn PostMessageW(hwnd: P, msg: u32, w: usize, l: isize) -> i32;
}

/// What to ask for.
pub struct Ask<'a> {
    /// The window that the dialog belongs to.
    pub window: usize,
    pub title: &'a str,
    pub many: bool,
    pub folder: bool,
    /// The first of the filters: a name, and patterns like `*.png`.
    pub filter: Option<(String, Vec<String>)>,
    pub start: Option<&'a Path>,
}

/// Calls the function at this place in an object's table, which Windows never changes.
macro_rules! call {
    ($o:expr, $n:literal $(, $v:expr => $t:ty)*) => {{
        let p: P = $o.0;
        let f: unsafe extern "system" fn(P $(, $t)*) -> Hr = std::mem::transmute(*(*p.cast::<*const P>()).add($n));
        f(p $(, $v)*)
    }};
}
pub(super) use call;

/// A counted reference to an object of Windows.
pub(super) struct Com(pub P);
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: never null, and this reference is given back once.
        unsafe { call!(self, 2) };
    }
}
pub(super) fn made(f: impl FnOnce(*mut P) -> Hr) -> Result<Com, Hr> {
    let mut p = null_mut();
    let r = f(&mut p);
    if p.is_null() { Err(r) } else { Some(Com(p)).filter(|_| r >= 0).ok_or(r) }
}
pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|c| *c != 0).chain(Some(0)).collect()
}

/// COM in this thread, until this is dropped.
pub(super) struct Room;
impl Room {
    fn new() -> Result<Room, Hr> {
        const APARTMENT_NO_OLE1: u32 = 2 | 4;
        // SAFETY: only a call; the thread belongs to the dialog.
        let r = unsafe { CoInitializeEx(null_mut(), APARTMENT_NO_OLE1) };
        if r >= 0 { Ok(Room) } else { Err(r) }
    }
    /// One without messages, which all threads of its kind share.
    pub(super) fn shared() -> Result<Room, Hr> {
        // SAFETY: only a call, in a thread of the caller's own.
        let r = unsafe { CoInitializeEx(null_mut(), 0) };
        if r >= 0 { Ok(Room) } else { Err(r) }
    }
}
impl Drop for Room {
    fn drop(&mut self) {
        // SAFETY: once for each that has worked, after all objects have gone.
        unsafe { CoUninitialize() };
    }
}

/// The dialog that is open in this thread, and whether somebody still waits for it.
type Open<'a> = (P, &'a dyn Fn() -> bool);
thread_local!(static OPEN: Cell<*const c_void> = const { Cell::new(null()) });
/// Closes the dialog when its page has gone, as if the user had: its own `Close` leaves it there for up to half a minute.
/// The dialog has Windows call this every now and then.
unsafe extern "system" fn look(_: P, _: u32, _: usize, _: u32) {
    let o = OPEN.get().cast::<Open>();
    // SAFETY: it is there as long as the pointer is, see `choose`, and in this thread.
    if let Some((dialog, wanted)) = o.as_ref() {
        if !wanted() {
            let d = std::mem::ManuallyDrop::new(Com(*dialog));
            let mut hwnd = null_mut();
            if let Ok(w) = made(|p| call!(d, 0, &OLE_WINDOW => *const Guid, p => *mut P)) {
                call!(w, 3, &mut hwnd => *mut P);
            }
            if !hwnd.is_null() {
                const WM_COMMAND: u32 = 0x111;
                const IDCANCEL: usize = 2;
                PostMessageW(hwnd, WM_COMMAND, IDCANCEL, 0);
            }
        }
    }
}

/// Shows the dialog and waits for the user: `Ok(None)` if they do not want to, or if `wanted` says that nobody waits for
/// it any more. An error means that there is no such dialog here.
pub fn choose(a: &Ask, wanted: &dyn Fn() -> bool) -> Result<Option<Vec<PathBuf>>, Hr> {
    let _room = Room::new()?;
    const IN_PROCESS: u32 = 1;
    // SAFETY: all objects are used in this thread, with the numbers and types of `shobjidl_core.h`, and what they are given
    // to read lives until the dialog has gone.
    unsafe {
        let d = made(|p| CoCreateInstance(&DIALOG, null_mut(), IN_PROCESS, &OPEN_DIALOG, p))?;
        const FOLDERS: u32 = 0x20;
        const REAL_FILES: u32 = 0x40;
        const MANY: u32 = 0x200;
        const MUST_EXIST: u32 = 0x800 | 0x1000;
        const NOT_TO_RECENT: u32 = 0x0200_0000;
        const STAY: u32 = 8;
        let how = REAL_FILES | MUST_EXIST | NOT_TO_RECENT | STAY | if a.folder { FOLDERS } else { 0 } | if a.many { MANY } else { 0 };
        let r = call!(d, 9, how => u32);
        if r < 0 {
            return Err(r);
        }
        let title = wide(a.title);
        call!(d, 17, title.as_ptr() => *const u16);
        let names: Vec<(Vec<u16>, Vec<u16>)> = a.filter.iter().map(|(n, l)| (wide(n), wide(&l.join(";")))).chain(Some((wide("All files"), wide("*.*")))).collect();
        let specs: Vec<[*const u16; 2]> = names.iter().map(|(n, l)| [n.as_ptr(), l.as_ptr()]).collect();
        if !a.folder {
            call!(d, 4, specs.len() as u32 => u32, specs.as_ptr() => *const [*const u16; 2]);
        }
        if let Some(s) = a.start.and_then(|s| made(|p| SHCreateItemFromParsingName(wide(&s.to_string_lossy()).as_ptr(), null_mut(), &SHELL_ITEM, p)).ok()) {
            call!(d, 12, s.0 => P);
        }
        let open: Open = (d.0, wanted);
        OPEN.set((&raw const open).cast());
        let timer = SetTimer(null_mut(), 0, 200, Some(look));
        let r = call!(d, 3, a.window as P => P);
        KillTimer(null_mut(), timer);
        OPEN.set(null());
        if r == CANCELLED {
            return Ok(None);
        } else if r < 0 {
            return Err(r);
        }
        let l = made(|p| call!(d, 27, p => *mut P))?;
        let mut n = 0;
        call!(l, 7, &mut n => *mut u32);
        let path = |i: u32| {
            let item = made(|p| call!(l, 8, i => u32, p => *mut P)).ok()?;
            const FILE_PATH: u32 = 0x8005_8000;
            let mut t: *mut u16 = null_mut();
            call!(item, 5, FILE_PATH => u32, &mut t => *mut *mut u16);
            (!t.is_null()).then(|| {
                use std::os::windows::ffi::OsStringExt;
                let len = (0..).take_while(|i| *t.add(*i) != 0).count();
                let p = std::ffi::OsString::from_wide(std::slice::from_raw_parts(t, len));
                CoTaskMemFree(t.cast());
                PathBuf::from(p)
            })
        };
        Ok(Some((0..n).filter_map(path).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dialog opens, and closes by itself once nobody wants it any more. This counts how often it asks, as a busy
    /// computer may take seconds to open it.
    #[test]
    fn a_dialog_that_nobody_wants() {
        std::thread::spawn(|| {
            let dir = std::env::temp_dir();
            let asks = Cell::new(0);
            let wanted = || {
                asks.set(asks.get() + 1);
                asks.get() < 4
            };
            let a = Ask { window: 0, title: "Test", many: true, folder: false, filter: Some(("Pictures".into(), vec!["*.png".into(), "*.jpg".into()])), start: Some(&dir) };
            // On a server without a desktop, there may be none.
            if let Ok(l) = choose(&a, &wanted) {
                assert!(l.is_none() && asks.get() >= 4, "{l:?} {}", asks.get());
            }
            assert!(OPEN.get().is_null());
        }).join().unwrap();
    }
}
