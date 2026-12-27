//! Memory that two processes see. Pictures are drawn into it, so that they do not have to be copied on
//! their way to the window.
use super::line::Line;
use crate::gfx::Bitmap;
#[cfg(target_os = "linux")]
use std::ffi::{c_int, c_long, c_uint, c_void};
#[cfg(target_os = "linux")]
use std::io::Result;
use std::io::Error;
#[cfg(target_os = "linux")]
use std::fs::File;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(target_os = "macos")]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(target_os = "linux")]
extern "C" {
    fn mmap(at: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, len: usize) -> c_int;
    fn fcntl(fd: c_int, what: c_int, ...) -> c_int;
    fn syscall(n: c_long, ...) -> c_long;
}
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const MEMFD_CREATE: c_long = 319;
#[cfg(all(target_os = "linux", not(target_arch = "x86_64")))]
const MEMFD_CREATE: c_long = 279;

#[cfg(target_os = "linux")]
const ADD_SEALS: c_int = 1033;
#[cfg(target_os = "linux")]
const GET_SEALS: c_int = 1034;
/// Its size stays as it is: whoever reads memory that is gone would be killed.
#[cfg(target_os = "linux")]
const FIXED: c_int = 1 | 2 | 4;

/// A piece of memory with a descriptor by which others can get at it.
#[cfg(target_os = "linux")]
pub struct Map {
    at: *mut u8,
    pub len: usize,
}
// SAFETY: only a place; what is in there has its own rules.
#[cfg(target_os = "linux")]
unsafe impl Send for Map {}
#[cfg(target_os = "linux")]
unsafe impl Sync for Map {}
#[cfg(target_os = "linux")]
impl Map {
    /// New memory, all zeros.
    pub fn new(len: usize) -> Result<(Map, OwnedFd)> {
        Map::make(len, 0)
    }
    /// The same, but whoever gets the descriptor can only read it.
    pub fn for_others(len: usize) -> Result<(Map, OwnedFd)> {
        const FUTURE_WRITE: c_int = 16;
        Map::make(len, FUTURE_WRITE)
    }
    fn make(len: usize, seals: c_int) -> Result<(Map, OwnedFd)> {
        // SAFETY: plain calls; the descriptor is new. The first try says that nothing in there will be
        // run, which older kernels do not know.
        unsafe {
            let make = |flags: c_uint| syscall(MEMFD_CREATE, c"graviton".as_ptr(), flags) as c_int;
            let fd = match make(1 | 2 | 8) {
                -1 => make(1 | 2),
                n => n,
            };
            if fd < 0 {
                return Err(Error::last_os_error());
            }
            let f = File::from(OwnedFd::from_raw_fd(fd));
            f.set_len(len as u64)?;
            let m = Map::at(&f, len, true)?;
            if fcntl(fd, ADD_SEALS, FIXED | seals) != 0 {
                return Err(Error::last_os_error());
            }
            Ok((m, f.into()))
        }
    }
    /// The memory behind a descriptor that came from another process.
    pub fn open(fd: OwnedFd, write: bool) -> Result<Map> {
        // SAFETY: asks for a number.
        if unsafe { fcntl(fd.as_raw_fd(), GET_SEALS) } & 3 != 3 {
            return Err(Error::other("its size may change"));
        }
        let f = File::from(fd);
        let len = f.metadata()?.len() as usize;
        Map::at(&f, len, write)
    }
    fn at(f: &File, len: usize, write: bool) -> Result<Map> {
        if len == 0 || len > 1 << 30 {
            return Err(Error::other("bad size"));
        }
        // SAFETY: a new shared mapping of a file that keeps its size.
        let at = unsafe { mmap(std::ptr::null_mut(), len, if write { 3 } else { 1 }, 1, f.as_raw_fd(), 0) };
        if at as isize == -1 { Err(Error::last_os_error()) } else { Ok(Map { at: at.cast(), len }) }
    }
    pub fn place<T>(&self) -> *mut T {
        self.at.cast()
    }
}
#[cfg(target_os = "linux")]
impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: whoever uses it holds it.
        unsafe { munmap(self.at.cast(), self.len) };
    }
}


