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
#[cfg(unix)]
pub fn many_files() {
    extern "C" {
        fn getrlimit(what: i32, l: *mut [u64; 2]) -> i32;
        fn setrlimit(what: i32, l: *const [u64; 2]) -> i32;
    }
    // RLIMIT_NOFILE. A Mac refuses more than OPEN_MAX, even if it says that there is no limit.
    const WHAT: i32 = if cfg!(target_os = "linux") { 7 } else { 8 };
    const MOST: u64 = if cfg!(target_os = "macos") { 10240 } else { 1 << 16 };
    let mut l = [0; 2];
    // SAFETY: `l` is a `struct rlimit`: what counts now and the most there can be.
    unsafe {
        if getrlimit(WHAT, &mut l) == 0 {
            l[0] = l[1].min(MOST).max(l[0]);
            setrlimit(WHAT, &l);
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
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(file: *mut std::ffi::c_void, how: *const std::ffi::c_void, prot: u32, high: u32, low: u32, name: *const u16) -> *mut std::ffi::c_void;
    fn MapViewOfFile(map: *mut std::ffi::c_void, how: u32, high: u32, low: u32, len: usize) -> *mut std::ffi::c_void;
    fn UnmapViewOfFile(at: *const std::ffi::c_void) -> i32;
    fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
}

impl Bytes {
    /// Maps a file that nobody is going to replace: Windows refuses that as long as it is mapped.
    pub fn map(file: &std::path::Path) -> Option<Bytes> {
        Bytes::keep(&std::fs::File::open(file).ok()?)
    }
    /// The same with one that is open.
    #[cfg(unix)]
    fn keep(f: &std::fs::File) -> Option<Bytes> {
        Bytes::of(f)
    }
    /// The same with one that is open.
    #[cfg(windows)]
    pub fn keep(f: &std::fs::File) -> Option<Bytes> {
        use std::os::windows::io::AsRawHandle;
        let len = f.metadata().ok()?.len() as usize;
        if len == 0 {
            return None;
        }
        // SAFETY: a new read-only view of a file that is open; PAGE_READONLY=2, FILE_MAP_READ=4. The
        // view keeps what it needs, so both handles can be closed.
        let p = unsafe {
            let m = CreateFileMappingW(f.as_raw_handle(), std::ptr::null(), 2, 0, 0, std::ptr::null());
            if m.is_null() {
                return None;
            }
            let p = MapViewOfFile(m, 4, 0, 0, len);
            CloseHandle(m);
            p
        };
        (!p.is_null()).then_some(Bytes::Map(p, len))
    }
    /// The content of an open file: mapped, or a copy on Windows.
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
        if let Bytes::Map(p, _n) = self {
            // SAFETY: nothing borrows from it any more.
            #[cfg(unix)]
            unsafe {
                munmap(*p, *_n)
            };
            // SAFETY: the same.
            #[cfg(windows)]
            unsafe {
                UnmapViewOfFile(*p)
            };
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
            // The performance counter behind `Instant` goes on during sleep there.
            static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            // Not from zero, so that there are times before the first one.
            Moment(std::time::Duration::from_secs(1 << 20) + START.get_or_init(std::time::Instant::now).elapsed())
        }
        #[cfg(unix)]
        {
            extern "C" {
                fn clock_gettime(clock: i32, to: *mut [std::ffi::c_long; 2]) -> i32;
            }
            // CLOCK_BOOTTIME, and CLOCK_MONOTONIC on a Mac.
            const CLOCK: i32 = if cfg!(target_os = "linux") { 7 } else { 6 };
            let mut t = [0; 2];
            // SAFETY: a `timespec` is two of these.
            unsafe { clock_gettime(CLOCK, &mut t) };
            Moment(std::time::Duration::new(t[0] as u64, t[1] as u32))
        }
    }
    pub fn elapsed(self) -> std::time::Duration {
        Moment::now().0.saturating_sub(self.0)
    }
}

/// Text in an old encoding, read with the tables of the system's C library. `None` if it has none for `name`.
pub fn recode(b: &[u8], name: &str) -> Option<String> {
    // A page picks the number of a code page. Only those are read that are the same on every system and
    // keep ASCII as it is: 0 to 3 stand for whatever this system is set to, and in others, like those of
    // EBCDIC, bytes that look harmless to the server are tags.
    if name.strip_prefix("CP").is_some_and(|n| !matches!(n.parse::<u32>(), Ok(437 | 720 | 737 | 775 | 819 | 850 | 852 | 855 | 857 | 858 | 860..=866 | 869 | 874 | 932 | 936 | 949 | 950 | 1250..=1258))) {
        return None;
    }
    #[cfg(windows)]
    return recode_win(b, name);
    #[cfg(unix)]
    recode_unix(b, name)
}

#[cfg(unix)]
fn recode_unix(b: &[u8], name: &str) -> Option<String> {
    use std::ffi::{c_char, c_void, CString};
    #[cfg_attr(not(target_os = "linux"), link(name = "iconv"))]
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
    // The names are those of `old_name` in `net`.
    if let "UTF-16LE" | "UTF-16BE" = name {
        // There is no code page for these.
        let read = if name.ends_with("LE") { u16::from_le_bytes } else { u16::from_be_bytes };
        let mut s = String::from_utf16_lossy(&b.chunks_exact(2).map(|c| read([c[0], c[1]])).collect::<Vec<_>>());
        s.extend((b.len() % 2 == 1).then_some('\u{fffd}'));
        return Some(s);
    }
    let cp: u32 = match name {
        "GB18030" => 54936,
        "BIG5-HKSCS" => 950,
        "EUC-JP-MS" => 20932,
        "ISO-2022-JP" => 50220,
        "KOI8-R" => 20866,
        "KOI8-U" => 21866,
        "MACINTOSH" => 10000,
        "MAC-CYRILLIC" => 10007,
        // Windows has no 10, 14 and 16.
        _ => match (name.strip_prefix("CP"), name.strip_prefix("ISO-8859-")) {
            (Some(n), _) => n.parse().ok()?,
            (_, Some(n)) => 28590 + n.parse::<u32>().ok().filter(|n| (1..=15).contains(n))?,
            _ => return None,
        },
    };
    if b.is_empty() {
        return Some(String::new());
    }
    let read = |b: &[u8], flags: u32| {
        let len = i32::try_from(b.len()).ok()?;
        // SAFETY: `b` has `len` bytes; a null destination with capacity 0 asks for the needed length.
        let need = unsafe { MultiByteToWideChar(cp, flags, b.as_ptr(), len, std::ptr::null_mut(), 0) };
        let mut w = vec![0u16; usize::try_from(need).ok().filter(|n| *n > 0)?];
        // SAFETY: `w` has room for `need` UTF-16 units and `b` has `len` bytes.
        let got = unsafe { MultiByteToWideChar(cp, flags, b.as_ptr(), len, w.as_mut_ptr(), need) };
        w.truncate(usize::try_from(got).ok()?);
        Some(String::from_utf16_lossy(&w))
    };
    // Where a letter can have several bytes, some that are none would become a letter that nobody has written.
    const STRICT: u32 = 8;
    if !matches!(cp, 932 | 936 | 949 | 950 | 20932 | 51949 | 54936) {
        return read(b, 0);
    }
    if let Some(s) = read(b, STRICT) {
        return Some(s);
    }
    // No letter has the end of a line in it.
    let mut out = String::with_capacity(b.len() * 2);
    for line in b.split_inclusive(|c| *c == b'\n') {
        if let Some(s) = read(line, STRICT) {
            out += &s;
            continue;
        }
        let mut l = line;
        while !l.is_empty() {
            match (1..=l.len().min(4)).find_map(|n| Some((n, read(&l[..n], STRICT)?))) {
                Some((n, s)) => (out, l) = (out + &s, &l[n..]),
                // No letter starts with this byte, or it is cut off.
                None => (out, l) = (out + "\u{fffd}", &l[1..]),
            }
        }
    }
    Some(out)
}

/// Lets other threads go first from now on. For work that nobody waits for.
pub fn step_back() {
    #[cfg(target_os = "linux")]
    {
        extern "C" {
            fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        }
        // SAFETY: only changes a number; 0, 0 stands for the calling thread on Linux.
        unsafe { setpriority(0, 0, 10) };
    }
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, less: i32) -> i32;
        }
        // SAFETY: only changes the calling thread; 0x11 is QOS_CLASS_UTILITY.
        unsafe { pthread_set_qos_class_self_np(0x11, 0) };
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(t: *mut std::ffi::c_void, prio: i32) -> i32;
        }
        // SAFETY: only changes the calling thread; -1 is THREAD_PRIORITY_BELOW_NORMAL.
        unsafe { SetThreadPriority(GetCurrentThread(), -1) };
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
