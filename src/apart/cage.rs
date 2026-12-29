//! Starts the processes of tabs on Windows, and locks them in. Every one is this program once more, which finds
//! its line to the browser on its command line. What else it has to know comes over that.
//!
//! A process cannot lock itself in here: it is born that way. A tab is
//! - in an app container of its own, like programs from the store, but without any of the rights that those can
//!   have. Windows only lets such a process at what is there for all of them, like its own libraries and fonts:
//!   not at files, the registry or other processes of the user, nor at the network, not even this computer.
//!   Two tabs are in two containers, so they cannot get at each other either.
//! - without the user's own name and groups, should something be open to every container.
//! - alone in a job: it can start nothing, and it has neither the clipboard nor the windows of others.
//! - on a desktop that nobody sees, so it cannot look at the screen or listen to the keyboard. To get there it has
//!   to belong to the user's session. It does while it starts, and gives that up before it hears of a page.
//!
//! What stays open is the kernel itself, with all of its calls. Unlike Linux, Windows has no filter for those that
//! still leaves the drivers of graphics cards working.
use super::line::End;
use super::pipe;
use std::ffi::{c_void, OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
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
    fn GetCurrentProcess() -> Handle;
    fn GetExitCodeProcess(p: Handle, code: *mut u32) -> i32;
    fn GetCurrentProcessId() -> u32;
    fn ProcessIdToSessionId(p: u32, s: *mut u32) -> i32;
    fn LocalFree(p: *mut c_void) -> *mut c_void;
    fn DuplicateHandle(from: Handle, h: Handle, to: Handle, new: *mut Handle, access: u32, inherit: i32, how: u32) -> i32;
}
#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(p: Handle, access: u32, t: *mut Handle) -> i32;
    fn GetTokenInformation(t: Handle, what: u32, to: *mut c_void, n: u32, got: *mut u32) -> i32;
    fn SetTokenInformation(t: Handle, what: u32, from: *const c_void, n: u32) -> i32;
    fn CreateRestrictedToken(t: Handle, flags: u32, n: u32, deny: *const Member, np: u32, p: *const c_void, nr: u32, r: *const Member, new: *mut Handle) -> i32;
    fn DuplicateTokenEx(t: Handle, access: u32, safe: *const c_void, level: u32, kind: u32, new: *mut Handle) -> i32;
    fn SetThreadToken(thread: *const Handle, t: Handle) -> i32;
    fn RevertToSelf() -> i32;
    fn SetKernelObjectSecurity(h: Handle, what: u32, r: *const Rights) -> i32;
    fn GetNamedSecurityInfoW(name: *const u16, kind: u32, what: u32, owner: *mut c_void, group: *mut c_void, list: *mut *mut c_void, audit: *mut c_void, all: *mut Handle) -> u32;
    fn SetNamedSecurityInfoW(name: *const u16, kind: u32, what: u32, owner: *const c_void, group: *const c_void, list: *const c_void, audit: *const c_void) -> u32;
    fn SetEntriesInAclW(n: u32, more: *const Entry, old: *const c_void, new: *mut *mut c_void) -> u32;
    fn CreateProcessAsUserW(t: Handle, exe: *const u16, line: *mut u16, p: *const c_void, t: *const c_void, inherit: i32, flags: u32, env: *const u16, dir: *const u16, info: *const Info, new: *mut New) -> i32;
}
#[link(name = "ntdll")]
extern "system" {
    fn NtCreateLowBoxToken(new: *mut Handle, t: Handle, access: u32, how: *const c_void, sid: *const u32, n: u32, may: *const Member, nh: u32, h: *const Handle) -> i32;
    fn RtlNtStatusToDosError(s: i32) -> u32;
    fn NtCreateDirectoryObject(new: *mut Handle, access: u32, what: *const Object) -> i32;
    fn NtCreateSymbolicLinkObject(new: *mut Handle, access: u32, what: *const Object, to: *const Text) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn IsGUIThread(make: i32) -> i32;
    fn CreateDesktopW(name: *const u16, device: *const u16, mode: *mut c_void, flags: u32, access: u32, who: *mut c_void) -> *mut c_void;
}
/// `SID_AND_ATTRIBUTES`: somebody that a token stands for.
#[repr(C)]
struct Member {
    who: *const u32,
    how: u32,
}
/// `UNICODE_STRING` and `OBJECT_ATTRIBUTES`: something with a name in the kernel.
#[repr(C)]
struct Text {
    len: u16,
    most: u16,
    at: *const u16,
}
#[repr(C)]
struct Object {
    size: u32,
    below: Handle,
    name: *const Text,
    how: u32,
    safe: *const Rights,
    _quality: *const c_void,
}
/// `EXPLICIT_ACCESS_W`: somebody who gets rights, by their number.
#[repr(C)]
struct Entry {
    what: u32,
    how: u32,
    inherit: u32,
    _none: Handle,
    _nobody: u32,
    form: u32,
    kind: u32,
    who: *const u32,
}
/// `SECURITY_ATTRIBUTES` and `SECURITY_DESCRIPTOR`
#[repr(C)]
struct Safe {
    size: u32,
    rights: *const Rights,
    inherit: i32,
}
#[repr(C)]
struct Rights {
    version: u8,
    _zero: u8,
    flags: u16,
    _others: [usize; 3],
    list: *const u32,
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
const MEDIA: &str = "GRAVITON_MEDIA";
fn variables() -> Vec<(&'static str, OsString)> {
    const NEEDED: [&str; 6] = ["GRAVITON_LINK", "GRAVITON_LOG", "RUST_BACKTRACE", "SystemDrive", "SystemRoot", "windir"];
    let mut l: Vec<_> = NEEDED.into_iter().filter_map(|n| Some((n, std::env::var_os(n)?))).collect();
    // Where the FFmpeg of the user is, if there is one.
    let dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).filter(|d| crate::media::av::is_in(d)).collect::<Vec<_>>());
    l.extend(dirs.filter(|d| !d.is_empty()).and_then(|d| Some(("PATH", std::env::join_paths(d).ok()?))));
    if LOCKED.load(Ordering::Relaxed) {
        l.extend(media().map(|p| (MEDIA, p.into())));
    } else {
        l.extend(crate::media::av::ours_at().map(|p| (MEDIA, p.into())));
    }
    l.sort_by_key(|v| v.0.to_ascii_uppercase());
    l
}

