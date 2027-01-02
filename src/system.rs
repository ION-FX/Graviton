//! What only the system knows: how much memory there is, what it is called, and the time zones. Each
//! system has its own way to ask.

use std::fs::File;
use std::path::Path;

/// Memory of this process, in bytes, and the most that it has ever been.
pub fn memory() -> (usize, usize) {
    os::memory().unwrap_or_default()
}
/// Memory of the computer in MB: what programs can still get, and all of it.
pub fn computer_mb() -> (f64, f64) {
    os::computer().map_or((0., 0.), |(free, all)| (free as f64 / 1048576., all as f64 / 1048576.))
}
/// Keeps the computer on, and its screen if `screen` says so, until somebody says otherwise on the same thread. Returns
/// whether this system lets Graviton do that.
pub fn keep_awake(on: bool, screen: bool) -> bool {
    #[cfg(windows)]
    return os::keep_awake(on, screen);
    #[cfg(not(windows))]
    return !(on || screen);
}
/// For how long nobody has used the keyboard or the mouse of this computer, if the system says that.
pub fn idle() -> Option<std::time::Duration> {
    #[cfg(windows)]
    return os::idle();
    #[cfg(not(windows))]
    None
}
/// Like `Windows 11 (build 26100)`.
pub fn name() -> String {
    os::name().unwrap_or_else(|| std::env::consts::OS.into())
}
#[cfg(windows)]
pub use os::{careful, console, memory_of, tell, zone_name, zone_offset, zone_of_user, zones};

