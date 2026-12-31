//! The process of a tab: starts it, and does for the page what the browser has to be asked for. The
//! network, the stores and the sound look the same to everybody else; see `me()` there.
use super::line::{End, Line, Reader};
use super::shared::{self, Map};
use super::wire::Wire;
use super::{files_of, Down, Lent, Settings, Sound, Up};
use crate::ext::store::Put;
use crate::given::Gone;
use crate::media::sound::Voice;
use crate::net::cache::Code;
use crate::net::cookies::Reach;
use crate::net::pieces::Pieces;
use crate::net::url::Url;
use crate::net::ws::Ev;
use crate::net::{Callback, Request, Response};
use crate::page::host::Sessions;
use crate::page::tab::{self, Config, Handle};
use crate::page::{ports, storage, Frame, Msg, Out};
use crate::shell::adblock;
#[cfg(not(windows))]
use crate::util::Bytes;
use std::cell::Cell;
use std::collections::HashMap;
use std::fs::File;
#[cfg(target_os = "linux")]
use std::ffi::{c_char, CStr};
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
extern "C" {
    fn _exit(code: i32) -> !;
}

fn exit_now() -> ! {
    #[cfg(target_os = "linux")]
    unsafe {
        _exit(0)
    }
    // Otherwise libraries would tidy up, and wait for threads that are gone.
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn TerminateProcess(p: *mut std::ffi::c_void, code: u32) -> i32;
        }
        // SAFETY: nothing comes after this.
        unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    }
    #[cfg(not(target_os = "linux"))]
    std::process::exit(0)
}

/// A request without an answer yet.
struct Wait {
    done: Callback,
    cancel: Option<Arc<AtomicBool>>,
    pieces: Option<Arc<Pieces>>,
    gone: Option<Gone>,
    /// The body, if nobody takes it in pieces.
    body: Vec<u8>,
}
type Reply = (Vec<u8>, Option<OwnedFd>);
type Answer = Box<dyn FnOnce(Reply) + Send>;
/// What script sees of the cookies for an address, at which state of them and when.
type Seen = HashMap<String, (u64, Instant, String)>;

pub struct Me {
    line: Arc<Line>,
    next: AtomicU32,
    waits: Mutex<HashMap<u32, Wait>>,
    /// Whoever sends files does that alone.
    lends: Mutex<()>,
    asks: Mutex<HashMap<u32, Answer>>,
    sockets: Mutex<HashMap<u32, Box<dyn Fn(Ev) + Send>>>,
    bases: Mutex<HashMap<u32, Box<dyn Fn(Vec<u8>) + Send>>>,
    ways: Mutex<HashMap<u32, Box<crate::rtc::ways::Told>>>,
    /// Changes when cookies do.
    clock: OnceLock<Map>,
    cookies: Mutex<Seen>,
    /// Pictures that the window has not taken yet, and how often it has been given them.
    flying: Mutex<HashMap<u32, (usize, Arc<crate::gfx::Bitmap>)>>,
}
static ME: OnceLock<Me> = OnceLock::new();
thread_local!(static READS: Cell<bool> = const { Cell::new(false) });

/// The line to the browser, in the process of a tab.
#[inline]
pub fn me() -> Option<&'static Me> {
    ME.get()
}

/// Sends a message without anything else.
pub(super) fn say(l: &Arc<Line>, m: &Up) -> bool {
    send(l, m, None, None)
}
fn send(l: &Arc<Line>, m: &Up, tail: Option<Arc<Vec<u8>>>, fd: Option<OwnedFd>) -> bool {
    let mut b = Line::message();
    m.put(&mut b);
    l.send(b, tail, fd, false)
}