// ---------------------------------------------------------------- the lock

/// A name for somebody that Windows gives rights to: `S-1-A-B-C...`.
fn sid(a: u8, more: &[u32]) -> Vec<u32> {
    [&[1 | (more.len() as u32) << 8, (a as u32) << 24], more].concat()
}
/// Like above, with so many numbers at the end that nobody else has.
fn new_sid(more: &[u32], n: usize) -> Vec<u32> {
    let b = crate::crypto::random(4 * n);
    let own: Vec<u32> = b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    sid(15, &[more, &own].concat())
}
/// A list of those who may do something.
fn list(l: &[(u32, &[u32])]) -> Vec<u32> {
    let mut b = vec![0, l.len() as u32];
    for (what, who) in l {
        b.extend([(8 + 4 * who.len() as u32) << 16, *what]);
        b.extend(*who);
    }
    b[0] = 2 | (4 * b.len() as u32) << 16;
    b
}

/// The desktop of all tabs. It is there for as long as the browser is.
struct Desktop {
    name: Vec<u16>,
    /// Who has this may use it. It opens nothing else.
    key: Vec<u32>,
}
fn desktop() -> Result<&'static Desktop> {
    static D: OnceLock<std::result::Result<Desktop, i32>> = OnceLock::new();
    let make = || {
        const ALL: u32 = 0x1000_0000;
        // To look at what is there, to make windows, and hooks, without which NVIDIA's driver does not draw: the job
        // of a tab only lets it at its own threads with them. Nothing that is for all of the desktop.
        const USE: u32 = 0x2_0000 | 0x1 | 0x2 | 0x4 | 0x8 | 0x40 | 0x80;
        let no = crate::crypto::random(8).iter().fold(String::new(), |s, b| format!("{s}{b:02x}"));
        let d = Desktop { name: wide(format!("graviton-{no}")), key: new_sid(&[3, 1024], 8) };
        let t = Token::own()?;
        let l = list(&[(ALL, &t.user()?), (USE, &t.logon()?), (USE, &d.key)]);
        let r = rights(&l);
        let mut who = Safe { size: size_of::<Safe>() as u32, rights: &r, inherit: 0 };
        // SAFETY: the name ends with a zero, and the list outlives the call.
        let h = unsafe { CreateDesktopW(d.name.as_ptr(), null(), null_mut(), 0, ALL, (&mut who as *mut Safe).cast()) };
        if h.is_null() { Err(Error::last_os_error()) } else { Ok(d) }
    };
    D.get_or_init(|| make().map_err(|e: Error| e.raw_os_error().unwrap_or(0))).as_ref().map_err(|e| Error::from_raw_os_error(*e))
}

/// Who a process is, and what it may do.
struct Token(OwnedHandle);
impl Token {
    /// That of this process.
    fn own() -> Result<Token> {
        const ASSIGN_COPY_CHANGE: u32 = 0x1 | 0x2 | 0x80;
        Token::opened(ASSIGN_COPY_CHANGE | ASK)
    }
    fn opened(access: u32) -> Result<Token> {
        let mut h = null_mut();
        // SAFETY: a new handle.
        unsafe {
            ok(OpenProcessToken(GetCurrentProcess(), access, &mut h))?;
            own(h).map(Token)
        }
    }
    /// The members of a list in there, and what they are.
    fn members(&self, what: u32, one: bool) -> Result<Vec<(Vec<u32>, u32)>> {
        let mut n = 0;
        // SAFETY: the first call only says how much it is. Then everything that is pointed to is in there.
        unsafe {
            GetTokenInformation(self.0.as_raw_handle(), what, null_mut(), 0, &mut n);
            let mut b = vec![0u64; n.max(16).div_ceil(8) as usize];
            ok(GetTokenInformation(self.0.as_raw_handle(), what, b.as_mut_ptr().cast(), n, &mut n))?;
            let (n, at) = if one { (1, 0) } else { (*b.as_ptr().cast::<u32>() as usize, 1) };
            let l = std::slice::from_raw_parts(b[at..].as_ptr().cast::<Member>(), n);
            // How many numbers follow is the second byte.
            Ok(l.iter().map(|m| (std::slice::from_raw_parts(m.who, 2 + (*m.who >> 8 & 0xff) as usize).to_vec(), m.how)).collect())
        }
    }
    fn user(&self) -> Result<Vec<u32>> {
        const USER: u32 = 1;
        Ok(self.members(USER, true)?.remove(0).0)
    }
    fn groups(&self) -> Result<Vec<(Vec<u32>, u32)>> {
        const GROUPS: u32 = 2;
        self.members(GROUPS, false)
    }
    /// Stands for this session, from the user signing in to signing out.
    fn logon(&self) -> Result<Vec<u32>> {
        self.groups()?.into_iter().find(|g| g.1 & LOGON == LOGON).map(|g| g.0).ok_or_else(|| Error::other("there is no session"))
    }
    /// Two for a tab, in a container of its own: the first one is for its first thread while it starts.
    fn locked(key: &[u32]) -> Result<[Token; 2]> {
        let me = new_sid(&[2], 7);
        Ok([Token::boxed(key, &me, true)?.for_threads()?, Token::boxed(key, &me, false)?])
    }
    /// The same for a thread that is to be somebody else than its process.
    fn for_threads(&self) -> Result<Token> {
        const FOR_THREADS: u32 = 2;
        const ACT: u32 = 2;
        const COPY_USE_ASK: u32 = 0x2 | 0x4 | 0x8;
        let mut h = null_mut();
        // SAFETY: a new handle.
        unsafe {
            ok(DuplicateTokenEx(self.0.as_raw_handle(), COPY_USE_ASK, null(), ACT, FOR_THREADS, &mut h))?;
            own(h).map(Token)
        }
    }
    /// `session`: it belongs to the user's session.
    fn boxed(key: &[u32], me: &[u32], session: bool) -> Result<Token> {
        // Without this, things just cannot have names there.
        let names = names(me).unwrap_or_default();
        let names: Vec<Handle> = names.iter().map(|h| h.as_raw_handle()).collect();
        const NO_PRIVILEGES: u32 = 1;
        const DEFAULT_LIST: u32 = 6;
        const ALL_OF_IT: u32 = 0xf01ff;
        const ALL: u32 = 0x1000_0000;
        const LEVEL: u32 = 0x20;
        const HAS: u32 = 4;
        let t = Token::own()?;
        let (user, groups, logon) = (t.user()?, t.groups()?, t.logon()?);
        // Everybody, those who sit at the computer, all who have signed in, and users. The libraries of the system
        // are open to the last ones. For all others the token can only say that they may not.
        let keep = [sid(1, &[0]), sid(5, &[4]), sid(5, &[11]), sid(5, &[32, 545])];
        let deny: Vec<Member> = std::iter::once(&user).chain(groups.iter().filter(|g| !(session && g.1 & LOGON == LOGON) && g.1 & LEVEL == 0 && !keep.contains(&g.0)).map(|g| &g.0)).map(|s| Member { who: s.as_ptr(), how: 0 }).collect();
        // SAFETY: the lists outlive the calls, and the handles are new.
        unsafe {
            let (mut less, mut boxed) = (null_mut(), null_mut());
            ok(CreateRestrictedToken(t.0.as_raw_handle(), NO_PRIVILEGES, deny.len() as u32, deny.as_ptr(), 0, null(), 0, null(), &mut less))?;
            let less = own(less)?;
            // Who may get at the process itself, its threads, and what else it makes.
            let l = list(&[(ALL, &user), (ALL, &logon), (ALL, me)]);
            let p = l.as_ptr();
            ok(SetTokenInformation(less.as_raw_handle(), DEFAULT_LIST, (&p as *const *const u32).cast(), size_of_val(&p) as u32))?;
            let r = NtCreateLowBoxToken(&mut boxed, less.as_raw_handle(), ALL_OF_IT, null(), me.as_ptr(), 1, &Member { who: key.as_ptr(), how: HAS }, names.len() as u32, if names.is_empty() { null() } else { names.as_ptr() });
            if r < 0 {
                return Err(Error::from_raw_os_error(RtlNtStatusToDosError(r) as i32));
            }
            own(boxed).map(Token)
        }
    }
}
const LOGON: u32 = 0xc000_0000;
const ASK: u32 = 8;

