//! A small second process that stays outside of the lock (`lock.rs`) and does the few things that the
//! browser itself may not: it creates new files in the downloads folder, opens the files that the user
//! named when starting Graviton, opens folders, runs Proton's program for passwords, lets the user choose files for a page (`give.rs`), and starts the one that fetches a new
//! version of Graviton (`update.rs`). It reads the folders of extensions that the user has chosen (`unpacked.rs`). The processes
//! of tabs are copies of it (`apart/`), which lock themselves in before they see anything of a page.
//!
//! It does not trust the browser. Each request is one of those below, and none of them names a program,
//! or a place to write to. If the desktop has no dialog for files, the browser shows one, and has to be
//! believed what the user wants in there; but nothing hidden is given to it that way. A request is a packet of words with zeros in between, and comes with one end
//! of a line of its own, on which the answer goes back: `y` or `n`, then a text, and perhaps an open file.
//!
//! On Windows only the processes of tabs are locked in, and on macOS nothing is. There the helper lives in the
//! browser process: downloads are made, kept and deleted right here with the same rules, and other requests are
//! answered by threads of their own. Files are chosen in the window's own dialog.
use super::{pass, update};
#[cfg(target_os = "linux")]
use crate::apart::{inside, line};
#[cfg(any(target_os = "linux", windows))]
use crate::net::url::{percent_decode, Url};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
#[cfg(unix)]
use std::io::Read;
#[cfg(target_os = "linux")]
use std::io::IsTerminal;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
#[cfg(unix)]
use std::time::{Duration, Instant};

/// Requests and lists of addresses are not longer than this.
const MOST: usize = 1 << 16;

/// The line that an answer to `ask` comes on.
#[cfg(unix)]
pub type HelperStream = UnixStream;
/// Windows has no pairs of sockets, so it is a connection of this computer with itself.
#[cfg(windows)]
pub type HelperStream = std::net::TcpStream;

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
/// Sends a packet in one go.
fn send(to: &impl AsRawFd, b: &[u8], fd: Option<&dyn AsRawFd>) -> Result<()> {
    match line::send(to.as_raw_fd(), [b, &[]], fd.map(|f| f.as_raw_fd()), true)? {
        n if n == b.len() => Ok(()),
        _ => Err(ErrorKind::WriteZero.into()),
    }
}
#[cfg(target_os = "linux")]
fn receive(from: &impl AsRawFd, b: &mut [u8]) -> Result<(usize, Option<OwnedFd>)> {
    line::receive(from.as_raw_fd(), b)
}
#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
static LINE: OnceLock<OwnedFd> = OnceLock::new();

/// Sends a request; the answer comes on the line that is returned.
#[cfg(target_os = "linux")]
pub fn ask(words: &[&str]) -> Result<HelperStream> {
    let l = LINE.get().ok_or(ErrorKind::Unsupported)?;
    if words.iter().any(|w| w.contains('\0')) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (mine, yours) = UnixStream::pair()?;
    send(l, words.join("\0").as_bytes(), Some(&yours))?;
    Ok(mine)
}

