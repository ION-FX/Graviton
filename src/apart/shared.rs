//! Memory that two processes see. Pictures are drawn into it, so that they do not have to be copied on
//! their way to the window.
use super::line::Line;
use crate::gfx::Bitmap;
#[cfg(target_os = "linux")]
use std::ffi::{c_int, c_long, c_uint, c_void};
#[cfg(target_os = "linux")]
use std::io::Result;
#[cfg(not(windows))]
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
        let seals = unsafe { fcntl(fd.as_raw_fd(), GET_SEALS) };
        // Below zero it is nothing that can be sealed at all, a file on the disk for instance, and all bits
        // of that would look like seals.
        if seals < 0 || seals & 3 != 3 {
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
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn only_memory_that_keeps_its_size() {
        let (_m, fd) = Map::new(4096).unwrap();
        assert!(Map::open(fd, false).is_ok());
        // A file on the disk can get shorter under whoever has it in memory: a tab has such files, its
        // databases for instance.
        let f = File::open(std::env::current_exe().unwrap()).unwrap();
        assert!(Map::open(f.into(), false).is_err());
    }
}

/// The same on Windows: a section, which is a piece of memory with a handle.
#[cfg(windows)]
mod section {
    use std::ffi::c_void;
    use std::io::{Error, Result};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::null_mut;

    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileMappingW(file: Handle, safe: *const std::ffi::c_void, prot: u32, high: u32, low: u32, name: *const u16) -> Handle;
        fn MapViewOfFile(map: Handle, how: u32, high: u32, low: u32, len: usize) -> Handle;
        fn UnmapViewOfFile(at: *const c_void) -> i32;
        fn DuplicateHandle(from: Handle, h: Handle, to: Handle, new: *mut Handle, access: u32, inherit: i32, how: u32) -> i32;
        fn GetCurrentProcess() -> Handle;
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySection(h: Handle, what: i32, to: *mut Basic, n: usize, got: *mut usize) -> i32;
    }
    /// `SECTION_BASIC_INFORMATION`
    #[repr(C)]
    #[derive(Default)]
    struct Basic {
        at: usize,
        kind: u32,
        size: i64,
    }
    /// `SECURITY_ATTRIBUTES` and `SECURITY_DESCRIPTOR`
    #[repr(C)]
    struct Safe(u32, *const Rights, i32);
    #[repr(C)]
    struct Rights(u8, u8, u16, [usize; 3], *const [u32; 7]);

    const QUERY: u32 = 1;
    const WRITE: u32 = 2;
    const READ: u32 = 4;

    /// A piece of memory with a handle by which others can get at it.
    pub struct Map {
        at: *mut u8,
        pub len: usize,
    }
    // SAFETY: only a place; what is in there has its own rules.
    unsafe impl Send for Map {}
    unsafe impl Sync for Map {}
    impl Map {
        /// New memory, all zeros.
        pub fn new(len: usize) -> Result<(Map, OwnedHandle)> {
            Map::make(len, WRITE)
        }
        /// The same, but whoever gets the handle can only read it.
        pub fn for_others(len: usize) -> Result<(Map, OwnedHandle)> {
            Map::make(len, 0)
        }
        /// Memory that others can read, with these bytes at its beginning.
        pub fn of(b: &[u8]) -> Result<OwnedHandle> {
            let (m, h) = Map::for_others(b.len())?;
            // SAFETY: there is room for them, and nobody else has it yet.
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), m.at, b.len()) };
            Ok(h)
        }
        fn make(len: usize, more: u32) -> Result<(Map, OwnedHandle)> {
            const PAGE_READWRITE: u32 = 4;
            // A list of those who may open it: only its owner, to read this list (S-1-3-4). Without one,
            // everybody who has a handle could make another one of it that allows to write, and without the
            // owner in there, that one could always change the list.
            const NOBODY: &[u32; 7] = &[0x1c_0002, 1, 0x14_0000, 0x2_0000, 0x0101, 0x0300_0000, 4];
            const HAS_LIST: u16 = 4;
            let r = Rights(1, 0, HAS_LIST, [0; 3], NOBODY);
            // SAFETY: all of this is only read, and the handles are new.
            unsafe {
                let h = CreateFileMappingW(-1isize as Handle, (&Safe(size_of::<Safe>() as u32, &r, 0) as *const Safe).cast(), PAGE_READWRITE, (len as u64 >> 32) as u32, len as u32, std::ptr::null());
                if h.is_null() {
                    return Err(Error::last_os_error());
                }
                let h = OwnedHandle::from_raw_handle(h);
                let m = Map::at(&h, len, true)?;
                let mut less = null_mut();
                if DuplicateHandle(GetCurrentProcess(), h.as_raw_handle(), GetCurrentProcess(), &mut less, READ | QUERY | more, 0, 0) == 0 {
                    return Err(Error::last_os_error());
                }
                Ok((m, OwnedHandle::from_raw_handle(less)))
            }
        }
        /// The memory behind a handle that came from another process.
        pub fn open(h: OwnedHandle, write: bool) -> Result<Map> {
            const COMMIT: u32 = 0x0800_0000;
            let mut b = Basic::default();
            // SAFETY: fills in a structure of this size.
            let r = unsafe { NtQuerySection(h.as_raw_handle(), 0, &mut b, size_of::<Basic>(), null_mut()) };
            // Neither a file, which could be cut off, nor memory that is not there yet: reading it would be the
            // end of this process.
            if r < 0 || b.kind != COMMIT {
                return Err(Error::other("this is no memory to share"));
            }
            Map::at(&h, usize::try_from(b.size).unwrap_or(0), write)
        }
        fn at(h: &OwnedHandle, len: usize, write: bool) -> Result<Map> {
            if len == 0 || len > 1 << 30 {
                return Err(Error::other("bad size"));
            }
            // SAFETY: a new view of the whole. It keeps what it needs, whatever happens to the handle.
            let at = unsafe { MapViewOfFile(h.as_raw_handle(), if write { READ | WRITE } else { READ }, 0, 0, len) };
            if at.is_null() { Err(Error::last_os_error()) } else { Ok(Map { at: at.cast(), len }) }
        }
        pub fn place<T>(&self) -> *mut T {
            self.at.cast()
        }
        /// What is in there. It stays as it is, and for good.
        pub fn keep(self) -> &'static [u8] {
            let m = std::mem::ManuallyDrop::new(self);
            // SAFETY: mapped with this length, and nobody writes to what the browser has made for all.
            unsafe { std::slice::from_raw_parts(m.at, m.len) }
        }
        /// The same for as long as somebody has it.
        pub fn bytes(self) -> crate::util::Bytes {
            let m = std::mem::ManuallyDrop::new(self);
            crate::util::Bytes::Map(m.at.cast(), m.len)
        }
    }
    impl Drop for Map {
        fn drop(&mut self) {
            // SAFETY: whoever uses it holds it.
            unsafe { UnmapViewOfFile(self.at.cast()) };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn nobody_else_writes() {
            let (m, h) = Map::for_others(5000).unwrap();
            // SAFETY: there is room for it.
            unsafe { *m.place::<u8>() = 7 };
            let copy = |h: &OwnedHandle, access: u32| {
                let mut n = null_mut();
                // SAFETY: asks for a new handle, and gets it or not.
                unsafe { (DuplicateHandle(GetCurrentProcess(), h.as_raw_handle(), GetCurrentProcess(), &mut n, access, 0, 0) != 0).then(|| OwnedHandle::from_raw_handle(n)) }
            };
            assert!(copy(&h, READ).is_some());
            // Neither writing, nor everything, nor changing the list or the owner.
            for more in [WRITE, READ | WRITE, 0xf_001f, 0x1000_0000, 0x4_0000, 0x8_0000] {
                assert!(copy(&h, more).is_none(), "{more:x} is more than it came with");
            }
            assert!(Map::open(h.try_clone().unwrap(), true).is_err());
            let r = Map::open(h, false).unwrap();
            // SAFETY: the same memory.
            assert_eq!((r.len, unsafe { *r.place::<u8>() }), (8192, 7));
        }
        #[test]
        fn only_memory_that_is_there() {
            let make = |file: Handle, how: u32| {
                // SAFETY: a new handle.
                unsafe {
                    let h = CreateFileMappingW(file, std::ptr::null(), how, 0, if file as isize == -1 { 4096 } else { 0 }, std::ptr::null());
                    assert!(!h.is_null());
                    OwnedHandle::from_raw_handle(h)
                }
            };
            const RESERVED: u32 = 0x0400_0000;
            const IMAGE: u32 = 0x0100_0000;
            let exe = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
            assert!(Map::open(make(-1isize as Handle, 4), true).is_ok());
            for h in [make(-1isize as Handle, 4 | RESERVED), make(exe.as_raw_handle(), 2), make(exe.as_raw_handle(), 2 | IMAGE), exe.into()] {
                assert!(Map::open(h, false).is_err());
            }
        }
    }
}
#[cfg(windows)]
pub use section::Map;

/// On macOS tabs are threads, and pictures are plain bitmaps in the same memory as the page that drew them.
#[cfg(target_os = "macos")]
pub struct Map {
    at: *mut u8,
    pub len: usize,
}
#[cfg(target_os = "macos")]
unsafe impl Send for Map {}
#[cfg(target_os = "macos")]
unsafe impl Sync for Map {}
#[cfg(target_os = "macos")]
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
