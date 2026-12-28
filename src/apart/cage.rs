//! Starts the processes of tabs on Windows. Every one is this program once more, which finds its line to the
//! browser on its command line. What else it has to know comes over that.
use super::line::End;
use super::pipe;
use std::ffi::{c_void, OsStr, OsString};
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type Handle = *mut c_void;
/// `STARTUPINFOEXW`
#[repr(C)]
struct Info {
    size: u32,
    /// The second one is the name of a desktop.
    texts: [*mut u16; 3],
    /// The last ones are flags.
    numbers: [u32; 8],
    words: [u16; 2],
    more: *mut u8,
    std: [Handle; 3],
    extra: Handle,
}
/// `PROCESS_INFORMATION`
#[repr(C)]
struct New {
    process: Handle,
    thread: Handle,
    ids: [u32; 2],
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateProcessW(exe: *const u16, line: *mut u16, p: *const c_void, t: *const c_void, inherit: i32, flags: u32, env: *const u16, dir: *const u16, info: *const Info, new: *mut New) -> i32;
    fn InitializeProcThreadAttributeList(l: Handle, n: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(l: Handle, flags: u32, what: usize, v: *const c_void, n: usize, old: Handle, got: *mut usize) -> i32;
    fn DeleteProcThreadAttributeList(l: Handle);
    fn CreateJobObjectW(safe: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(j: Handle, what: u32, v: *const c_void, n: u32) -> i32;
    fn AssignProcessToJobObject(j: Handle, p: Handle) -> i32;
    fn ResumeThread(t: Handle) -> u32;
    fn TerminateProcess(p: Handle, code: u32) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn SetHandleInformation(h: Handle, mask: u32, flags: u32) -> i32;
    fn GetFileType(h: Handle) -> u32;
    fn QueryPerformanceCounter(t: *mut i64) -> i32;
    fn QueryPerformanceFrequency(f: *mut i64) -> i32;
}

/// The process of a tab. It ends when this is dropped, and also when the browser does.
pub struct Child {
    pub process: OwnedHandle,
    _job: OwnedHandle,
}
impl Child {
    /// Gives it a little time to end by itself.
    pub fn end(self) {
        const LONG: u32 = 2000;
        let wait = move || {
            // SAFETY: the handle is open.
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), LONG) };
        };
        let _ = std::thread::Builder::new().name("tab-end".into()).stack_size(64 << 10).spawn(wait);
    }
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn ok(r: i32) -> Result<()> {
    if r != 0 { Ok(()) } else { Err(Error::last_os_error()) }
}
/// # Safety
/// It has to be a new handle, or null.
unsafe fn own(h: Handle) -> Result<OwnedHandle> {
    if h.is_null() { Err(Error::last_os_error()) } else { Ok(OwnedHandle::from_raw_handle(h)) }
}

/// The variables that a tab needs. The others are nobody's business: people keep passwords and keys in there.
fn variables() -> Vec<(&'static str, OsString)> {
    const NEEDED: [&str; 6] = ["GRAVITON_LINK", "GRAVITON_LOG", "RUST_BACKTRACE", "SystemDrive", "SystemRoot", "windir"];
    let mut l: Vec<_> = NEEDED.into_iter().filter_map(|n| Some((n, std::env::var_os(n)?))).collect();
    // Where the FFmpeg of the user is, if there is one.
    let dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).filter(|d| crate::media::av::is_in(d)).collect::<Vec<_>>());
    l.extend(dirs.filter(|d| !d.is_empty()).and_then(|d| Some(("PATH", std::env::join_paths(d).ok()?))));
    l.sort_by_key(|v| v.0.to_ascii_uppercase());
    l
}