/// Where there is no other process, a thread of this one answers.
#[cfg(not(target_os = "linux"))]
pub fn ask(words: &[&str]) -> Result<HelperStream> {
    if words.iter().any(|w| w.contains('\0')) || words.iter().map(|w| w.len()).sum::<usize>() > MOST {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (mine, yours) = lines()?;
    let h = here().clone();
    let t: Vec<String> = words.iter().map(|s| s.to_string()).collect();
    std::thread::Builder::new().name("request".into()).stack_size(512 << 10).spawn(move || h.answer(&t.iter().map(String::as_str).collect::<Vec<_>>(), yours))?;
    Ok(mine)
}

#[cfg(target_os = "linux")]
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
#[cfg(target_os = "linux")]
/// The line to the service that reads aloud.
pub fn voice() -> Result<UnixStream> {
    ask_file(&["voice"]).map(|f| OwnedFd::from(f.0).into())
}
#[cfg(target_os = "linux")]
/// Starts the process of a tab, and returns the line to it.
pub fn tab() -> Result<OwnedFd> {
    ask(&["tab"]).map(Into::into)
}
#[cfg(target_os = "linux")]
/// Sees to it that this one ends, soon.
pub fn end_tab(pid: u32) {
    let _ = ask(&["end", &pid.to_string()]);
}
/// Two ends of such a line.
#[cfg(any(not(target_os = "linux"), test))]
pub fn lines() -> Result<(HelperStream, HelperStream)> {
    #[cfg(unix)]
    return UnixStream::pair();
    #[cfg(windows)]
    os::pair()
}
/// Opens a file for a page with a `file:` address.
pub fn open(path: &str) -> Result<File> {
    // In the process of a tab, only the browser can do that.
    #[cfg(windows)]
    if let Some(t) = crate::apart::inside::me() {
        return t.file(path);
    }
    open_inner(path)
}
/// The same for the process of a tab. The helper decides what may be opened.
#[cfg(not(windows))]
pub fn open_for_tab(path: &str) -> Result<File> {
    // Not this process first: the lock lets the browser itself read more than a page may have, such as its profile
    // and what the system keeps in /etc.
    #[cfg(target_os = "linux")]
    if LINE.get().is_some() {
        return ask_file(&["read", path]).map(|f| f.0);
    }
    open(path)
}
#[cfg(windows)]
pub fn open_for_tab(path: &str) -> Result<File> {
    here().read(path)
}
/// The user has opened this address, so pages may open the file, and mostly those next to it.
#[cfg(windows)]
pub fn allow(url: &str) {
    if let Some(r) = room(url) {
        let mut l = here().files.lock().unwrap();
        if !l.contains(&r) {
            l.push(r);
        }
    }
}
/// The helper is asked before there is a browser, and does not believe it afterwards.
#[cfg(not(windows))]
pub fn allow(_: &str) {}
/// Whether the file of an address is one that the user has opened, or next to it.
pub fn allowed(url: &str) -> bool {
    #[cfg(windows)]
    return file_of(url).is_some_and(|p| here().files.lock().unwrap().iter().any(|d| p.starts_with(d)));
    #[cfg(not(windows))]
    return !url.is_empty();
}
#[cfg(target_os = "linux")]
fn open_inner(path: &str) -> Result<File> {
    if let Some(t) = inside::me() {
        return t.file(path);
    }
    match File::open(path) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied && LINE.get().is_some() => ask_file(&["read", path]).map(|f| f.0),
        r => r,
    }
}
/// Pages that are threads of this process may open everything that it can.
#[cfg(not(target_os = "linux"))]
fn open_inner(path: &str) -> Result<File> {
    let mut o = File::options();
    #[cfg(unix)]
    o.custom_flags(4); // O_NONBLOCK, or a pipe with a name would stop the page
    #[cfg(windows)]
    let path = &*crate::net::url::windows_path(path).ok_or_else(|| Error::other("only files on the drives of this computer can be opened"))?;
    let f = o.read(true).open(path)?;
    if f.metadata()?.is_file() { Ok(f) } else { Err(Error::other("this is not a file")) }
}

/// A new file for a download that is still to come, with room for so many bytes, and what it is called.
pub fn part(name: &str, size: u64) -> Result<(File, String)> {
    part_pub(name, size)
}
#[cfg(target_os = "linux")]
fn part_pub(name: &str, size: u64) -> Result<(File, String)> {
    ask_file(&["part", name, &size.to_string()])
}
#[cfg(not(target_os = "linux"))]
fn part_pub(name: &str, size: u64) -> Result<(File, String)> {
    here().part(&downloads_dir(), name, size.min(i64::MAX as u64) as i64)
}
/// Gives it the name that it is to have, or a similar one if that is taken. Returns that.
pub fn keep(part: &str, name: &str) -> Result<String> {
    keep_pub(part, name)
}
#[cfg(target_os = "linux")]
fn keep_pub(part: &str, name: &str) -> Result<String> {
    let mut t = String::new();
    ask(&["keep", part, name])?.read_to_string(&mut t)?;
    match t.strip_prefix('y') {
        Some(n) => Ok(n.into()),
        None => Err(Error::other(t.get(1..).filter(|t| !t.is_empty()).unwrap_or("no answer").to_string())),
    }
}
#[cfg(not(target_os = "linux"))]
fn keep_pub(part: &str, name: &str) -> Result<String> {
    here().keep(part, name)
}
/// Deletes it. Waits until that is done if `now`.
pub fn discard(part: &str, now: bool) {
    discard_pub(part, now)
}
#[cfg(target_os = "linux")]
fn discard_pub(part: &str, now: bool) {
    if let Ok(mut s) = ask(&["discard", part]) {
        let _ = now.then(|| s.read_to_end(&mut vec![]));
    }
}
#[cfg(not(target_os = "linux"))]
fn discard_pub(part: &str, _now: bool) {
    here().discard(part)
}
/// How much still fits on the disk that a file is on.
pub fn space(f: &File) -> Option<u64> {
    space_of(f)
}
#[cfg(target_os = "linux")]
fn space_of(f: &File) -> Option<u64> {
    let mut b = [0u64; 32];
    // SAFETY: `struct statvfs` begins with the sizes and numbers of blocks and is shorter than this.
    let r = unsafe { fstatvfs(f.as_raw_fd(), b.as_mut_ptr()) };
    (r == 0).then(|| b[1].saturating_mul(b[4]))
}
/// Programs need some room, too. What is small may use it.
pub const SPARE: u64 = 500 << 20;
/// Hands over the addresses that other starts of Graviton want opened, for as long as it runs. On Windows
/// the window itself gets them, see `win32.rs`.
#[cfg(target_os = "linux")]
pub fn watch(f: impl Fn(Vec<String>) + Send + 'static) {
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
/// They come to a socket in the profile.
#[cfg(target_os = "macos")]
pub fn watch(f: impl Fn(Vec<String>) + Send + 'static) {
    let sock = here().dir.join("socket");
    let _ = std::fs::remove_file(&sock);
    let Ok(l) = UnixListener::bind(&sock) else { return };
    let _ = std::thread::Builder::new().name("helper".into()).stack_size(128 << 10).spawn(move || {
        for s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            let mut t = String::new();
            let _ = s.take(MOST as u64).read_to_string(&mut t);
            f(t.lines().filter(|l| !l.is_empty()).map(String::from).collect());
        }
    });
}

