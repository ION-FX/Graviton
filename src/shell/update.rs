//! New versions of Graviton, from its page on GitHub.
//!
//! The browser only says when. It has no say in what is fetched, from where, or where it goes: the helper
//! starts this program once more for that, outside of the lock and only for as long as it takes.
//!
//! A release has a list next to the program: which version it is, and the size and checksum of the file.
//! The list is signed with a key that is not on GitHub, and the other half of that key is in here. So
//! neither somebody on the way nor somebody who gets into the account can hand out a program of their
//! own. Only newer versions are taken, and only if they start on this computer.
use super::*;
use crate::media::av;
use crate::net::Response;
use std::fs::File;
use std::io::{Error, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where the releases are. Only the scripts that make them set it: who builds Graviton from the source gets new versions
/// from there, too, and would not want to have the program replaced.
const FROM: Option<&str> = option_env!("GRAVITON_UPDATES");
/// The public half of the key for releases, as hexadecimal digits.
const KEY: &str = match option_env!("GRAVITON_UPDATES_KEY") {
    Some(k) => k,
    None => include_str!("release.pub"),
};
/// How often to look, in hours, and how many seconds after the start at the earliest.
const EVERY: f64 = 12.;
const AFTER: Duration = Duration::from_secs(30);
/// Lists and programs are not larger than this.
const LIST: usize = 1 << 16;
const PROGRAM: usize = 100 << 20;

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- the program that fetches it

/// What a list says.
#[derive(Debug, PartialEq)]
struct Offer {
    version: String,
    file: String,
    size: usize,
    sum: String,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim().as_bytes();
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    s.len().is_multiple_of(2).then(|| s.chunks(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect())?
}
fn sum(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
fn numbers(v: &str) -> Option<[u32; 3]> {
    let l: Vec<u32> = v.split('.').map(|n| n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<_>>()?;
    l.try_into().ok()
}
fn newer(a: &str, than: &str) -> bool {
    matches!((numbers(a), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// Reads a list. Nothing in it counts before the signature in its last line has been checked.
fn read(list: &[u8], key: &str) -> Res<Offer> {
    let bad = || "the list of the new version is not signed by Graviton's makers".to_string();
    let end = list.windows(11).rposition(|w| w == b"\nsignature ").ok_or_else(bad)? + 1;
    let sign = std::str::from_utf8(&list[end + 10..]).ok().and_then(unhex).ok_or_else(bad)?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, unhex(key).ok_or_else(bad)?).verify(&list[..end], &sign).map_err(|_| bad())?;
    let t = std::str::from_utf8(&list[..end]).map_err(|e| e.to_string())?;
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ')).unwrap_or_default().to_string();
    // A list can say until when it holds, in seconds since 1970. After that it is an old one that somebody plays back,
    // to keep a newer version from being found.
    let (until, now) = (get("until"), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    if !until.is_empty() && !until.parse::<u64>().is_ok_and(|t| t >= now) {
        return Err("the list of the new version is out of date".into());
    }
    let o = Offer { version: get("graviton"), file: get("file"), size: get("size").parse().unwrap_or(0), sum: get("sha256") };
    // The file belongs to this kind of computer: a signed list for another one is of no use here.
    let fits = get("for") == format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH) && !o.file.contains('/') && numbers(&o.version).is_some();
    if fits { Ok(o) } else { Err("the list of the new version makes no sense".into()) }
}

/// What there is in a release for this computer: the program, the free decoders for videos that come with it, and
/// the texts about both.
#[derive(Debug, Default, PartialEq)]
struct Files {
    program: Vec<u8>,
    media: Option<Vec<u8>>,
    texts: Vec<(&'static str, Vec<u8>)>,
}
/// The licenses are first: by them one sees that the others are Graviton's, too.
const TEXTS: [&str; 4] = ["THIRD-PARTY-LICENSES.txt", "LICENSE", "NOTICE", "README.md"];

/// Whether a member of the release archive is the program itself for this kind of computer.
fn is_program_member(name: &str, windows: bool) -> bool {
    matches!(name.rsplit('/').next(), Some("graviton")) || (windows && name.rsplit('/').next() == Some("graviton.exe"))
}

/// The files out of a packed release.
fn unpack(b: &[u8]) -> Res<Files> {
    unpack_for(b, cfg!(windows))
}
fn unpack_for(b: &[u8], windows: bool) -> Res<Files> {
    let t = crate::net::gunzip(b)?;
    let (mut at, mut out, bad) = (0, Files::default(), || "the release cannot be unpacked".to_string());
    while let Some(head) = t.get(at..at + 512).filter(|h| h[0] != 0) {
        let text = |r: std::ops::Range<usize>| String::from_utf8_lossy(&head[r]).trim_matches(['\0', ' ']).to_string();
        let size = usize::from_str_radix(&text(124..136), 8).map_err(|_| bad())?;
        let body = t.get(at + 512..(at + 512).checked_add(size).ok_or_else(bad)?).ok_or_else(bad)?;
        if matches!(head[156], 0 | b'0') {
            let name = text(0..100);
            if is_program_member(&name, windows) {
                out.program = body.to_vec();
            } else if name.rsplit('/').next() == Some(av::OURS) {
                out.media = Some(body.to_vec());
            } else if let Some(n) = TEXTS.iter().find(|n| name.rsplit('/').next() == Some(n)) {
                out.texts.push((n, body.to_vec()));
            }
        }
        at += 512 + size.next_multiple_of(512);
    }
    if out.program.is_empty() { Err(bad()) } else { Ok(out) }
}

fn fetch(u: &str, most: usize) -> Res<Response> {
    let r = net().fetch_blocking(Request::get(Url::parse(u).ok_or("unexpected address")?, Kind::Fetch, None))?;
    match r.status {
        200 if r.body.len() <= most => Ok(r),
        200 => Err("the server sent too much".into()),
        404 => Err("there is no release for this kind of computer yet".into()),
        n => Err(format!("the server answered with an error (HTTP {n})")),
    }
}

/// Which version a program is, if it runs at all.
fn version_of(p: &Path) -> Option<String> {
    let mut c = Command::new(p).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let end = Instant::now() + Duration::from_secs(10);
    let ok = loop {
        match c.try_wait().ok()? {
            Some(s) => break s.success(),
            None if Instant::now() > end => {
                let _ = c.kill();
                break c.wait().is_err();
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let mut t = String::new();
    c.stdout.take()?.take(100).read_to_string(&mut t).ok()?;
    t.trim().strip_prefix("Graviton ").filter(|_| ok).map(String::from)
}

/// A new file next to the program, or none if it is not the user's own: from a package, for example.
fn beside(exe: &Path) -> std::io::Result<(PathBuf, File)> {
    #[cfg(unix)]
    let p = exe.with_file_name(".graviton-update");
    #[cfg(windows)]
    let p = exe.with_file_name(".graviton-update.exe");
    let _ = std::fs::remove_file(&p);
    let mut o = File::options();
    o.write(true).create_new(true);
    #[cfg(unix)]
    o.mode(0o700);
    let f = o.open(&p)?;
    Ok((p, f))
}

/// Whether the user may put something there.
fn own(exe: &Path) -> bool {
    beside(exe).is_ok_and(|(p, _)| std::fs::remove_file(p).is_ok())
}

/// Puts the decoders next to the program, completely or not at all. Every version can use those of any other.
fn swap_media(exe: &Path, new: &[u8]) -> std::io::Result<()> {
    let [to, p, old] = [av::OURS, ".graviton-media-new", ".graviton-media-old"].map(|n| exe.with_file_name(n));
    let _ = std::fs::remove_file(&old);
    if std::fs::read(&to).is_ok_and(|b| b == new) {
        return Ok(());
    }
    let _ = std::fs::remove_file(&p);
    let mut f = File::options().write(true).create_new(true).open(&p)?;
    f.write_all(new).and_then(|_| f.sync_all())?;
    drop(f);
    // On Windows a library that is in use can neither be replaced nor removed, but it can have another name.
    let moved = cfg!(windows) && std::fs::rename(&to, &old).is_ok();
    let r = std::fs::rename(&p, &to);
    if r.is_err() {
        let _ = std::fs::remove_file(&p);
        if moved {
            let _ = std::fs::rename(&old, &to);
        }
    } else if moved {
        let _ = std::fs::remove_file(&old);
    }
    r
}

/// The texts next to the program are about the version that was unpacked or installed, which had other parts with other
/// licenses. Only those that are there get a new one, and only if they are Graviton's: the folder may have others.
fn swap_texts(exe: &Path, new: &[(&'static str, Vec<u8>)]) {
    let begin = |b: &[u8]| b.split(|c| *c == b'\n').next().map(|l| l.trim_ascii_end().to_vec());
    let first = |l: &[u8]| std::fs::read(exe.with_file_name(TEXTS[0])).is_ok_and(|b| begin(&b) == begin(l));
    if !new.iter().any(|(n, b)| *n == TEXTS[0] && first(b)) {
        return;
    }
    for (n, b) in new {
        let to = exe.with_file_name(n);
        if std::fs::read(&to).is_ok_and(|had| had != *b) {
            let p = exe.with_file_name(".graviton-text-new");
            let r = std::fs::write(&p, b).and_then(|_| std::fs::rename(&p, &to));
            if r.is_err() {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// Puts another program in the place of this one, completely or not at all. Those that run keep what they have.
#[cfg(unix)]
fn swap(exe: &Path, new: &[u8], version: &str) -> Res<()> {
    let (p, mut f) = beside(exe).map_err(|e| e.to_string())?;
    let mode = exe.metadata().map_or(0o755, |m| m.permissions().mode() & 0o777);
    let put = || -> Res<()> {
        f.write_all(new).and_then(|_| f.set_permissions(std::fs::Permissions::from_mode(mode))).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
        // A file that is open for writing cannot be started.
        drop(f);
        if version_of(&p).as_deref() != Some(version) {
            return Err("the new version does not start on this computer".into());
        }
        std::fs::rename(&p, exe).and_then(|_| File::open(exe.parent().unwrap_or(exe))?.sync_all()).map_err(|e| e.to_string())
    };
    let r = put();
    if r.is_err() {
        let _ = std::fs::remove_file(&p);
    }
    r
}

// ---------------------------------------------------------------- swapping on Windows

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(h: *mut std::ffi::c_void, ms: u32) -> u32;
        fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
        fn SetHandleInformation(h: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
        fn QueryFullProcessImageNameW(h: *mut std::ffi::c_void, how: u32, to: *mut u16, len: *mut u32) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(root: isize, key: *const u16, name: *const u16, kinds: u32, kind: *mut u32, to: *mut std::ffi::c_void, size: *mut u32) -> i32;
        fn RegSetKeyValueW(root: isize, key: *const u16, name: *const u16, kind: u32, from: *const std::ffi::c_void, size: u32) -> i32;
    }

    pub fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }

    pub fn move_file(from: &Path, to: &Path, replace: bool) -> std::io::Result<()> {
        let (a, b) = (wide(from.as_os_str()), wide(to.as_os_str()));
        // SAFETY: both strings are null-terminated and outlive the call; flags 0 never overwrites a file.
        let ok = unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), if replace { 1 } else { 0 }) };
        if ok != 0 { Ok(()) } else { Err(Error::last_os_error()) }
    }

    /// The list of programs in the settings of Windows still has the version that was installed. `key` is where the
    /// installer has put that, see `tools/windows/setup.iss`. It is left alone if it is about another folder.
    pub fn tell_version(key: &str, exe: &Path, version: &str) -> bool {
        const USER: isize = 0x8000_0001u32 as i32 as isize;
        const TEXT: u32 = 1;
        const ONLY_TEXT: u32 = 2;
        let (key, mut b, mut n) = (wide(OsStr::new(key)), [0u16; 1024], 2048u32);
        // SAFETY: the names end with a zero, and the sizes are those of the buffers in bytes.
        unsafe {
            if RegGetValueW(USER, key.as_ptr(), wide(OsStr::new("InstallLocation")).as_ptr(), ONLY_TEXT, std::ptr::null_mut(), b.as_mut_ptr().cast(), &mut n) != 0 {
                return false;
            }
            let dir = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)]).to_lowercase();
            if exe.parent().is_none_or(|p| Path::new(&p.to_string_lossy().to_lowercase()) != Path::new(&dir)) {
                return false;
            }
            let v = wide(OsStr::new(version));
            RegSetKeyValueW(USER, key.as_ptr(), wide(OsStr::new("DisplayVersion")).as_ptr(), TEXT, v.as_ptr().cast(), v.len() as u32 * 2) == 0
        }
    }

    /// Programs that this one starts from now on do not get its input and output as well. Windows gives them away even if
    /// they are to have others, and who reads what this one prints would then wait until those have ended, too.
    pub fn keep_output() {
        for which in [-10i32, -11, -12] {
            const INHERIT: u32 = 1;
            // SAFETY: only calls, which refuse a handle that is none.
            unsafe { SetHandleInformation(GetStdHandle(which as u32), INHERIT, 0) };
        }
    }

    /// The window of the next program may come to the front, although nobody has clicked for it.
    pub fn let_next_to_front() {
        const ANY: u32 = u32::MAX;
        // SAFETY: only a call.
        unsafe { AllowSetForegroundWindow(ANY) };
    }

    /// Whether the process with this number still runs this program. After a while, others get the same number.
    pub fn runs(pid: u32, exe: &Path) -> bool {
        const QUERY: u32 = 0x1000;
        let (mut b, mut n) = ([0u16; 2048], 2048);
        // SAFETY: the buffer has as much room as `n` says, and the handle is closed once.
        let ok = unsafe {
            let h = OpenProcess(QUERY, 0, pid);
            !h.is_null() && {
                let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) != 0;
                CloseHandle(h);
                ok
            }
        };
        let same = |a: &str, b: &str| a.trim_start_matches(r"\\?\").to_lowercase() == b.trim_start_matches(r"\\?\").to_lowercase();
        ok && same(&String::from_utf16_lossy(&b[..n as usize]), &exe.to_string_lossy())
    }

    pub fn wait_for_exit(pid: u32) {
        if pid == 0 || pid == std::process::id() {
            return;
        }
        // SAFETY: plain kernel calls on a process handle that is closed once.
        unsafe {
            let h = OpenProcess(0x0010_0000, 0, pid); // SYNCHRONIZE
            if !h.is_null() {
                WaitForSingleObject(h, u32::MAX); // INFINITE
                CloseHandle(h);
            }
        }
    }
}

/// Where the installer leaves what Windows shows about the program. The number is its `AppId`.
#[cfg(windows)]
const INSTALLED: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6D1B6E0C-3C1F-4B52-9E0E-7C1C5A3B9F42}_is1";

/// Where the new program is kept until the running one has ended.
#[cfg(windows)]
fn new_sibling(exe: &Path) -> PathBuf {
    exe.with_file_name(".graviton-new.exe")
}
#[cfg(any(windows, test))]
fn swap_info_path(exe: &Path) -> PathBuf {
    let mut n = exe.as_os_str().to_os_string();
    n.push(".swap-info");
    PathBuf::from(n)
}
#[cfg(windows)]
fn swap_restart_path(exe: &Path) -> PathBuf {
    let mut n = exe.as_os_str().to_os_string();
    n.push(".swap-restart");
    PathBuf::from(n)
}

/// The state file for a Windows swap: the browser's process number, the new program's path, and whether to start it again.
#[cfg(any(windows, test))]
fn format_swap_info(pid: u32, new: &Path, relaunch: bool) -> Option<String> {
    let p = new.to_str()?;
    (pid != 0 && !p.contains('\n') && !p.contains('\r')).then(|| format!("{pid}\n{p}\n{}\n", relaunch as u8))
}
#[cfg(any(windows, test))]
fn parse_swap_info(text: &str) -> Option<(u32, PathBuf, bool)> {
    let mut l = text.lines();
    let pid: u32 = l.next()?.parse().ok()?;
    let new = PathBuf::from(l.next()?);
    let relaunch = l.next()?;
    (pid != 0 && new.is_absolute() && l.next().is_none() && matches!(relaunch, "0" | "1")).then(|| (pid, new, relaunch == "1"))
}

/// On Windows: the user wants it to start again, so the waiting swap helper does that once it has swapped. Behind the
/// first line are the options that it was started with, one in each. False if no helper waits: then another window has
/// already put the new version in its place.
#[cfg(windows)]
pub fn mark_restart(exe: &Path) -> bool {
    win::let_next_to_front();
    let args = kept(std::env::args_os().skip(1)).iter().map(|a| format!("{}\n", a.to_string_lossy())).collect::<String>();
    swap_info_path(exe).exists() && std::fs::write(swap_restart_path(exe), format!("1\n{args}")).is_ok()
}
#[cfg(any(windows, test))]
fn parse_restart(text: &str) -> Vec<&str> {
    text.lines().skip(1).filter(|l| !l.is_empty()).collect()
}

/// On Windows a running `.exe` cannot be replaced in place: put the new one beside it, verify it, and
/// leave a small copy of it in the temp folder to do the move once this browser process has ended.
#[cfg(windows)]
fn swap(exe: &Path, new: &[u8], version: &str) -> Res<()> {
    let next = new_sibling(exe);
    let _ = std::fs::remove_file(&next);
    let put = || -> Res<()> {
        let mut f = File::options().write(true).create_new(true).open(&next).map_err(|e| e.to_string())?;
        f.write_all(new).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
        drop(f);
        if version_of(&next).as_deref() != Some(version) {
            return Err("the new version does not start on this computer".into());
        }
        let browser_pid = std::env::var("GRAVITON_BROWSER_PID").ok().and_then(|s| s.parse().ok()).filter(|p| *p != 0).unwrap_or_else(std::process::id);
        let info = format_swap_info(browser_pid, &next, false).ok_or("the new version's path cannot be stored")?;
        let swapper = std::env::temp_dir().join(format!("graviton-swap-{}.exe", std::process::id()));
        let _ = std::fs::remove_file(&swapper);
        std::fs::copy(&next, &swapper).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(swap_restart_path(exe));
        std::fs::write(swap_info_path(exe), info).map_err(|e| e.to_string())?;
        win::keep_output();
        Command::new(&swapper).arg("--update").arg("swap").arg(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
        Ok(())
    };
    let r = put();
    if r.is_err() {
        let _ = std::fs::remove_file(&next);
        let _ = std::fs::remove_file(swap_info_path(exe));
    }
    r
}

#[cfg(windows)]
fn clean_old_swappers() {
    let now = std::time::SystemTime::now();
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("graviton-swap-") && name.ends_with(".exe") {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|d| d.as_secs() > 24 * 3600);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Runs from a copy in the temp folder (`--update swap EXE`), after the browser has exited.
#[cfg(windows)]
fn swap_and_exit(exe: &Path) -> ! {
    let fail = |t: String| -> ! {
        eprintln!("{t}");
        std::process::exit(1)
    };
    let raw = std::fs::read_to_string(swap_info_path(exe)).unwrap_or_else(|e| fail(format!("no swap information: {e}")));
    let Some((pid, next, _)) = parse_swap_info(&raw) else { fail("bad swap information".into()) };
    if !next.is_file() {
        fail("the new program is no longer there".into());
    }
    win::wait_for_exit(pid);
    // The program has ended. Move the new one in, trying a little longer if a virus scanner still holds it.
    let mut moved = false;
    for _ in 0..40 {
        if win::move_file(&next, exe, true).is_ok() {
            moved = true;
            break;
        }
        if !next.is_file() {
            // The user was quicker, and the browser has done it as it started: see `finish`.
            std::process::exit(0)
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if !moved && !push_in(exe, &next) {
        fail("could not put the new version in place".into());
    }
    // This is a copy of the new program.
    win::tell_version(INSTALLED, exe, env!("CARGO_PKG_VERSION"));
    let restart = std::fs::read_to_string(swap_restart_path(exe)).ok();
    let _ = std::fs::remove_file(swap_info_path(exe));
    let _ = std::fs::remove_file(swap_restart_path(exe));
    if let Some(l) = restart {
        // Only the options that `mark_restart` writes, and no addresses: the file lies next to the program, where
        // not only Graviton may have written it.
        let _ = Command::new(exe).args(kept(parse_restart(&l).into_iter().map(|a| a.into()))).stdin(Stdio::null()).spawn();
    }
    std::process::exit(0)
}

/// Puts the new program in the place of one that runs: that cannot be replaced, but it can have another name.
#[cfg(windows)]
fn push_in(exe: &Path, next: &Path) -> bool {
    let old = exe.with_file_name(format!("graviton-old-{}.exe", std::process::id()));
    if win::move_file(exe, &old, true).is_err() {
        return false;
    }
    let ok = win::move_file(next, exe, false).is_ok();
    if !ok {
        let _ = win::move_file(&old, exe, false);
    }
    ok
}

/// When the computer is switched off, it does not wait for the swap helper. Then the browser puts the new program in its
/// place as it starts, and has that go on: true if there is nothing left to do for this one.
#[cfg(windows)]
pub fn finish() -> bool {
    std::env::current_exe().is_ok_and(|exe| finish_with(&exe, std::env::args_os().skip(1), FROM.is_some()))
}
#[cfg(windows)]
fn finish_with(exe: &Path, args: impl Iterator<Item = std::ffi::OsString>, own: bool) -> bool {
    if !own {
        return false;
    }
    // Those that ran while another took their place.
    for e in exe.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("graviton-old-") && n.ends_with(".exe") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let info = swap_info_path(exe);
    let Some((pid, next, _)) = std::fs::read_to_string(&info).ok().and_then(|t| parse_swap_info(&t)) else { return false };
    // The helper still waits for another window.
    if win::runs(pid, exe) {
        return false;
    }
    // Only what `swap` has put there is started, to ask for its version or for anything else.
    let version = (next == new_sibling(exe)).then(|| version_of(&next)).flatten().filter(|v| newer(v, env!("CARGO_PKG_VERSION")));
    let ok = version.as_ref().is_some_and(|_| push_in(exe, &next));
    // Whatever has become of it, it is not tried again and again.
    for p in [info, swap_restart_path(exe), new_sibling(exe)] {
        let _ = std::fs::remove_file(p);
    }
    ok && {
        win::tell_version(INSTALLED, exe, &version.unwrap_or_default());
        Command::new(exe).args(args).stdin(Stdio::null()).spawn().is_ok()
    }
}

/// Looks for a new version, and with `get` puts it in the place of `exe`. Returns what has become of that, and the version.
fn update(from: &str, key: &str, exe: &Path, get: bool) -> Res<(&'static str, String)> {
    let this = env!("CARGO_PKG_VERSION");
    // Two at the same time would get in each other's way.
    let one = File::open(exe).map_err(|e| e.to_string())?;
    one.try_lock().map_err(|_| "another window is looking already")?;
    let o = read(&fetch(&format!("{from}/latest/download/update-{}-{}.txt", std::env::consts::OS, std::env::consts::ARCH), LIST)?.body, key)?;
    let load = || {
        let r = fetch(&format!("{from}/download/v{}/{}", o.version, o.file), PROGRAM)?;
        if r.body.len() != o.size || sum(&r.body) != o.sum { Err("the download is damaged, please try again".into()) } else { unpack(&r.body) }
    };
    if !newer(&o.version, this) {
        // Versions before the decoders came along have only taken the program out of the release.
        if get && o.version == this && exe.parent().is_some_and(|d| av::ours_of(d).is_none()) && own(exe) {
            let f = load()?;
            if let Some(m) = f.media {
                swap_media(exe, &m).map_err(|e| e.to_string())?;
                swap_texts(exe, &f.texts);
            }
        }
        return Ok(("none", this.into()));
    }
    // Another window may have done it already.
    if version_of(exe).is_some_and(|v| v == o.version || newer(&v, &o.version)) {
        return Ok(("ready", o.version));
    }
    if !own(exe) {
        return Ok(("elsewhere", o.version));
    }
    if !get {
        return Ok(("there", o.version));
    }
    let new = load()?;
    if let Some(m) = &new.media {
        swap_media(exe, m).map_err(|e| e.to_string())?;
    }
    swap(exe, &new.program, &o.version)?;
    swap_texts(exe, &new.texts);
    Ok(("ready", o.version))
}

pub fn update_and_exit(what: &str, exe: &str) -> ! {
    #[cfg(windows)]
    {
        clean_old_swappers();
        if what == "swap" {
            swap_and_exit(Path::new(exe));
        }
    }
    match FROM.ok_or("this Graviton was built from the source".into()).and_then(|f| update(f, KEY, Path::new(exe), what == "get")) {
        Ok((k, v)) => println!("{k} {v}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
    std::process::exit(0)
}

// ---------------------------------------------------------------- in the helper

/// Does what the browser asks for: to look, or to get what is there. The answer is one line.
pub fn serve(exe: &Path, what: &str) -> std::io::Result<String> {
    if !matches!(what, "look" | "get") || FROM.is_none() {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    let mut c = Command::new(std::env::current_exe()?);
    c.arg("--update").arg(what).arg(exe).stdin(Stdio::null());
    #[cfg(windows)]
    c.env("GRAVITON_BROWSER_PID", std::process::id().to_string());
    let o = c.output()?;
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).trim().to_string();
    if o.status.success() { Ok(text(o.stdout)) } else { Err(Error::other(text(o.stderr))) }
}
/// How the program was started, but without the addresses.
fn kept(args: impl Iterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    let (mut args, mut keep) = (args, vec![]);
    while let Some(x) = args.next() {
        if x == "--url" {
            break;
        } else if x == "--unlocked" {
            keep.push(x);
        } else if x == "--profile" || x == "--allow" {
            keep.extend([x].into_iter().chain(args.next()));
        }
    }
    keep
}
/// Starts the program anew, as it was started.
pub fn start_again(exe: &Path) {
    let _ = Command::new(exe).args(kept(std::env::args_os().skip(1))).stdin(Stdio::null()).spawn();
}

// ---------------------------------------------------------------- in the browser

#[derive(Default)]
pub struct Update {
    /// `look`, `get`: under way. Then what came out: `none`, `there`, `elsewhere`, `ready`, or `failed`.
    state: String,
    /// The version that this is about, or what went wrong.
    text: String,
    /// The next time to look, if that has not worked.
    again: Option<Instant>,
}
fn hours() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64() / 3600.)
}

impl Browser {
    pub(super) fn update_state(&self) -> Json {
        obj! {"own": FROM.is_some(), "state": self.update.state.as_str(), "text": self.update.text.as_str(), "version": env!("CARGO_PKG_VERSION")}
    }
    fn update_now(&mut self, state: &str, text: &str) {
        (self.update.state, self.update.text) = (state.into(), text.into());
        let v = self.update_state();
        self.emit("ui:update", v);
    }
    /// Now and then, if the user has not switched it off.
    pub(super) fn update_look(&mut self) {
        let u = &self.update;
        let due = (hours() - self.set.v.n("updateLooked")).abs() > EVERY && u.again.is_none_or(|t| Instant::now() > t);
        if FROM.is_some() && !self.headless && self.set.v.b("autoUpdate") && due && crate::apart::start().elapsed() > AFTER && matches!(u.state.as_str(), "" | "none" | "there" | "failed") {
            self.update_do("get");
        }
    }
    pub(super) fn update_do(&mut self, what: &str) {
        match what {
            "look" | "get" if FROM.is_some() && !matches!(self.update.state.as_str(), "look" | "get" | "ready") => {
                let (tx, w) = (self.tx.clone(), what.to_string());
                self.update_now(what, "");
                std::thread::spawn(move || {
                    let r = helper::ask(&["update", &w]).and_then(|mut s| {
                        let mut t = String::new();
                        s.read_to_string(&mut t).map(|_| t)
                    });
                    let r = r.map_err(|e| e.to_string()).and_then(|t| t.strip_prefix('y').map(String::from).ok_or(t.get(1..).filter(|t| !t.is_empty()).unwrap_or("no answer").into()));
                    let _ = tx.send(Ev::Update(r));
                });
            }
            "restart" if self.update.state == "ready" => {
                #[cfg(windows)]
                if !std::env::current_exe().is_ok_and(|exe| mark_restart(&exe)) {
                    helper::restart();
                }
                #[cfg(target_os = "macos")]
                helper::restart();
                #[cfg(target_os = "linux")]
                let _ = helper::ask(&["update", "restart"]);
                self.quit = true;
            }
            _ => {}
        }
    }
    pub(super) fn updated(&mut self, r: Res<String>) {
        match r {
            Ok(t) => {
                let (state, version) = t.split_once(' ').unwrap_or((&t, ""));
                self.set.set(&obj! {"updateLooked": hours()});
                self.update_now(state, version);
            }
            Err(e) => {
                self.update.again = Some(Instant::now() + Duration::from_secs(3600));
                self.update_now("failed", &e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn signed(key: &Ed25519KeyPair, t: &str) -> Vec<u8> {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        format!("{t}signature {}\n", hex(key.sign(t.as_bytes()).as_ref())).into_bytes()
    }
    fn list(v: &str, file: &[u8]) -> String {
        format!("graviton {v}\nfor {}-{}\nfile g.tar.gz\nsize {}\nsha256 {}\n", std::env::consts::OS, std::env::consts::ARCH, file.len(), sum(file))
    }
    /// A packed release with this program in it.
    fn release_named(program: &[u8], member: &str) -> Vec<u8> {
        let mut t = vec![];
        let name = format!("graviton-9.9.9/{member}");
        let media = format!("graviton-9.9.9/{}", av::OURS);
        for (name, b) in [("graviton-9.9.9/LICENSE".to_string(), &b"text"[..]), (name, program), (media, b"decoders")] {
            let mut h = [0; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
            h[156] = b'0';
            t.extend(h);
            t.extend(b);
            t.resize(t.len().next_multiple_of(512), 0);
        }
        t.resize(t.len() + 1024, 0);
        crate::net::zip("gzip", true, &t).unwrap()
    }

    #[test]
    fn versions_and_lists() {
        assert!(newer("0.2.0", "0.1.9") && newer("0.10.0", "0.9.0") && newer("1.0.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0") && !newer("0.1.0", "0.2.0") && !newer("1.0", "0.1.0") && !newer("1.0.0-x", "0.1.0") && !newer("+1.0.0", "0.1.0"));
        let new = || Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref()).unwrap();
        let (key, other) = (new(), new());
        let public = |k: &Ed25519KeyPair| k.public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>();
        let good = signed(&key, &list("9.9.9", b"abc"));
        let o = read(&good, &public(&key)).unwrap();
        assert_eq!((o.version.as_str(), o.file.as_str(), o.size), ("9.9.9", "g.tar.gz", 3));
        // Another key, one letter changed anywhere, more text behind it, no signature.
        assert!(read(&good, &public(&other)).is_err() && read(&signed(&other, &list("9.9.9", b"abc")), &public(&key)).is_err());
        for i in 0..good.len() - 1 {
            let mut b = good.clone();
            b[i] ^= 1;
            assert!(read(&b, &public(&key)).is_err(), "{i}");
        }
        assert!(read(&[&good[..], b"graviton 9.9.10\n"].concat(), &public(&key)).is_err() && read(list("9.9.9", b"abc").as_bytes(), &public(&key)).is_err() && read(b"", &public(&key)).is_err());
        // Signed, but not for here.
        assert!(read(&signed(&key, "graviton 9.9.9\nfor moon-z80\nfile a\nsize 1\nsha256 0\n"), &public(&key)).is_err());
        assert!(read(&signed(&key, &list("9.9.9", b"abc").replace("g.tar.gz", "../g")), &public(&key)).is_err());
        // One that says until when it holds is not taken after that.
        let until = |t: &str| read(&signed(&key, &format!("{}until {t}\n", list("9.9.9", b"abc"))), &public(&key));
        assert!(until(&u64::MAX.to_string()).is_ok() && until("1").is_err() && until("soon").is_err());
        assert_eq!(unhex(include_str!("release.pub")).unwrap().len(), 32);
    }

    #[test]
    fn windows_names_and_swap_info() {
        // A Windows archive has `graviton.exe` in it; a Linux one has `graviton`.
        assert_eq!(unpack_for(&release_named(b"win", "graviton.exe"), true).unwrap(), Files { program: b"win".into(), media: Some(b"decoders".into()), texts: vec![("LICENSE", b"text".into())] });
        assert!(unpack_for(&release_named(b"win", "graviton.exe"), false).is_err());
        assert!(unpack_for(&release_named(b"not in a folder", "other.exe"), true).is_err());
        assert!(is_program_member("graviton-0.2.1/graviton", false) && is_program_member("graviton-0.2.1/graviton.exe", true));
        assert!(!is_program_member("graviton.exe", false) && !is_program_member("other/graviton.exe", false));

        // The swap state survives a round trip and refuses anything incomplete or odd.
        let at = if cfg!(windows) { "C:\\a" } else { "/a" };
        let new = PathBuf::from(at).join("graviton-new");
        let s = format_swap_info(4242, &new, true).unwrap();
        assert_eq!(parse_swap_info(&s), Some((4242, new, true)));
        assert_eq!(format_swap_info(0, Path::new("/a"), false), None);
        assert_eq!(format_swap_info(1, Path::new("/a\nb"), false), None);
        assert_eq!(parse_swap_info("4242\nrel\n0\n"), None);
        assert_eq!(parse_swap_info(&format!("4242\n{at}\n2\n")), None);
        assert_eq!(parse_swap_info(&format!("4242\n{at}\n0\nextra\n")), None);
        assert_eq!(swap_info_path(Path::new("/x/graviton")).to_str(), Some("/x/graviton.swap-info"));
    }

    #[test]
    fn decoders_next_to_the_program() {
        let d = std::env::temp_dir().join(format!("graviton-swap-media-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (exe, to) = (d.join("graviton"), d.join(av::OURS));
        for b in [&b"first"[..], b"first", b"second"] {
            swap_media(&exe, b).unwrap();
            assert_eq!(std::fs::read(&to).unwrap(), b);
            assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert!(swap_media(&exe, b"x").is_err());
    }

    #[test]
    fn how_it_starts_again() {
        let keep = |l: &[&str]| kept(l.iter().map(|s| s.into())).iter().map(|s| s.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(keep(&["https://a.example", "--profile", r"C:\a b", "x", "--unlocked", "--allow", "/d"]), ["--profile", r"C:\a b", "--unlocked", "--allow", "/d"]);
        // Behind `--url` comes what other programs want to be opened, whatever it looks like.
        assert_eq!(keep(&["--unlocked", "--url", "--profile", "x"]), ["--unlocked"]);
        assert_eq!(keep(&["--profile"]), ["--profile"]);
        assert_eq!(parse_restart("1\n--profile\nC:\\a b\n"), ["--profile", "C:\\a b"]);
        // Versions before this one have only written the first line.
        assert!(parse_restart("1").is_empty() && parse_restart("").is_empty());
        // What is started from that file gets no more than what was written into it.
        assert_eq!(keep(&parse_restart("1\n--unlocked\nhttps://a.example\n--url\nx\n")), ["--unlocked"]);
    }

    #[test]
    fn texts_next_to_the_program() {
        let d = std::env::temp_dir().join(format!("graviton-swap-texts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (exe, is) = (d.join("graviton"), |n: &str| std::fs::read_to_string(d.join(n)).ok());
        let new = [("LICENSE", b"new".to_vec()), (TEXTS[0], b"Parts\nnew".to_vec()), ("NOTICE", b"new".to_vec())];
        std::fs::write(d.join("LICENSE"), "old").unwrap();
        // In a folder with those of another program, nothing changes.
        swap_texts(&exe, &new);
        std::fs::write(d.join(TEXTS[0]), "Others\nold").unwrap();
        swap_texts(&exe, &new);
        assert_eq!((is("LICENSE").unwrap(), is(TEXTS[0]).unwrap()), ("old".into(), "Others\nold".into()));
        std::fs::write(d.join(TEXTS[0]), "Parts\r\nold").unwrap();
        swap_texts(&exe, &new);
        assert_eq!((is("LICENSE").unwrap(), is(TEXTS[0]).unwrap(), is("NOTICE")), ("new".into(), "Parts\nnew".into(), None));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The browser waits for the answer that a new version is there, and what waits for the browser's end must not
    /// have a part in that. This test starts itself as the one that answers.
    #[cfg(windows)]
    #[test]
    fn the_answer_comes_at_once() {
        const ME: &str = "GRAVITON_TEST_ANSWER";
        if std::env::var_os(ME).is_some() {
            win::keep_output();
            #[allow(clippy::zombie_processes)] // that is what this is about
            Command::new("ping").args(["-n", "9", "127.0.0.1"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            return println!("ready 9.9.9");
        }
        let t = Instant::now();
        let mut c = Command::new(std::env::current_exe().unwrap());
        let o = c.args(["--exact", "shell::update::tests::the_answer_comes_at_once", "--nocapture"]).env(ME, "1").stdin(Stdio::null()).output().unwrap();
        assert!(String::from_utf8_lossy(&o.stdout).contains("ready 9.9.9") && t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
    }

    /// What is left of an update when the computer is switched off: nothing of it is trusted, and nothing stays.
    #[cfg(windows)]
    #[test]
    fn an_update_that_was_left() {
        let d = std::env::temp_dir().join(format!("graviton-left-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("graviton.exe");
        let there = || { let mut l: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect(); l.sort(); l };
        for n in ["graviton.exe", "graviton-old-12.exe", "graviton-old.txt"] {
            std::fs::write(d.join(n), "old").unwrap();
        }
        assert!(!finish_with(&exe, std::iter::empty(), false) && there().len() == 3, "one that was built from the source has no updates");
        assert!(!finish_with(&exe, std::iter::empty(), true));
        assert_eq!(there(), ["graviton-old.txt", "graviton.exe"]);
        for next in [new_sibling(&exe), d.join("other.exe")] {
            std::fs::write(new_sibling(&exe), "no program").unwrap();
            std::fs::write(swap_info_path(&exe), format_swap_info(u32::MAX - 7, &next, false).unwrap()).unwrap();
            assert!(!finish_with(&exe, std::iter::empty(), true));
            assert_eq!((there(), std::fs::read(&exe).unwrap()), (vec!["graviton-old.txt".to_string(), "graviton.exe".into()], b"old".to_vec()));
        }
        std::fs::remove_dir_all(&d).unwrap();
        let me = std::env::current_exe().unwrap();
        assert!(win::runs(std::process::id(), &me) && !win::runs(std::process::id(), &exe) && !win::runs(u32::MAX - 7, &me));
    }

    #[cfg(windows)]
    #[test]
    fn the_list_of_programs() {
        let key = format!(r"Software\graviton-test-{}", std::process::id());
        let reg = |a: &[&str]| Command::new("reg").args(a).stdin(Stdio::null()).output().unwrap();
        let (full, dir) = (format!(r"HKCU\{key}"), std::env::temp_dir().join("Graviton Å"));
        assert!(!win::tell_version(&key, &dir.join("graviton.exe"), "9.9.9"));
        assert!(reg(&["add", &full, "/v", "InstallLocation", "/d", &format!("{}/", dir.display()), "/f"]).status.success());
        assert!(!win::tell_version(&key, &dir.join("other").join("graviton.exe"), "9.9.8"));
        assert!(win::tell_version(&key, &dir.join("GRAVITON.exe"), "9.9.9"));
        let o = reg(&["query", &full, "/v", "DisplayVersion"]);
        assert!(reg(&["delete", &full, "/f"]).status.success());
        let t = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(t.contains("REG_SZ") && t.contains("9.9.9"), "{t}");
    }

    #[test]
    fn data_next_to_the_program() {
        let d = std::env::temp_dir().join(format!("graviton-beside-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(beside_program(&d.join("graviton")), None);
        std::fs::write(d.join("Graviton-Data"), "not a folder").unwrap();
        assert_eq!(beside_program(&d.join("graviton")), None);
        std::fs::remove_file(d.join("Graviton-Data")).unwrap();
        std::fs::create_dir(d.join("Graviton-Data")).unwrap();
        assert_eq!(beside_program(&d.join("graviton")), Some(d.join("Graviton-Data")));
        let var = |k: &str| Some(PathBuf::from(if k == "APPDIR" { "/tmp/.mount_x" } else { "/home/a/graviton.AppImage" }));
        let inside = PathBuf::from("/tmp/.mount_x/usr/bin/graviton");
        assert_eq!(as_file(inside.clone(), var), if cfg!(target_os = "linux") { "/home/a/graviton.AppImage".into() } else { inside.clone() });
        // The variables are about another program.
        assert_eq!(as_file("/usr/bin/graviton".into(), var), PathBuf::from("/usr/bin/graviton"));
        assert_eq!(as_file(inside.clone(), |_| None), inside);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_new_program() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("graviton-update-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("graviton");
        let is = |v: &str| format!("#!/bin/sh\necho Graviton {v}\n").into_bytes();
        std::fs::write(&exe, is("0.0.1")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o750)).unwrap();
        let new = unpack(&release_named(&is("9.9.9"), "graviton")).unwrap().program;
        assert_eq!(new, is("9.9.9"));
        // One that says something else, or does not run, does not take the place of the old one.
        assert!(swap(&exe, &is("9.9.8"), "9.9.9").is_err() && swap(&exe, b"\x7fELF", "9.9.9").is_err());
        assert_eq!(version_of(&exe).as_deref(), Some("0.0.1"));
        swap(&exe, &new, "9.9.9").unwrap();
        assert_eq!((version_of(&exe).as_deref(), exe.metadata().unwrap().permissions().mode() & 0o777), (Some("9.9.9"), 0o750));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        for cut in [0, 1, 40, release_named(&new, "graviton").len() / 2] {
            assert!(unpack(&release_named(&new, "graviton")[..cut]).is_err(), "{cut}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