/// Starts this program with these arguments, which gets these handles and nothing else. What it prints goes to `out`.
fn launch(args: &str, env: &[(&str, OsString)], give: &[&OwnedHandle], out: Option<&OwnedHandle>) -> Result<Child> {
    const HANDLES: usize = 0x20002;
    const INHERIT: u32 = 1;
    const USE_STD: u32 = 0x100;
    const SUSPENDED: u32 = 4;
    const UNICODE: u32 = 0x400;
    const EXTRA: u32 = 0x80000;
    let exe = std::env::current_exe()?;
    let mut line: Vec<u16> = [OsStr::new("\""), exe.as_os_str(), OsStr::new("\" "), OsStr::new(args)].iter().flat_map(|s| s.encode_wide()).chain([0]).collect();
    let mut block: Vec<u16> = env.iter().flat_map(|(k, v)| [OsStr::new(k), OsStr::new("="), v].into_iter().flat_map(OsStr::encode_wide).chain([0]).collect::<Vec<_>>()).collect();
    block.extend([0, 0]);
    // Whatever folder this was started in is not to be kept busy.
    let dir = std::env::var_os("SystemRoot").map(|d| wide(std::path::Path::new(&d).join("System32")));
    let list: Vec<Handle> = give.iter().copied().chain(out).map(|h| h.as_raw_handle()).collect();
    let to = out.map_or(null_mut(), |o| o.as_raw_handle());
    // SAFETY: all texts end with a zero, and everything that is pointed to lives until the process is there.
    unsafe {
        let job = own(CreateJobObjectW(null(), null()))?;
        limit(&job)?;
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut room = vec![0u64; size.div_ceil(8)];
        let extra: Handle = room.as_mut_ptr().cast();
        ok(InitializeProcThreadAttributeList(extra, 1, 0, &mut size))?;
        let mut r = ok(UpdateProcThreadAttribute(extra, 0, HANDLES, list.as_ptr().cast(), size_of_val(&list[..]), null_mut(), null_mut()));
        let mut new = New { process: null_mut(), thread: null_mut(), ids: [0; 2] };
        if r.is_ok() {
            let info = Info { size: size_of::<Info>() as u32, texts: [null_mut(); 3], numbers: [0, 0, 0, 0, 0, 0, 0, USE_STD], words: [0; 2], more: null_mut(), std: [null_mut(), to, to], extra };
            let share = |f| list.iter().for_each(|h| _ = SetHandleInformation(*h, INHERIT, f));
            share(INHERIT);
            r = ok(CreateProcessW(wide(&exe).as_ptr(), line.as_mut_ptr(), null(), null(), 1, SUSPENDED | UNICODE | EXTRA, block.as_ptr(), dir.as_ref().map_or(null(), |d| d.as_ptr()), &info, &mut new));
            share(0);
        }
        DeleteProcThreadAttributeList(extra);
        r?;
        let (process, thread) = (own(new.process)?, own(new.thread)?);
        if let Err(e) = ok(AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle())) {
            TerminateProcess(process.as_raw_handle(), 1);
            return Err(e);
        }
        ResumeThread(thread.as_raw_handle());
        Ok(Child { process, _job: job })
    }
}

/// What the processes in a job may do.
fn limit(job: &OwnedHandle) -> Result<()> {
    const EXTENDED: u32 = 9;
    const END_WITH_JOB: u64 = 0x2000;
    const NO_ERROR_BOXES: u64 = 0x400;
    // `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`, in pieces of 8 bytes. The flags are half of the third one.
    let mut l = [0u64; 18];
    l[2] = END_WITH_JOB | NO_ERROR_BOXES;
    // SAFETY: as large as that structure.
    ok(unsafe { SetInformationJobObject(job.as_raw_handle(), EXTENDED, l.as_ptr().cast(), size_of_val(&l) as u32) })
}

/// Where errors are printed, if that is a file or another program. A window with text is nothing for a tab.
fn errors() -> Option<OwnedHandle> {
    const FILE: u32 = 1;
    const PIPE: u32 = 3;
    let e = std::io::stderr();
    // SAFETY: only asks. It is no handle at all if there is nowhere to print to.
    let some = !e.as_raw_handle().is_null() && matches!(unsafe { GetFileType(e.as_raw_handle()) }, FILE | PIPE);
    some.then(|| std::os::windows::io::AsHandle::as_handle(&e).try_clone_to_owned().ok()).flatten()
}