// ---------------------------------------------------------------- the helper's side

pub struct Setup {
    pub dir: PathBuf,
    /// Addresses the user gave; files among them may be read.
    pub urls: Vec<String>,
    /// Folders with files that may be read.
    pub folders: Vec<PathBuf>,
    /// Folders with extensions that may be read.
    pub exts: Vec<PathBuf>,
    /// Takes the addresses of further starts.
    pub listen: bool,
}
struct Helper {
    dir: PathBuf,
    exts: Vec<PathBuf>,
    /// The files that the processes of tabs may read, and folders with such files.
    #[cfg(any(target_os = "linux", windows))]
    files: Mutex<Vec<PathBuf>>,
    #[cfg(target_os = "linux")]
    line: OwnedFd,
    /// It is a process, and has no threads: only then can it make copies of itself.
    #[cfg(target_os = "linux")]
    apart: bool,
    #[cfg(target_os = "linux")]
    kids: Mutex<Vec<Kid>>,
    /// This program. After an update, there is another one in its place.
    exe: PathBuf,
    /// Downloads that are not complete. They stay open, or a file of somebody else could get the same number.
    parts: Mutex<HashMap<String, (PathBuf, File)>>,
}
/// Whether to start again after the end.
static AGAIN: AtomicBool = AtomicBool::new(false);
/// Starts the program again if that was asked for, once everything is saved. Not in a browser that is
/// locked in: there the helper does it. On Windows it is mostly the swap helper of `update.rs`.
pub fn again() {
    if AGAIN.load(Ordering::Relaxed) {
        update::start_again(&std::env::current_exe().unwrap_or_default());
    }
}
#[cfg(target_os = "linux")]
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
/// Elsewhere than on Linux it is always in this process.
pub fn start(s: Setup, apart: bool) -> Result<()> {
    // The program was inside the profile once. After the first time, whatever is there is left alone.
    let p = programs(&s.dir);
    if !p.exists() && std::fs::create_dir(&p).is_ok() {
        let _ = std::fs::rename(s.dir.join("pass/pass-cli"), p.join("pass-cli"));

    }
    // So was what Proton's program keeps about who is signed in. A page that got at the profile could put another
    // account there, so only a real folder is taken along, once, before any page runs.
    let to = pass::session(&s.dir);
    if std::fs::symlink_metadata(&to).is_err() {
        let from = s.dir.join("pass/session");
        if !(std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir()) && std::fs::rename(&from, &to).is_ok()) {
            let _ = std::fs::create_dir(&to);
        }
        // Next to the profile, nothing else keeps other users of the computer out.
        #[cfg(unix)]
        let _ = std::fs::set_permissions(&to, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    }
    start_inner(s, apart)
}