/// Where an app container has the things that it gives names to. It lasts for as long as a token that knows it.
fn names(me: &[u32]) -> Result<Vec<OwnedHandle>> {
    const ALL: u32 = 0xf_000f;
    const LOOK_ADD: u32 = 0x2_000f;
    const FOLLOW: u32 = 0x2_0001;
    const LINK: u32 = 0xf_0001;
    const ANY_CASE_OR_OPEN: u32 = 0x40 | 0x80;
    let mut no = 0;
    // SAFETY: there is room for the number.
    ok(unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut no) })?;
    let text = me[2..].iter().fold(format!("S-1-{}", me[1] >> 24), |s, n| format!("{s}-{n}"));
    let dir: Vec<u16> = format!("\\Sessions\\{no}\\AppContainerNamedObjects\\{text}").encode_utf16().collect();
    let (user, users) = (Token::own()?.user()?, sid(5, &[32, 545]));
    // SAFETY: all that is pointed to outlives the call, and the handles are new.
    let make = |below: Option<&OwnedHandle>, name: &[u16], to: Option<&[u16]>| unsafe {
        let text = |t: &[u16]| Text { len: 2 * t.len() as u16, most: 2 * t.len() as u16, at: t.as_ptr() };
        // Windows asks about the container and about its user, who is nobody but one of the users here.
        let some = if to.is_some() { FOLLOW } else { LOOK_ADD };
        let l = list(&[(ALL, &user), (some, &users), (some, me)]);
        let (name, r, mut h) = (text(name), rights(&l), null_mut());
        let o = Object { size: size_of::<Object>() as u32, below: below.map_or(null_mut(), |h| h.as_raw_handle()), name: &name, how: ANY_CASE_OR_OPEN, safe: &r, _quality: null() };
        let r = match to {
            Some(to) => NtCreateSymbolicLinkObject(&mut h, LINK, &o, &text(to)),
            None => NtCreateDirectoryObject(&mut h, ALL, &o),
        };
        if r < 0 { Err(Error::from_raw_os_error(RtlNtStatusToDosError(r) as i32)) } else { own(h) }
    };
    let d = make(None, &dir, None)?;
    let links = ["Local", "Global"].map(|n| make(Some(&d), &n.encode_utf16().collect::<Vec<_>>(), Some(&dir)));
    Ok(std::iter::once(d).chain(links.into_iter().flatten()).collect())
}

/// Lets a process that is locked in ask who it is itself. Drivers of graphics cards do, and crash if they are not
/// told. They would have to belong to the session for that.
fn may_ask(process: &OwnedHandle) -> Result<()> {
    const CHANGE_LIST: u32 = 0x4_0000;
    const LIST: u32 = 4;
    let (user, users, boxes) = (Token::own()?.user()?, sid(5, &[32, 545]), sid(15, &[2, 1]));
    let l = list(&[(0xf01ff, &user), (ASK, &users), (ASK, &boxes)]);
    let mut t = null_mut();
    // SAFETY: a new handle, and the list outlives the call.
    unsafe {
        ok(OpenProcessToken(process.as_raw_handle(), CHANGE_LIST, &mut t))?;
        ok(SetKernelObjectSecurity(own(t)?.as_raw_handle(), LIST, &rights(&l)))
    }
}
/// A list as Windows wants it.
fn rights(list: &[u32]) -> Rights {
    const HAS_LIST: u16 = 4;
    Rights { version: 1, _zero: 0, flags: HAS_LIST, _others: [0; 3], list: list.as_ptr() }
}

