//! A small second process that stays outside of the lock (`lock.rs`) and does the few things that the
//! browser itself may not: it creates new files in the downloads folder, opens the files that the user
//! named when starting Graviton, opens folders, runs Proton's program for passwords, lets the user choose files for a page (`give.rs`), and starts the one that fetches a new
//! version of Graviton (`update.rs`). The processes
//! of tabs are copies of it (`apart/`), which lock themselves in before they see anything of a page.
//!
//! It does not trust the browser. Each request is one of those below, and none of them names a program,
//! or a place to write to. If the desktop has no dialog for files, the browser shows one, and has to be
//! believed what the user wants in there; but nothing hidden is given to it that way. A request is a packet of words with zeros in between, and comes with one end
//! of a line of its own, on which the answer goes back: `y` or `n`, then a text, and perhaps an open file.
//!
//! On Windows tabs are threads of the browser itself and there is no file lock to keep the helper outside
//! of. There the helper lives in the browser process (`start` with `apart` still false in spirit): downloads
//! are made, kept and deleted in-process with the same rules, and other requests go over a loopback line so
//! they run on their own threads. There is no `SCM_RIGHTS` and no portal `choose` on that side.
use super::{pass, update};
#[cfg(unix)]
use crate::apart::{inside, line};
#[cfg(unix)]
use crate::net::url::percent_decode;
#[cfg(unix)]
use crate::net::url::Url;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result};
#[cfg(unix)]
use std::io::IsTerminal;
#[cfg(unix)]
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
#[cfg(unix)]
use std::time::{Duration, Instant};
#[cfg(windows)]
use std::time::Duration;

/// Requests and lists of addresses are not longer than this.
const MOST: usize = 1 << 16;

/// The line that an answer to `ask` comes on. On Unix it is the same socket pair stream as ever.
#[cfg(unix)]
pub type HelperStream = UnixStream;
/// On Windows an in-process answer comes back over a loopback TCP connection, which is `Read + Write`.
#[cfg(windows)]
pub type HelperStream = std::net::TcpStream;

#[cfg(unix)]
extern "C" {
    fn fork() -> i32;
    fn _exit(code: i32) -> !;
    fn getppid() -> i32;
    fn getpid() -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn dup2(old: i32, new: i32) -> i32;
    fn syscall(n: i64, ...) -> i64;
    fn prctl(what: i32, ...) -> i32;
    fn socketpair(domain: i32, ty: i32, protocol: i32, fds: *mut i32) -> i32;
    fn fallocate(fd: i32, mode: i32, from: i64, len: i64) -> i32;
    fn fstatvfs(fd: i32, to: *mut u64) -> i32;
    fn getsockopt(fd: i32, level: i32, name: i32, value: *mut i32, len: *mut u32) -> i32;
}

#[cfg(unix)]
/// Sends a packet in one go.
fn send(to: &impl AsRawFd, b: &[u8], fd: Option<&dyn AsRawFd>) -> Result<()> {
    match line::send(to.as_raw_fd(), [b, &[]], fd.map(|f| f.as_raw_fd()), true)? {
        n if n == b.len() => Ok(()),
        _ => Err(ErrorKind::WriteZero.into()),
    }
}
#[cfg(unix)]
fn receive(from: &impl AsRawFd, b: &mut [u8]) -> Result<(usize, Option<OwnedFd>)> {
    line::receive(from.as_raw_fd(), b)
}
#[cfg(unix)]
/// Two ends of a line that keeps packets apart.
fn pair() -> Result<(OwnedFd, OwnedFd)> {
    const UNIX: i32 = 1;
    const SEQPACKET_CLOEXEC: i32 = 5 | 0o2000000;
    let mut f = [0; 2];
    // SAFETY: fills in two new descriptors.
    unsafe {
        if socketpair(UNIX, SEQPACKET_CLOEXEC, 0, f.as_mut_ptr()) != 0 {
            return Err(Error::last_os_error());
        }
        Ok((OwnedFd::from_raw_fd(f[0]), OwnedFd::from_raw_fd(f[1])))
    }
}

// ---------------------------------------------------------------- the browser's side

#[cfg(unix)]
static LINE: OnceLock<OwnedFd> = OnceLock::new();

/// Sends a request; the answer comes on the line that is returned.
#[cfg(unix)]
pub fn ask(words: &[&str]) -> Result<HelperStream> {
    let l = LINE.get().ok_or(ErrorKind::Unsupported)?;
    if words.iter().any(|w| w.contains('\0')) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (mine, yours) = UnixStream::pair()?;
    send(l, words.join("\0").as_bytes(), Some(&yours))?;
    Ok(mine)
}