#[cfg(target_os = "linux")]
fn start_inner(s: Setup, apart: bool) -> Result<()> {
    let (mine, yours) = pair()?;
    let h = Helper { files: Mutex::new([s.folders, s.urls.iter().filter_map(|u| room(u)).collect()].concat()), dir: s.dir, exts: s.exts, line: yours, apart, kids: Default::default(), exe: std::env::current_exe().unwrap_or_default(), parts: Default::default() };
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

#[cfg(not(target_os = "linux"))]
static HERE: OnceLock<Arc<Helper>> = OnceLock::new();
#[cfg(not(target_os = "linux"))]
fn helper(dir: PathBuf, exts: Vec<PathBuf>) -> Arc<Helper> {
    Arc::new(Helper { dir, exts, #[cfg(windows)] files: Default::default(), exe: std::env::current_exe().unwrap_or_default(), parts: Default::default() })
}
/// The one that was started, or one without a profile for a browser without a window.
#[cfg(not(target_os = "linux"))]
fn here() -> &'static Arc<Helper> {
    static BARE: OnceLock<Arc<Helper>> = OnceLock::new();
    HERE.get().unwrap_or_else(|| BARE.get_or_init(|| helper(PathBuf::new(), vec![])))
}
#[cfg(not(target_os = "linux"))]
fn start_inner(s: Setup, _apart: bool) -> Result<()> {
    let _ = (s.listen, s.urls);
    let _ = HERE.set(helper(s.dir, s.exts));
    #[cfg(windows)]
    here().files.lock().unwrap().extend(s.folders);
    Ok(())
}

#[cfg(any(target_os = "linux", windows))]
/// The folder that a page from this address may use: the one it is in, as it may have pictures next to
/// it. From the user's own folder and those above only the file itself, as everything else is in there.
fn room(url: &str) -> Option<PathBuf> {
    let f = file_of(url)?;
    let d = f.parent()?;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).and_then(|h| PathBuf::from(h).canonicalize().ok()).unwrap_or_default();
    // Another drive is not above that folder, but just as much.
    Some(if home.starts_with(d) || d.parent().is_none() { f } else { d.into() })
}
/// Where the file of an address really is, after all links.
#[cfg(any(target_os = "linux", windows))]
fn file_of(url: &str) -> Option<PathBuf> {
    let u = Url::parse(url).filter(|u| u.scheme == "file")?;
    let p = String::from_utf8_lossy(&percent_decode(&u.path)).into_owned();
    #[cfg(windows)]
    let p = crate::net::url::windows_path(&p).filter(|_| u.host.is_empty())?;
    PathBuf::from(p).canonicalize().ok()
}

pub fn downloads_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("graviton-downloads-{}", std::process::id()));
    }
    // Tries of the whole browser must not leave anything among the files of the user.
    std::env::var_os("GRAVITON_DOWNLOADS").map_or_else(downloads_dir_inner, PathBuf::from)
}
#[cfg(target_os = "linux")]
fn downloads_dir_inner() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let conf = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let t = std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default();
    let named = t.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim_matches('"').replace("$HOME", &home.to_string_lossy()));
    named.map(PathBuf::from).unwrap_or(home.join("Downloads"))
}
#[cfg(not(target_os = "linux"))]
fn downloads_dir_inner() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    folders(&home).into_iter().find(|f| f.1 == "Downloads").map_or(home.join("Downloads"), |f| f.0)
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
                #[cfg(target_os = "linux")]
                let e = if full {
                    Some(28)
                } else {
                    const KEEP_SIZE: i32 = 1;
                    // SAFETY: a plain call for a file of our own. Not every file system can do it.
                    if unsafe { fallocate(f.as_raw_fd(), KEEP_SIZE, 0, size) } == 0 { None } else { Error::last_os_error().raw_os_error() }
                };
                #[cfg(not(target_os = "linux"))]
                let e = full.then_some(crate::system::FULL[0]); // files grow as the download comes in
                // Too large, the disk is full, or the user's part of it: half a file is of no use.
                if let Some(e) = e.filter(|e| crate::system::FULL.contains(e) || *e == crate::system::TOO_LARGE) {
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
pub fn show(what: impl AsRef<std::ffi::OsStr>) {
    #[cfg(unix)]
    // Waits for it, or it would stay behind as a zombie.
    let _ = Command::new(OPENER).arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    #[cfg(windows)]
    os::shell_open(what.as_ref());
}
/// The program that knows which one opens what.
#[cfg(unix)]
const OPENER: &str = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };

/// Gives a confirmed link for another program to the desktop. Never a shell, so punctuation in the
/// address is only text, and the address itself is checked again here. Waits a bounded time.
#[cfg(unix)]
fn ext_open(url: &str) -> bool {
    if !crate::page::tab::external_url_ok(url) {
        return false;
    }
    let child = Command::new(OPENER).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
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

/// The same with the program that Windows knows for this kind of address.
#[cfg(windows)]
fn ext_open(url: &str) -> bool {
    // Parts of Windows itself that take commands in this way, which other browsers never open either.
    const NEVER: [&str; 19] = [
        "hcp", "ie.http", "iehistory", "ierss", "its", "mk", "ms-appinstaller", "ms-cxh", "ms-cxh-full", "ms-help", "ms-its", "ms-msdt", "ms-officecmd", "res", "search", "search-ms", "shell", "vbscript", "vnd.ms.radio",
    ];
    let scheme = url.split(':').next().unwrap_or("");
    let ok = crate::page::tab::external_url_ok(url) && !NEVER.contains(&scheme) && os::knows(scheme);
    ok && os::shell_open(std::ffi::OsStr::new(&argument(url)))
}
/// An address as part of a command: programs get it between quotation marks, which it must not leave.
#[cfg(any(windows, test))]
fn argument(url: &str) -> String {
    let odd = |b: u8| b <= 32 || b >= 127 || b"\"<>\\^`{|}".contains(&b);
    url.bytes().fold(String::new(), |o, b| if odd(b) { format!("{o}%{b:02X}") } else { o + &*(b as char).encode_utf8(&mut [0; 4]) })
}

#[cfg(target_os = "linux")]
/// Who is at the other end of a line.
fn peer(s: &UnixStream) -> i32 {
    let (mut who, mut len) = ([0i32; 3], 12);
    // SAFETY: SO_PEERCRED fills in three numbers.
    let r = unsafe { getsockopt(s.as_raw_fd(), 1, 17, who.as_mut_ptr(), &mut len) };
    if r == 0 { who[0] } else { 0 }
}

#[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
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
            let got = receive(&h.line, &mut b);
            let t = got.as_ref().map_or(String::new(), |g| String::from_utf8_lossy(&b[..g.0]).into_owned());
            // A copy of this process becomes a tab. It is not to find there what was asked for before.
            b.fill(0);
            match got {
                Ok((n, Some(fd))) if n > 0 => h.hear(t, fd),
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

    #[cfg(target_os = "linux")]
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
            let mut how = 0;
            let there = waitpid(k.pid, &mut how, 1) == 0;
            // It stands in these bits if one has ended it.
            let signal = how & 0x7f;
            if !there && k.tab && k.due.is_none() && signal != 0 {
                eprintln!("graviton: signal {signal} has ended the process of a tab");
            }
            there
        });
        // Old kernels have no descriptors for processes.
        let old = l.iter().any(|k| k.fd.is_none()).then_some(Duration::from_millis(500));
        l.iter().filter_map(|k| Some(k.due?.saturating_duration_since(now))).chain(old).min()
    }

    #[cfg(target_os = "linux")]
    /// Does what the browser wants: what is quick at once, everything else on the side.
    fn hear(self: &Arc<Self>, t: String, fd: OwnedFd) {
        let words: Vec<&str> = t.split('\0').collect();
        match words[..] {
            ["tab"] => {
                if let Some(true) = self.copy(true) {
                    // Neither which files may be read, nor the names of downloads. The command line and what
                    // memory was given back are still there.
                    let gone = |p: PathBuf| pass::wipe(&mut p.into_os_string().into_encoded_bytes());
                    std::mem::take(&mut *self.files.lock().unwrap()).into_iter().for_each(gone);
                    for (name, (p, _)) in std::mem::take(&mut *self.parts.lock().unwrap()) {
                        pass::wipe(&mut name.into_bytes());
                        gone(p);
                    }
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
    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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

    #[cfg(target_os = "linux")]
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
            #[cfg(target_os = "linux")]
            ["notices"] => {
                if let Err(e) = super::portal::notices(s) {
                    eprintln!("graviton: no notices: {e}");
                }
            }
            #[cfg(target_os = "linux")]
            ["voice"] => drop(match super::speech::dispatcher::connect() {
                Ok(c) => send(&s, b"y", Some(&c)),
                Err(e) => send(&s, format!("n{e}").as_bytes(), None),
            }),
            ["extension", "choose", how @ ..] => super::give::serve_folder(&self.dir, how, s),
            ["extension", how @ ..] => super::unpacked::serve(&self.dir, &self.exts, how, s),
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
        let same = !m.file_type().is_symlink() && m.is_file() && os::same_open_file(&f, &p);
        if same { Ok(p) } else { Err(Error::other("there is another file in its place")) }
    }
    fn keep(&self, part: &str, name: &str) -> Result<String> {
        let p = self.known(part)?;
        #[cfg(target_os = "linux")]
        {
            // An empty file keeps the name free from everybody else until the other one takes its place.
            let (_, n) = create(p.parent().unwrap_or(Path::new("/")), name, 0)?;
            std::fs::rename(&p, p.with_file_name(&n)).inspect_err(|_| drop(std::fs::remove_file(p.with_file_name(&n))))?;
            Ok(n)
        }
        #[cfg(not(target_os = "linux"))]
        {
            // The system warns before it starts programs from the internet, if it knows that they are.
            os::mark(&p);
            // This never overwrites a file of the user, so there is no need to keep the name free first.
            let dir = p.parent().unwrap_or(Path::new("."));
            for i in 0..1000 {
                let n = candidate(name, i)?;
                match os::move_file(&p, &dir.join(&n)) {
                    Ok(()) => return Ok(n),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e),
                }
            }
            Err(Error::other("too many files with this name"))
        }
    }
    fn discard(&self, part: &str) {
        let _ = self.known(part).and_then(std::fs::remove_file);
    }

    #[cfg(target_os = "linux")]
    fn read(&self, p: &str) -> Result<File> {
        const NONBLOCK_NOCTTY: i32 = 0o4000 | 0o400;
        let no = || Error::other(format!("web pages must never get at your files, so Graviton only opens those that it is started with. Do that in a terminal: graviton '{p}'"));
        let f = File::options().read(true).custom_flags(NONBLOCK_NOCTTY).open(p)?;
        // Where it really is, after all links, and with nothing in between that could change it.
        let at = std::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
        let ok = f.metadata()?.is_file() && self.files.lock().unwrap().iter().any(|d| at.starts_with(d));
        if ok { Ok(f) } else { Err(no()) }
    }

    #[cfg(windows)]
    fn read(&self, p: &str) -> Result<File> {
        let f = open_inner(p)?;
        // As above: where it really is, now that it is open.
        let ok = os::path_of(&f).is_some_and(|at| self.files.lock().unwrap().iter().any(|d| at.starts_with(d)));
        let no = || Error::other("web pages must never get at your files, so Graviton only opens those that you open yourself. Do that by pressing Enter in the address bar");
        if ok { Ok(f) } else { Err(no()) }
    }

    /// Answers a request. The reader sees the end when `s` is dropped. Everything about files is done
    /// without a line there: see `part_pub` and the others, and `give.rs`.
    #[cfg(not(target_os = "linux"))]
    fn answer(&self, words: &[&str], mut s: HelperStream) {
        let r = match words {
            ["update", what] => update::serve(&self.exe, what),
            ["show", "data"] => Ok(show(&self.dir)).map(|_| String::new()),
            ["show", "downloads"] => std::fs::create_dir_all(downloads_dir()).map(|_| show(downloads_dir())).map(|_| String::new()),
            ["show", l] if l.starts_with(pass::SIGN_IN) => Ok(show(l)).map(|_| String::new()),
            ["ext-open", u] => ext_open(u).then(String::new).ok_or(ErrorKind::NotFound.into()),
            ["pass", how @ ..] => return pass::serve(&self.dir, how, s),
            ["extension", how @ ..] => return super::unpacked::serve(&self.dir, &self.exts, how, s),
            _ => Err(ErrorKind::Unsupported.into()),
        };
        let _ = std::io::Write::write_all(&mut s, r.map_or_else(|e| format!("n{e}"), |t| format!("y{t}")).as_bytes());
    }
}
/// Starts the program again once it has ended.
#[cfg(not(target_os = "linux"))]
pub fn restart() {
    AGAIN.store(true, Ordering::Relaxed);
}

#[cfg(target_os = "linux")]
fn reply(s: UnixStream, r: Result<(File, String)>) {
    let _ = match r {
        Ok((f, t)) => send(&s, format!("y{t}").as_bytes(), Some(&f)),
        Err(e) => send(&s, format!("n{e}").as_bytes(), None),
    };
}

// ---------------------------------------------------------------- what other systems do differently

/// The user's folders, which can be anywhere, with their names here.
#[cfg(not(target_os = "linux"))]
pub fn folders(home: &Path) -> Vec<(PathBuf, &'static str)> {
    os::folders(home)
}
/// Disks and sticks.
#[cfg(not(target_os = "linux"))]
pub fn disks() -> Vec<(String, PathBuf)> {
    os::disks()
}
#[cfg(not(target_os = "linux"))]
fn space_of(f: &File) -> Option<u64> {
    os::free_space(f)
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;
    use std::ffi::{c_char, c_void, CString};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    extern "C" {
        fn renamex_np(from: *const c_char, to: *const c_char, flags: u32) -> i32;
        fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, len: usize, at: u32, options: i32) -> i32;
        fn fstatvfs(fd: i32, to: *mut Room) -> i32;
    }
    /// The start of `struct statvfs`, and more room than the rest needs.
    #[repr(C)]
    struct Room {
        block: std::ffi::c_ulong,
        part: std::ffi::c_ulong,
        blocks: u32,
        free: u32,
        available: u32,
        rest: [u64; 16],
    }

    fn text(p: &Path) -> Result<CString> {
        CString::new(p.as_os_str().as_bytes()).map_err(|_| ErrorKind::InvalidInput.into())
    }
    /// Gives a file another name, but never that of one that is there.
    pub fn move_file(from: &Path, to: &Path) -> Result<()> {
        const EXCL: u32 = 4;
        let (a, b) = (text(from)?, text(to)?);
        // SAFETY: both end with a zero and outlive the call.
        if unsafe { renamex_np(a.as_ptr(), b.as_ptr(), EXCL) } == 0 {
            return Ok(());
        }
        match Error::last_os_error() {
            // Other file systems than Apple's own cannot do that, but they have links or no other programs that hurry.
            e if e.raw_os_error() == Some(45) => match std::fs::hard_link(from, to) {
                Ok(()) => std::fs::remove_file(from),
                Err(_) if to.exists() => Err(ErrorKind::AlreadyExists.into()),
                Err(_) => std::fs::rename(from, to),
            },
            e => Err(e),
        }
    }
    /// Notes that a file is from the internet, for Gatekeeper.
    pub fn mark(p: &Path) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let v = format!("0083;{now:08x};Graviton;");
        if let Ok(p) = text(p) {
            // SAFETY: names end with a zero, and there are so many bytes.
            unsafe { setxattr(p.as_ptr(), c"com.apple.quarantine".as_ptr(), v.as_ptr().cast(), v.len(), 0, 0) };
        }
    }
    pub fn free_space(f: &File) -> Option<u64> {
        let mut r = Room { block: 0, part: 0, blocks: 0, free: 0, available: 0, rest: [0; 16] };
        // SAFETY: it is shorter than this.
        let ok = unsafe { fstatvfs(f.as_raw_fd(), &mut r) } == 0;
        ok.then(|| (r.part as u64).saturating_mul(r.available as u64))
    }
    pub fn folders(home: &Path) -> Vec<(PathBuf, &'static str)> {
        [("Desktop", "Desktop"), ("Documents", "Documents"), ("Downloads", "Downloads"), ("Pictures", "Pictures"), ("Music", "Music"), ("Movies", "Videos")].map(|(d, name)| (home.join(d), name)).into()
    }
    pub fn disks() -> Vec<(String, PathBuf)> {
        let mut l: Vec<_> = std::fs::read_dir("/Volumes").into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).take(20).collect();
        l.sort();
        l
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::ffi::{c_void, OsStr, OsString};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetFinalPathNameByHandleW(h: *mut c_void, buf: *mut u16, len: u32, flags: u32) -> u32;
        fn GetDiskFreeSpaceExW(path: *const u16, free_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
        fn GetFileInformationByHandle(h: *mut c_void, info: *mut FileInfo) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(window: *mut c_void, verb: *const u16, file: *const u16, args: *const u16, dir: *const u16, show: i32) -> isize;
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: *mut c_void, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(p: *mut c_void);
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, len: *mut u32) -> i32;
    }

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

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
    /// The path of a file in the form that may be longer than 260 letters.
    fn long(p: &Path) -> Vec<u16> {
        let dir = p.parent().and_then(|d| d.canonicalize().ok());
        wide(dir.zip(p.file_name()).map_or(p.into(), |(d, n)| d.join(n)).as_os_str())
    }

    /// Two connected ends of a loopback stream, matched by port so nobody else can slip into `accept` first.
    pub fn pair() -> Result<(HelperStream, HelperStream)> {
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

    /// Gives a file another name, but never that of one that is there.
    pub fn move_file(from: &Path, to: &Path) -> Result<()> {
        let (a, b) = (long(from), long(to));
        // SAFETY: both strings are null-terminated and outlive the call; without flags nothing is replaced.
        let ok = unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) };
        if ok != 0 { Ok(()) } else { Err(Error::last_os_error()) }
    }
    /// Notes that a file is from the internet, for SmartScreen and Office. Not every file system can do that.
    pub fn mark(p: &Path) {
        let mut s = p.as_os_str().to_os_string();
        s.push(":Zone.Identifier");
        let _ = std::fs::write(s, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }

    fn info_of(h: *mut c_void) -> Option<(u32, u32, u32)> {
        let mut info = FileInfo { attrs: 0, created: [0; 2], accessed: [0; 2], written: [0; 2], volume: 0, size_hi: 0, size_lo: 0, links: 0, index_hi: 0, index_lo: 0 };
        // SAFETY: `info` has the layout of BY_HANDLE_FILE_INFORMATION and outlives the call.
        let ok = unsafe { GetFileInformationByHandle(h, &mut info) };
        (ok != 0).then(|| (info.volume, info.index_hi, info.index_lo))
    }

    /// Whether `p` is still the very file that open handle `f` points at (same volume and file number).
    pub fn same_open_file(f: &File, p: &Path) -> bool {
        let Ok(cur) = File::options().read(true).open(p) else { return false };
        info_of(f.as_raw_handle()).is_some_and(|a| Some(a) == info_of(cur.as_raw_handle()))
    }

    /// Where an open file is, after all links, in the form that `canonicalize` has.
    pub fn path_of(f: &File) -> Option<PathBuf> {
        let mut b = vec![0u16; 1 << 15];
        // SAFETY: `b` is a buffer of `b.len()` wide characters.
        let n = unsafe { GetFinalPathNameByHandleW(f.as_raw_handle(), b.as_mut_ptr(), b.len() as u32, 0) };
        (0 < n && (n as usize) < b.len()).then(|| OsString::from_wide(&b[..n as usize]).into())
    }
    pub fn free_space(f: &File) -> Option<u64> {
        let p = path_of(f)?;
        let d = wide(p.parent().unwrap_or(&p).as_os_str());
        let mut free = 0u64;
        // SAFETY: `d` is a null-terminated directory path and `free` is a valid out-pointer.
        let ok = unsafe { GetDiskFreeSpaceExW(d.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }

    pub fn folders(home: &Path) -> Vec<(PathBuf, &'static str)> {
        let of = |id: Guid| {
            let mut p = std::ptr::null_mut();
            // SAFETY: it returns a new text that ends with a zero, which is ours to free.
            unsafe {
                let ok = SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut p) == 0 && !p.is_null();
                let path = ok.then(|| PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, (0..).take_while(|i| *p.add(*i) != 0).count()))));
                CoTaskMemFree(p.cast());
                path
            }
        };
        [
            (Guid(0xB4BF_CC3A, 0xDB2C, 0x424C, [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41]), "Desktop"),
            (Guid(0xFDD3_9AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]), "Documents"),
            (Guid(0x374D_E290, 0x123F, 0x4565, [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B]), "Downloads"),
            (Guid(0x33E2_8130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB]), "Pictures"),
            (Guid(0x4BD8_D571, 0x6D19, 0x48D3, [0xBE, 0x97, 0x42, 0x22, 0x20, 0x08, 0x0E, 0x43]), "Music"),
            (Guid(0x1898_9B1D, 0x99B5, 0x455B, [0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC]), "Videos"),
        ]
        .into_iter()
        .map(|(id, name)| (of(id).unwrap_or(home.join(name)), name))
        .collect()
    }
    pub fn disks() -> Vec<(String, PathBuf)> {
        // SAFETY: plain calls; a set bit is a letter that is in use.
        let used = unsafe { GetLogicalDrives() };
        let root = |c: char| format!("{c}:\\");
        // Sticks, disks and those of other computers. An empty slot for discs would only make noise.
        let shown = |c: &char| matches!(unsafe { GetDriveTypeW(wide(OsStr::new(&root(*c))).as_ptr()) }, 2..=4);
        ('A'..='Z').enumerate().filter(|(i, _)| used >> i & 1 != 0).map(|(_, c)| c).filter(shown).map(|c| (format!("{c}:"), root(c).into())).collect()
    }

    /// Opens a folder, a file or an address like a double click does.
    pub fn shell_open(what: &OsStr) -> bool {
        let (what, null) = (wide(what), std::ptr::null());
        // SAFETY: the texts end with a zero and outlive the call; 1 is SW_SHOWNORMAL.
        unsafe { ShellExecuteW(std::ptr::null_mut(), wide(OsStr::new("open")).as_ptr(), what.as_ptr(), null, null, 1) > 32 }
    }
    /// Whether some program has said that it opens addresses that begin like this.
    pub fn knows(scheme: &str) -> bool {
        const CLASSES_ROOT: isize = 0x8000_0000u32 as i32 as isize;
        const ANY: u32 = 0xffff;
        let (key, value) = (wide(OsStr::new(scheme)), wide(OsStr::new("URL Protocol")));
        // SAFETY: only asks whether it is there.
        unsafe { RegGetValueW(CLASSES_ROOT, key.as_ptr(), value.as_ptr(), ANY, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 }
    }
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

    #[cfg(target_os = "linux")]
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
        let h = Helper { dir: d.join("profile"), exts: vec![], files: Mutex::new(vec![room(&format!("file://{}/site/a%20page.html", d.display())).unwrap()]), line, apart: false, kids: Default::default(), exe: PathBuf::new(), parts: Default::default() };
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
    fn only_files_that_were_opened() {
        let d = std::env::temp_dir().join(format!("graviton-rooms-{}", std::process::id()));
        for p in ["site\\pictures", "other"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        for p in ["site\\a page.html", "site\\pictures\\b", "other\\c"] {
            std::fs::write(d.join(p), p).unwrap();
        }
        let url = |p: &str| crate::net::url::of_file(d.join(p).to_str().unwrap());
        let text = |h: &Helper, p: &str| h.read(d.join(p).to_str().unwrap()).and_then(std::io::read_to_string);
        let mut h = Helper { dir: PathBuf::new(), exts: vec![], files: Default::default(), exe: PathBuf::new(), parts: Default::default() };
        assert!(text(&h, "site\\a page.html").is_err());
        h.files = Mutex::new(vec![room(&url("site\\a page.html")).unwrap()]);
        for p in ["site\\a page.html", "SITE\\A Page.HTML", "site\\pictures\\b"] {
            assert!(text(&h, p).unwrap().starts_with("site"), "{p}");
        }
        for p in ["other\\c", "site\\..\\other\\c", "site/../other/c"] {
            assert!(text(&h, p).unwrap_err().to_string().contains("address bar"), "{p}");
        }
        assert!(text(&h, "site\\pictures").is_err());
        // Another folder with that name at its beginning is another one.
        (std::fs::create_dir_all(d.join("site2")).unwrap(), std::fs::write(d.join("site2\\x"), "").unwrap());
        assert!(text(&h, "site2\\x").is_err());
        // A folder that leads somewhere else does not help. Everybody may make those.
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/j"]).arg(d.join("site\\link")).arg(d.join("other")).output().unwrap();
        assert!(made.status.success() && d.join("site\\link\\c").exists());
        assert!(text(&h, "site\\link\\c").is_err());

        // Only the file itself from the user's own folder and the beginning of a drive, nothing from other computers.
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).canonicalize().unwrap();
        assert_eq!(room(&crate::net::url::of_file(home.to_str().unwrap())).unwrap(), home);
        for u in ["https://example.com/C:/Windows/win.ini", "file://localhost2/C:/Windows/win.ini", "file:///Windows/win.ini", "file:///C:/no/such/file"] {
            assert!(room(u).is_none(), "{u}");
        }
        assert!(room("file:///C:/Windows/win.ini").unwrap().ends_with("Windows"));
        assert!(room("file:///C:/Windows").unwrap().ends_with("Windows"));
        std::fs::remove_dir(d.join("site\\link")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn parts_never_overwrite() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("graviton-win-helper-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let h = Helper { dir: d.clone(), exts: vec![], #[cfg(windows)] files: Default::default(), exe: PathBuf::new(), parts: Default::default() };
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