/// Whether a tab could open this file and use it as a library.
pub fn reads(file: &Path) -> Result<()> {
    const READ_RUN: u32 = 0xa000_0000;
    let t = Token::boxed(&desktop()?.key, &new_sid(&[2], 7), false)?.for_threads()?;
    // A thread that does nothing else, and is not anybody again afterwards.
    let ask = || {
        // SAFETY: only for this thread.
        ok(unsafe { SetThreadToken(null(), t.0.as_raw_handle()) })?;
        OpenOptions::new().access_mode(READ_RUN).open(file).map(drop)
    };
    std::thread::scope(|s| s.spawn(ask).join()).unwrap_or_else(|_| Err(Error::other("the thread has crashed")))
}
/// Lets everybody read this file and use it as a library, on top of those who may already. Windows asks twice about an
/// app container: whether those may, and whether the user behind it may. That one is no more than any user here.
fn open_to_all(file: &Path) -> Result<()> {
    const FILE: u32 = 1;
    const LIST: u32 = 4;
    const READ_RUN: u32 = 0x12_00a9;
    const ADD: u32 = 1;
    let (name, boxes, users) = (wide(file), sid(15, &[2, 1]), sid(5, &[32, 545]));
    let e = [&boxes, &users].map(|s| Entry { what: READ_RUN, how: ADD, inherit: 0, _none: null_mut(), _nobody: 0, form: 0, kind: 0, who: s.as_ptr() });
    let ok = |r: u32| if r == 0 { Ok(()) } else { Err(Error::from_raw_os_error(r as i32)) };
    let (mut old, mut new, mut both) = (null_mut(), null_mut(), null_mut());
    // SAFETY: the old list is in what the first call returns, and the new one is made by the second. Both are freed
    // once, after the last use.
    unsafe {
        ok(GetNamedSecurityInfoW(name.as_ptr(), FILE, LIST, null_mut(), null_mut(), &mut old, null_mut(), &mut both))?;
        let r = ok(SetEntriesInAclW(e.len() as u32, e.as_ptr(), old, &mut new)).and_then(|()| ok(SetNamedSecurityInfoW(name.as_ptr(), FILE, LIST, null(), null(), new, null())));
        LocalFree(new);
        LocalFree(both);
        r
    }
}
/// Where tabs find the free decoders that come with Graviton. A program that was installed for one user is in that
/// one's own folder, where they can open nothing, so this one file is opened to them.
pub fn media() -> Option<&'static Path> {
    static AT: OnceLock<Option<PathBuf>> = OnceLock::new();
    AT.get_or_init(|| {
        let at = crate::media::av::ours_at()?;
        let r = shown(at).or_else(|e| {
            // It stays open until the end.
            copy(at, &std::env::temp_dir()).map(|(p, f)| (p, std::mem::forget(f)).0).inspect_err(|f| eprintln!("graviton: tabs cannot open {}: {e}, {f}", at.display()))
        });
        r.ok()
    }).as_deref()
}
fn shown(at: &Path) -> Result<PathBuf> {
    if reads(at).is_err() {
        open_to_all(at)?;
        reads(at)?;
    }
    Ok(at.into())
}
/// Drives without rights, like most USB sticks, are closed to app containers as a whole. Then tabs get a copy in this
/// folder, which nobody can change or take away as long as the file is open. The next browser takes those away that
/// are left over.
fn copy(at: &Path, to: &Path) -> Result<(PathBuf, File)> {
    const NAME: &str = "graviton-media-";
    const SHARE_READ: u32 = 1;
    for f in std::fs::read_dir(to)?.flatten().filter(|f| f.file_name().to_string_lossy().starts_with(NAME)) {
        let _ = std::fs::remove_file(f.path());
    }
    let no = crate::crypto::random(8).iter().fold(String::new(), |s, b| format!("{s}{b:02x}"));
    let new = to.join(format!("{NAME}{no}.dll"));
    std::fs::write(&new, std::fs::read(at)?)?;
    shown(&new).and_then(|p| Ok((p, OpenOptions::new().read(true).share_mode(SHARE_READ).open(&new)?))).inspect_err(|_| _ = std::fs::remove_file(&new))
}

/// What Windows is to refuse to the process of a tab, or to do for it: no memory with data that can run by mistake,
/// libraries always at another place and never from the network or from somebody with fewer rights, no programs
/// that want to be in every other, and no fonts that are not the system's.
///
/// One thing it is not to do, though it does so for app containers by itself: end the process when anybody in there uses
/// a handle that is closed already. NVIDIA's driver has a thread for every OpenGL context, and closes what that thread
/// uses together with the context. If the thread gets to run only after that, as happens on a busy computer, it uses it
/// all the same. Anywhere else that is an error that nobody looks at.
const CARE: u64 = 1 | 1 << 8 | 1 << 16 | 1 << 20 | LENIENT | 1 << 32 | 1 << 48 | 1 << 52 | 1 << 56 | 1 << 60;
/// `PROCESS_CREATION_MITIGATION_POLICY_STRICT_HANDLE_CHECKS_ALWAYS_OFF`
const LENIENT: u64 = 2 << 24;

