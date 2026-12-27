//! Small shared helpers.
use std::hash::{BuildHasherDefault, Hasher};

/// Multiplicative hash for keys that are already small numbers, such as interned names and node
/// ids. Not for text that comes from the network.
#[derive(Default, Clone, Copy)]
pub struct Fast(u64);
impl Hasher for Fast {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        let mut c = b.chunks_exact(8);
        for w in &mut c {
            self.write_u64(u64::from_le_bytes(w.try_into().unwrap()));
        }
        if !c.remainder().is_empty() {
            self.write_u64(c.remainder().iter().rev().fold(0, |n, b| n << 8 | *b as u64));
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64)
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64)
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64)
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x517c_c1b7_2722_0a95);
        self.0 ^= self.0 >> 32;
    }
}
pub type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Fast>>;
pub type HashSet<K> = std::collections::HashSet<K, BuildHasherDefault<Fast>>;

/// Makes room for one more. Long lists grow by a quarter instead of doubling: the system extends
/// large blocks without copying them, and half of the room would often stay empty.
pub fn room<T>(v: &mut Vec<T>) {
    if v.len() == v.capacity() {
        v.reserve_exact((v.len() / 4).max(16));
    }
}

/// Lets this process have as many files open as it may: those that the user gives to pages count.
pub fn many_files() {
    #[cfg(unix)]
    {
        extern "C" {
            fn getrlimit(what: i32, l: *mut [u64; 2]) -> i32;
            fn setrlimit(what: i32, l: *const [u64; 2]) -> i32;
        }
        let mut l = [0; 2];
        // SAFETY: 7 is RLIMIT_NOFILE, and `l` is a `struct rlimit`: what counts now and the most there can be.
        unsafe {
            if getrlimit(7, &mut l) == 0 {
                l[0] = l[1].min(1 << 16).max(l[0]);
                setrlimit(7, &l);
            }
        }
    }
}

/// Bytes in memory or in a file that is mapped.
pub enum Bytes {
    Own(Vec<u8>),
    Map(*mut std::ffi::c_void, usize),
}
// SAFETY: a mapping is private, read-only and lives as long as the value.
unsafe impl Send for Bytes {}
unsafe impl Sync for Bytes {}

#[cfg(unix)]
extern "C" {
    fn mmap(at: *mut std::ffi::c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut std::ffi::c_void;
    fn munmap(at: *mut std::ffi::c_void, len: usize) -> i32;
}

impl Bytes {
    pub fn map(file: &std::path::Path) -> Option<Bytes> {
        Bytes::of(&std::fs::File::open(file).ok()?)
    }
    pub fn of(f: &std::fs::File) -> Option<Bytes> {
        let len = f.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: a new private mapping; PROT_READ=1, MAP_PRIVATE=2.
            let p = unsafe { mmap(std::ptr::null_mut(), len, 1, 2, f.as_raw_fd(), 0) };
            (p as isize != -1).then_some(Bytes::Map(p, len))
        }
        #[cfg(windows)]
        {
            // Read the file into owned memory without moving the caller's cursor.
            let mut v = vec![0u8; len];
            let (mut off, mut done) = (0u64, 0usize);
            while done < len {
                let n = std::os::windows::fs::FileExt::seek_read(f, &mut v[done..], off).ok()?;
                if n == 0 {
                    v.truncate(done);
                    return (!v.is_empty()).then_some(Bytes::Own(v));
                }
                done += n;
                off += n as u64;
            }
            Some(Bytes::Own(v))
        }
    }
}
impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Own(v) => v,
            // SAFETY: mapped with this length, see `map`.
            Bytes::Map(p, n) => unsafe { std::slice::from_raw_parts(*p as *const u8, *n) },
        }
    }
}
impl Drop for Bytes {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Bytes::Map(p, n) = self {
            // SAFETY: nothing borrows from it any more.
            unsafe { munmap(*p, *n) };
        }
    }
}

/// Like `Instant`, but the clock goes on while the computer sleeps. For what others may forget meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(pub std::time::Duration);
impl Moment {
    pub fn now() -> Moment {
        #[cfg(windows)]
        {
            // UCRT's timespec is 16 bytes (64-bit time_t, 32-bit long); use a monotonic Instant instead.
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            return Moment(START.get_or_init(std::time::Instant::now).elapsed());
        }
        #[cfg(unix)]
        {
            extern "C" {
                fn clock_gettime(clock: i32, to: *mut [std::ffi::c_long; 2]) -> i32;
            }
            let mut t = [0; 2];
            // SAFETY: a `timespec` is two of these; 7 is CLOCK_BOOTTIME.
            unsafe { clock_gettime(7, &mut t) };
            Moment(std::time::Duration::new(t[0] as u64, t[1] as u32))
        }
    }
    pub fn elapsed(self) -> std::time::Duration {
        Moment::now().0.saturating_sub(self.0)
    }
}

/// Text in an old encoding, read with the tables of the system's C library. `None` if it has none for `name`.
pub fn recode(b: &[u8], name: &str) -> Option<String> {
    #[cfg(windows)]
    return recode_win(b, name);
    #[cfg(unix)]
    recode_unix(b, name)
}