/// On Windows: answers come over a loopback TCP pair from a helper thread in this process.
#[cfg(windows)]
pub fn ask(words: &[&str]) -> Result<HelperStream> {
    if words.iter().any(|w| w.contains('\0')) || words.iter().map(|w| w.len()).sum::<usize>() > MOST {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (mine, yours) = win::tcp_pair()?;
    let h = win_helper().clone();
    let t: Vec<String> = words.iter().map(|s| s.to_string()).collect();
    std::thread::Builder::new().name("helper-request".into()).stack_size(256 << 10).spawn(move || {
        let mut yours = yours;
        let words: Vec<&str> = t.iter().map(String::as_str).collect();
        let _ = h.answer_win(&words, &mut yours);
    })?;
    Ok(mine)
}

#[cfg(unix)]
/// The same for requests that are answered with a file.
fn ask_file(words: &[&str]) -> Result<(File, String)> {
    let mut s = ask(words)?;
    let mut b = [0; 1024];
    let (n, fd) = receive(&s, &mut b)?;
    let mut t = b[..n].to_vec();
    s.read_to_end(&mut t)?;
    let t = String::from_utf8_lossy(&t).into_owned();
    match (fd, t.strip_prefix('y')) {
        (Some(f), Some(t)) => Ok((f.into(), t.into())),
        _ => Err(Error::other(t.get(1..).filter(|t| !t.is_empty()).unwrap_or("no answer").to_string())),
    }
}
#[cfg(unix)]
/// Starts the process of a tab, and returns the line to it.
pub fn tab() -> Result<OwnedFd> {
    ask(&["tab"]).map(Into::into)
}
#[cfg(unix)]
/// Sees to it that this one ends, soon.
pub fn end_tab(pid: u32) {
    let _ = ask(&["end", &pid.to_string()]);
}
/// Opens a file for a page with a `file:` address.
pub fn open(path: &str) -> Result<File> {
    open_inner(path)
}
#[cfg(unix)]
fn open_inner(path: &str) -> Result<File> {
    if let Some(t) = inside::me() {
        return t.file(path);
    }
    match File::open(path) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied && LINE.get().is_some() => ask_file(&["read", path]).map(|f| f.0),
        r => r,
    }
}
/// On Windows pages are threads in this process and there is no landlock: open the file directly.
#[cfg(windows)]
fn open_inner(path: &str) -> Result<File> {
    File::open(path)
}

/// A new file for a download that is still to come, with room for so many bytes, and what it is called.
pub fn part(name: &str, size: u64) -> Result<(File, String)> {
    part_pub(name, size)
}
#[cfg(unix)]
fn part_pub(name: &str, size: u64) -> Result<(File, String)> {
    ask_file(&["part", name, &size.to_string()])
}
#[cfg(windows)]
fn part_pub(name: &str, size: u64) -> Result<(File, String)> {
    win_helper().part(&downloads_dir(), name, size.min(i64::MAX as u64) as i64)
}
/// Gives it the name that it is to have, or a similar one if that is taken. Returns that.
pub fn keep(part: &str, name: &str) -> Result<String> {
    keep_pub(part, name)
}
#[cfg(unix)]
fn keep_pub(part: &str, name: &str) -> Result<String> {
    let mut t = String::new();
    ask(&["keep", part, name])?.read_to_string(&mut t)?;
    match t.strip_prefix('y') {
        Some(n) => Ok(n.into()),
        None => Err(Error::other(t.get(1..).filter(|t| !t.is_empty()).unwrap_or("no answer").to_string())),
    }
}
#[cfg(windows)]
fn keep_pub(part: &str, name: &str) -> Result<String> {
    win_helper().keep(part, name)
}
/// Deletes it. Waits until that is done if `now`. On Windows deleting in-process is already done when it returns.
pub fn discard(part: &str, now: bool) {
    discard_pub(part, now)
}
#[cfg(unix)]
fn discard_pub(part: &str, now: bool) {
    if let Ok(mut s) = ask(&["discard", part]) {
        let _ = now.then(|| s.read_to_end(&mut vec![]));
    }
}
#[cfg(windows)]
fn discard_pub(part: &str, _now: bool) {
    win_helper().discard(part)
}
/// How much still fits on the disk that a file is on.
pub fn space(f: &File) -> Option<u64> {
    space_of(f)
}
#[cfg(unix)]
fn space_of(f: &File) -> Option<u64> {
    let mut b = [0u64; 32];
    // SAFETY: `struct statvfs` begins with the sizes and numbers of blocks and is shorter than this.
    let r = unsafe { fstatvfs(f.as_raw_fd(), b.as_mut_ptr()) };
    (r == 0).then(|| b[1].saturating_mul(b[4]))
}
/// Programs need some room, too. What is small may use it.
pub const SPARE: u64 = 500 << 20;
/// Hands over the addresses that other starts of Graviton want opened, for as long as it runs.
pub fn watch(f: impl Fn(Vec<String>) + Send + 'static) {
    watch_inner(f)
}
#[cfg(unix)]
fn watch_inner(f: impl Fn(Vec<String>) + Send + 'static) {
    let _ = std::thread::Builder::new().name("helper".into()).stack_size(128 << 10).spawn(move || {
        let mut b = vec![0; MOST];
        while let Some(l) = LINE.get() {
            match receive(l, &mut b) {
                Ok((n, _)) if n > 0 => f(String::from_utf8_lossy(&b[..n]).lines().filter(|l| !l.is_empty()).map(String::from).collect()),
                _ => return,
            }
        }
    });
}
/// Second starts and their addresses are handed to the window on Windows, not over this line.
#[cfg(windows)]
fn watch_inner(_f: impl Fn(Vec<String>) + Send + 'static) {}

// ---------------------------------------------------------------- the helper's side

pub struct Setup {
    pub dir: PathBuf,
    /// Addresses the user gave; files among them may be read.
    pub urls: Vec<String>,
    /// Folders with files that may be read.
    pub folders: Vec<PathBuf>,
    /// Takes the addresses of further starts.
    pub listen: bool,
}
struct Helper {
    dir: PathBuf,
    #[cfg(unix)]
    files: Mutex<Vec<PathBuf>>,
    #[cfg(unix)]
    line: OwnedFd,
    /// It is a process, and has no threads: only then can it make copies of itself.
    #[cfg(unix)]
    apart: bool,
    #[cfg(unix)]
    kids: Mutex<Vec<Kid>>,
    /// This program. After an update, there is another one in its place.
    exe: PathBuf,
    /// Downloads that are not complete. They stay open, or a file of somebody else could get the same number.
    parts: Mutex<HashMap<String, (PathBuf, File)>>,
}
/// Whether to start again after the end.
#[cfg(unix)]
static AGAIN: AtomicBool = AtomicBool::new(false);
/// Starts the program again if that was asked for, once everything is saved. Not in a browser that is
/// locked in: there the helper does it. On Windows the swap helper of `update.rs` starts it again.
pub fn again() {
    #[cfg(unix)]
    if AGAIN.load(Ordering::Relaxed) {
        update::start_again(&std::env::current_exe().unwrap_or_default());
    }
}
#[cfg(unix)]
/// Another process that this one has started.
struct Kid {
    pid: i32,
    /// Can be read when it has ended.
    fd: Option<OwnedFd>,
    tab: bool,
    /// When to stop it, if it has not ended by then.
    due: Option<Instant>,
}

/// Where Proton's program is kept: next to the profile, as the browser can write to everything in it.
pub fn programs(dir: &Path) -> PathBuf {
    let mut n = dir.file_name().unwrap_or_default().to_os_string();
    n.push("-programs");
    dir.with_file_name(n)
}

/// Starts the helper, as a copy of this process or, for a browser that is not locked in, as a thread.
/// Has to come before all other threads: a copy has none of them, but keeps the locks they hold.
/// On Windows it is always in-process: no process is copied, and download requests use the shared `Helper` directly.
pub fn start(s: Setup, apart: bool) -> Result<()> {
    // The program was inside the profile once. After the first time, whatever is there is left alone.
    let p = programs(&s.dir);
    if !p.exists() && std::fs::create_dir(&p).is_ok() {
        let _ = std::fs::rename(s.dir.join("pass/pass-cli"), p.join("pass-cli"));
        #[cfg(windows)]
        let _ = std::fs::rename(s.dir.join("pass/pass-cli.exe"), p.join("pass-cli.exe"));
    }
    start_inner(s, apart)
}

#[cfg(unix)]
fn start_inner(s: Setup, apart: bool) -> Result<()> {
    let (mine, yours) = pair()?;
    let h = Helper { files: Mutex::new([s.folders, s.urls.iter().filter_map(|u| room(u)).collect()].concat()), dir: s.dir, line: yours, apart, kids: Default::default(), exe: std::env::current_exe().unwrap_or_default(), parts: Default::default() };
    if apart {
        // SAFETY: there is only this thread, so the copy is complete.
        match unsafe { fork() } {
            0 => {
                drop(mine);
                // SAFETY: a name for the lists of processes; leaves without the clean-up of the browser.
                unsafe {
                    prctl(15, c"graviton-helper".as_ptr());
                    inside::prepare(&h.dir);
                    h.serve(s.listen);
                    _exit(0)
                }
            }
            n if n < 0 => return Err(Error::last_os_error()),
            _ => {}
        }
    } else {
        std::thread::Builder::new().name("helper".into()).stack_size(256 << 10).spawn(move || h.serve(s.listen))?;
    }
    let _ = LINE.set(mine);
    Ok(())
}

#[cfg(windows)]
static WIN_HELPER: OnceLock<Arc<Helper>> = OnceLock::new();
#[cfg(windows)]
static WIN_FALLBACK: OnceLock<Arc<Helper>> = OnceLock::new();
#[cfg(windows)]
fn win_helper() -> &'static Arc<Helper> {
    WIN_HELPER.get().unwrap_or_else(|| {
        WIN_FALLBACK.get_or_init(|| Arc::new(Helper { dir: PathBuf::new(), exe: std::env::current_exe().unwrap_or_default(), parts: Default::default() }))
    })
}
#[cfg(windows)]
fn start_inner(s: Setup, _apart: bool) -> Result<()> {
    let _ = s.listen;
    let h = Helper { dir: s.dir, exe: std::env::current_exe().unwrap_or_default(), parts: Default::default() };
    let _ = WIN_HELPER.set(Arc::new(h));
    Ok(())
}

