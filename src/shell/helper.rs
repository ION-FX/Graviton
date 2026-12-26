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
use super::{give, pass, update};
use crate::apart::{inside, line};
use crate::net::url::percent_decode;
use crate::net::url::Url;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Error, ErrorKind, IsTerminal, Read, Result};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Requests and lists of addresses are not longer than this.
const MOST: usize = 1 << 16;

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

/// Sends a packet in one go.
fn send(to: &impl AsRawFd, b: &[u8], fd: Option<&dyn AsRawFd>) -> Result<()> {
    match line::send(to.as_raw_fd(), [b, &[]], fd.map(|f| f.as_raw_fd()), true)? {
        n if n == b.len() => Ok(()),
        _ => Err(ErrorKind::WriteZero.into()),
    }
}
fn receive(from: &impl AsRawFd, b: &mut [u8]) -> Result<(usize, Option<OwnedFd>)> {
    line::receive(from.as_raw_fd(), b)
}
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

static LINE: OnceLock<OwnedFd> = OnceLock::new();

/// Sends a request; the answer comes on the line that is returned.
pub fn ask(words: &[&str]) -> Result<UnixStream> {
    let l = LINE.get().ok_or(ErrorKind::Unsupported)?;
    if words.iter().any(|w| w.contains('\0')) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let (mine, yours) = UnixStream::pair()?;
    send(l, words.join("\0").as_bytes(), Some(&yours))?;
    Ok(mine)
}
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
/// Starts the process of a tab, and returns the line to it.
pub fn tab() -> Result<OwnedFd> {
    ask(&["tab"]).map(Into::into)
}
/// Sees to it that this one ends, soon.
pub fn end_tab(pid: u32) {
    let _ = ask(&["end", &pid.to_string()]);
}
/// Opens a file for a page with a `file:` address.
pub fn open(path: &str) -> Result<File> {
    if let Some(t) = inside::me() {
        return t.file(path);
    }
    match File::open(path) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied && LINE.get().is_some() => ask_file(&["read", path]).map(|f| f.0),
        r => r,
    }
}
/// A new file for a download that is still to come, with room for so many bytes, and what it is called.
pub fn part(name: &str, size: u64) -> Result<(File, String)> {
    ask_file(&["part", name, &size.to_string()])
}
/// Gives it the name that it is to have, or a similar one if that is taken. Returns that.
pub fn keep(part: &str, name: &str) -> Result<String> {
    let mut t = String::new();
    ask(&["keep", part, name])?.read_to_string(&mut t)?;
    match t.strip_prefix('y') {
        Some(n) => Ok(n.into()),
        None => Err(Error::other(t.get(1..).filter(|t| !t.is_empty()).unwrap_or("no answer").to_string())),
    }
}
/// Deletes it. Waits until that is done if `now`.
pub fn discard(part: &str, now: bool) {
    if let Ok(mut s) = ask(&["discard", part]) {
        let _ = now.then(|| s.read_to_end(&mut vec![]));
    }
}
/// How much still fits on the disk that a file is on.
pub fn space(f: &File) -> Option<u64> {
    let mut b = [0u64; 32];
    // SAFETY: `struct statvfs` begins with the sizes and numbers of blocks and is shorter than this.
    let r = unsafe { fstatvfs(f.as_raw_fd(), b.as_mut_ptr()) };
    (r == 0).then(|| b[1].saturating_mul(b[4]))
}
/// Programs need some room, too. What is small may use it.
pub const SPARE: u64 = 500 << 20;
/// Hands over the addresses that other starts of Graviton want opened, for as long as it runs.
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
    files: Mutex<Vec<PathBuf>>,
    line: OwnedFd,
    /// It is a process, and has no threads: only then can it make copies of itself.
    apart: bool,
    kids: Mutex<Vec<Kid>>,
    /// This program. After an update, there is another one in its place.
    exe: PathBuf,
    /// Downloads that are not complete. They stay open, or a file of somebody else could get the same number.
    parts: Mutex<HashMap<String, (PathBuf, File)>>,
}
/// Whether to start again after the end.
static AGAIN: AtomicBool = AtomicBool::new(false);
/// Starts the program again if that was asked for, once everything is saved. Not in a browser that is
/// locked in: there the helper does it.
pub fn again() {
    if AGAIN.load(Ordering::Relaxed) {
        update::start_again(&std::env::current_exe().unwrap_or_default());
    }
}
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
pub fn start(s: Setup, apart: bool) -> Result<()> {
    // The program was inside the profile once. After the first time, whatever is there is left alone.
    let p = programs(&s.dir);
    if !p.exists() && std::fs::create_dir(&p).is_ok() {
        let _ = std::fs::rename(s.dir.join("pass/pass-cli"), p.join("pass-cli"));
    }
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
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let conf = std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from);
    let t = std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default();
    let named = t.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim_matches('"').replace("$HOME", &home.to_string_lossy()));
    named.map(PathBuf::from).unwrap_or(home.join("Downloads"))
}
/// A new, empty file with room for so many bytes; never one that is there already.
fn create(dir: &Path, name: &str, size: i64) -> Result<(File, String)> {
    let name = name.trim_start_matches('.');
    if name.is_empty() || name.contains('/') {
        return Err(Error::other("bad file name"));
    }
    std::fs::create_dir_all(dir)?;
    let (stem, ext) = name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    for i in 0..1000 {
        let n = if i == 0 { name.to_string() } else { format!("{stem} ({i}){ext}") };
        match File::options().read(true).write(true).create_new(true).open(dir.join(&n)) {
            Ok(f) => {
                const KEEP_SIZE: i32 = 1;
                // SAFETY: a plain call for a file of our own. Not every file system can do it.
                let e = if size > 50 << 20 && space(&f).is_some_and(|s| s < SPARE + size as u64) {
                    Some(28)
                } else if unsafe { fallocate(f.as_raw_fd(), KEEP_SIZE, 0, size) } == 0 {
                    None
                } else {
                    Error::last_os_error().raw_os_error()
                };
                // Too large, the disk is full, or the user's part of it: half a file is of no use.
                if let Some(e @ (27 | 28 | 122)) = e {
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
    // Waits for it, or it would stay behind as a zombie.
    let _ = Command::new("xdg-open").arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// Gives a confirmed link for another program to the desktop. Never a shell, so punctuation in the
/// address is only text, and the address itself is checked again here. Waits a bounded time.
fn ext_open(url: &str) -> bool {
    if !crate::page::tab::external_url_ok(url) {
        return false;
    }
    let child = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    let until = Instant::now() + Duration::from_secs(15);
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

/// Who is at the other end of a line.
fn peer(s: &UnixStream) -> i32 {
    let (mut who, mut len) = ([0i32; 3], 12);
    // SAFETY: SO_PEERCRED fills in three numbers.
    let r = unsafe { getsockopt(s.as_raw_fd(), 1, 17, who.as_mut_ptr(), &mut len) };
    if r == 0 { who[0] } else { 0 }
}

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
            ["choose", how @ ..] => give::serve(&self.dir, how, s),
            ["give"] => give::bring(&self.dir, s),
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
        let (p, f) = self.parts.lock().unwrap().remove(part).ok_or(ErrorKind::PermissionDenied)?;
        let m = std::fs::symlink_metadata(&p).map_err(|_| Error::other("the file is not there any more"))?;
        let own = f.metadata()?;
        if (m.dev(), m.ino()) == (own.dev(), own.ino()) { Ok(p) } else { Err(Error::other("there is another file in its place")) }
    }
    fn keep(&self, part: &str, name: &str) -> Result<String> {
        let p = self.known(part)?;
        // An empty file keeps the name free from everybody else until the other one takes its place.
        let (_, n) = create(p.parent().unwrap_or(Path::new("/")), name, 0)?;
        std::fs::rename(&p, p.with_file_name(&n)).inspect_err(|_| drop(std::fs::remove_file(p.with_file_name(&n))))?;
        Ok(n)
    }
    fn discard(&self, part: &str) {
        let _ = self.known(part).and_then(std::fs::remove_file);
    }

    fn read(&self, p: &str) -> Result<File> {
        const NONBLOCK_NOCTTY: i32 = 0o4000 | 0o400;
        let no = || Error::other(format!("web pages must never get at your files, so Graviton only opens those that it is started with. Do that in a terminal: graviton '{p}'"));
        let f = File::options().read(true).custom_flags(NONBLOCK_NOCTTY).open(p)?;
        // Where it really is, after all links, and with nothing in between that could change it.
        let at = std::fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
        let ok = f.metadata()?.is_file() && self.files.lock().unwrap().iter().any(|d| at.starts_with(d));
        if ok { Ok(f) } else { Err(no()) }
    }
}

fn reply(s: UnixStream, r: Result<(File, String)>) {
    let _ = match r {
        Ok((f, t)) => send(&s, format!("y{t}").as_bytes(), Some(&f)),
        Err(e) => send(&s, format!("n{e}").as_bytes(), None),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn files_and_downloads() {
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
}