/// What pages are told that the user reads, the best first. Empty until somebody says otherwise.
static SPOKEN: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(vec![]);
/// Languages that the user reads, as in `sv-SE`.
pub fn languages() -> Vec<String> {
    let l = SPOKEN.read().unwrap();
    if l.is_empty() { vec!["en-US".into(), "en".into()] } else { l.clone() }
}
pub fn speak(l: Vec<String>) {
    *SPOKEN.write().unwrap() = l;
}
/// Goes by what the user has told the system.
pub fn speak_like_the_system() {
    speak(spread(&os::languages()));
}
/// For the header of a request: `sv-SE,sv;q=0.9`.
pub fn accepted() -> String {
    let all = languages();
    let one = |(i, l): (usize, &String)| if i == 0 { l.clone() } else { format!("{l};q=0.{}", 10 - i.min(9)) };
    all.iter().enumerate().map(one).collect::<Vec<_>>().join(",")
}
/// Names of languages as systems write them, with `sv` after all kinds of Swedish. English is always there, as pages
/// have that most often.
pub fn spread(names: &[String]) -> Vec<String> {
    let clean = |n: &String| {
        let n = n.split(['.', '@']).next()?.replace('_', "-");
        let fits = n.split('-').all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()));
        (fits && n.len() < 24 && n.split('-').next().is_some_and(|p| (2..=3).contains(&p.len()))).then_some(n)
    };
    let mut all: Vec<String> = names.iter().filter_map(clean).take(4).collect();
    if !all.iter().any(|l| base(l) == "en") {
        all.push("en-US".into());
    }
    let mut out: Vec<String> = vec![];
    for (i, l) in all.iter().enumerate() {
        let more = all.get(i + 1).filter(|n| base(n) == base(l)).is_none().then(|| base(l).to_string());
        for l in std::iter::once(l.clone()).chain(more) {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    out
}
fn base(l: &str) -> &str {
    l.split('-').next().unwrap_or(l)
}
/// What programs on Unix go by, in the order of what counts more.
#[cfg(unix)]
pub fn named_languages() -> Vec<String> {
    let of = |n| std::env::var(n).ok().filter(|v| !v.is_empty());
    let l = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(of).unwrap_or_default();
    // A list with others that will do, which does not count for those who have said nothing else.
    let more = of("LANGUAGE").filter(|_| !l.is_empty() && l != "C" && !l.starts_with("C.") && l != "POSIX").unwrap_or_default();
    more.split(':').chain([l.as_str()]).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// The numbers of errors that say that the disk is full, or the user's part of it.
pub const FULL: &[i32] = if cfg!(windows) { &[112, 39, 1295] } else if cfg!(target_os = "macos") { &[28, 69] } else { &[28, 122] };
/// The number of the error that says that a file is too large for its disk.
pub const TOO_LARGE: i32 = if cfg!(windows) { 223 } else { 27 };

/// Bytes that are free where this folder is.
pub fn free_space(dir: &Path) -> Option<u64> {
    os::free_space(dir)
}
/// How much room on the disk a file takes, which is less than its length if it has holes.
pub fn room(f: &File) -> u64 {
    os::room(f).or_else(|| Some(f.metadata().ok()?.len())).unwrap_or(0)
}
/// Gives room back that is in the middle of a file. Not every file system can do that, and none has to.
pub fn hole(f: &File, at: u64, n: u64) {
    os::hole(f, at, n)
}
/// A file without a name, which is gone when it is closed.
pub fn unnamed_file() -> std::io::Result<File> {
    os::unnamed_file()
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    pub use super::named_languages as languages;
    use std::ffi::{c_char, CString};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    extern "C" {
        fn statvfs(path: *const c_char, to: *mut u64) -> i32;
        fn memfd_create(name: *const c_char, flags: u32) -> i32;
        fn fallocate(fd: i32, mode: i32, from: i64, n: i64) -> i32;
    }
    pub fn free_space(dir: &Path) -> Option<u64> {
        let p = CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut b = [0u64; 32];
        // SAFETY: the structure is smaller than that. It has the size of blocks at 1, and at 4 how many are free.
        (unsafe { statvfs(p.as_ptr(), b.as_mut_ptr()) } == 0).then(|| b[1].saturating_mul(b[4]))
    }
    pub fn room(f: &File) -> Option<u64> {
        Some(f.metadata().ok()?.blocks() * 512)
    }
    pub fn hole(f: &File, at: u64, n: u64) {
        // SAFETY: a plain system call. 3: the length of the file stays.
        unsafe { fallocate(f.as_raw_fd(), 3, at as i64, n as i64) };
    }
    pub fn unnamed_file() -> std::io::Result<File> {
        // SAFETY: a plain system call, and the file is ours.
        Ok(match unsafe { memfd_create(c"database".as_ptr(), 1) } {
            -1 => return Err(std::io::Error::last_os_error()),
            fd => unsafe { File::from_raw_fd(fd) },
        })
    }
    /// A value in KB from a file with a name and a value in each line.
    fn kb(text: &str, k: &str) -> Option<u64> {
        text.lines().find_map(|l| l.strip_prefix(k)?.trim().split(' ').next()?.parse().ok())
    }
    pub fn memory() -> Option<(usize, usize)> {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        Some((kb(&s, "VmRSS:")? as usize * 1024, kb(&s, "VmHWM:")? as usize * 1024))
    }
    pub fn computer() -> Option<(u64, u64)> {
        let s = std::fs::read_to_string("/proc/meminfo").ok()?;
        Some((kb(&s, "MemAvailable:")? * 1024, kb(&s, "MemTotal:")? * 1024))
    }
    pub fn name() -> Option<String> {
        let s = std::fs::read_to_string("/etc/os-release").ok()?;
        Some(s.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?.trim_matches('"').into())
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;
    pub use super::named_languages as languages;
    use std::ffi::{c_char, c_ulong, c_void, CStr, CString};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    extern "C" {
        fn statvfs(path: *const c_char, to: *mut Space) -> i32;
        fn fcntl(fd: i32, what: i32, ...) -> i32;
        static mach_task_self_: u32;
        fn task_info(task: u32, what: u32, to: *mut u32, words: *mut u32) -> i32;
        fn sysctlbyname(name: *const std::ffi::c_char, to: *mut c_void, len: *mut usize, new: *const c_void, n: usize) -> i32;
    }
    /// The start of `struct statvfs`, and more room than the rest needs.
    #[repr(C)]
    #[derive(Default)]
    struct Space {
        block: c_ulong,
        part: c_ulong,
        blocks: u32,
        free: u32,
        available: u32,
        rest: [u64; 16],
    }
    pub fn free_space(dir: &Path) -> Option<u64> {
        let p = CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut s = Space::default();
        // SAFETY: the structure is not longer than this.
        (unsafe { statvfs(p.as_ptr(), &mut s) } == 0).then(|| (s.part as u64).saturating_mul(s.available as u64))
    }
    pub fn room(f: &File) -> Option<u64> {
        Some(f.metadata().ok()?.blocks() * 512)
    }
    pub fn hole(f: &File, at: u64, n: u64) {
        /// `struct fpunchhole`.
        #[repr(C)]
        struct Hole {
            flags: [u32; 2],
            at: i64,
            n: i64,
        }
        const F_PUNCHHOLE: i32 = 99;
        // Only whole blocks of the file system.
        let (from, to) = (at.next_multiple_of(4096), (at + n) / 4096 * 4096);
        if from < to {
            // SAFETY: a plain system call.
            unsafe { fcntl(f.as_raw_fd(), F_PUNCHHOLE, &Hole { flags: [0; 2], at: from as i64, n: (to - from) as i64 }) };
        }
    }
    pub fn unnamed_file() -> std::io::Result<File> {
        use std::os::unix::fs::OpenOptionsExt;
        static NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!("graviton-{}-{}", std::process::id(), NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let f = File::options().read(true).write(true).create_new(true).mode(0o600).open(&p)?;
        std::fs::remove_file(p)?;
        Ok(f)
    }
    fn sysctl(name: &CStr) -> Option<Vec<u8>> {
        let (mut b, mut n) = (vec![0u8; 256], 256);
        // SAFETY: the system writes at most `n` bytes and says how many.
        (unsafe { sysctlbyname(name.as_ptr(), b.as_mut_ptr().cast(), &mut n, std::ptr::null(), 0) } == 0).then(|| b.truncate(n))?;
        Some(b)
    }
    pub fn memory() -> Option<(usize, usize)> {
        // Virtual, resident and the most of that, and then times: MACH_TASK_BASIC_INFO.
        let (mut b, mut n) = ([0u32; 12], 12);
        // SAFETY: as above, with a length in words.
        let ok = unsafe { task_info(mach_task_self_, 20, b.as_mut_ptr(), &mut n) } == 0;
        let at = |i: usize| (b[i] as u64 | (b[i + 1] as u64) << 32) as usize;
        ok.then(|| (at(2), at(4)))
    }
    pub fn computer() -> Option<(u64, u64)> {
        let all = u64::from_le_bytes(sysctl(c"hw.memsize")?.try_into().ok()?);
        // In percent, which counts what the system can give away.
        let free = u32::from_le_bytes(sysctl(c"kern.memorystatus_level")?.try_into().ok()?);
        Some((all / 100 * free.min(100) as u64, all))
    }
    pub fn name() -> Option<String> {
        Some(format!("macOS {}", String::from_utf8_lossy(&sysctl(c"kern.osproductversion")?).trim_end_matches('\0')))
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::{c_char, c_void, CStr};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn GetUserPreferredUILanguages(how: u32, n: *mut u32, to: *mut u16, len: *mut u32) -> i32;
        fn K32GetProcessMemoryInfo(p: Handle, to: *mut Counters, size: u32) -> i32;
        fn GlobalMemoryStatusEx(to: *mut Status) -> i32;
        fn LoadLibraryExW(name: *const u16, file: Handle, how: u32) -> Handle;
        fn GetProcAddress(lib: Handle, name: *const u8) -> *mut c_void;
        fn SetErrorMode(mode: u32) -> u32;
        fn SetDllDirectoryW(dir: *const u16) -> i32;
        fn GetStdHandle(which: u32) -> Handle;
        fn SetStdHandle(which: u32, h: Handle) -> i32;
        fn AttachConsole(pid: u32) -> i32;
        fn GetTickCount() -> u32;
        fn SetThreadExecutionState(what: u32) -> u32;
        fn GetDiskFreeSpaceExW(dir: *const u16, for_user: *mut u64, all: *mut u64, free: *mut u64) -> i32;
        fn GetFileInformationByHandleEx(h: Handle, what: u32, to: *mut c_void, size: u32) -> i32;
        fn DeviceIoControl(h: Handle, what: u32, input: *const c_void, n: u32, out: *mut c_void, room: u32, got: *mut u32, over: *mut c_void) -> i32;
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(to: *mut Version) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: Handle, text: *const u16, title: *const u16, how: u32) -> i32;
        fn GetLastInputInfo(to: *mut Input) -> i32;
    }
    /// `LASTINPUTINFO`.
    #[repr(C)]
    struct Input {
        size: u32,
        at: u32,
    }
    /// `PROCESS_MEMORY_COUNTERS`.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        faults: u32,
        peak: usize,
        now: usize,
        others: [usize; 6],
    }
    /// `MEMORYSTATUSEX`.
    #[repr(C)]
    #[derive(Default)]
    struct Status {
        size: u32,
        load: u32,
        all: u64,
        free: u64,
        others: [u64; 5],
    }
    /// `OSVERSIONINFOW`.
    #[repr(C)]
    struct Version {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        pack: [u16; 128],
    }

    pub fn memory() -> Option<(usize, usize)> {
        let mut c = Counters { size: size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: the structures say how large they are, here and below.
        (unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.size) } != 0).then_some((c.now, c.peak))
    }
    /// How much another process has for itself.
    pub fn memory_of(p: &std::os::windows::io::OwnedHandle) -> Option<usize> {
        // `PROCESS_MEMORY_COUNTERS_EX2`, which older systems do not know, begins like `Counters`. That has what the
        // process has asked for, and the longer one how much of that is in memory.
        [(96, 10), (72, 7)].into_iter().find_map(|(size, at)| {
            let mut b = [size as u64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            // SAFETY: as above; the process is open.
            (unsafe { K32GetProcessMemoryInfo(p.as_raw_handle().cast(), b.as_mut_ptr().cast(), size) } != 0).then_some(b[at] as usize)
        })
    }
    pub fn keep_awake(on: bool, screen: bool) -> bool {
        // From now on, the system, the screen.
        let what = 0x8000_0000 | on as u32 | (on && screen) as u32 * 2;
        // SAFETY: it gets a number and returns one.
        unsafe { SetThreadExecutionState(what) != 0 }
    }
    pub fn idle() -> Option<std::time::Duration> {
        let mut i = Input { size: size_of::<Input>() as u32, at: 0 };
        // SAFETY: it only writes into `i`, which says how large it is; the other one only returns a number.
        let now = unsafe { (GetLastInputInfo(&mut i) != 0).then(|| GetTickCount()) }?;
        // Both start again after 49 days.
        Some(std::time::Duration::from_millis(now.wrapping_sub(i.at) as u64))
    }
    pub fn computer() -> Option<(u64, u64)> {
        let mut s = Status { size: size_of::<Status>() as u32, ..Default::default() };
        (unsafe { GlobalMemoryStatusEx(&mut s) } != 0).then_some((s.free, s.all))
    }
    pub fn name() -> Option<String> {
        let mut v = Version { size: size_of::<Version>() as u32, major: 0, minor: 0, build: 0, platform: 0, pack: [0; 128] };
        unsafe { RtlGetVersion(&mut v) };
        // Windows 11 still calls itself 10.
        let n = if v.build >= 22000 { 11 } else { v.major };
        Some(format!("Windows {n} (build {})", v.build))
    }

    pub fn free_space(dir: &Path) -> Option<u64> {
        let p: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let (mut mine, mut all, mut free) = (0, 0, 0);
        // SAFETY: the path ends with a zero.
        (unsafe { GetDiskFreeSpaceExW(p.as_ptr(), &mut mine, &mut all, &mut free) } != 0).then_some(mine)
    }
    pub fn room(f: &File) -> Option<u64> {
        const FILE_STANDARD_INFO: u32 = 1;
        // The room it takes, its length, and then what else there is to know.
        let mut b = [0u64; 3];
        // SAFETY: 24 bytes are the size of that structure.
        (unsafe { GetFileInformationByHandleEx(f.as_raw_handle().cast(), FILE_STANDARD_INFO, b.as_mut_ptr().cast(), 24) } != 0).then_some(b[0])
    }
    pub fn hole(f: &File, at: u64, n: u64) {
        const SET_SPARSE: u32 = 0x900c4;
        const SET_ZERO_DATA: u32 = 0x980c8;
        let (h, mut got, none) = (f.as_raw_handle().cast(), 0, std::ptr::null_mut());
        // SAFETY: from where to where, as two numbers of 64 bits. Files may only have holes if one has said so.
        unsafe {
            if DeviceIoControl(h, SET_SPARSE, none, 0, none, 0, &mut got, none) != 0 {
                DeviceIoControl(h, SET_ZERO_DATA, [at, at + n].as_ptr().cast(), 16, none, 0, &mut got, none);
            }
        }
    }
    pub fn unnamed_file() -> std::io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        static NO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        const TEMPORARY: u32 = 0x100;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let n = NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        // It has a name after all, but nobody else can open it.
        let p = std::env::temp_dir().join(format!("graviton-{}-{t}-{n}.tmp", std::process::id()));
        File::options().read(true).write(true).create_new(true).share_mode(0).attributes(TEMPORARY).custom_flags(DELETE_ON_CLOSE).open(p)
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    /// What has to be set before anything else happens.
    pub fn careful() {
        // SAFETY: only calls.
        unsafe {
            // No boxes for libraries or drives that are not there.
            SetErrorMode(1);
            // Libraries never come from the folder that this happens to be started in: that may be one with
            // downloads, where a file with the right name would run.
            SetDllDirectoryW([0].as_ptr());
        }
    }
    /// Has what is printed appear in the terminal that this was started from, if there is one: a program with
    /// windows does not get that by itself. Whoever wants to read the output has already said where it goes.
    pub fn console() {
        const OUT: u32 = -11i32 as u32;
        const ERR: u32 = -12i32 as u32;
        const PARENT: u32 = u32::MAX;
        // SAFETY: only calls. The file stays open for as long as the program runs.
        unsafe {
            if [OUT, ERR].iter().all(|h| GetStdHandle(*h).is_null()) && AttachConsole(PARENT) != 0 {
                if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open("CONOUT$") {
                    let h = std::os::windows::io::IntoRawHandle::into_raw_handle(f);
                    SetStdHandle(OUT, h.cast());
                    SetStdHandle(ERR, h.cast());
                }
            }
        }
    }
    /// Says why there is no window. Nobody would see it if it were only printed.
    pub fn tell(why: &str) {
        const ERROR: u32 = 0x10;
        // SAFETY: both texts end with a zero.
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(why).as_ptr(), wide("Graviton").as_ptr(), ERROR) };
    }

    // ------------------------------------------------------------ time zones

    /// The part of ICU for time zones, which Windows brings along.
    struct Icu {
        user: unsafe extern "C" fn(*mut u16, i32, *mut i32) -> i32,
        real: unsafe extern "C" fn(*const u16, i32, *mut u16, i32, *mut i8, *mut i32) -> i32,
        open: unsafe extern "C" fn(*const u16, i32, *const c_char, i32, *mut i32) -> *mut c_void,
        close: unsafe extern "C" fn(*mut c_void),
        set: unsafe extern "C" fn(*mut c_void, f64, *mut i32),
        get: unsafe extern "C" fn(*mut c_void, i32, *mut i32) -> i32,
        name: unsafe extern "C" fn(*mut c_void, i32, *const c_char, *mut u16, i32, *mut i32) -> i32,
        list: unsafe extern "C" fn(i32, *const c_char, *const i32, *mut i32) -> *mut c_void,
        next: unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> *const c_char,
        end: unsafe extern "C" fn(*mut c_void),
    }
    fn icu() -> Option<&'static Icu> {
        static ICU: OnceLock<Option<Icu>> = OnceLock::new();
        ICU.get_or_init(|| {
            const FROM_SYSTEM: u32 = 0x800;
            // SAFETY: a library of the system, with the functions as its documentation has them.
            unsafe {
                let l = Some(LoadLibraryExW(wide("icu.dll").as_ptr(), std::ptr::null_mut(), FROM_SYSTEM)).filter(|l| !l.is_null())?;
                macro_rules! f {
                    ($n:literal) => {
                        std::mem::transmute(Some(GetProcAddress(l, $n.as_ptr().cast())).filter(|p| !p.is_null())?)
                    };
                }
                Some(Icu {
                    user: f!(c"ucal_getDefaultTimeZone"),
                    real: f!(c"ucal_getCanonicalTimeZoneID"),
                    open: f!(c"ucal_open"),
                    close: f!(c"ucal_close"),
                    set: f!(c"ucal_setMillis"),
                    get: f!(c"ucal_get"),
                    name: f!(c"ucal_getTimeZoneDisplayName"),
                    list: f!(c"ucal_openTimeZoneIDEnumeration"),
                    next: f!(c"uenum_next"),
                    end: f!(c"uenum_close"),
                })
            }
        })
        .as_ref()
    }

    pub fn languages() -> Vec<String> {
        const NAMES: u32 = 8;
        let (mut n, mut b) = (0u32, [0u16; 512]);
        let mut len = b.len() as u32;
        // SAFETY: writes no more than it has room for.
        if unsafe { GetUserPreferredUILanguages(NAMES, &mut n, b.as_mut_ptr(), &mut len) } == 0 {
            return vec![];
        }
        b.split(|c| *c == 0).take(n as usize).map(String::from_utf16_lossy).collect()
    }
    pub fn zone_of_user() -> Option<String> {
        let (i, mut b, mut e) = (icu()?, [0u16; 128], 0);
        // SAFETY: it writes at most as much as there is room for. Above 0 is an error.
        let n = unsafe { (i.user)(b.as_mut_ptr(), 128, &mut e) };
        (e <= 0).then(|| String::from_utf16_lossy(&b[..n.clamp(0, 128) as usize]))
    }
    /// A calendar for a zone. ICU's are only for one thread.
    struct Cal(*mut c_void);
    impl Cal {
        fn new(zone: &str) -> Option<Cal> {
            let (i, z) = (icu()?, wide(zone));
            let (n, mut b, mut real, mut e) = (z.len() as i32 - 1, [0u16; 128], 0, 0);
            // SAFETY: as above.
            unsafe {
                // It takes any name, and has UTC for those that it does not know.
                (i.real)(z.as_ptr(), n, b.as_mut_ptr(), 128, &mut real, &mut e);
                const GREGORIAN: i32 = 1;
                let c = if e <= 0 && real != 0 { (i.open)(z.as_ptr(), n, c"en".as_ptr(), GREGORIAN, &mut e) } else { std::ptr::null_mut() };
                (e <= 0 && !c.is_null()).then_some(Cal(c))
            }
        }
        fn offset(&self, ms: f64) -> Option<f64> {
            const ZONE_OFFSET: i32 = 15;
            const DST_OFFSET: i32 = 16;
            let (i, mut e) = (icu()?, 0);
            // SAFETY: the calendar is open.
            let n = unsafe {
                (i.set)(self.0, ms, &mut e);
                (i.get)(self.0, ZONE_OFFSET, &mut e) + (i.get)(self.0, DST_OFFSET, &mut e)
            };
            (e <= 0).then_some(n as f64 / 60000.)
        }
        /// Such as `Central European Summer Time`.
        fn name(&self, ms: f64) -> Option<String> {
            const DST_OFFSET: i32 = 16;
            const NAME: i32 = 0;
            const NAME_IN_SUMMER: i32 = 2;
            let (i, mut b, mut e) = (icu()?, [0u16; 128], 0);
            // SAFETY: the calendar is open, and it writes at most as much as there is room for.
            let n = unsafe {
                (i.set)(self.0, ms, &mut e);
                let which = if (i.get)(self.0, DST_OFFSET, &mut e) != 0 { NAME_IN_SUMMER } else { NAME };
                (i.name)(self.0, which, c"en_US".as_ptr(), b.as_mut_ptr(), 128, &mut e)
            };
            (e <= 0).then(|| String::from_utf16_lossy(&b[..n.clamp(0, 128) as usize]))
        }
    }
    impl Drop for Cal {
        fn drop(&mut self) {
            // SAFETY: closed once.
            icu().into_iter().for_each(|i| unsafe { (i.close)(self.0) });
        }
    }
    /// Offset from UTC in minutes at a time in milliseconds.
    pub fn zone_offset(zone: &str, ms: f64) -> Option<f64> {
        with_zone(zone, |c| c.offset(ms))
    }
    /// What it is called then, in English.
    pub fn zone_name(zone: &str, ms: f64) -> Option<String> {
        with_zone(zone, |c| c.name(ms))
    }
    fn with_zone<T>(zone: &str, f: impl FnOnce(&Cal) -> Option<T>) -> Option<T> {
        thread_local!(static CACHE: RefCell<HashMap<String, Option<Cal>>> = Default::default());
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if !c.contains_key(zone) {
                // Pages may ask for any names.
                if c.len() >= 64 {
                    c.clear();
                }
                c.insert(zone.into(), Cal::new(zone));
            }
            f(c[zone].as_ref()?)
        })
    }
    pub fn zones() -> Vec<String> {
        const REAL_PLACES: i32 = 2;
        let Some(i) = icu() else { return vec![] };
        let (mut out, mut e) = (vec![], 0);
        // SAFETY: each name is copied before the next one is asked for.
        unsafe {
            let l = (i.list)(REAL_PLACES, std::ptr::null(), std::ptr::null(), &mut e);
            while e <= 0 && !l.is_null() {
                let z = (i.next)(l, std::ptr::null_mut(), &mut e);
                if z.is_null() {
                    break;
                }
                out.push(CStr::from_ptr(z).to_string_lossy().into_owned());
            }
            if !l.is_null() {
                (i.end)(l);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn languages_in_order() {
        let of = |l: &[&str]| super::spread(&l.iter().map(|l| l.to_string()).collect::<Vec<_>>()).join(" ");
        assert_eq!(of(&["sv-SE"]), "sv-SE sv en-US en");
        assert_eq!(of(&["de_AT.UTF-8", "de", "en_GB"]), "de-AT de en-GB en");
        assert_eq!(of(&["zh-Hans-CN", "zh-TW"]), "zh-Hans-CN zh-TW zh en-US en");
        assert_eq!(of(&[]), "en-US en");
        // What is no language does not get into a header.
        assert_eq!(of(&["C", "POSIX", "sv\r\nX: y", "", "a b", "fi@euro"]), "fi en-US en");
        assert_eq!(super::accepted(), "en-US,en;q=0.9");
    }
    #[test]
    fn the_system_answers() {
        let ((now, most), (free, all)) = (super::memory(), super::computer_mb());
        assert!(now > 1 << 20 && most >= now && now < 1 << 36, "{now} {most}");
        assert!(free > 0. && free < all && all > 512., "{free} {all}");
        assert!(super::name().len() > 5, "{}", super::name());
    }
    #[test]
    fn files_with_holes() {
        use std::io::{Read, Seek, SeekFrom, Write};
        let dir = std::env::temp_dir();
        assert!(super::free_space(&dir).is_some_and(|n| n > 1 << 20) && super::free_space(&dir.join("is-not-there")).is_none());
        let mut f = super::unnamed_file().unwrap();
        f.write_all(&vec![7; 4 << 20]).unwrap();
        f.sync_all().unwrap();
        let before = super::room(&f);
        super::hole(&f, 1 << 20, 2 << 20);
        f.sync_all().unwrap();
        let after = super::room(&f);
        assert!(before >= 4 << 20 && after < 3 << 20, "{before} {after}");
        // The rest is as it was.
        let mut b = vec![];
        f.seek(SeekFrom::Start(0)).unwrap();
        f.read_to_end(&mut b).unwrap();
        assert!(b.len() == 4 << 20 && b.iter().enumerate().all(|(i, x)| *x == if i >> 20 == 1 || i >> 20 == 2 { 0 } else { 7 }));
    }
}