impl Me {
    fn say(&self, m: &Up) {
        say(&self.line, m);
    }
    fn number(&self) -> u32 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }
    /// Asks something and waits for the answer. The thread that reads the line would wait for itself.
    fn ask(&self, m: impl FnOnce(u32) -> Up) -> Reply {
        if READS.get() {
            return Default::default();
        }
        let (ask, (tx, rx)) = (self.number(), sync_channel(1));
        self.asks.lock().unwrap().insert(ask, Box::new(move |r| drop(tx.send(r))));
        self.say(&m(ask));
        rx.recv().unwrap_or_default()
    }
    fn text(&self, m: impl FnOnce(u32) -> Up) -> String {
        String::from_utf8(self.ask(m).0).unwrap_or_default()
    }

    // ---------------------------------------------------------------- network

    pub fn fetch(&self, mut req: Request, done: Callback) {
        let (id, cancel, pieces, gone) = (self.number(), req.cancel.take(), req.pieces.take(), req.gone.take());
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            return done(Err("aborted".into()));
        }
        let (flows, lasts) = (pieces.is_some(), cancel.is_none());
        self.waits.lock().unwrap().insert(id, Wait { done, cancel, pieces, gone, body: vec![] });
        // Another thread may send the same file, and nothing may come between.
        let _one = req.body.on_disk().then(|| self.lends.lock().unwrap());
        Lent::send([&req.body], |no, fd| _ = send(&self.line, &Up::Lend(no), None, Some(fd)));
        self.say(&Up::Fetch { id, req: Box::new(req), flows, lasts });
    }
    /// Lets the browser know what nobody waits for any more.
    pub fn sweep(&self) {
        let gone: Vec<(u32, Wait)> = {
            let mut w = self.waits.lock().unwrap();
            let l: Vec<u32> = w.iter().filter(|w| w.1.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))).map(|w| *w.0).collect();
            l.into_iter().filter_map(|i| Some((i, w.remove(&i)?))).collect()
        };
        for (id, w) in gone {
            self.say(&Up::Cancel(id));
            (w.done)(Err("aborted".into()));
        }
    }
    fn answer(&self, id: u32, res: Result<Response, String>, body: Vec<u8>) {
        let Some(w) = self.waits.lock().unwrap().remove(&id) else { return };
        let body = if w.body.is_empty() { body } else { w.body };
        let large = body.len() > 32 << 10;
        let done = w.done;
        let go = move || done(res.map(|r| Response { body: Arc::new(body), ..r }));
        // What comes in the meantime should not have to wait for a large script to be looked through.
        if large { crate::pool::run(go) } else { crate::util::calm(go) }
    }
    fn head(&self, id: u32, r: Response) {
        let p = self.waits.lock().unwrap().get(&id).and_then(|w| w.pieces.clone());
        if p.is_some_and(|p| !p.offer(r)) {
            // It wants the whole.
            self.waits.lock().unwrap().get_mut(&id).iter_mut().for_each(|w| w.pieces = None);
        }
    }
    fn body(&self, id: u32, b: Vec<u8>) {
        let mut l = self.waits.lock().unwrap();
        let Some(w) = l.get_mut(&id) else { return };
        match w.pieces.clone() {
            Some(p) => {
                drop(l);
                p.feed(b);
            }
            None if w.body.is_empty() => w.body = b,
            None => w.body.extend(b),
        }
    }
    fn sent(&self, id: u32, n: u64) {
        let g = self.waits.lock().unwrap().get(&id).and_then(|w| w.gone.clone());
        g.iter().for_each(|g| g.tell(n));
    }
    pub fn warm(&self, url: Url, page: &Url) {
        self.say(&Up::Warm { url, page: page.clone() });
    }
    /// What extensions put into a document.
    pub fn puts(&self, u: &Url, framed: bool, blank: bool) -> Vec<Put> {
        let b = self.ask(|ask| Up::Puts { ask, url: u.clone(), framed, blank }).0;
        Wire::get(&mut &b[..]).unwrap_or_default()
    }
    pub fn trouble(&self, origin: &str) -> Vec<String> {
        self.text(|ask| Up::Trouble { ask, origin: origin.into() }).lines().map(String::from).collect()
    }

    /// 0 if the user has to be asked whether an origin may show notices, 1 if it may.
    pub fn may(&self, origin: &str) -> u32 {
        self.ask(|ask| Up::May { ask, origin: origin.into() }).0.first().map_or(2, |n| *n as u32)
    }

    pub fn cookies(&self, u: &Url, reach: Reach, part: &str) -> String {
        // SAFETY: a page of memory of the browser, which only ever counts this up.
        let now = self.clock.get().map_or(0, |c| unsafe { &*c.place::<AtomicU64>() }.load(Ordering::Acquire));
        let key = format!("{} {part}", Url { query: None, fragment: None, ..u.clone() }.to_string());
        if let Some((n, at, t)) = self.cookies.lock().unwrap().get(&key) {
            // Some may have run out.
            if *n == now && now > 0 && at.elapsed() < Duration::from_secs(1) {
                return t.clone();
            }
        }
        let t = self.text(|ask| Up::Cookies { ask, url: u.clone(), reach, part: part.into() });
        let mut l = self.cookies.lock().unwrap();
        if l.len() > 16 {
            l.clear();
        }
        l.insert(key, (now, Instant::now(), t.clone()));
        t
    }
    pub fn set_cookie(&self, u: &Url, text: &str, reach: Reach, part: &str) {
        self.say(&Up::Cookie { url: u.clone(), text: text.into(), reach, part: part.into() });
        self.cookies.lock().unwrap().clear();
    }

    pub fn socket(&'static self, url: Url, page: Option<Url>, protocols: Vec<String>, out: impl Fn(Ev) + Send + 'static) -> Socket {
        let id = self.number();
        self.sockets.lock().unwrap().insert(id, Box::new(out));
        self.say(&Up::Socket { id, url, page, protocols });
        Socket { id, seen: AtomicUsize::new(0), me: self }
    }

    /// A connection to another page.
    pub fn way(&'static self, told: Box<crate::rtc::ways::Told>) -> Way {
        let id = self.number();
        self.ways.lock().unwrap().insert(id, told);
        self.say(&Up::Way(id));
        Way { id, me: self }
    }

    /// Something about service workers.
    pub fn serve(&self, m: crate::serve::talk::Say, data: Option<Arc<Vec<u8>>>) {
        send(&self.line, &Up::Serve(m), data, None);
    }

    // ---------------------------------------------------------------- stores

    pub fn databases(&'static self, origin: String, hear: Box<dyn Fn(Vec<u8>) + Send>) -> Databases {
        let id = self.number();
        self.bases.lock().unwrap().insert(id, hear);
        self.say(&Up::Bases { id, origin });
        Databases { id, me: self }
    }

    /// The files that the pages of an origin make for themselves.
    pub fn own_files(&'static self, origin: String) -> OwnFiles {
        let id = self.number();
        self.say(&Up::Own { id, origin });
        OwnFiles { id, me: self }
    }

    pub fn code(&self, key: &str) -> Option<Arc<Code>> {
        let b = self.ask(|ask| Up::Code { ask, key: key.into() }).0;
        (!b.is_empty()).then(|| Arc::new(Code::New(b)))
    }
    pub fn keep_code(&self, key: &str, c: &Arc<Code>) {
        send(&self.line, &Up::Keep(key.into()), Some(Arc::new(c.to_vec())), None);
    }
    /// Gets what an origin has stored. It is in `storage` when this returns.
    pub fn storage(&self, origin: &str) {
        self.ask(|ask| Up::Storage { ask, origin: origin.into() });
    }
    pub fn store(&self, origin: &str, key: Option<&str>, value: Option<&str>) {
        self.say(&Up::Store { origin: origin.into(), key: key.map(Into::into), value: value.map(Into::into) });
    }
    pub fn cast(&self, origin: &str, name: &str, data: Arc<Vec<u8>>) {
        send(&self.line, &Up::Cast { origin: origin.into(), name: name.into() }, Some(data), None);
    }
    pub fn file(&self, path: &str) -> std::io::Result<File> {
        match self.ask(|ask| Up::File { ask, path: path.into() }) {
            (_, Some(f)) => Ok(f.into()),
            (e, None) => Err(std::io::Error::other(String::from_utf8(e).unwrap_or_default())),
        }
    }
    #[cfg(windows)]
    pub fn draws(&self) -> bool {
        self.ask(Up::Draws).0 == [1]
    }
    #[cfg(windows)]
    pub fn font(&self, no: usize) -> Option<File> {
        self.ask(|ask| Up::Font { ask, no: no as u32 }).1.map(Into::into)
    }
    /// The content blocker has stopped something here.
    pub fn blocked(&self) {
        self.say(&Up::Blocked);
    }

    // ---------------------------------------------------------------- sound

    pub fn voice(&'static self, hz: u32) -> Option<Voice> {
        let id = self.number();
        let map = Map::open(self.ask(|ask| Up::Voice { ask, id, hz }).1?, false).ok()?;
        Voice::new(id, hz, map)
    }
    pub fn sound(&self, id: u32, what: Sound) {
        self.say(&Up::Sound { id, what });
    }
    pub fn add_sound(&self, id: u32, pairs: Vec<u8>) {
        send(&self.line, &Up::Sound { id, what: Sound::Add }, Some(Arc::new(pairs)), None);
    }
    pub fn pause_sound(&self, id: u32) -> Option<u64> {
        u64::get(&mut &self.ask(|ask| Up::Sound { id, what: Sound::Pause { ask } }).0[..])
    }

    // ---------------------------------------------------------------- what the page says

    fn out(&self, o: Out) {
        match o {
            Out::Frame(f) => self.frame(f),
            Out::Download { name, body: Some(b), .. } => {
                let mut m = Line::message();
                Up::Save(name).put(&mut m);
                self.line.send_long(m, Some(b), None, false);
            }
            // Between a page and its frames, or of the browser's own page.
            Out::Leave { .. } | Out::Rolled { .. } | Out::Tabbed(_) | Out::DragWindow | Out::Invoke { .. } | Out::Beyond(_) | Out::Login(_) | Out::Load(_) => {}
            o => self.say(&Up::Out(o)),
        }
    }
    fn frame(&self, f: Frame) {
        let Frame { size, full, moved, parts, hole: _, over: _, dim: _, film } = f;
        let mut pixels = vec![];
        let mut l = Vec::with_capacity(parts.len());
        for p in parts {
            let at = |no| super::Part { at: (p.x, p.y), size: (p.bm.w, p.bm.h), no };
            match p.bm.px.piece() {
                Some(m) => {
                    if let Some(fd) = m.fd() {
                        send(&self.line, &Up::Memory(m.no), None, Some(fd));
                    }
                    l.push(at(m.no));
                    self.flying.lock().unwrap().entry(m.no).or_insert((0, p.bm.clone())).0 += 1;
                }
                None => {
                    l.push(at(0));
                    // SAFETY: pixels are plain numbers.
                    pixels.extend_from_slice(unsafe { std::slice::from_raw_parts(p.bm.px.as_ptr().cast::<u8>(), p.bm.px.len() * 4) });
                }
            }
        }
        send(&self.line, &Up::Frame { size, full, moved, parts: l, film }, (!pixels.is_empty()).then(|| Arc::new(pixels)), None);
    }
    fn landed(&self, no: u32) {
        let mut l = self.flying.lock().unwrap();
        let last = l.get_mut(&no).is_some_and(|f| {
            f.0 -= 1;
            f.0 == 0
        });
        let gone = if last { l.remove(&no) } else { None };
        drop(l);
        // Its end is told to the browser.
        drop(gone);
    }
}