/// Starts this program with these arguments, which gets these handles and nothing else. What it prints goes to `out`.
fn launch(args: &str, env: &[(&str, OsString)], give: &[&OwnedHandle], out: Option<&OwnedHandle>, locked: bool) -> Result<Child> {
    const HANDLES: usize = 0x20002;
    const CHILDREN: usize = 0x2000e;
    const MITIGATION: usize = 0x20007;
    const INHERIT: u32 = 1;
    const USE_STD: u32 = 0x100;
    const SUSPENDED: u32 = 4;
    const NO_CONSOLE: u32 = 8;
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
    let lock = if locked { Some(desktop().and_then(|d| Ok((d, Token::locked(&d.key)?)))?) } else { None };
    let none = 1u32;
    // SAFETY: all texts end with a zero, and everything that is pointed to lives until the process is there.
    unsafe {
        let job = own(CreateJobObjectW(null(), null()))?;
        limit(&job, locked)?;
        let n = if locked { 3 } else { 1 };
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), n, 0, &mut size);
        let mut room = vec![0u64; size.div_ceil(8)];
        let extra: Handle = room.as_mut_ptr().cast();
        ok(InitializeProcThreadAttributeList(extra, n, 0, &mut size))?;
        let set = |what, v: *const c_void, n| ok(UpdateProcThreadAttribute(extra, 0, what, v, n, null_mut(), null_mut()));
        let mut r = set(HANDLES, list.as_ptr().cast(), size_of_val(&list[..]));
        if locked {
            r = r.and_then(|()| set(CHILDREN, (&none as *const u32).cast(), 4)).and_then(|()| set(MITIGATION, (&CARE as *const u64).cast(), 8));
        }
        let mut new = New { process: null_mut(), thread: null_mut(), ids: [0; 2] };
        if r.is_ok() {
            let info = Info { size: size_of::<Info>() as u32, texts: [null_mut(), lock.as_ref().map_or(null_mut(), |l| l.0.name.as_ptr().cast_mut()), null_mut()], numbers: [0, 0, 0, 0, 0, 0, 0, USE_STD], words: [0; 2], more: null_mut(), std: [null_mut(), to, to], extra };
            let share = |f| list.iter().for_each(|h| _ = SetHandleInformation(*h, INHERIT, f));
            share(INHERIT);
            let (exe, line, how, env, dir) = (wide(&exe), line.as_mut_ptr(), SUSPENDED | NO_CONSOLE | UNICODE | EXTRA, block.as_ptr(), dir.as_ref().map_or(null(), |d| d.as_ptr()));
            r = ok(match &lock {
                Some((_, [_, t])) => CreateProcessAsUserW(t.0.as_raw_handle(), exe.as_ptr(), line, null(), null(), 1, how, env, dir, &info, &mut new),
                None => CreateProcessW(exe.as_ptr(), line, null(), null(), 1, how, env, dir, &info, &mut new),
            });
            share(0);
        }
        DeleteProcThreadAttributeList(extra);
        r?;
        let (process, thread) = (own(new.process)?, own(new.thread)?);
        let first = |t: &[Token; 2]| may_ask(&process).and_then(|()| ok(SetThreadToken(&thread.as_raw_handle(), t[0].0.as_raw_handle())));
        if let Err(e) = ok(AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle())).and_then(|()| lock.as_ref().map_or(Ok(()), |l| first(&l.1))) {
            TerminateProcess(process.as_raw_handle(), 1);
            return Err(e);
        }
        ResumeThread(thread.as_raw_handle());
        Ok(Child { process, _job: job })
    }
}

/// What the processes in a job may do.
fn limit(job: &OwnedHandle, locked: bool) -> Result<()> {
    const EXTENDED: u32 = 9;
    const WINDOWS: u32 = 4;
    const SO_MANY: u64 = 8;
    const END_WITH_JOB: u64 = 0x2000;
    const NO_ERROR_BOXES: u64 = 0x400;
    // `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`, in pieces of 8 bytes. The flags are half of the third one.
    let mut l = [0u64; 18];
    l[2] = END_WITH_JOB | NO_ERROR_BOXES;
    if locked {
        l[2] |= SO_MANY;
        l[5] = 1;
    }
    // No windows of others, clipboard, settings of the system, texts for all programs, other desktops, or signing out.
    let nothing = 0xffu32;
    // SAFETY: as large as these structures are.
    unsafe {
        ok(SetInformationJobObject(job.as_raw_handle(), EXTENDED, l.as_ptr().cast(), size_of_val(&l) as u32))?;
        if locked { ok(SetInformationJobObject(job.as_raw_handle(), WINDOWS, (&nothing as *const u32).cast(), 4)) } else { Ok(()) }
    }
}

/// Where errors are printed, if that is a file or another program. A window with text is nothing for a tab.
fn errors() -> Option<OwnedHandle> {
    const FILE: u32 = 1;
    const PIPE: u32 = 3;
    let e = std::io::stderr();
    // It may write there, but not read what others have written.
    const WRITE: u32 = 0x10_0000 | 0x2 | 0x4 | 0x80;
    // SAFETY: only asks, and then makes a new handle. It is none at all if there is nowhere to print to.
    unsafe {
        let mut h = null_mut();
        let some = !e.as_raw_handle().is_null() && matches!(GetFileType(e.as_raw_handle()), FILE | PIPE);
        if some && DuplicateHandle(GetCurrentProcess(), e.as_raw_handle(), GetCurrentProcess(), &mut h, WRITE, 0, 0) != 0 { own(h).ok() } else { None }
    }
}

const TAB: &str = "--tab";

/// What came of it, as one line for people.
pub fn state() -> String {
    match WORKS.get() {
        None => "Not locked in: it was started with --unlocked".into(),
        Some(Ok(())) => "Tabs are locked in by Windows: a web page that finds a bug still cannot read your files, start programs, or get at the logins of other sites".into(),
        Some(Err(e)) => format!("Not locked in, your files are only protected by Graviton itself: {e}"),
    }
}
/// Whether this process is locked in, says Windows.
pub fn inside() -> bool {
    const IS_BOXED: u32 = 29;
    let (mut is, mut n) = (0u32, 0);
    // SAFETY: there is room for the number.
    Token::opened(ASK).is_ok_and(|t| unsafe { GetTokenInformation(t.0.as_raw_handle(), IS_BOXED, (&mut is as *mut u32).cast(), 4, &mut n) } != 0 && is != 0)
}
/// The same for reports, which are written in tabs.
pub fn brief() -> String {
    if inside() || matches!(WORKS.get(), Some(Ok(()))) { "app container" } else { "no" }.into()
}
static WORKS: OnceLock<std::result::Result<(), String>> = OnceLock::new();
/// Whether tabs are locked in. If Windows refuses that, they still have processes of their own.
static LOCKED: AtomicBool = AtomicBool::new(true);