#[cfg(unix)]
fn recode_unix(b: &[u8], name: &str) -> Option<String> {
    use std::ffi::{c_char, c_void, CString};
    extern "C" {
        fn iconv_open(to: *const c_char, from: *const c_char) -> *mut c_void;
        fn iconv(c: *mut c_void, from: *mut *const u8, n: *mut usize, to: *mut *mut u8, room: *mut usize) -> usize;
        fn iconv_close(c: *mut c_void) -> i32;
    }
    let name = CString::new(name).ok()?;
    // SAFETY: both names end with a zero.
    let c = unsafe { iconv_open(c"UTF-8".as_ptr(), name.as_ptr()) };
    if c as isize == -1 {
        return None;
    }
    let (mut from, mut n) = (b.as_ptr(), b.len());
    let mut out: Vec<u8> = Vec::with_capacity(b.len() + b.len() / 2 + 16);
    while n > 0 {
        out.reserve(16);
        let mut room = out.capacity() - out.len();
        let all = room;
        // SAFETY: it reads at most `n` bytes and writes at most `room` into the free part, and says how many.
        let r = unsafe {
            let mut to = out.as_mut_ptr().add(out.len());
            let r = iconv(c, &mut from, &mut n, &mut to, &mut room);
            out.set_len(out.len() + all - room);
            r
        };
        const E2BIG: i32 = 7;
        if r != usize::MAX {
            break;
        } else if std::io::Error::last_os_error().raw_os_error() == Some(E2BIG) {
            out.reserve(n * 2);
        } else if n > 0 {
            // No letter starts with this byte, or it is cut off.
            out.extend("\u{fffd}".as_bytes());
            // SAFETY: there are `n` bytes left.
            (from, n) = (unsafe { from.add(1) }, n - 1);
        }
    }
    // SAFETY: opened above.
    unsafe { iconv_close(c) };
    Some(String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// A panic in one thing must not take the thread with it that does many.
pub fn calm(f: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
}

#[cfg(windows)]
fn recode_win(b: &[u8], name: &str) -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn MultiByteToWideChar(cp: u32, flags: u32, src: *const u8, len: i32, dst: *mut u16, cap: i32) -> i32;
    }
    let lower = name.trim().to_ascii_lowercase();
    let n = lower.as_str();
    let cp: u32 = match n {
        "utf-8" | "utf8" => 65001,
        "utf-16" | "utf-16le" => 1200,
        "iso-8859-1" | "latin1" | "latin-1" | "l1" => 28591,
        "windows-1252" | "cp1252" => 1252,
        "shift-jis" | "shift_jis" | "sjis" => 932,
        "gbk" | "gb2312" => 936,
        "big5" => 950,
        "euc-kr" | "euc_kr" => 949,
        _ => n.strip_prefix("windows-").or_else(|| n.strip_prefix("cp")).and_then(|d| d.parse().ok()).unwrap_or(1252),
    };
    if b.is_empty() {
        return Some(String::new());
    }
    let len = b.len().min(i32::MAX as usize) as i32;
    // SAFETY: `b` has `len` bytes; a null destination with capacity 0 asks for the needed length.
    let need = unsafe { MultiByteToWideChar(cp, 0, b.as_ptr(), len, std::ptr::null_mut(), 0) };
    if need <= 0 {
        return None;
    }
    let mut w = vec![0u16; need as usize];
    // SAFETY: `w` has room for `need` UTF-16 units and `b` has `len` bytes.
    let got = unsafe { MultiByteToWideChar(cp, 0, b.as_ptr(), len, w.as_mut_ptr(), need) };
    if got <= 0 {
        return None;
    }
    w.truncate(got as usize);
    Some(String::from_utf16_lossy(&w))
}

/// Lets other threads go first from now on. For work that nobody waits for.
pub fn step_back() {
    #[cfg(unix)]
    {
        extern "C" {
            fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        }
        // SAFETY: only changes a number; 0, 0 stands for the calling thread on Linux.
        unsafe { setpriority(0, 0, 10) };
    }
}

/// Whether `GRAVITON_LOG` asks for this kind of messages.
pub fn logs(what: &str) -> bool {
    std::env::var("GRAVITON_LOG").is_ok_and(|v| v.contains(what))
}

/// Runs `f`. With `GRAVITON_LOG=time`, steps that take 2 ms or more are printed.
pub fn timed<T>(what: impl std::fmt::Display, f: impl FnOnce() -> T) -> T {
    static START: std::sync::OnceLock<Option<std::time::Instant>> = std::sync::OnceLock::new();
    let Some(start) = START.get_or_init(|| std::env::var("GRAVITON_LOG").is_ok_and(|v| v.contains("time")).then(std::time::Instant::now)) else { return f() };
    let t = std::time::Instant::now();
    let r = f();
    if t.elapsed().as_millis() > 1 {
        eprintln!("time {:>6} {:>5} ms  {what:.110}", (t - *start).as_millis(), t.elapsed().as_millis());
    }
    r
}

static MARKS: std::sync::Mutex<Vec<(std::time::Instant, String)>> = std::sync::Mutex::new(vec![]);

/// Notes when something happened, for the timeline of the test driver.
pub fn mark(what: impl FnOnce() -> String) {
    if TIMELINE.load(std::sync::atomic::Ordering::Relaxed) {
        MARKS.lock().unwrap().push((std::time::Instant::now(), what()));
    }
}
pub static TIMELINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn marks() -> Vec<(std::time::Instant, String)> {
    std::mem::take(&mut MARKS.lock().unwrap())
}