/// The page's end of a connection that the browser has.
pub struct Socket {
    id: u32,
    seen: AtomicUsize,
    me: &'static Me,
}
impl Socket {
    pub fn send(&self, text: bool, data: Vec<u8>) {
        send(&self.me.line, &Up::Say { id: self.id, text }, Some(Arc::new(data)), None);
    }
    pub fn close(&self, code: Option<u16>, reason: String) {
        self.me.say(&Up::Hang { id: self.id, code, reason });
    }
    pub fn unsent(&self) -> usize {
        usize::get(&mut &self.me.ask(|ask| Up::Unsent { ask, id: self.id }).0[..]).unwrap_or(0)
    }
    pub fn seen(&self, n: usize) {
        // The browser only has to know this so that not too much piles up.
        if self.seen.fetch_add(n, Ordering::Relaxed) + n > 1 << 18 {
            self.me.say(&Up::Seen { id: self.id, n: self.seen.swap(0, Ordering::Relaxed) });
        }
    }
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.me.sockets.lock().unwrap().remove(&self.id);
        self.me.say(&Up::Drop(self.id));
    }
}

/// The tab's end of a connection to another page.
pub struct Way {
    id: u32,
    me: &'static Me,
}
impl Way {
    pub fn tell(&self, what: crate::rtc::ways::Do) {
        self.me.say(&Up::WayDo { id: self.id, what });
    }
    pub fn send(&self, b: Vec<u8>) {
        send(&self.me.line, &Up::WayData(self.id), Some(Arc::new(b)), None);
    }
}
impl Drop for Way {
    fn drop(&mut self) {
        self.me.ways.lock().unwrap().remove(&self.id);
        self.me.say(&Up::WayEnd(self.id));
    }
}