#[cfg(unix)]
/// The folder that a page from this address may use: the one it is in, as it may have pictures next to
/// it. From the user's own folder and those above only the file itself, as everything else is in there.
fn room(url: &str) -> Option<PathBuf> {
    let u = Url::parse(url).filter(|u| u.scheme == "file")?;
    let f = PathBuf::from(String::from_utf8_lossy(&percent_decode(&u.path)).into_owned()).canonicalize().ok()?;
    let d = f.parent()?;
    let home = std::env::var_os("HOME").and_then(|h| PathBuf::from(h).canonicalize().ok()).unwrap_or_default();
    Some(if home.starts_with(d) { f } else { d.into() })
}

pub fn downloads_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("graviton-downloads-{}", std::process::id()));
    }
    downloads_dir_inner()
}
#[cfg(unix)]
fn downloads_dir_inner() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let conf = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let t = std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default();
    let named = t.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim_matches('"').replace("$HOME", &home.to_string_lossy()));
    named.map(PathBuf::from).unwrap_or(home.join("Downloads"))
}
#[cfg(windows)]
fn downloads_dir_inner() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Downloads")
}

/// Whether a trimmed name cannot be a file of its own in the downloads folder. On Windows a colon would
/// also make an alternate data stream rather than a file.
fn bad_name(name: &str, windows: bool) -> bool {
    name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') || (windows && name.contains(':'))
}
/// The `i`-th name to try for `name`: `a.tar`, then `a (1).tar`, and so on.
fn candidate(name: &str, i: usize) -> Result<String> {
    let name = name.trim_start_matches('.');
    if bad_name(name, cfg!(windows)) {
        return Err(Error::other("bad file name"));
    }
    let (stem, ext) = name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    Ok(if i == 0 { name.to_string() } else { format!("{stem} ({i}){ext}") })
}