/// Shared memory without a file descriptor is never handed to another process on Windows; large pictures
/// are then plain bitmaps in the same memory as the page that drew them.
#[cfg(not(target_os = "linux"))]
pub struct Map {
    at: *mut u8,
    pub len: usize,
}
#[cfg(not(target_os = "linux"))]
unsafe impl Send for Map {}
#[cfg(not(target_os = "linux"))]
unsafe impl Sync for Map {}
#[cfg(not(target_os = "linux"))]
impl Map {
    pub fn new(_len: usize) -> std::io::Result<(Map, OwnedFd)> {
        Err(Error::other("no shared memory files between processes on this system"))
    }
    pub fn for_others(_len: usize) -> std::io::Result<(Map, OwnedFd)> {
        Err(Error::other("no shared memory files between processes on this system"))
    }
    pub fn open(_fd: OwnedFd, _write: bool) -> std::io::Result<Map> {
        Err(Error::other("no shared memory files between processes on this system"))
    }
    pub fn place<T>(&self) -> *mut T {
        self.at.cast()
    }
}

/// Memory for a picture, with its number on the line. `end` hears when it is not used any more.
pub struct Piece {
    pub map: Arc<Map>,
    pub no: u32,
    /// Until the browser has it.
    fd: Mutex<Option<OwnedFd>>,
    end: Box<dyn Fn(&mut Piece) + Send + Sync>,
}
impl Piece {
    pub fn new(map: Arc<Map>, no: u32, fd: Option<OwnedFd>, end: impl Fn(&mut Piece) + Send + Sync + 'static) -> Piece {
        Piece { map, no, fd: Mutex::new(fd), end: Box::new(end) }
    }
    /// The descriptor, which is needed only once.
    pub fn fd(&self) -> Option<OwnedFd> {
        self.fd.lock().unwrap().take()
    }
}
impl Drop for Piece {
    fn drop(&mut self) {
        let end = std::mem::replace(&mut self.end, Box::new(|_| ()));
        end(self);
    }
}

// ---------------------------------------------------------------- in the process of a tab

/// Smaller pictures are sent as they are.
const LARGE: usize = 32 << 10;
/// A tab draws into two or three in turns.
const SPARE: usize = 3;

type Spare = (Arc<Map>, u32, Option<OwnedFd>);
static SPARES: Mutex<Vec<Spare>> = Mutex::new(vec![]);
static LINE: OnceLock<Arc<Line>> = OnceLock::new();

/// From now on large pictures are drawn into shared memory.
pub fn share(l: &Arc<Line>) {
    let _ = LINE.set(l.clone());
}

/// A picture that is going to the window. What is in there is left from others.
pub fn picture(w: i32, h: i32) -> Bitmap {
    let n = w.max(0) as usize * h.max(0) as usize;
    if n < LARGE || LINE.get().is_none() {
        return Bitmap::new(w, h);
    }
    let old = {
        let mut s = SPARES.lock().unwrap();
        let fits = s.iter().enumerate().filter(|(_, s)| s.0.len >= n * 4 && s.0.len <= n * 8 + (1 << 16)).min_by_key(|(_, s)| s.0.len).map(|s| s.0);
        fits.map(|i| s.swap_remove(i))
    };
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let new = || Map::new((n * 4).next_multiple_of(1 << 16)).ok().map(|(m, fd)| (Arc::new(m), NEXT.fetch_add(1, Ordering::Relaxed), Some(fd)));
    let Some((map, no, fd)) = old.or_else(new) else { return Bitmap::new(w, h) };
    let p = Piece::new(map, no, fd, |p| {
        let s = (p.map.clone(), p.no, p.fd());
        let over = {
            let mut l = SPARES.lock().unwrap();
            l.insert(0, s);
            if l.len() > SPARE { l.pop() } else { None }
        };
        forget(over);
    });
    // SAFETY: large enough, and nobody else draws into it until it is dropped.
    Bitmap { w, h, px: unsafe { crate::gfx::px::Px::shared(Arc::new(p), n) }, solid: false }
}
/// Gives back what is not in use.
pub fn rest() {
    let l = std::mem::take(&mut *SPARES.lock().unwrap());
    forget(l);
}
fn forget(l: impl IntoIterator<Item = Spare>) {
    for (map, no, fd) in l {
        drop(map);
        // With a descriptor, the browser has never heard of it.
        if let (None, Some(l)) = (fd, LINE.get()) {
            super::inside::say(l, &super::Up::Forget(no));
        }
    }
}