/// A page's end of its databases (`page/idb.rs`).
pub struct Databases {
    id: u32,
    me: &'static Me,
}
impl Databases {
    pub fn send(&self, b: Vec<u8>) {
        send(&self.me.line, &Up::BasesDo(self.id), Some(Arc::new(b)), None);
    }
}
impl Drop for Databases {
    fn drop(&mut self) {
        self.me.bases.lock().unwrap().remove(&self.id);
        self.me.say(&Up::BasesEnd(self.id));
    }
}

/// A page's end of the files that it makes for itself (`page/opfs.rs`).
pub struct OwnFiles {
    id: u32,
    me: &'static Me,
}
impl OwnFiles {
    pub fn ask(&self, b: Vec<u8>, back: crate::opfs::Back) {
        let ask = self.me.number();
        self.me.asks.lock().unwrap().insert(ask, Box::new(move |(b, f): Reply| back(b, f.map(Into::into))));
        send(&self.me.line, &Up::OwnDo { ask, id: self.id }, Some(Arc::new(b)), None);
    }
}
impl Drop for OwnFiles {
    fn drop(&mut self) {
        self.me.say(&Up::OwnEnd(self.id));
    }
}

// ---------------------------------------------------------------- the process

/// Does in advance what every tab would do for itself: all of them are copies of this process.
#[cfg(not(windows))]
pub fn prepare(dir: &std::path::Path) {
    let _ = crate::gfx::font::LIST.set(dir.join("fonts.tsv"));
    let _ = crate::page::compile::OWN.set(dir.join("code"));
    crate::gfx::font::system_fonts();
    crate::page::js::prepare();
    crate::page::trim_heap();
}