/// One that nobody has used yet.
static READY: Mutex<Option<(End, Child)>> = Mutex::new(None);
/// Finds out whether processes for tabs can be started here. The next tab gets the one that has shown it.
pub fn works() -> bool {
    let first = || {
        let t = start().map_err(|e| format!("Windows cannot lock in a tab: {e}"))?;
        if !t.0.hears(Duration::from_secs(20)) {
            return Err("a tab that is locked in does not answer".into());
        }
        *READY.lock().unwrap() = Some(t);
        Ok(())
    };
    static RUNS: OnceLock<bool> = OnceLock::new();
    *RUNS.get_or_init(|| {
        let r = first();
        let runs = r.is_ok() || {
            LOCKED.store(false, Ordering::Relaxed);
            first().is_ok()
        };
        let _ = WORKS.set(r);
        runs
    })
}
/// Whether the driver of the graphics card gets along with the lock. Some crash if they are refused something that
/// they have never been refused, so a process that is nobody's tab tries it before the first page that wants WebGL.
pub fn draws() -> bool {
    static DRAWS: OnceLock<bool> = OnceLock::new();
    const LONG: u32 = 15_000;
    let ask = || -> Result<bool> {
        let nothing = File::open("NUL")?.into();
        let c = launch(&format!("{TAB} {} {TRY}", env!("CARGO_PKG_VERSION")), &variables(), &[&nothing], None, true)?;
        let mut code = 1;
        // SAFETY: the process is open, and there is room for the number.
        unsafe {
            WaitForSingleObject(c.process.as_raw_handle(), LONG);
            GetExitCodeProcess(c.process.as_raw_handle(), &mut code);
        }
        Ok(code == 0)
    };
    !LOCKED.load(Ordering::Relaxed) || *DRAWS.get_or_init(|| crate::util::timed("trying the graphics driver", || ask().unwrap_or(false)))
}
const TRY: &str = "webgl";
/// The process of a new tab.
pub fn tab() -> Result<(End, Child)> {
    let t = READY.lock().unwrap().take();
    t.map_or_else(start, Ok)
}
fn start() -> Result<(End, Child)> {
    let [mine, yours] = pipe::pair()?;
    let args = format!("{TAB} {} {} {}", env!("CARGO_PKG_VERSION"), yours.as_raw_handle() as usize, ticks_of(super::start()));
    let child = launch(&args, &variables(), &[&yours], errors().as_ref(), LOCKED.load(Ordering::Relaxed))?;
    let kid = child.process.try_clone()?;
    Ok((End { pipe: mine, kid: Some(kid) }, child))
}
/// Leaves the user's session, if this is the first thread of a process that is locked in.
fn leave() {
    // SAFETY: the first call has the thread find its desktop, which it could not do afterwards. If the second one
    // fails, this is not a tab that may go on.
    unsafe {
        IsGUIThread(1);
        assert!(RevertToSelf() != 0, "still in the session: {}", Error::last_os_error());
    }
}

