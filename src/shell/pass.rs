//! Logins from Proton Pass, through `pass-cli`, Proton's own program for the command line. The
//! vault stays there: only names, user names and addresses of the entries are kept here, and a
//! password is fetched when its entry is picked.
use super::*;
use crate::net::url::site_of;
use crate::page::Filled;
use super::helper::HelperStream;
use std::fs::File;
use std::io::{Read, Write};
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::Path;
#[cfg(unix)]
use std::process::Child;
use std::process::{Command, Stdio};
use std::sync::Mutex;
#[cfg(windows)]
use console::Term;

const HOME: &str = "https://proton.me/download/pass-cli/";
/// Where people sign in, and the only site that is opened with another browser.
pub const SIGN_IN: &str = "https://account.proton.me/";
/// The list of entries is fetched again after this time, when a login field asks for it.
const FRESH: Duration = Duration::from_secs(600);
const PATIENCE: Duration = Duration::from_secs(60);
/// An entry can be picked for this long after the user has done something with the page.
const SOON: Duration = Duration::from_secs(6);

/// Output that may contain passwords. It is large enough from the start to never be moved, and
/// overwritten in the end.
struct Secret(Vec<u8>);
impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
pub(super) fn wipe(b: &mut [u8]) {
    // SAFETY: plain writes to borrowed bytes, in a way that is not optimized out.
    b.iter_mut().for_each(|b| unsafe { std::ptr::write_volatile(b, 0) });
}
fn wipe_text(s: &mut String) {
    // SAFETY: zeros are valid UTF-8.
    wipe(unsafe { s.as_bytes_mut() });
}
fn wipe_json(j: &mut Json) {
    match j {
        Json::Str(s) => wipe_text(s),
        Json::Arr(a) => a.iter_mut().for_each(wipe_json),
        Json::Obj(o) => o.iter_mut().for_each(|e| wipe_json(&mut e.1)),
        _ => {}
    }
}

#[derive(Debug, PartialEq)]
pub enum Trouble {
    SignedOut,
    /// The desktop's store for passwords, which has the key to the session, does not answer.
    Keyring,
    Other(String),
}
impl Trouble {
    fn from(text: &str) -> Trouble {
        let t = text.to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| t.contains(w));
        if has(&["secret service is unavailable"]) {
            return Trouble::Keyring;
        }
        if has(&["requires an authenticated client", "not authenticated", "not logged in", "please login", "session has been invalidated", "cannot get the encryption key"]) {
            return Trouble::SignedOut;
        }
        // "Error: what happened", then perhaps "Caused by:" and details.
        let l = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>();
        let e = l.iter().find_map(|l| l.strip_prefix("Error: ")).or(l.last().copied()).unwrap_or("pass-cli stopped without saying why");
        Trouble::Other(e.chars().take(200).collect())
    }
    fn text(&self) -> String {
        match self {
            Trouble::SignedOut => "Proton Pass has signed you out. Sign in again in the settings.".into(),
            Trouble::Keyring if cfg!(target_os = "linux") => "Your desktop's password store (KWallet or GNOME Keyring) is locked or not running. Unlock it, then try again.".into(),
            Trouble::Keyring => "The password store of this computer is locked. Unlock it, then try again.".into(),
            Trouble::Other(s) => format!("Proton Pass: {s}"),
        }
    }
}

/// `pass-cli` as the browser sees it: the helper runs it.
#[derive(Clone, Copy)]
struct Cli {
    /// The key to the session is in the desktop's password store. Otherwise the kernel keeps it, until
    /// the computer is turned off.
    dbus: bool,
}

impl Cli {
    fn ask(&self, words: &[&str]) -> std::io::Result<HelperStream> {
        helper::ask(&[&["pass", if self.dbus { "dbus" } else { "kernel" }], words].concat())
    }
    /// One of the requests in `serve`; what it printed comes after a `y`.
    fn run(&self, words: &[&str]) -> Result<Secret, Trouble> {
        let mut out = Secret(Vec::with_capacity(16 << 20));
        self.ask(words).and_then(|mut s| s.read_to_end(&mut out.0)).map_err(|e| Trouble::Other(e.to_string()))?;
        match out.0.split_first() {
            Some((b'y', _)) => Ok(out),
            Some((_, t)) => Err(Trouble::from(&String::from_utf8_lossy(t))),
            None => Err(Trouble::from("")),
        }
    }
    /// Runs a command and hands its JSON to `f`; all of it is overwritten afterwards.
    fn json<T>(&self, words: &[&str], f: impl FnOnce(&Json) -> Option<T>) -> Result<T, Trouble> {
        let out = self.run(words)?;
        let mut j = std::str::from_utf8(&out.0[1..]).ok().and_then(json::parse).unwrap_or(Json::Null);
        let r = f(&j).ok_or_else(|| Trouble::Other("pass-cli gave an answer that Graviton does not understand".into()));
        wipe_json(&mut j);
        r
    }

    fn list(&self) -> Result<Vec<Login>, Trouble> {
        let vaults = self.json(&["vaults"], |j| Some(j.get("vaults")?.as_arr().iter().map(|v| v.s("share_id").to_string()).collect::<Vec<_>>()))?;
        let mut all = vec![];
        for v in vaults.iter().filter(|v| !v.is_empty()) {
            all.extend(self.json(&["items", v], |j| Some(j.get("items")?.as_arr().iter().filter_map(|i| Login::read(i, v)).collect::<Vec<_>>()))?);
        }
        all.sort_by_key(|l| l.title.to_lowercase());
        Ok(all)
    }
    /// User name and password of an entry, or its current one-time code, for the page that it was picked on.
    fn get(&self, key: &str, code: bool, page: &Url) -> Result<[String; 3], Trouble> {
        let (share, item) = key.split_once('/').unwrap_or_default();
        // The list that it was picked from may be old, and what is fetched here is not.
        let view = self.json(&["view", share, item], |j| {
            let i = j.get("item").unwrap_or(j);
            let l = login_of(i)?;
            Some(still_for(i, page).then(|| [user_of(l).into(), if code { String::new() } else { l.s("password").into() }, String::new()]))
        })?;
        let Some(view) = view else { return Err(Trouble::Other("this entry is not saved for this site any more".into())) };
        if !code {
            return Ok(view);
        }
        self.json(&["totp", share, item], |j| {
            let Json::Obj(o) = j else { return None };
            let c = o.iter().find(|e| e.0.starts_with("totp")).or(o.first())?.1.as_str()?;
            Some([String::new(), String::new(), c.into()])
        })
    }
}