/// Takes what the browser has done for all tabs.
#[cfg(windows)]
fn unpack(b: &'static [u8], zone: String) -> Option<()> {
    let mut i = b;
    let k = super::Kit::get(&mut i)?;
    crate::net::cache::built(k.build);
    crate::gfx::font::listed(k.fonts);
    let mut at = b.len() - i.len();
    for (name, n) in k.code {
        at = super::room(at);
        crate::page::compile::made(name, b.get(at..at + n)?);
        at += n;
    }
    crate::page::storage::settled(zone);
    crate::page::js::prepare();
    Some(())
}

fn settle(s: Settings) {
    adblock::set(s.blocks, s.hides, s.spared);
    crate::page::media::AVOID_AV1.store(s.avoid_av1, Ordering::Relaxed);
    crate::page::ext::ON.store(s.exts, Ordering::Relaxed);
}

/// Forgets the variables that a page does not need: people keep passwords and keys in there.
///
/// # Safety
/// There must not be another thread.
#[cfg(target_os = "linux")]
unsafe fn forget_variables() {
    extern "C" {
        static mut environ: *mut *mut c_char;
    }
    const NEEDED: [&str; 9] = ["HOME", "LANG", "LC_ALL", "TZ", "XDG_DATA_HOME", "LD_LIBRARY_PATH", "GRAVITON_LOG", "GRAVITON_LINK", "RUST_BACKTRACE"];
    let (mut from, mut to) = (environ, environ);
    while !from.is_null() && !(*from).is_null() {
        let b = CStr::from_ptr(*from).to_bytes();
        if NEEDED.iter().any(|n| b.strip_prefix(n.as_bytes()).is_some_and(|r| r.first() == Some(&b'='))) {
            *to = *from;
            to = to.add(1);
        } else {
            let n = b.len();
            std::ptr::write_bytes(*from, 0, n);
        }
        from = from.add(1);
    }
    if !to.is_null() {
        *to = std::ptr::null_mut();
    }
}

/// What the process of a tab does, from the beginning to the end.
pub fn run(line: End) -> ! {
    // SAFETY: there is only this thread so far.
    #[cfg(target_os = "linux")]
    unsafe {
        forget_variables()
    }
    #[cfg(target_os = "linux")]
    crate::page::statm();
    #[cfg(target_os = "linux")]
    crate::util::many_files();
    crate::lock::tab();
    let line = Line::new(line, true);
    say(&line, &Up::Hello(std::process::id()));
    shared::share(&line);
    let me = Me { line: line.clone(), next: AtomicU32::new(1), waits: Default::default(), lends: Default::default(), asks: Default::default(), sockets: Default::default(), ways: Default::default(), bases: Default::default(), clock: OnceLock::new(), cookies: Default::default(), flying: Default::default() };
    let _ = ME.set(me);
    listen(ME.get().unwrap(), line.reader());
    // Ends the process at once, without running cleanups of threads that are gone.
    exit_now()
}