/// A new, empty file with room for so many bytes; never one that is there already.
fn create(dir: &Path, name: &str, size: i64) -> Result<(File, String)> {
    std::fs::create_dir_all(dir)?;
    for i in 0..1000 {
        let n = candidate(name, i)?;
        match File::options().read(true).write(true).create_new(true).open(dir.join(&n)) {
            Ok(f) => {
                let full = size > 50 << 20 && space(&f).is_some_and(|s| s < SPARE + size.max(0) as u64);
                #[cfg(unix)]
                let e = if full {
                    Some(28)
                } else {
                    const KEEP_SIZE: i32 = 1;
                    // SAFETY: a plain call for a file of our own. Not every file system can do it.
                    if unsafe { fallocate(f.as_raw_fd(), KEEP_SIZE, 0, size) } == 0 { None } else { Error::last_os_error().raw_os_error() }
                };
                #[cfg(windows)]
                let e: Option<i32> = full.then_some(112); // ERROR_DISK_FULL; files grow as the download comes in
                // Too large, the disk is full, or the user's part of it: half a file is of no use.
                if let Some(e) = e.filter(|e| matches!(e, 27 | 28 | 122) || *e == 112 && cfg!(windows)) {
                    let _ = std::fs::remove_file(dir.join(&n));
                    return Err(Error::from_raw_os_error(e));
                }
                return Ok((f, n));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(Error::other("too many files with this name"))
}

/// Opens a folder or an address with the program that the desktop has for it.
fn show(what: impl AsRef<std::ffi::OsStr>) {
    #[cfg(unix)]
    // Waits for it, or it would stay behind as a zombie.
    let _ = Command::new("xdg-open").arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Gives a confirmed link for another program to the desktop. Never a shell, so punctuation in the
/// address is only text, and the address itself is checked again here. Waits a bounded time.
#[cfg(unix)]
fn ext_open(url: &str) -> bool {
    if !crate::page::tab::external_url_ok(url) {
        return false;
    }
    let child = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    // A desktop handler started cold (a Flatpak or D-Bus service such as Sober) can take a while to start.
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(unix)]
/// Who is at the other end of a line.
fn peer(s: &UnixStream) -> i32 {
    let (mut who, mut len) = ([0i32; 3], 12);
    // SAFETY: SO_PEERCRED fills in three numbers.
    let r = unsafe { getsockopt(s.as_raw_fd(), 1, 17, who.as_mut_ptr(), &mut len) };
    if r == 0 { who[0] } else { 0 }
}

#[cfg(unix)]
/// The rest of the life of a copy that is a tab: only its line stays open.
fn become_tab(fd: OwnedFd) -> ! {
    let mut fd = std::mem::ManuallyDrop::new(fd).as_raw_fd();
    // SAFETY: nothing of what the helper had open is used after this.
    unsafe {
        prctl(15, c"graviton-tab".as_ptr());
        if fd != 3 {
            fd = dup2(fd, 3);
        }
        const CLOSE_RANGE: i64 = 436;
        if syscall(CLOSE_RANGE, 4u32, u32::MAX, 0u32) != 0 {
            let l: Vec<i32> = std::fs::read_dir("/proc/self/fd").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).filter(|n| *n > 3).collect();
            l.into_iter().for_each(|n| _ = close(n));
        }
        // It may write to the terminal, but not read what somebody types there.
        let null = File::options().read(true).write(true).open("/dev/null");
        null.iter().for_each(|f| _ = dup2(f.as_raw_fd(), 0));
        for n in [1, 2].into_iter().filter(|n| BorrowedFd::borrow_raw(*n).is_terminal()) {
            const NOCTTY: i32 = 0o400;
            let f = File::options().write(true).custom_flags(NOCTTY).open(format!("/proc/self/fd/{n}"));
            dup2(f.as_ref().map_or(0, |f| f.as_raw_fd()), n);
        }
        // If memory runs out, a page goes before the browser does.
        let _ = std::fs::write("/proc/self/oom_score_adj", "300");
        inside::run(OwnedFd::from_raw_fd(fd))
    }
}

impl Helper {
    #[cfg(unix)]
    fn serve(self, listen: bool) {
        let h = Arc::new(self);
        let sock = h.dir.join("socket");
        let listener = listen.then(|| {
            let _ = std::fs::remove_file(&sock);
            UnixListener::bind(&sock).ok()
        });
        let listener = listener.flatten();
        let mut b = vec![0; MOST];
        loop {
            // Whoever has something to say: the browser, another start, or a process that has ended.
            let on = |fd: RawFd| line::Poll { fd, want: line::IN, is: 0 };
            let mut l = vec![on(h.line.as_raw_fd()), on(listener.as_ref().map_or(-1, |l| l.as_raw_fd()))];
            l.extend(h.kids.lock().unwrap().iter().map(|k| on(k.fd.as_ref().map_or(-1, |f| f.as_raw_fd()))));
            line::wait(&mut l, h.look_after().map_or(-1, |d| d.as_millis() as i32 + 1));
            if l[1].is != 0 {
                listener.iter().filter_map(|l| l.accept().ok()).for_each(|s| h.further(s.0));
            }
            if l[0].is == 0 {
                continue;
            }
            match receive(&h.line, &mut b) {
                Ok((n, Some(fd))) if n > 0 => h.hear(String::from_utf8_lossy(&b[..n]).into_owned(), fd),
                Ok((n, _)) if n > 0 => {}
                Err(e) if e.kind() == ErrorKind::InvalidData => {}
                // The browser has gone.
                _ => break,
            }
        }
        // Nobody can go on with these.
        let parts: Vec<String> = h.parts.lock().unwrap().keys().cloned().collect();
        parts.iter().for_each(|p| h.discard(p));
        if listen {
            let _ = std::fs::remove_file(sock);
        }
        // For those who stop a program.
        std::thread::sleep(Duration::from_millis(100));
        if h.apart && AGAIN.load(Ordering::Relaxed) {
            update::start_again(&h.exe);
        }
    }

    #[cfg(unix)]
    /// Notes who has ended, and stops who should have. Returns when to look again.
    fn look_after(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut l = self.kids.lock().unwrap();
        // SAFETY: plain calls. The number cannot belong to anybody else before `waitpid` has returned it.
        l.retain_mut(|k| unsafe {
            if k.due.is_some_and(|d| now >= d) {
                kill(k.pid, 9);
                k.due = Some(now + Duration::from_secs(1));
            }
            waitpid(k.pid, std::ptr::null_mut(), 1) == 0
        });
        // Old kernels have no descriptors for processes.
        let old = l.iter().any(|k| k.fd.is_none()).then_some(Duration::from_millis(500));
        l.iter().filter_map(|k| Some(k.due?.saturating_duration_since(now))).chain(old).min()
    }

    #[cfg(unix)]
    /// Does what the browser wants: what is quick at once, everything else on the side.
    fn hear(self: &Arc<Self>, t: String, fd: OwnedFd) {
        let words: Vec<&str> = t.split('\0').collect();
        match words[..] {
            ["tab"] => {
                if let Some(true) = self.copy(true) {
                    become_tab(fd);
                }
            }
            ["end", pid] => {
                let mut l = self.kids.lock().unwrap();
                l.iter_mut().filter(|k| k.tab && pid.parse() == Ok(k.pid)).for_each(|k| k.due = Some(Instant::now() + Duration::from_secs(2)));
            }
            ["read" | "part" | "keep" | "discard", ..] => self.answer(&words, fd.into()),
            ["update", "restart"] => AGAIN.store(true, Ordering::Relaxed),
            _ if self.apart => {
                if let Some(true) = self.copy(false) {
                    self.answer(&words, fd.into());
                    // SAFETY: leaves without the clean-up of the helper, which is still there.
                    unsafe { _exit(0) }
                }
            }
            _ => {
                let h = self.clone();
                let _ = std::thread::Builder::new().name("request".into()).stack_size(256 << 10).spawn(move || h.answer(&t.split('\0').collect::<Vec<_>>(), fd.into()));
            }
        }
    }
    #[cfg(unix)]
    /// Makes a copy of this process: true in there, false here.
    fn copy(&self, tab: bool) -> Option<bool> {
        if !self.apart {
            return None;
        }
        // SAFETY: there is only this thread, so the copy is complete.
        unsafe {
            let me = getpid();
            match fork() {
                0 => {
                    // It does not outlive the helper.
                    prctl(1, 9u64);
                    if getppid() != me {
                        _exit(0);
                    }
                    Some(true)
                }
                n if n < 0 => None,
                pid => {
                    const PIDFD_OPEN: i64 = 434;
                    let fd = syscall(PIDFD_OPEN, pid, 0u32) as i32;
                    self.kids.lock().unwrap().push(Kid { pid, fd: (fd >= 0).then(|| OwnedFd::from_raw_fd(fd)), tab, due: None });
                    Some(false)
                }
            }
        }
    }

    #[cfg(unix)]
    /// Another start of Graviton, with addresses to open.
    fn further(&self, s: UnixStream) {
        // Nothing else is done in the meantime, but whoever comes here has everything ready.
        let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
        let who = peer(&s);
        let mut t = String::new();
        let _ = s.take(MOST as u64 - 1).read_to_string(&mut t);
        // The browser itself must not get at files this way.
        // SAFETY: only returns a number.
        if who != 0 && who != unsafe { getppid() } {
            self.files.lock().unwrap().extend(t.lines().filter_map(room));
        }
        // Without addresses, too: the window then comes to the front.
        let _ = send(&self.line, format!("{t}\n").as_bytes(), None);
    }

    #[cfg(unix)]
    fn answer(&self, words: &[&str], s: UnixStream) {
        match words {
            ["read", p] => reply(s, self.read(p).map(|f| (f, String::new()))),
            ["part", name, size] => reply(s, self.part(&downloads_dir(), name, size.parse().unwrap_or(0))),
            ["keep", part, name] => {
                let r = self.keep(part, name);
                let _ = send(&s, r.map_or_else(|e| format!("n{e}"), |n| format!("y{n}")).as_bytes(), None);
            }
            ["discard", part] => self.discard(part),
            ["show", "data"] => show(&self.dir),
            ["show", "downloads"] => {
                let _ = std::fs::create_dir_all(downloads_dir());
                show(downloads_dir())
            }
            ["show", l] if l.starts_with(pass::SIGN_IN) => show(l),
            ["ext-open", u] => {
                let r: &[u8] = if ext_open(u) { b"y" } else { b"n" };
                let _ = send(&s, r, None);
            }
            ["pass", how @ ..] => pass::serve(&self.dir, how, s),
            ["update", what] => {
                let _ = match update::serve(&self.exe, what) {
                    Ok(t) => send(&s, format!("y{t}").as_bytes(), None),
                    Err(e) => send(&s, format!("n{e}").as_bytes(), None),
                };
            }
            ["choose", how @ ..] => super::give::serve(&self.dir, how, s),
            ["give"] => super::give::bring(&self.dir, s),
            _ => reply(s, Err(ErrorKind::Unsupported.into())),
        }
    }

    fn part(&self, dir: &Path, name: &str, size: i64) -> Result<(File, String)> {
        let (f, n) = create(dir, &format!("{name}.part"), size)?;
        self.parts.lock().unwrap().insert(n.clone(), (dir.join(&n), f.try_clone()?));
        Ok((f, n))
    }
    /// Only for files that have been made here, and as long as they are still those.
    fn known(&self, part: &str) -> Result<PathBuf> {
        if part.contains('/') || part.contains('\\') {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let (p, f) = self.parts.lock().unwrap().remove(part).ok_or(ErrorKind::PermissionDenied)?;
        let m = std::fs::symlink_metadata(&p).map_err(|_| Error::other("the file is not there any more"))?;
        #[cfg(unix)]
        let same = {
            let own = f.metadata()?;
            (m.dev(), m.ino()) == (own.dev(), own.ino())
        };
        #[cfg(windows)]
        let same = !m.file_type().is_symlink() && m.is_file() && win::same_open_file(&f, &p);
        if same { Ok(p) } else { Err(Error::other("there is another file in its place")) }
    }
    fn keep(&self, part: &str, name: &str) -> Result<String> {
        let p = self.known(part)?;
        #[cfg(unix)]
        {
            // An empty file keeps the name free from everybody else until the other one takes its place.
            let (_, n) = create(p.parent().unwrap_or(Path::new("/")), name, 0)?;
            std::fs::rename(&p, p.with_file_name(&n)).inspect_err(|_| drop(std::fs::remove_file(p.with_file_name(&n))))?;
            Ok(n)
        }
        #[cfg(windows)]
        {
            // MoveFileExW without MOVEFILE_REPLACE_EXISTING is atomic and never overwrites a user's file.
            // Do not make a placeholder first, as `fs::rename` on Windows could not replace that either.
            let dir = p.parent().unwrap_or(Path::new("."));
            for i in 0..1000 {
                let n = candidate(name, i)?;
                match win::move_file(&p, &dir.join(&n), false) {
                    Ok(()) => return Ok(n),
                    Err(e) if matches!(e.raw_os_error(), Some(80 | 183)) => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(Error::other("too many files with this name"))
        }
    }
    fn discard(&self, part: &str) {
        let _ = self.known(part).and_then(std::fs::remove_file);
    }

    #[cfg(unix)]
    fn read(&self, p: &str) -> Result<File> {
        const NONBLOCK_NOCTTY: i32 = 0o4000 | 0o400;
        let no = || Error::other(format!("web pages must never get at your files, so Graviton only opens those that it is started with. Do that in a terminal: graviton '{p}'"));
        let f = File::options().read(true).custom_flags(NONBLOCK_NOCTTY).open(p)?;
        // Where it really is, after all links, and with nothing in between that could change it.
        let at = std::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
        let ok = f.metadata()?.is_file() && self.files.lock().unwrap().iter().any(|d| at.starts_with(d));
        if ok { Ok(f) } else { Err(no()) }
    }

    /// On Windows: answers one `ask` request on `s`, then lets `s` drop so the reader sees the end.
    #[cfg(windows)]
    fn answer_win(&self, words: &[&str], s: &mut std::net::TcpStream) -> Result<()> {
        use std::io::Write;
        let out: Vec<u8> = match words {
            ["update", "restart"] => {
                let _ = update::mark_restart(&self.exe);
                b"y".to_vec()
            }
            ["update", what] => match update::serve(&self.exe, what) {
                Ok(t) => format!("y{t}").into_bytes(),
                Err(e) => format!("n{e}").into_bytes(),
            },
            ["show", "data"] => {
                show(&self.dir);
                b"y".to_vec()
            }
            ["show", "downloads"] => {
                let _ = std::fs::create_dir_all(downloads_dir());
                show(downloads_dir());
                b"y".to_vec()
            }
            ["show", l] if l.starts_with(pass::SIGN_IN) => {
                show(l);
                b"y".to_vec()
            }
            ["pass", store, how @ ..] => win_pass(self, store, how),
            ["keep", part, name] => match self.keep(part, name) {
                Ok(n) => format!("y{n}").into_bytes(),
                Err(e) => format!("n{e}").into_bytes(),
            },
            ["discard", part] => {
                self.discard(part);
                b"y".to_vec()
            }
            // Choosing files belongs to the window on Windows (`give.rs`); `part` is done in-process via `part()`.
            ["choose", ..] => b"nfile choosing is done by the browser window on Windows".to_vec(),
            ["give"] => b"ngive is done by the browser window on Windows".to_vec(),
            _ => b"nunsupported helper request on Windows".to_vec(),
        };
        let r = s.write_all(&out);
        drop(out);
        r
    }
}

#[cfg(unix)]
fn reply(s: UnixStream, r: Result<(File, String)>) {
    let _ = match r {
        Ok((f, t)) => send(&s, format!("y{t}").as_bytes(), Some(&f)),
        Err(e) => send(&s, format!("n{e}").as_bytes(), None),
    };
}

// ---------------------------------------------------------------- Windows helpers

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::OsStr;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(h: *mut std::ffi::c_void, buf: *mut u16, len: u32, flags: u32) -> u32;
        fn GetDiskFreeSpaceExW(path: *const u16, free_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
        fn GetFileInformationByHandle(h: *mut std::ffi::c_void, info: *mut FileInfo) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }

    #[repr(C)]
    struct FileInfo {
        attrs: u32,
        created: [u32; 2],
        accessed: [u32; 2],
        written: [u32; 2],
        volume: u32,
        size_hi: u32,
        size_lo: u32,
        links: u32,
        index_hi: u32,
        index_lo: u32,
    }

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }

    /// Two connected ends of a loopback stream, matched by port so nobody else can slip into `accept` first.
    pub fn tcp_pair() -> Result<(TcpStream, TcpStream)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let mine = TcpStream::connect(listener.local_addr()?)?;
        let port = mine.local_addr()?.port();
        for s in listener.incoming() {
            let s = s?;
            if s.peer_addr().map(|a| a.port()).ok() == Some(port) {
                let _ = mine.set_nodelay(true);
                let _ = s.set_nodelay(true);
                return Ok((mine, s));
            }
        }
        Err(Error::other("loopback pair failed"))
    }

    pub fn move_file(from: &Path, to: &Path, replace: bool) -> Result<()> {
        let (a, b) = (wide(from.as_os_str()), wide(to.as_os_str()));
        // SAFETY: both strings are null-terminated and outlive the call.
        let ok = unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), if replace { 1 } else { 0 }) };
        if ok != 0 { Ok(()) } else { Err(Error::last_os_error()) }
    }

    fn info_of(h: *mut std::ffi::c_void) -> Option<(u32, u32, u32)> {
        let mut info = FileInfo { attrs: 0, created: [0; 2], accessed: [0; 2], written: [0; 2], volume: 0, size_hi: 0, size_lo: 0, links: 0, index_hi: 0, index_lo: 0 };
        // SAFETY: `info` has the layout of BY_HANDLE_FILE_INFORMATION and outlives the call.
        let ok = unsafe { GetFileInformationByHandle(h, &mut info) };
        (ok != 0).then(|| (info.volume, info.index_hi, info.index_lo))
    }

    /// Whether `p` is still the very file that open handle `f` points at (same volume and file number).
    pub fn same_open_file(f: &File, p: &Path) -> bool {
        let Ok(cur) = File::options().read(true).open(p) else { return false };
        info_of(f.as_raw_handle() as *mut _).is_some_and(|a| Some(a) == info_of(cur.as_raw_handle() as *mut _))
    }

    pub fn free_space(f: &File) -> Option<u64> {
        let mut b = [0u16; 1024];
        // SAFETY: `b` is a buffer of `b.len()` wide characters.
        let n = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle() as *mut _, b.as_mut_ptr(), b.len() as u32, 0) };
        if n == 0 || n as usize >= b.len() {
            return None;
        }
        let s = String::from_utf16_lossy(&b[..n as usize]);
        let clean = s.strip_prefix(r"\\?\UNC\").map(|r| format!(r"\\{r}")).or_else(|| s.strip_prefix(r"\\?\").map(String::from)).unwrap_or(s);
        let p = PathBuf::from(clean);
        let dir = p.parent().unwrap_or(&p);
        let d = wide(dir.as_os_str());
        let mut free = 0u64;
        // SAFETY: `d` is a null-terminated directory path and `free` is a valid out-pointer.
        let ok = unsafe { GetDiskFreeSpaceExW(d.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
}

#[cfg(windows)]
fn space_of(f: &File) -> Option<u64> {
    win::free_space(f)
}

/// Runs Proton's `pass-cli.exe` on Windows without a shell, only for the commands `pass.rs` knows.
/// UNTESTED at runtime on Windows 11 here; interactive `login` is refused cleanly.
#[cfg(windows)]
fn win_pass(h: &Helper, _store: &str, how: &[&str]) -> Vec<u8> {
    let exe_name = "pass-cli.exe";
    let own = programs(&h.dir).join(exe_name);
    let plain = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink()) && !p.starts_with(&h.dir);
    let found = if plain(&own) {
        Some(own)
    } else {
        std::env::var_os("PATH").map(|v| std::env::split_paths(&v).map(|d| d.join(exe_name)).find(|p| plain(p))).flatten()
    };
    let Some(exe) = found else {
        return b"nProton's pass-cli.exe is not installed next to Graviton's data or on PATH".to_vec();
    };
    let share = |v: &str| format!("--share-id={v}");
    let args: Vec<String> = match how {
        ["info"] => vec!["info".into()],
        ["vaults"] => vec!["vault".into(), "list".into(), "--output".into(), "json".into()],
        ["items", v] => vec!["item".into(), "list".into(), share(v), "--filter-type".into(), "login".into(), "--filter-state".into(), "active".into(), "--output".into(), "json".into(), "--show-secrets".into()],
        [what @ ("view" | "totp"), v, i] => vec!["item".into(), (*what).into(), share(v), format!("--item-id={i}"), "--output".into(), "json".into()],
        ["logout"] => vec!["logout".into()],
        ["forget"] => vec!["logout".into(), "--force".into()],
        _ => return b"nthis Proton Pass command is not supported on Windows yet (sign in with pass-cli in a terminal first)".to_vec(),
    };
    let session = h.dir.join("pass/session");
    let mut c = Command::new(&exe);
    c.args(&args)
        .env("PROTON_PASS_SESSION_DIR", &session)
        .env("PROTON_PASS_KEY_PROVIDER", "keyring")
        .env("PASS_LOG_LEVEL", "off")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = c.spawn() else {
        return b"nProton's pass-cli.exe could not be started".to_vec();
    };
    let so = child.stdout.take();
    let se = child.stderr.take();
    let ho = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(r) = so {
            let _ = r.take(64 << 20).read_to_end(&mut v);
        }
        v
    });
    let he = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(r) = se {
            let _ = r.take(1 << 20).read_to_end(&mut v);
        }
        v
    });
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if std::time::Instant::now() > end => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => break false,
        }
    };
    let mut out = ho.join().unwrap_or_default();
    let mut err = he.join().unwrap_or_default();
    let mut reply = Vec::with_capacity(out.len() + 1);
    if ok {
        reply.push(b'y');
        reply.append(&mut out);
    } else {
        reply.push(b'n');
        if err.is_empty() {
            reply.extend_from_slice(b"no answer from Proton, or pass-cli failed");
        } else {
            reply.append(&mut err);
        }
    }
    out.fill(0);
    err.fill(0);
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_names() {
        let ok = |n: &str, i: usize| candidate(n, i).unwrap();
        let (a, b, c) = (ok("a.tar", 0), ok("a.tar", 2), ok("..b", 0));
        assert_eq!((a.as_str(), b.as_str(), c.as_str()), ("a.tar", "a (2).tar", "b"));
        for n in ["", "..", "../x", "/etc/x", "a/b", "a\\b"] {
            assert!(candidate(n, 0).is_err(), "{n}");
        }
        assert!(bad_name("a:b", true) && !bad_name("a:b", false));
        assert!(candidate("..part", 0).is_ok()); // trims to "part"
    }

    #[cfg(unix)]
    #[test]
    fn files_and_downloads() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("graviton-helper-{}", std::process::id()));
        for p in ["site/pictures", "other", "profile"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let d = d.canonicalize().unwrap();
        for p in ["site/a page.html", "site/pictures/b", "other/c"] {
            std::fs::write(d.join(p), p).unwrap();
        }
        std::os::unix::fs::symlink(d.join("other/c"), d.join("site/link")).unwrap();
        let (_mine, line) = pair().unwrap();
        let h = Helper { dir: d.join("profile"), files: Mutex::new(vec![room(&format!("file://{}/site/a%20page.html", d.display())).unwrap()]), line, apart: false, kids: Default::default(), exe: PathBuf::new(), parts: Default::default() };
        let text = |p: &str| h.read(d.join(p).to_str().unwrap()).and_then(|mut f| { let mut t = String::new(); f.read_to_string(&mut t).map(|_| t) });
        assert_eq!(text("site/a page.html").unwrap(), "site/a page.html");
        assert_eq!(text("site/pictures/b").unwrap(), "site/pictures/b");
        for p in ["other/c", "site/../other/c", "site/link", "site/pictures"] {
            assert!(text(p).unwrap_err().to_string().contains("graviton '"), "{p}");
        }
        // Only the file itself from the user's own folder, and nothing for addresses of other kinds.
        let home = PathBuf::from(std::env::var_os("HOME").unwrap()).canonicalize().unwrap();
        assert_eq!(room("file:///etc/passwd").unwrap(), Path::new("/etc"));
        assert_eq!(room(&format!("file://{}", home.display())).unwrap(), home);
        assert!(room("https://example.com/etc/passwd").is_none());

        let new = |n: &str| create(&d.join("new"), n, 5).map(|f| f.1);
        assert_eq!((new("a.tar").unwrap(), new("a.tar").unwrap(), new("..b").unwrap()), ("a.tar".into(), "a (1).tar".into(), "b".into()));
        for n in ["", "..", "../x", "/etc/x"] {
            assert!(new(n).is_err(), "{n}");
        }
        // What is not complete has another name, and only what was made here can be renamed or deleted.
        let dir = d.join("new");
        let (mut f, p) = h.part(&dir, "a.tar", 3).unwrap();
        f.write_all(b"abc").unwrap();
        assert_eq!((p.as_str(), h.keep(&p, "a.tar").unwrap(), std::fs::read(dir.join("a (2).tar")).unwrap()), ("a.tar.part", "a (2).tar".into(), b"abc".to_vec()));
        assert_eq!(std::fs::read(dir.join("a.tar")).unwrap(), b"");
        for bad in ["a.tar", "a.tar.part", "../site/link", ""] {
            assert!(h.keep(bad, "x").is_err(), "{bad}");
            h.discard(bad);
        }
        assert!(dir.join("a.tar").exists() && !dir.join("x").exists());
        let (_, p) = h.part(&dir, "c", 0).unwrap();
        assert!(h.keep(&p, "../y").is_err() && !d.join("y").exists());
        let (_, p) = h.part(&dir, "e", 0).unwrap();
        (std::fs::remove_file(dir.join(&p)).unwrap(), std::os::unix::fs::symlink(d.join("other/c"), dir.join(&p)).unwrap());
        assert!(h.keep(&p, "z").is_err() && !dir.join("z").exists());
        let (_, p) = h.part(&dir, "g", 0).unwrap();
        h.discard(&p);
        assert!(!dir.join(&p).exists() && d.join("other/c").exists());
        // Nothing stays of a file that there is no room for.
        assert!(create(&d.join("new"), "huge", i64::MAX).is_err() && !d.join("new/huge").exists());

        // A file goes over a line, and an answer without one is an error.
        let (a, b) = UnixStream::pair().unwrap();
        reply(b, h.read(d.join("site/pictures/b").to_str().unwrap()).map(|f| (f, "name".into())));
        let mut t = [0; 64];
        let (n, fd) = receive(&a, &mut t).unwrap();
        let mut s = String::new();
        File::from(fd.unwrap()).read_to_string(&mut s).unwrap();
        assert_eq!((&t[..n], s.as_str()), (&b"yname"[..], "site/pictures/b"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_parts_never_overwrite() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("graviton-win-helper-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let h = Helper { dir: d.clone(), exe: PathBuf::new(), parts: Default::default() };
        let dir = d.join("dl");
        let (mut f, p) = h.part(&dir, "a.tar", 0).unwrap();
        f.write_all(b"abc").unwrap();
        // Even if the caller's own handle is still open, keep makes a new name and leaves others alone.
        std::fs::write(dir.join("b.tar"), b"mine").unwrap();
        assert_eq!(h.keep(&p, "b.tar").unwrap(), "b (1).tar");
        assert_eq!(std::fs::read(dir.join("b.tar")).unwrap(), b"mine");
        assert_eq!(std::fs::read(dir.join("b (1).tar")).unwrap(), b"abc");
        for bad in ["../b.tar", "..\\b.tar", "b.tar", "a.tar.part"] {
            assert!(h.keep(bad, "z").is_err());
            h.discard(bad);
        }
        assert!(dir.join("b.tar").exists() && !dir.join("z").exists());
        let (_, p) = h.part(&dir, "gone", 0).unwrap();
        h.discard(&p);
        assert!(!dir.join(&p).exists());
        assert!(h.part(&dir, "../escape", 0).is_err() && h.part(&dir, "..\\escape", 0).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