fn login_of(item: &Json) -> Option<&Json> {
    item.get("content")?.get("content")?.get("Login")
}
fn user_of(l: &Json) -> &str {
    if l.s("username").trim().is_empty() { l.s("email").trim() } else { l.s("username").trim() }
}
/// Whether an entry as it is now is still one for this page: not thrown away, and none of its addresses taken from
/// it since the list was read. An answer that says nothing of addresses leaves that to the list.
fn still_for(item: &Json, page: &Url) -> bool {
    let told = login_of(item).is_some_and(|l| l.get("urls").is_some());
    !item.s("state").eq_ignore_ascii_case("trashed") && (!told || Login::read(item, "").is_some_and(|l| l.fits(page)))
}

/// An entry of the vault, without its secrets.
#[derive(Debug)]
pub struct Login {
    /// Its vault and its own name for Proton, with a slash in between.
    key: String,
    title: String,
    user: String,
    at: Vec<Url>,
    code: bool,
}
impl Login {
    fn read(item: &Json, vault: &str) -> Option<Login> {
        let l = login_of(item)?;
        let share = Some(item.s("share_id")).filter(|s| !s.is_empty()).unwrap_or(vault);
        let at = l.get("urls").map_or(&[][..], Json::as_arr).iter().filter_map(|u| {
            let u = u.as_str().unwrap_or(u.s("url")).trim();
            let u = Url::parse(&if u.contains("://") { u.to_string() } else { format!("https://{u}") })?;
            (u.is_http() && !u.host.is_empty()).then_some(u)
        });
        let title = Some(item.get("content")?.s("title")).filter(|t| !t.is_empty()).unwrap_or(item.s("title"));
        Some(Login { key: format!("{share}/{}", item.s("id")), title: title.into(), user: user_of(l).into(), at: at.collect(), code: !l.s("totp_uri").is_empty() || !l.s("totp").is_empty() })
    }
    /// Whether it was saved for this page's site: the same host, or one the page's host is a part of.
    /// Passwords only go over an open line if they were saved for one.
    fn fits(&self, page: &Url) -> bool {
        let bare = |h: &str| h.strip_prefix("www.").unwrap_or(h).to_string();
        self.at.iter().any(|u| {
            let (p, s) = (bare(&page.host), bare(&u.host));
            let part = p.strip_suffix(&s).is_some_and(|r| r.ends_with('.')) && s.contains('.') && !s.bytes().all(|b| b.is_ascii_digit() || b == b'.');
            // `github.io` is no site; `someone.github.io` is.
            let part = part && site_of(&p) == site_of(&s);
            (p == s || part) && u.port == page.port && (page.scheme == "https" || page.scheme == "http" && u.scheme == "http")
        })
    }
    fn label(&self) -> String {
        if self.user.is_empty() { self.title.clone() } else { format!("{}  ·  {}", self.user, self.title) }
    }
}

// ---------------------------------------------------------------- in the helper