/// Reads the line until it ends.
fn listen(me: &'static Me, mut r: Reader) {
    READS.set(true);
    let mut tab: Option<Handle> = None;
    let sessions = Sessions::default();
    let lent = Lent::default();
    while let Some((b, tail, fd)) = r.next() {
        let Some(m) = Down::get(&mut &b[..]) else { return };
        match m {
            Down::Start(s) => {
                if let Some(h) = s.home {
                    *crate::page::NEW_TAB.lock().unwrap() = h;
                }
                let cfg = Config { w: s.size.0, h: s.size.1, scale: s.size.2, look: s.look, visible: s.visible, screen: s.screen, outer: s.outer, privileged: false, headless: s.headless, within: None, around: s.around, sessions: sessions.clone() };
                let end = || {
                    me.line.flush(1000);
                    exit_now()
                };
                tab = Some(tab::spawn_until(cfg, Arc::new(|o| me.out(o)), end));
            }
            Down::Settings(s) => settle(s),
            Down::Rules(stamp) => {
                #[cfg(windows)]
                let of = |f| Map::open(f, false).ok().map(Map::bytes);
                #[cfg(not(windows))]
                let of = |f: OwnedFd| Bytes::of(&f.into());
                fd.and_then(of).and_then(|b| adblock::Engine::open(b, stamp)).map(adblock::install);
            }
            Down::Clock => {
                fd.and_then(|f| Map::open(f, false).ok()).map(|m| me.clock.set(m));
            }
            Down::Cmd(mut c) => {
                files_of(&mut c, |b| *b = lent.fill(b).unwrap_or_default());
                match &tab {
                    Some(t) => t.send(c),
                    // A service worker has no tab, only what it has wished for.
                    None => drop(crate::page::wish::hear(&c)),
                }
            }
            #[cfg(windows)]
            Down::Kit(zone) => {
                fd.and_then(|f| Map::open(f, false).ok()).and_then(|m| unpack(m.keep(), zone));
            }
            #[cfg(not(windows))]
            Down::Kit(_) => {}
            Down::Lend(no) => lent.put(no, fd, None),
            Down::Sent { id, n } => me.sent(id, n),
            Down::Sessions(l) => sessions.lock().unwrap().extend(l),
            Down::End if tab.is_none() => return,
            Down::End => tab = None,
            Down::Serve(m) => crate::page::serve::told(m, (!tail.is_empty()).then(|| Arc::new(tail))),
            Down::Answer { id, res } => me.answer(id, res, tail),
            Down::Head { id, res } => me.head(id, res),
            Down::Body(id) => me.body(id, tail),
            Down::Reply(ask) => {
                let f = me.asks.lock().unwrap().remove(&ask);
                if let Some(f) = f {
                    f((tail, fd));
                }
            }
            Down::Storage { ask, origin, map } => {
                // Before anything that has changed since then.
                storage::fill(&origin, map);
                let f = me.asks.lock().unwrap().remove(&ask);
                if let Some(f) = f {
                    f(Default::default());
                }
            }
            Down::Stored { origin, key, value, mine } => storage::changed(&origin, key, value, mine),
            Down::Cast { origin, name } => {
                let data = Arc::new(tail);
                ports::tell(&ports::channel_of(&origin, &name), None, |gen| Msg::Cast { gen, name: name.clone(), data: data.clone(), by: None });
            }
            Down::Way { id, what } => _ = me.ways.lock().unwrap().get(&id).inspect(|f| f(what, tail)),
            Down::Bases(id) => drop(me.bases.lock().unwrap().get(&id).map(|f| f(tail))),
            Down::Done(no) => me.landed(no),
            Down::Socket { id, ev } => {
                let mut l = me.sockets.lock().unwrap();
                let last = matches!(ev, Ev::Closed { .. });
                l.get(&id).inspect(|f| f(ev));
                if last {
                    l.remove(&id);
                }
            }
        }
    }
}