const TAB: &str = "--tab";

/// What came of it, as one line for people.
pub fn state() -> String {
    match WORKS.get() {
        None => "Not locked in: it was started with --unlocked".into(),
        Some(Ok(())) => "Not locked in: tabs have processes of their own, but those may do what every program may".into(),
        Some(Err(e)) => format!("Not locked in, your files are only protected by Graviton itself: {e}"),
    }
}
static WORKS: OnceLock<std::result::Result<(), String>> = OnceLock::new();

/// One that nobody has used yet.
static READY: Mutex<Option<(End, Child)>> = Mutex::new(None);
/// Finds out whether processes for tabs can be started here. The next tab gets the one that has shown it.
pub fn works() -> bool {
    let first = || {
        let t = start().map_err(|e| format!("Windows starts no process for a tab: {e}"))?;
        if !t.0.hears(Duration::from_secs(20)) {
            return Err("the process of a tab does not answer".into());
        }
        *READY.lock().unwrap() = Some(t);
        Ok(())
    };
    WORKS.get_or_init(first).is_ok()
}
/// The process of a new tab.
pub fn tab() -> Result<(End, Child)> {
    let t = READY.lock().unwrap().take();
    t.map_or_else(start, Ok)
}
fn start() -> Result<(End, Child)> {
    let [mine, yours] = pipe::pair()?;
    let args = format!("{TAB} {} {} {}", env!("CARGO_PKG_VERSION"), yours.as_raw_handle() as usize, ticks_of(super::start()));
    let child = launch(&args, &variables(), &[&yours], errors().as_ref())?;
    let kid = child.process.try_clone()?;
    Ok((End { pipe: mine, kid: Some(kid) }, child))
}
/// The line to the browser if this is the process of a tab.
pub fn line() -> Option<End> {
    let a: Vec<String> = std::env::args_os().skip(1).take(5).map(|a| a.to_string_lossy().into_owned()).collect();
    let [tab, version, no, ticks] = &a[..] else { return None };
    if tab != TAB {
        return None;
    }
    // After an update, the program may be another one than the browser that still runs.
    let (Some(no), Some(ticks), true) = (no.parse::<usize>().ok().filter(|n| *n > 0), ticks.parse().ok(), version == env!("CARGO_PKG_VERSION")) else { std::process::exit(2) };
    super::started(instant_of(ticks));
    // SAFETY: the browser has put it here for this.
    Some(End { pipe: unsafe { OwnedHandle::from_raw_handle(no as Handle) }, kid: None })
}

// All processes have the same clock, but `Instant` does not say what it shows.

const NANOS: i128 = 1_000_000_000;
/// The clock of the system at an instant that is now, and how many ticks there are in a second.
fn clock() -> (i128, i128, Instant) {
    let (mut a, mut b, mut f) = (0, 0, 0);
    // SAFETY: only fill in numbers.
    unsafe {
        QueryPerformanceFrequency(&mut f);
        QueryPerformanceCounter(&mut a);
        let now = Instant::now();
        QueryPerformanceCounter(&mut b);
        ((a as i128 + b as i128) / 2, f.max(1) as i128, now)
    }
}
fn ticks_of(t: Instant) -> i64 {
    let (at, f, now) = clock();
    (at - now.saturating_duration_since(t).as_nanos() as i128 * f / NANOS) as i64
}
fn instant_of(ticks: i64) -> Instant {
    let (at, f, now) = clock();
    now.checked_sub(Duration::from_nanos(((at - ticks as i128) * NANOS / f).max(0) as u64)).unwrap_or(now)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_same_instant() {
        let t = Instant::now() - Duration::from_secs(5);
        let u = instant_of(ticks_of(t));
        let d = u.max(t) - u.min(t);
        assert!(d < Duration::from_millis(2), "{d:?}");
    }
}