/// How to start `pass-cli`. Graviton has a session of its own, apart from the one in a terminal.
struct Program {
    exe: PathBuf,
    session: PathBuf,
    dbus: bool,
}
impl Program {
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(&self.exe);
        // It is made for terminals, and would open one.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
        c.args(args).env("PROTON_PASS_SESSION_DIR", &self.session).env("PROTON_PASS_KEY_PROVIDER", "keyring");
        c.env("PROTON_PASS_LINUX_KEYRING", if self.dbus { "dbus" } else { "kernel" }).env("PASS_LOG_LEVEL", "off").env("NO_COLOR", "1");
        c
    }
    /// Whether it went well, and what it printed or complained about.
    fn run(&self, args: &[&str]) -> std::io::Result<(bool, Secret)> {
        let mut c = self.command(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let read = |mut f: Box<dyn Read + Send>, room: usize| {
            std::thread::spawn(move || {
                let mut s = Secret(Vec::with_capacity(room));
                let _ = f.read_to_end(&mut s.0);
                s
            })
        };
        let (out, err) = (read(Box::new(c.stdout.take().unwrap()), 16 << 20), read(Box::new(c.stderr.take().unwrap()), 1 << 10));
        let end = Instant::now() + PATIENCE;
        let ok = loop {
            match c.try_wait()? {
                Some(s) => break s.success(),
                None if Instant::now() > end => {
                    let _ = c.kill();
                    let _ = c.wait();
                    return Err(std::io::Error::other("no answer from Proton within a minute"));
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let (out, err) = (out.join().unwrap(), err.join().unwrap());
        Ok((ok, if ok { out } else { err }))
    }
}

fn own_cli(dir: &Path) -> PathBuf {
    helper::programs(dir).join(if cfg!(windows) { "pass-cli.exe" } else { "pass-cli" })
}
/// Where Proton's program keeps who is signed in. Not in the profile, which the browser can write to: a page that
/// got that far could put the session of another account there, and what is saved next would go to that one.
pub(super) fn session(dir: &Path) -> PathBuf {
    helper::programs(dir).join("session")
}
/// Where the program is: one the user has installed, or the one that Graviton has fetched. Never one
/// from the profile, where the browser could have put it.
fn find(dir: &Path) -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".local/bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let name = if cfg!(windows) { "pass-cli.exe" } else { "pass-cli" };
    let ok = |f: &PathBuf| {
        let exec = f.metadata().is_ok_and(|m| m.is_file() && exec_bit(&m));
        f.is_absolute() && !f.starts_with(dir) && exec
    };
    std::env::split_paths(&path).chain(home).map(|d| d.join(name)).chain([own_cli(dir)]).find(ok)
}
#[cfg(unix)]
fn exec_bit(m: &std::fs::Metadata) -> bool {
    m.permissions().mode() & 0o111 != 0
}
#[cfg(windows)]
fn exec_bit(m: &std::fs::Metadata) -> bool {
    !m.permissions().readonly()
}

/// Does what the browser asks for: one of these commands, and nothing else.
pub fn serve(dir: &Path, words: &[&str], mut s: HelperStream) {
    let mut say = |r: std::io::Result<(bool, Secret)>| {
        let (ok, t) = r.unwrap_or_else(|e| (false, Secret(format!("Error: {e}").into())));
        let _ = s.write_all(if ok { b"y" } else { b"n" }).and_then(|_| s.write_all(&t.0));
    };
    let [store, words @ ..] = words else { return };
    if words == ["install"] {
        return say(fetch(&own_cli(dir)));
    }
    let Some(exe) = find(dir) else { return say(Err(std::io::Error::other("pass-cli is not there any more"))) };
    let p = Program { exe, session: session(dir), dbus: *store == "dbus" };
    let share = |v: &str| format!("--share-id={v}");
    say(match words {
        ["info"] => p.run(&["info"]),
        ["vaults"] => p.run(&["vault", "list", "--output", "json"]),
        // Addresses are part of what counts as secret.
        ["items", v] => p.run(&["item", "list", &share(v), "--filter-type", "login", "--filter-state", "active", "--output", "json", "--show-secrets"]),
        [what @ ("view" | "totp"), v, i] => p.run(&["item", what, &share(v), &format!("--item-id={i}"), "--output", "json"]),
        ["logout"] => p.run(&["logout"]),
        ["forget"] => p.run(&["logout", "--force"]),
        ["login"] => {
            // `helper::start` has made it, if it could. Where it is now, only this keeps other users of the computer out.
            let _ = std::fs::create_dir_all(&p.session);
            #[cfg(unix)]
            let _ = std::fs::set_permissions(&p.session, std::fs::Permissions::from_mode(0o700));
            match Term::start(p.command(&["login"])) {
                Ok(t) => return sign_in(t, s),
                Err(e) => Err(e),
            }
        }
        _ => Err(std::io::ErrorKind::Unsupported.into()),
    })
}

/// Passes on what `pass-cli` prints, and the answers of the user. In the end comes a zero, and `y` or `n`.
/// The sign-in is stopped when the browser hangs up.
fn sign_in((t, mut out): (Term, File), mut s: HelperStream) {
    let t = Arc::new(t);
    if let Ok(answers) = s.try_clone() {
        let t = t.clone();
        std::thread::spawn(move || {
            std::io::BufRead::lines(std::io::BufReader::new(answers)).map_while(Result::ok).for_each(|l| t.answer(&l));
            t.stop();
        });
    }
    let mut b = [0; 4096];
    let mut plain = Plain::default();
    while let Some(n) = out.read(&mut b).ok().filter(|n| *n > 0) {
        if s.write_all(&plain.text(&b[..n])).is_err() {
            break;
        }
    }
    let _ = s.write_all(if t.wait() { b"\0y" } else { b"\0n" });
    let _ = s.shutdown(Shutdown::Both);
}

/// Runs this program once more, for `install`: it may write to the folder, and it takes the memory for
/// the download with it.
fn fetch(to: &Path) -> std::io::Result<(bool, Secret)> {
    let o = Command::new(if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe()? }).arg("--fetch-pass-cli").arg(to).stdin(Stdio::null()).stdout(Stdio::null()).output()?;
    Ok((o.status.success(), Secret(o.stderr)))
}
pub fn install_and_exit(to: &str) -> ! {
    let r = install(Path::new(to));
    if let Err(e) = &r {
        eprintln!("{e}");
    }
    std::process::exit(r.is_err() as i32)
}

#[cfg(unix)]
extern "C" {
    fn posix_openpt(flags: i32) -> i32;
    fn grantpt(fd: i32) -> i32;
    fn unlockpt(fd: i32) -> i32;
    fn ptsname_r(fd: i32, buf: *mut u8, len: usize) -> i32;
    fn setsid() -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
    fn ioctl(fd: i32, what: std::ffi::c_ulong, ...) -> i32;
}

/// A sign-in that is under way, in the helper. It runs in a terminal, as `pass-cli` asks for the second password of a
/// vault there and nowhere else.
#[cfg(unix)]
struct Term {
    tty: Mutex<File>,
    child: Mutex<Child>,
}
#[cfg(unix)]
impl Term {
    fn start(mut c: Command) -> std::io::Result<(Term, File)> {
        /// Without it, the terminal becomes that of Graviton itself if a desktop started it, and takes it
        /// along when it is closed.
        const O_NOCTTY: i32 = if cfg!(target_os = "linux") { 0o400 } else { 0x20000 };
        const O_CLOEXEC: i32 = if cfg!(target_os = "linux") { 0o2000000 } else { 0x100_0000 };
        const FLAGS: i32 = 0o2 | O_NOCTTY | O_CLOEXEC; // 2 is for reading and writing
        const TIOCSCTTY: std::ffi::c_ulong = if cfg!(target_os = "linux") { 0x540E } else { 0x2000_7461 };
        // SAFETY: plain C calls on a descriptor that is owned by `tty` from the start; `pre_exec` only
        // makes system calls.
        unsafe {
            let fd = posix_openpt(FLAGS);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let tty = File::from_raw_fd(fd);
            let mut name = [0u8; 64];
            if grantpt(fd) != 0 || unlockpt(fd) != 0 || ptsname_r(fd, name.as_mut_ptr(), name.len()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let name = String::from_utf8_lossy(&name[..name.iter().position(|b| *b == 0).unwrap_or(0)]).into_owned();
            let end = File::options().read(true).write(true).custom_flags(O_NOCTTY).open(name)?;
            c.stdin(end.try_clone()?).stdout(end.try_clone()?).stderr(end);
            c.pre_exec(|| {
                setsid();
                ioctl(0, TIOCSCTTY, 0i32);
                Ok(())
            });
            let child = c.spawn()?;
            debug_assert!(tty.as_raw_fd() == fd);
            let read = tty.try_clone()?;
            Ok((Term { tty: Mutex::new(tty), child: Mutex::new(child) }, read))
        }
    }
    fn answer(&self, s: &str) {
        let _ = self.tty.lock().unwrap().write_all(format!("{}\n", s.replace(['\n', '\r'], "")).as_bytes());
    }
    fn stop(&self) {
        let mut c = self.child.lock().unwrap();
        // It leads a group, in which there may be others that it has started.
        if let Ok(None) = c.try_wait() {
            // SAFETY: only a system call. The number is still that of the program, as nobody has asked for its end.
            unsafe { kill(-(c.id() as i32), 9) };
        }
    }
    fn wait(&self) -> bool {
        loop {
            if let Ok(Some(s)) = self.child.lock().unwrap().try_wait() {
                return s.success();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Takes the commands for a terminal out of what a program prints there: colours, or where to write next.
#[derive(Default)]
struct Plain {
    /// The command that is not complete yet.
    esc: Vec<u8>,
}
impl Plain {
    fn text(&mut self, b: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        for &c in b {
            match self.esc[..] {
                [] if c != 27 => {
                    out.push(c);
                    continue;
                }
                [] => {}
                // Titles and links: up to a bell, or an escape and a backslash.
                [_, b']', ..] if c != 7 && !(c == b'\\' && self.esc.last() == Some(&27)) => {}
                [_, b'[', ..] if !(0x40..0x7f).contains(&c) => {}
                [_] if matches!(c, b'[' | b']') => {}
                [_, b'[', ..] => {
                    // Windows leaves out empty space by going on somewhere else.
                    match c {
                        b'C' => out.push(b' '),
                        b'H' | b'f' | b'B' | b'E' => out.push(b'\n'),
                        _ => {}
                    }
                    self.esc.clear();
                    continue;
                }
                _ => {
                    self.esc.clear();
                    continue;
                }
            }
            self.esc.push(c);
            // Nothing sensible is this long.
            if self.esc.len() > 8192 {
                self.esc.clear();
            }
        }
        out
    }
}

/// The same for Windows, where a terminal is called a console.
#[cfg(windows)]
mod console {
    use super::*;
    use std::ffi::{c_void, OsStr, OsString};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;

    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreatePipe(read: *mut Handle, write: *mut Handle, how: *const c_void, size: u32) -> i32;
        fn CreatePseudoConsole(size: u32, input: Handle, output: Handle, flags: u32, to: *mut Handle) -> i32;
        fn ClosePseudoConsole(c: Handle);
        fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
        fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, what: usize, value: *const c_void, size: usize, old: *mut c_void, len: *mut usize) -> i32;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(app: *const u16, line: *mut u16, p: *const c_void, t: *const c_void, inherit: i32, flags: u32, env: *const u16, dir: *const u16, start: *const Startup, out: *mut Made) -> i32;
        fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
        fn GetExitCodeProcess(h: Handle, code: *mut u32) -> i32;
        fn TerminateProcess(h: Handle, code: u32) -> i32;
        fn CloseHandle(h: Handle) -> i32;
    }
    /// STARTUPINFOEXW.
    #[repr(C)]
    struct Startup {
        size: u32,
        texts: [*mut u16; 3],
        numbers: [u32; 8],
        words: [u16; 2],
        reserved: *mut u8,
        handles: [Handle; 3],
        list: *mut c_void,
    }
    /// PROCESS_INFORMATION.
    #[repr(C)]
    struct Made {
        process: Handle,
        thread: Handle,
        ids: [u32; 2],
    }

    /// What has become of the program; its handle is only good before that.
    enum State {
        Runs(usize),
        Ended(bool),
    }
    pub struct Term {
        keys: Mutex<File>,
        state: Arc<Mutex<State>>,
    }

    /// Puts a word between quotation marks if that is needed.
    fn quoted(w: &OsStr) -> String {
        let w = w.to_string_lossy();
        if !w.is_empty() && !w.contains([' ', '\t', '"']) { w.into_owned() } else { format!("\"{}\"", w.replace('"', "\\\"")) }
    }
    fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain([0]).collect()
    }

    impl Term {
        pub fn start(c: Command) -> std::io::Result<(Term, File)> {
            let line = std::iter::once(c.get_program()).chain(c.get_args()).map(quoted).collect::<Vec<_>>().join(" ");
            let mut env: Vec<(OsString, OsString)> = std::env::vars_os().filter(|(k, _)| !c.get_envs().any(|(o, _)| o.eq_ignore_ascii_case(k))).collect();
            env.extend(c.get_envs().filter_map(|(k, v)| Some((k.into(), v?.into()))));
            let mut block: Vec<u16> = env.iter().flat_map(|(k, v)| k.encode_wide().chain([b'=' as u16]).chain(v.encode_wide()).chain([0])).collect();
            block.push(0);
            let last = std::io::Error::last_os_error;
            // SAFETY: plain Windows calls. Every handle has one owner: the files below, or it is closed here. The
            // list of attributes is as large as Windows says, and it, the texts and the block outlive the call.
            unsafe {
                let (mut from, mut keys, mut out, mut to) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
                if CreatePipe(&mut from, &mut keys, std::ptr::null(), 0) == 0 {
                    return Err(last());
                }
                // The console's own ends are closed when these go.
                let (from_file, keys) = (File::from_raw_handle(from), File::from_raw_handle(keys));
                if CreatePipe(&mut out, &mut to, std::ptr::null(), 0) == 0 {
                    return Err(last());
                }
                let (out, to_file) = (File::from_raw_handle(out), File::from_raw_handle(to));
                // So wide that no address is broken into lines: 4000 letters, and 60 lines.
                let mut console = std::ptr::null_mut();
                let r = CreatePseudoConsole(60 << 16 | 4000, from, to, 0, &mut console);
                if r != 0 {
                    return Err(std::io::Error::from_raw_os_error(r));
                }
                let mut size = 0;
                InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
                let mut list = vec![0usize; size.div_ceil(8)];
                let list = list.as_mut_ptr().cast::<c_void>();
                const PSEUDOCONSOLE: usize = 0x0002_0016;
                let mut made = Made { process: std::ptr::null_mut(), thread: std::ptr::null_mut(), ids: [0; 2] };
                let mut ok = InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0;
                if ok {
                    let mut s = Startup { size: size_of::<Startup>() as u32, texts: [std::ptr::null_mut(); 3], numbers: [0; 8], words: [0; 2], reserved: std::ptr::null_mut(), handles: [std::ptr::null_mut(); 3], list };
                    // STARTF_USESTDHANDLES without any: it must not get those of this process.
                    s.numbers[7] = 0x100;
                    // EXTENDED_STARTUPINFO_PRESENT and CREATE_UNICODE_ENVIRONMENT.
                    ok = UpdateProcThreadAttribute(list, 0, PSEUDOCONSOLE, console, size_of::<Handle>(), std::ptr::null_mut(), std::ptr::null_mut()) != 0
                        && CreateProcessW(std::ptr::null(), wide(&line).as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x0008_0400, block.as_ptr(), std::ptr::null(), &s, &mut made) != 0;
                    let e = last();
                    DeleteProcThreadAttributeList(list);
                    if !ok {
                        ClosePseudoConsole(console);
                        return Err(e);
                    }
                }
                if !ok {
                    let e = last();
                    ClosePseudoConsole(console);
                    return Err(e);
                }
                drop((from_file, to_file));
                CloseHandle(made.thread);
                let state = Arc::new(Mutex::new(State::Runs(made.process as usize)));
                let (told, h, console) = (state.clone(), made.process as usize, console as usize);
                std::thread::spawn(move || {
                    let h = h as Handle;
                    let mut code = 1;
                    WaitForSingleObject(h, u32::MAX);
                    GetExitCodeProcess(h, &mut code);
                    {
                        let mut s = told.lock().unwrap();
                        *s = State::Ended(code == 0);
                        CloseHandle(h);
                    }
                    // Whoever reads what it has printed gets the rest of it, and then the end.
                    ClosePseudoConsole(console as Handle);
                });
                Ok((Term { keys: Mutex::new(keys), state }, out))
            }
        }
        pub fn answer(&self, s: &str) {
            let _ = self.keys.lock().unwrap().write_all(format!("{}\r", s.replace(['\n', '\r'], "")).as_bytes());
        }
        pub fn stop(&self) {
            if let State::Runs(h) = *self.state.lock().unwrap() {
                // SAFETY: only a call; the handle is not closed as long as this is locked.
                unsafe { TerminateProcess(h as Handle, 1) };
            }
        }
        pub fn wait(&self) -> bool {
            loop {
                if let State::Ended(ok) = *self.state.lock().unwrap() {
                    return ok;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// The address for signing in, once all of it has been printed.
fn link(text: &str) -> Option<String> {
    let at = text.find(SIGN_IN)?;
    let end = text[at..].find(char::is_whitespace)?;
    Some(text[at..at + end].into())
}

/// Fetches Proton's program, for people who don't have it, and checks that it is what Proton lists.
fn install(to: &Path) -> Result<(), String> {
    let get = |u: &str| {
        let r = net().fetch_blocking(Request::get(Url::parse(u).filter(|_| u.starts_with(HOME)).ok_or("unexpected address")?, Kind::Fetch, None))?;
        if r.status == 200 { Ok(r) } else { Err(format!("Proton's server answered with an error (HTTP {})", r.status)) }
    };
    let list = json::parse(&get(&format!("{HOME}versions.json"))?.text()).unwrap_or(Json::Null);
    // Windows runs programs for the other kind of processor, too.
    let arch = if cfg!(windows) { "x86_64" } else { std::env::consts::ARCH };
    let it = list.get("passCliVersions").and_then(|v| v.get("urls")?.get(std::env::consts::OS)?.get(arch)).ok_or("Proton has no version for this computer")?;
    let r = get(it.s("url"))?;
    let sum: String = ring::digest::digest(&ring::digest::SHA256, &r.body).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if it.s("hash") != sum {
        return Err("the download is damaged, please try again".into());
    }
    let packed = it.s("url").ends_with(".zip").then(|| crate::net::out_of_zip(&r.body, "pass-cli.exe").ok_or("the download cannot be unpacked")).transpose()?;
    let tmp = to.with_extension("tmp");
    let done = std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| std::fs::write(&tmp, packed.as_ref().unwrap_or(&r.body)));
    #[cfg(unix)]
    let done = done.and_then(|_| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o700)));
    done.and_then(|_| std::fs::rename(&tmp, to)).map_err(|e| e.to_string())
}

/// News from the threads that wait for `pass-cli`. The number tells what was started before something
/// was cancelled.
pub enum Note {
    Installed(u32, Result<(), String>),
    /// The sign-in can begin, with the key in the desktop's store or not.
    Ready(u32, bool),
    Link(u32, String),
    Ask(u32),
    SignedIn(u32, Result<bool, String>),
    Listed(u32, Result<Vec<Login>, Trouble>),
    Got { inst: u32, ticket: u64, what: Result<[String; 3], Trouble> },
}

#[derive(Default, PartialEq, Clone, Copy)]
enum State {
    #[default]
    Out,
    Installing,
    Signing,
    In,
}

/// A login field that somebody went into.
pub struct Field {
    pub inst: u32,
    pub ticket: u64,
    pub url: String,
    pub code: bool,
    /// Asked for through the menu, so there is an answer in any case.
    pub asked: bool,
}

#[derive(Default)]
pub struct Pass {
    state: State,
    round: u32,
    logins: Vec<Login>,
    at: Option<Instant>,
    loading: bool,
    waiting: Vec<Field>,
    /// The entries that were shown last, with the page and the ticket of the field: only those can be picked.
    shown: Option<(u32, u64, Vec<String>)>,
    /// The pages that an entry is being fetched for.
    getting: Vec<u32>,
    /// The line to a sign-in that is under way.
    term: Option<HelperStream>,
    link: String,
    ask: bool,
    error: String,
}
impl Drop for Pass {
    fn drop(&mut self) {
        self.term.iter().for_each(|t| drop(t.shutdown(Shutdown::Both)));
    }
}

impl Browser {
    fn cli(&self) -> Option<Cli> {
        find(&self.dir).map(|_| Cli { dbus: self.set.group("pass", "dbus") })
    }
    pub(super) fn pass_start(&mut self) {
        if self.set.group("pass", "on") {
            self.pass.state = State::In;
        }
    }
    pub(super) fn pass_on(&self) -> bool {
        self.pass.state == State::In
    }

    pub(super) fn pass_state(&self) -> Json {
        let p = &self.pass;
        let cli = find(&self.dir);
        let s = match p.state {
            State::Out if cli.is_none() => "missing",
            State::Out => "out",
            State::Installing => "installing",
            State::Signing => "signing",
            State::In => "in",
        };
        obj! {
            "state": s, "link": p.link.as_str(), "ask": p.ask, "error": p.error.as_str(), "loading": p.loading, "listed": p.at.is_some(), "count": p.logins.len(),
            "sites": p.logins.iter().filter(|l| !l.at.is_empty()).count(), "own": cli.is_some_and(|c| c == own_cli(&self.dir)), "lasting": self.set.group("pass", "dbus"),
        }
    }
    fn pass_tell(&self) {
        self.emit("ui:pass", self.pass_state());
    }
    fn pass_reset(&mut self, state: State) {
        let round = self.pass.round + 1;
        // Stops a sign-in that is under way.
        self.pass = Pass::default();
        (self.pass.state, self.pass.round) = (state, round);
        if self.set.group("pass", "on") != (state == State::In) {
            self.set.set(&obj! {"pass": obj! {"on": state == State::In}});
        }
    }

    /// What the settings page asks for.
    pub(super) fn pass_do(&mut self, what: &str, p: &Json) {
        let (tx, cli) = (self.tx.clone(), self.cli());
        let note = move |n: Note| drop(tx.send(Ev::Pass(n)));
        match (what, cli) {
            ("install", _) => {
                self.pass_reset(State::Installing);
                let round = self.pass.round;
                std::thread::spawn(move || {
                    let r = Cli { dbus: false }.run(&["install"]).map(drop);
                    note(Note::Installed(round, r.map_err(|e| if let Trouble::Other(t) = e { t } else { e.text() })));
                });
            }
            ("login", Some(mut c)) => {
                self.pass_reset(State::Signing);
                let round = self.pass.round;
                std::thread::spawn(move || {
                    // Only the desktop's store remembers the sign-in when the computer restarts.
                    c.dbus = !cfg!(target_os = "linux") || std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some();
                    c.dbus = c.dbus && !matches!(c.run(&["info"]), Err(Trouble::Keyring));
                    let _ = c.run(&["forget"]);
                    note(Note::Ready(round, c.dbus));
                });
            }
            ("cancel", _) => self.pass_reset(State::Out),
            ("extra", _) => {
                self.pass.ask = false;
                self.pass.error.clear();
                if let Some(t) = &mut self.pass.term {
                    let _ = t.write_all(format!("{}\n", p.s("text").replace(['\n', '\r'], "")).as_bytes());
                }
            }
            ("logout", Some(c)) => {
                self.pass_reset(State::Out);
                std::thread::spawn(move || {
                    if c.run(&["logout"]).is_err() {
                        let _ = c.run(&["forget"]);
                    }
                });
            }
            ("refresh", _) => self.pass_load(),
            ("open", _) if !self.pass.link.is_empty() => {
                let _ = helper::ask(&["show", &self.pass.link]);
            }
            ("copy", _) => {
                let l = self.pass.link.clone();
                self.win.copy(&l);
            }
            _ => {}
        }
        self.pass_tell();
    }

    fn pass_sign_in(&mut self, dbus: bool) {
        let (t, mut out) = match (Cli { dbus }).ask(&["login"]).and_then(|s| Ok((s.try_clone()?, s))) {
            Ok(t) => t,
            Err(e) => {
                self.pass_reset(State::Out);
                self.pass.error = e.to_string();
                return;
            }
        };
        self.pass.term = Some(t);
        let (tx, round) = (self.tx.clone(), self.pass.round);
        std::thread::spawn(move || {
            let (mut text, mut buf, mut from, mut linked) = (String::new(), [0; 4096], 0, false);
            let note = |n: Note| drop(tx.send(Ev::Pass(n)));
            while let Some(n) = out.read(&mut buf).ok().filter(|n| *n > 0) {
                text += &String::from_utf8_lossy(&buf[..n]);
                if let Some(l) = link(&text).filter(|_| !linked) {
                    linked = true;
                    note(Note::Link(round, l));
                }
                if text[from..].to_lowercase().contains("extra password:") {
                    from = text.len();
                    note(Note::Ask(round));
                }
            }
            let r = match text.rsplit_once('\0') {
                Some((_, "y")) => Ok(dbus),
                Some((t, _)) => Err(Trouble::from(t).text()),
                // It could not even begin.
                None => Err(Trouble::from(text.trim_start_matches('n')).text()),
            };
            note(Note::SignedIn(round, r));
        });
    }

    fn pass_load(&mut self) {
        if self.pass.state != State::In || self.pass.loading {
            return;
        }
        self.pass.loading = true;
        let (tx, round) = (self.tx.clone(), self.pass.round);
        let Some(c) = self.cli() else {
            return drop(tx.send(Ev::Pass(Note::Listed(round, Err(Trouble::Other("pass-cli is not there any more".into()))))));
        };
        std::thread::spawn(move || {
            let r = c.list();
            crate::page::trim_heap();
            let _ = tx.send(Ev::Pass(Note::Listed(round, r)));
        });
    }

    pub(super) fn pass_note(&mut self, n: Note) {
        let round = self.pass.round;
        match n {
            Note::Installed(r, res) if r == round => {
                self.pass_reset(State::Out);
                self.pass.error = res.err().unwrap_or_default();
            }
            Note::Link(r, l) if r == round => self.pass.link = l,
            Note::Ask(r) if r == round => {
                // Asked again: the first one was wrong.
                if self.pass.link.is_empty() {
                    self.pass.error = "That password was not right. Try again.".into();
                }
                self.pass.link.clear();
                self.pass.ask = true;
            }
            Note::Ready(r, dbus) if r == round => self.pass_sign_in(dbus),
            Note::SignedIn(r, Ok(dbus)) if r == round => {
                self.set.set(&obj! {"pass": obj! {"dbus": dbus}});
                self.pass_reset(State::In);
                self.set.save();
                self.pass_load();
                self.toast("toast", "Signed in to Proton Pass");
            }
            Note::SignedIn(r, Err(e)) if r == round => {
                self.pass_reset(State::Out);
                self.pass.error = e;
            }
            Note::Listed(r, res) if r == round => {
                self.pass.loading = false;
                let waiting = std::mem::take(&mut self.pass.waiting);
                match res {
                    Ok(l) => {
                        (self.pass.logins, self.pass.at) = (l, Some(Instant::now()));
                        self.pass.error.clear();
                        waiting.iter().for_each(|f| self.pass_offer(f));
                    }
                    Err(e) => {
                        waiting.iter().for_each(|f| self.pass_show(f, vec![]));
                        self.pass_trouble(e);
                    }
                }
            }
            Note::Got { inst, ticket, what } => {
                self.pass.getting.retain(|i| *i != inst);
                match what {
                    Ok([user, pass, code]) => {
                        if let Some(t) = self.tabs.iter().find(|t| t.inst == inst).and_then(|t| t.live.as_ref()) {
                            t.send(Cmd::Fill(Arc::new(Filled { ticket, user, pass, code })));
                        }
                    }
                    Err(e) => self.pass_trouble(e),
                }
            }
            _ => return,
        }
        self.pass_tell();
    }
    fn pass_trouble(&mut self, e: Trouble) {
        self.toast("toast", &e.text());
        if e == Trouble::SignedOut {
            self.pass_reset(State::Out);
        }
        self.pass.error = e.text();
    }

    /// Somebody went into a login field.
    pub(super) fn pass_field(&mut self, f: Field) {
        if self.pass.state != State::In {
            return;
        }
        if self.pass.at.is_some() {
            self.pass_offer(&f);
        } else {
            self.pass_show(&f, vec![("Reading your vault…".into(), String::new())]);
            self.pass.waiting.retain(|w| w.inst != f.inst);
            self.pass.waiting.push(f);
        }
        if self.pass.at.is_none_or(|t| t.elapsed() > FRESH) {
            self.pass_load();
        }
    }
    fn pass_offer(&mut self, f: &Field) {
        let Some(u) = Url::parse(&f.url) else { return };
        let mut rows: Vec<_> = self.pass.logins.iter().filter(|l| l.fits(&u) && (l.code || !f.code)).map(|l| (l.label(), l.key.clone())).collect();
        if rows.is_empty() && f.asked {
            rows.push((format!("Nothing saved for {}", u.host), String::new()));
        }
        self.pass_show(f, rows);
    }
    /// Shows the lines below the field; none take away what is there.
    fn pass_show(&mut self, f: &Field, rows: Vec<(String, String)>) {
        if let Some(t) = self.tabs.iter().find(|t| t.inst == f.inst && t.id == self.active).and_then(|t| t.live.as_ref()) {
            self.pass.shown = Some((f.inst, f.ticket, rows.iter().map(|r| r.1.clone()).filter(|k| !k.is_empty()).collect()));
            t.send(Cmd::Logins { ticket: f.ticket, head: if f.code { "Proton Pass: one-time code" } else { "Proton Pass" }.into(), rows });
        }
    }
    /// An entry was picked.
    pub(super) fn pass_pick(&mut self, f: Field, key: String) {
        // That is what the page says. It only counts in the tab that is in front, for an entry that was shown there
        // last, after a click or a key that the browser itself has just given to that page, and one at a time.
        let shown = self.pass.shown.as_ref().is_some_and(|s| s.0 == f.inst && s.1 == f.ticket && s.2.contains(&key)) && self.tabs.iter().any(|t| t.inst == f.inst && t.id == self.active);
        let done = self.give.used.get().is_some_and(|u| u.0 == f.inst && u.1.elapsed() < SOON);
        let Some(u) = Url::parse(&f.url).filter(|u| shown && done && !self.pass.getting.contains(&f.inst) && self.pass.logins.iter().any(|l| l.key == key && l.fits(u))) else { return };
        let Some(c) = self.cli().filter(|_| self.pass.state == State::In) else { return };
        self.pass.getting.push(f.inst);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let what = c.get(&key, f.code, &u);
            let _ = tx.send(Ev::Pass(Note::Got { inst: f.inst, ticket: f.ticket, what }));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEM: &str = r#"{"id":"i1","share_id":"s1","vault_id":"v1","content":{"title":"Work","note":"","item_uuid":"u","content":{"Login":{"username":"","email":"a@b.c","password":"geheim","urls":["https://www.example.com/login",{"url":"http://192.168.0.1"},"shop.example.org"],"totp_uri":"otpauth://totp/x"}},"extra_fields":[]},"state":"Active"}"#;

    #[test]
    fn entries() {
        let l = Login::read(&json::parse(ITEM).unwrap(), "s0").unwrap();
        assert_eq!((l.key.as_str(), l.label().as_str(), l.code), ("s1/i1", "a@b.c  ·  Work", true));
        assert!(!format!("{l:?}").contains("geheim"));
        // 1.192.168.0.1 is no address at all.
        let on = |u: &str| Url::parse(u).is_some_and(|u| l.fits(&u));
        for u in ["https://example.com/", "https://www.example.com/a?b", "https://login.example.com/", "http://192.168.0.1/admin", "https://shop.example.org/"] {
            assert!(on(u), "{u}");
        }
        for u in ["http://example.com/", "https://badexample.com/", "https://example.com.evil.net/", "https://example.org/", "https://example.com:8443/", "http://1.192.168.0.1/", "http://192.168.0.1:81/", "about:blank"] {
            assert!(!on(u), "{u}");
        }
    }
    #[test]
    fn fetched_again() {
        let page = Url::parse("https://example.com/").unwrap();
        let on = |t: &str| still_for(&json::parse(t).unwrap(), &page);
        assert!(on(ITEM) && on(&ITEM.replace("\"urls\"", "\"other\"")));
        assert!(!on(&ITEM.replace("https://www.example.com/login", "https://example.net")) && !on(&ITEM.replace("Active", "Trashed")));
    }
    #[test]
    fn shared_domains() {
        let l = Login::read(&json::parse(&ITEM.replace("https://www.example.com/login", "https://github.io")).unwrap(), "").unwrap();
        assert!(!l.fits(&Url::parse("https://evil.github.io/").unwrap()));
    }
    #[test]
    fn messages() {
        assert_eq!(Trouble::from("Error: This operation requires an authenticated client\n"), Trouble::SignedOut);
        assert_eq!(Trouble::from("Error: Error creating client features\n\nCaused by:\n    Linux keyring: D-Bus secret service is unavailable or locked."), Trouble::Keyring);
        assert_eq!(Trouble::from("\nError: No route\n"), Trouble::Other("No route".into()));
        assert_eq!(link("open:\n\nhttps://account.proton.me/desktop/login?app=pass#payload=0%3AM"), None);
        assert_eq!(link("open:\n\nhttps://account.proton.me/x#payload=0\r\n\r\nWaiting").as_deref(), Some("https://account.proton.me/x#payload=0"));
    }
    /// The same in a process like one that a desktop starts: at the head of a session without a terminal.
    #[cfg(unix)]
    #[test]
    fn terminal_from_a_desktop() {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "shell::pass::tests::terminal"]).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: only a system call.
        unsafe { c.pre_exec(|| if setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
        let s = c.status().unwrap();
        assert!(s.success(), "{s}");
    }
    #[test]
    fn plain_text() {
        let mut p = Plain::default();
        assert_eq!(p.text(b"a\x1b[1;31mb\x1b[0m c\x1b]0;title\x07d\x1b]8;;x\x1b\\e\x1b[5Cf\x1b[2;1Hg\x1bMh"), b"ab cde f\ngh");
        // In pieces, too.
        let all: Vec<u8> = b"a\x1b[?25lb\x1b]0;t\x07c".iter().flat_map(|b| p.text(&[*b])).collect();
        assert_eq!(all, b"abc");
    }
    /// All the way through both halves, with a program that acts like Proton's.
    #[test]
    fn sign_in_and_stop() {
        let run = |script: &str| {
            let mut c = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
            c.args([if cfg!(windows) { "/c" } else { "-c" }, script]);
            let ((mine, yours), t) = (helper::lines().unwrap(), Term::start(c).unwrap());
            (mine, std::thread::spawn(move || sign_in(t, yours)))
        };
        let read = if cfg!(windows) { "set /p a=what?& call echo https://account.proton.me/x#payload=0 got %^a%& exit 0" } else { "read a < /dev/tty; echo \"https://account.proton.me/x#payload=0 got $a\"; exit 0" };
        let (mut s, h) = run(read);
        s.write_all(b"two words\n").unwrap();
        let mut t = String::new();
        s.read_to_string(&mut t).unwrap();
        assert!(t.contains("got two words") && t.ends_with("\0y"), "{t:?}");
        assert_eq!(link(&t).as_deref(), Some("https://account.proton.me/x#payload=0"));
        h.join().unwrap();
        let (s, h) = run(if cfg!(windows) { "ping -n 30 127.0.0.1 >nul" } else { "sleep 30" });
        let t = Instant::now();
        s.shutdown(Shutdown::Both).unwrap();
        h.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(5));
    }
    #[cfg(unix)]
    #[test]
    fn terminal() {
        let mut c = Command::new("sh");
        c.args(["-c", "read a < /dev/tty; echo \"got $a\"; exit 3"]);
        let (t, mut f) = Term::start(c).unwrap();
        t.answer("two words\n");
        let (mut s, mut b) = (String::new(), [0; 256]);
        while let Some(n) = f.read(&mut b).ok().filter(|n| *n > 0) {
            s += &String::from_utf8_lossy(&b[..n]);
        }
        assert!(s.contains("got two words") && !t.wait(), "{s}");
        // Closing it must not hang up on this process.
        drop((t, f));
        std::thread::sleep(Duration::from_millis(100));
    }
}