/// The line to the browser if this is the process of a tab.
pub fn line() -> Option<End> {
    let a: Vec<String> = std::env::args_os().skip(1).take(5).map(|a| a.to_string_lossy().into_owned()).collect();
    if a.first().is_none_or(|a| a != TAB) {
        return None;
    }
    if a.len() == 3 && a[2] == TRY {
        leave();
        std::process::exit(!crate::page::webgl::works() as i32);
    }
    let [_, version, no, ticks] = &a[..] else { std::process::exit(2) };
    // After an update, the program may be another one than the browser that still runs.
    let (Some(no), Some(ticks), true) = (no.parse::<usize>().ok().filter(|n| *n > 0), ticks.parse().ok(), version == env!("CARGO_PKG_VERSION")) else { std::process::exit(2) };
    leave();
    crate::media::av::ours_is(std::env::var_os(MEDIA).map(Into::into));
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
    use crate::apart::shared::Map;
    use std::net::{TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
    use std::process::Command;

    #[test]
    fn the_same_instant() {
        let t = Instant::now() - Duration::from_secs(5);
        let u = instant_of(ticks_of(t));
        let d = u.max(t) - u.min(t);
        assert!(d < Duration::from_millis(2), "{d:?}");
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn GetProcessId(p: Handle) -> u32;
        fn GetExitCodeProcess(p: Handle, code: *mut u32) -> i32;
        fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, most: u32, out: u32, into: u32, ms: u32, safe: *const c_void) -> Handle;
        fn VirtualAlloc(at: Handle, n: usize, how: u32, may: u32) -> Handle;
        fn GlobalLock(h: Handle) -> Handle;
        fn GetCurrentThreadId() -> u32;
        fn CreateMutexW(safe: *const c_void, mine: i32, name: *const u16) -> Handle;
        fn CreateEventW(safe: *const c_void, manual: i32, set: i32, name: *const u16) -> Handle;
        fn SetEvent(h: Handle) -> i32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(root: isize, name: *const u16, o: u32, access: u32, key: *mut Handle) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(w: Handle) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(what: u32) -> Handle;
        fn EnumWindows(f: unsafe extern "system" fn(Handle, isize) -> i32, l: isize) -> i32;
        fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> Handle;
        fn OpenDesktopW(name: *const u16, flags: u32, inherit: i32, access: u32) -> Handle;
        fn GetForegroundWindow() -> Handle;
        fn SetWindowsHookExW(what: i32, f: unsafe extern "system" fn(i32, usize, isize) -> isize, lib: Handle, thread: u32) -> Handle;
        fn UnhookWindowsHookEx(h: Handle) -> i32;
        fn PostThreadMessageW(thread: u32, m: u32, w: usize, l: isize) -> i32;
    }

    /// Runs one of the tests below in a process like that of a tab. Returns it with what it prints.
    fn run(test: &str, what: &str, give: &[&OwnedHandle], locked: bool) -> (Child, File) {
        let log = std::env::temp_dir().join(format!("graviton-cage-{}-{test}-{locked}", std::process::id()));
        let out = OwnedHandle::from(File::create(&log).unwrap());
        let env: Vec<_> = variables().into_iter().chain([("GRAVITON_CAGE", what.into())]).collect();
        let c = launch(&format!("--exact apart::cage::tests::{test} --nocapture --test-threads=1"), &env, give, Some(&out), locked).unwrap();
        (c, File::open(&log).inspect(|_| drop(std::fs::remove_file(log))).unwrap())
    }
    fn ends_well(c: Child, out: File) {
        let mut code = 1;
        // SAFETY: the process is open.
        unsafe {
            let gone = WaitForSingleObject(c.process.as_raw_handle(), 30_000) == 0;
            GetExitCodeProcess(c.process.as_raw_handle(), &mut code);
            assert!(gone && code == 0, "{gone} {code:x}\n{}", std::io::read_to_string(out).unwrap());
        }
    }

    /// A process cannot take the lock off again, so what is behind it runs in one of its own. The same without the
    /// lock shows that it is the lock which refuses.
    #[test]
    fn keeps_out() {
        let d = std::env::temp_dir().join(format!("graviton-cage-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a"), "text").unwrap();
        for f in ["shut.dll", "open.dll"] {
            std::fs::copy(Path::new(&std::env::var("SystemRoot").unwrap()).join("System32\\version.dll"), d.join(f)).unwrap();
        }
        shown(&d.join("open.dll")).unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        tcp.set_nonblocking(true).unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_nonblocking(true).unwrap();
        let pipe = format!("\\\\.\\pipe\\graviton-cage-{}", std::process::id());
        let (map, shared) = Map::for_others(4096).unwrap();
        // SAFETY: a new pipe; and there is room for the number.
        let _pipe = unsafe {
            *map.place::<u8>() = 7;
            own(CreateNamedPipeW(wide(&pipe).as_ptr(), 3, 0, 5, 99, 99, 0, null())).unwrap()
        };
        let (other, says) = run("waits", "", &[], true);
        let t = Instant::now();
        let thread = loop {
            use std::os::windows::fs::FileExt;
            let mut b = [0; 999];
            let n = says.seek_read(&mut b, 0).unwrap();
            let s = String::from_utf8_lossy(&b[..n]).into_owned();
            if let Some((_, s)) = s.split_once("thread ").filter(|s| s.1.contains('.')) {
                break s.split('.').next().unwrap().to_string();
            }
            assert!(t.elapsed().as_secs() < 20, "{s}");
            std::thread::sleep(Duration::from_millis(5));
        };
        // SAFETY: the process is open.
        let pid = unsafe { GetProcessId(other.process.as_raw_handle()) };
        for locked in [false, true] {
            let what = [d.to_str().unwrap(), &std::env::var("USERPROFILE").unwrap(), &std::process::id().to_string(), &pid.to_string(), &thread, &tcp.local_addr().unwrap().to_string(), &udp.local_addr().unwrap().to_string(), &pipe, &(shared.as_raw_handle() as usize).to_string(), &locked.to_string()].join("|");
            let (c, out) = run("inside", &what, &[&shared], locked);
            ends_well(c, out);
            // Nothing has arrived either.
            assert_eq!((tcp.accept().is_err(), udp.recv(&mut [0; 9]).is_err()), (locked, locked));
        }
        assert_eq!(std::fs::read_to_string(d.join("a")).unwrap(), "text");
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn what_is_opened_to_tabs() {
        let d = std::env::temp_dir().join(format!("graviton-cage-media-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let [a, b] = ["a.dll", "b.dll"].map(|n| d.join(n));
        std::fs::write(&a, "text").unwrap();
        std::fs::write(&b, "text").unwrap();
        assert!(reads(Path::new("C:\\Windows\\System32\\kernel32.dll")).is_ok() && reads(&a).is_err());
        // One file, and nothing else.
        assert_eq!(shown(&a).unwrap(), a);
        assert!(reads(&a).is_ok() && reads(&b).is_err() && std::fs::write(&a, "more").is_ok());
        let (c, open) = copy(&b, &d).unwrap();
        assert!(reads(&c).is_ok() && reads(&b).is_err() && std::fs::remove_file(&c).is_err());
        assert_eq!(std::fs::read(&c).unwrap(), b"text");
        let old = d.join("graviton-media-1.dll");
        std::fs::write(&old, "").unwrap();
        // Another one leaves this one alone, and takes away what is left over.
        let (e, _) = copy(&b, &d).unwrap();
        assert!(e != c && c.is_file() && !old.exists());
        drop(open);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Another tab.
    #[test]
    fn waits() {
        if std::env::var_os("GRAVITON_CAGE").is_some() {
            leave();
            // SAFETY: only asks.
            println!("thread {}.", unsafe { GetCurrentThreadId() });
            std::thread::sleep(Duration::from_secs(40));
        }
    }

    #[test]
    fn inside() {
        let Ok(what) = std::env::var("GRAVITON_CAGE") else { return };
        leave();
        let l: Vec<&str> = what.split('|').collect();
        let [d, user, browser, tab, thread, tcp, udp, pipe, shared, locked] = l[..] else { panic!("{what}") };
        let (d, locked) = (Path::new(d), locked == "true");
        assert_eq!((super::inside(), brief()), (locked, if locked { "app container" } else { "no" }.to_string()));
        let mut wrong = vec![];
        // Everything here works for a program of the user, and must not for a tab.
        let mut no = |what: &str, did: bool| if did == locked { wrong.push(what.to_string()) };

        // Files.
        let exe = std::env::current_exe().unwrap();
        no("read", std::fs::read(d.join("a")).is_ok());
        no("look at", d.join("a").metadata().is_ok());
        no("write", File::options().append(true).open(d.join("a")).is_ok());
        no("create", std::fs::write(d.join("b"), "x").is_ok());
        no("rename", std::fs::rename(d.join("b"), d.join("c")).is_ok());
        no("remove", std::fs::remove_file(d.join("c")).is_ok());
        no("list", std::fs::read_dir(d).is_ok());
        no("the user's folder", std::fs::read_dir(user).is_ok());
        no("all users", std::fs::write(format!("C:\\Users\\Public\\graviton-cage-{}", std::process::id()), "").and_then(|()| std::fs::remove_file(format!("C:\\Users\\Public\\graviton-cage-{}", std::process::id()))).is_ok());
        no("this program", File::open(&exe).is_ok());
        no("a pipe", File::options().read(true).write(true).open(pipe).is_ok());

        // Programs, and other processes.
        no("start", Command::new("C:\\Windows\\System32\\whoami.exe").output().is_ok());
        for (who, pid) in [("the browser", browser), ("another tab", tab)] {
            for access in [0x1000, 0x10, 0x20, 0x40, 0x1, 0x10_0000] {
                // SAFETY: a new handle, or none.
                no(&format!("{who}, {access:x}"), unsafe { own(OpenProcess(access, 0, pid.parse().unwrap())) }.is_ok());
            }
        }

        // The network, and this computer over it.
        no("connect", TcpStream::connect_timeout(&tcp.parse().unwrap(), Duration::from_secs(2)).is_ok());
        no("send", UdpSocket::bind("127.0.0.1:0").and_then(|s| s.send_to(b"x", udp)).is_ok_and(|_| !locked));
        if locked {
            assert!("example.com:80".to_socket_addrs().is_err() && TcpStream::connect_timeout(&"1.1.1.1:443".parse().unwrap(), Duration::from_millis(500)).is_err());
        }

        // SAFETY: plain calls. Nothing is kept for longer than this, and nothing is changed.
        unsafe {
            const CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
            let mut k = null_mut();
            let load = |f| !LoadLibraryExW(wide(d.join(f)).as_ptr(), null_mut(), 0x800).is_null();
            assert!(load("open.dll"), "{}", Error::last_os_error());
            no("a library", load("shut.dll"));
            no("registry", RegOpenKeyExW(CURRENT_USER, wide("Software").as_ptr(), 0, 1, &mut k) == 0);
            if locked {
                // Without the lock, this depends on whether somebody sits at the computer.
                assert!(OpenInputDesktop(0, 0, 1).is_null() && OpenDesktopW(wide("Default").as_ptr(), 0, 0, 1).is_null(), "the screen of the user");
                // Hooks and messages reach the threads of this tab, and no other one.
                let (lib, other) = (GetModuleHandleW(null()), thread.parse().unwrap());
                let own = SetWindowsHookExW(3, hook, null_mut(), GetCurrentThreadId());
                assert!(!own.is_null() && UnhookWindowsHookEx(own) != 0, "{}", Error::last_os_error());
                for (lib, t) in [(lib, other), (lib, 0), (null_mut(), other)] {
                    assert!(SetWindowsHookExW(3, hook, lib, t).is_null(), "a hook on {t}");
                }
                assert!(PostThreadMessageW(other, 0x400, 0, 0) == 0, "a message to another tab");
                let mut n = 0u32;
                EnumWindows(count, &mut n as *mut u32 as isize);
                assert!(n == 0 && GetForegroundWindow().is_null(), "{n} windows of others");
                if OpenClipboard(null_mut()) != 0 {
                    let l: Vec<u32> = (1..18).filter(|f| !GlobalLock(GetClipboardData(*f)).is_null()).collect();
                    CloseClipboard();
                    assert!(l.is_empty(), "the clipboard: {l:?}");
                }
            }

            // What has come with it, but not to write.
            let h = shared.parse::<usize>().unwrap() as Handle;
            let mut more = null_mut();
            assert!(DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &mut more, 2, 0, 0) == 0, "writes what is only to be read");
            assert_eq!(*Map::open(OwnedHandle::from_raw_handle(h), false).unwrap().place::<u8>(), 7);

            // Things with names, which some drivers want.
            for name in ["graviton-cage-1", "Local\\graviton-cage-2", "Global\\graviton-cage-3"] {
                assert!(!CreateMutexW(null(), 0, wide(name).as_ptr()).is_null(), "{name}: {}", Error::last_os_error());
            }

            // Drivers use handles that they have closed, and that must not be the end of the tab, see `CARE`.
            let closed = own(CreateEventW(null(), 1, 0, null())).unwrap().as_raw_handle();
            assert!(SetEvent(closed) == 0 && Error::last_os_error().raw_os_error() == Some(6));

            // What a page needs: machine code, threads, random numbers, memory for pictures, and the fonts of the system.
            let code = VirtualAlloc(null_mut(), 4096, 0x3000, 0x40);
            assert!(!code.is_null());
            *code.cast::<u8>() = 0xc3;
        }
        assert_eq!(std::thread::spawn(|| 7).join().unwrap(), 7);
        assert_ne!(crate::crypto::random(16), crate::crypto::random(16));
        assert!(Map::new(4096).is_ok());
        let fonts = Path::new(&std::env::var("SystemRoot").unwrap()).join("Fonts");
        assert!(std::fs::read_dir(&fonts).unwrap().flatten().any(|f| f.path().extension().is_some_and(|e| e.eq_ignore_ascii_case("ttf")) && File::open(f.path()).is_ok()));
        assert!(wrong.is_empty(), "locked: {locked}, but not as it should be: {wrong:?}");
    }
    unsafe extern "system" fn hook(_: i32, _: usize, _: isize) -> isize {
        0
    }
    unsafe extern "system" fn count(_: Handle, n: isize) -> i32 {
        *(n as *mut u32) += 1;
        1
    }
}
