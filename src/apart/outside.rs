//! The browser's end of the line to the process of a tab. It does what the page there asks for as far
//! as that is the business of the page's site, and believes nothing of what the process says about itself:
//! a page may have taken it over.
#[cfg(windows)]
use super::cage;
use super::line::Line;
use super::shared::{Map, Piece};
use super::wire::Wire;
use super::{Beyond, Down, Lent, Part, Settings, Sound, Start, Up, ELSEWHERE, SAVED};
use crate::ext::store;
use crate::gfx::px::Px;
use crate::gfx::{Bitmap, IRect};
use crate::idb;
use crate::given::{self, Gone};
use crate::media::sound;
use crate::net::cache::Code;
use crate::net::login::Asker;
use crate::net::pieces::{Piece as Bit, Pieces, Sink as _, Took};
use crate::net::url::Url;
use crate::net::ws::{Ev, Ws};
use crate::net::{kept_apart, net, Away, Kind, Request, Response};
use crate::page::ask::short;
use crate::page::ext::{Do as Say, Kind as Script};
use crate::page::host::Nav;
use crate::page::rest::Rest;
use crate::page::windows::{At, Do};
use crate::page::{storage, Cmd, Frame, Out, Sink};
use crate::shell::downloads::{Load, Saver, Source};
use crate::shell::{adblock, helper};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Result;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

/// Stands for the site of a process that has none yet. No address has it.
const NONE: &str = "?";
/// So much of what a tab says is given to the window at once, where a picture counts as 16, and so much
/// of the rest is kept here, in pieces of 64 KB.
const MANY: usize = 256;
const LOTS: usize = 4096;
/// So many requests of a tab can be under way, and so many WebSockets.
const MOST_JOBS: usize = if cfg!(test) { 300 } else { 10_000 };
const MOST_SOCKETS: usize = 256;
/// Pages, frames and workers that use databases.
const BASES: usize = 200;
/// What a window may be called, and what a message may name as its receiver.
const LONG_NAME: usize = 1000;

/// A tab in a process of its own. Dropping this ends it.
pub struct Peer(Arc<Kid>);

/// What there is of an extension in a process of web pages.
#[derive(Clone, Copy, Default)]
struct In {
    scripts: bool,
    /// Those of the user, which may do less.
    user: bool,
    /// A page there may send messages to it.
    outer: bool,
}
struct Kid {
    /// The number that the window has for it.
    who: u32,
    line: Arc<Line>,
    out: Sink,
    /// What the window is to hear next, and how much each of those is that it has been given and not heard yet.
    talk: Mutex<(VecDeque<(usize, Out)>, VecDeque<usize>)>,
    heard: Condvar,
    pid: AtomicU32,
    #[cfg(windows)]
    own: Mutex<Option<cage::Child>>,
    /// The site whose pages it shows, once there has been one.
    bound: OnceLock<Arc<str>>,
    /// The browser does not want it any more.
    over: AtomicBool,
    jobs: Mutex<HashMap<u32, Job>>,
    /// Files that it wants to send, and as many as there are of those here.
    lent: Lent,
    files: Arc<()>,
    /// Every request and every WebSocket has one of these as long as anything is left of it.
    turns: [Arc<()>; 2],
    maps: Mutex<HashMap<u32, Arc<Map>>>,
    sockets: Mutex<HashMap<u32, Arc<Ws>>>,
    /// The databases that its pages use, and bytes that are waiting for them.
    bases: Mutex<HashMap<u32, idb::Client>>,
    queued: Arc<AtomicU64>,
    voices: Mutex<HashMap<u32, sound::Here>>,
    /// The largest size that its pictures can have by now.
    most: Mutex<(i32, i32)>,
    /// What it will hear about other windows as soon as it is known whether those are of its site.
    kin: Mutex<Vec<Cmd>>,
    /// Whose stored data it has a copy of.
    origins: Mutex<HashSet<String>>,
    /// What the tab has in `sessionStorage`, of all sites. `None` while that is still to come.
    sessions: Mutex<Option<Sessions>>,
    told: Condvar,
    /// The extensions that have something in its pages, and whether that is more than a page of theirs in a frame.
    exts: Mutex<HashMap<String, In>>,
}
type Sessions = HashMap<String, storage::Map>;
/// A request that is under way: how to stop it, and whether it goes on when the page has gone.
struct Job {
    stop: Arc<AtomicBool>,
    lasts: bool,
}

/// All that there are, and what new ones have to know.
#[derive(Default)]
struct All {
    kids: Vec<Weak<Kid>>,
    settings: Settings,
    rules: Option<(OwnedFd, u64)>,
}
static ALL: Mutex<All> = Mutex::new(All { kids: vec![], settings: Settings { blocks: false, hides: false, spared: vec![], avoid_av1: false, exts: false }, rules: None });
/// Whoever changes stored data and tells others about it does that alone, so that everybody hears
/// of it in the same order.
static ORDER: Mutex<()> = Mutex::new(());

fn kids() -> Vec<Arc<Kid>> {
    let mut l = ALL.lock().unwrap();
    l.kids.retain(|k| k.strong_count() > 0);
    l.kids.iter().filter_map(Weak::upgrade).collect()
}

/// Settings that concern pages have changed.
pub fn settings(s: Settings) {
    let l = kids();
    let mut a = ALL.lock().unwrap();
    if a.settings != s {
        a.settings = s.clone();
        l.iter().for_each(|k| k.say(&Down::Settings(s.clone())));
    }
}
/// Whether there are extensions, so that pages have to ask for what those put into them.
pub fn exts(on: bool) {
    let s = ALL.lock().unwrap().settings.clone();
    settings(Settings { exts: on, ..s });
}
/// There are new filter rules, in this file.
pub fn rules(f: File, stamp: u64) {
    // It could not be replaced there as long as a tab has it, so they all get the same copy.
    #[cfg(windows)]
    let f = match crate::util::Bytes::of(&f).map(|b| Map::of(&b)) {
        Some(Ok(m)) => m,
        _ => return,
    };
    #[cfg(not(windows))]
    let f = OwnedFd::from(f);
    for k in kids() {
        k.send(&Down::Rules(stamp), None, f.try_clone().ok(), false);
    }
    ALL.lock().unwrap().rules = Some((f, stamp));
}
/// Whether tabs can have processes of their own here.
#[cfg(windows)]
pub fn works() -> bool {
    // What all of them need is made on another thread, so that the first one does not have to wait for all of it.
    let _ = std::thread::Builder::new().name("kit".into()).spawn(kit);
    crate::util::timed("the first process", cage::works)
}
#[cfg(windows)]
fn kit() -> Option<&'static OwnedFd> {
    static KIT: OnceLock<Option<OwnedFd>> = OnceLock::new();
    let make = || {
        let l = crate::page::js::code();
        let k = super::Kit { build: crate::net::cache::build().into(), fonts: crate::gfx::font::list(), code: l.iter().map(|c| (c.0.into(), c.1.len())).collect() };
        let mut b = vec![];
        k.put(&mut b);
        for (_, c) in l {
            b.resize(super::room(b.len()), 0);
            b.extend_from_slice(c);
        }
        Map::of(&b).ok()
    };
    KIT.get_or_init(|| crate::util::timed("what all tabs need", make)).as_ref()
}
/// The user has cleared what pages have stored.
pub fn cleared() {
    let _one = ORDER.lock().unwrap();
    storage::clear();
    idb::clear();
    for k in kids() {
        for origin in k.origins.lock().unwrap().iter() {
            k.say(&Down::Stored { origin: origin.clone(), key: None, value: None, mine: false });
        }
    }
}

/// The databases of an origin, as `Kid::stores` has it. What is part of a site counts for that site.
pub fn databases(origin: &str, queued: Arc<AtomicU64>, hear: Box<dyn Fn(Vec<u8>) + Send>) -> idb::Client {
    let part = origin.split_once('^').map(|(_, p)| p.to_string());
    let group = part.or_else(|| Url::parse(origin).map(|u| site(&u))).unwrap_or_else(|| origin.into());
    idb::connect(&group, origin, queued, hear)
}

/// Goes up whenever a cookie changes. Tabs see it.
fn clock() -> Option<&'static (Map, OwnedFd)> {
    static CLOCK: OnceLock<Option<(Map, OwnedFd)>> = OnceLock::new();
    CLOCK.get_or_init(|| {
        let c = Map::for_others(4096).ok()?;
        // SAFETY: there is room for it, and it is zero.
        unsafe { &*c.0.place::<AtomicU64>() }.store(1, Ordering::Release);
        Some(c)
    }).as_ref()
}
pub fn cookies_changed() {
    if super::inside::me().is_none() {
        // SAFETY: see above.
        let _ = clock().map(|c| unsafe { &*c.0.place::<AtomicU64>() }.fetch_add(1, Ordering::AcqRel));
    }
}

/// How much memory the processes of all tabs have for themselves, in MB.
#[cfg(windows)]
pub fn memory_mb() -> f64 {
    let of = |k: &Arc<Kid>| k.own.lock().unwrap().as_ref().and_then(|c| crate::system::memory_of(&c.process));
    kids().iter().filter_map(of).sum::<usize>() as f64 / 1048576.
}
#[cfg(not(windows))]
pub fn memory_mb() -> f64 {
    kids().iter().map(|k| of_process(k.pid.load(Ordering::Relaxed))).sum()
}
#[cfg(not(windows))]
fn of_process(pid: u32) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    // Pictures are in the memory of the browser as well.
    s.lines().find_map(|l| l.strip_prefix("RssAnon:")?.trim().split(' ').next()?.parse::<f64>().ok()).unwrap_or(0.) / 1024.
}

/// The site that a process belongs to if it shows this page.
pub fn site(u: &Url) -> String {
    if u.is_http() || u.is_ext() { u.site() } else { format!("{}:", u.scheme) }
}

/// Starts a tab that shows nothing yet. One with a new-tab page is only for that.
/// Without `sessions` those will follow.
pub fn spawn(start: Start, sessions: Option<Sessions>, who: u32, out: Sink) -> Result<Peer> {
    #[cfg(target_os = "linux")]
    return adopt(helper::tab()?, start, sessions, who, out);
    #[cfg(windows)]
    {
        let (end, own) = cage::tab()?;
        let p = adopt(end, start, sessions, who, out)?;
        *p.0.own.lock().unwrap() = Some(own);
        Ok(p)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (start, sessions, who, out);
        Err(std::io::Error::other("process tabs are not used on macOS"))
    }
}
#[cfg(any(target_os = "linux", windows))]
fn adopt(end: super::line::End, start: Start, sessions: Option<Sessions>, who: u32, out: Sink) -> Result<Peer> {
    let line = Line::new(end, false);
    let k = Arc::new(Kid { who, line: line.clone(), out, talk: Default::default(), heard: Condvar::new(), pid: AtomicU32::new(0), #[cfg(windows)] own: Default::default(), bound: OnceLock::new(), over: AtomicBool::new(false), jobs: Default::default(), lent: Default::default(), files: Default::default(), turns: Default::default(), maps: Default::default(), sockets: Default::default(), bases: Default::default(), queued: Default::default(), voices: Default::default(), most: Default::default(), origins: Default::default(), sessions: Mutex::new(sessions), told: Condvar::new(), kin: Default::default(), exts: Default::default() });

    k.grow(start.size);
    if start.home.is_some() {
        let _ = k.bound.set("graviton:".into());
    }
    #[cfg(windows)]
    k.send(&Down::Kit(storage::local_zone()), None, kit().and_then(|m| m.try_clone().ok()), false);
    {
        let mut a = ALL.lock().unwrap();
        k.say(&Down::Settings(a.settings.clone()));
        if let Some((f, stamp)) = &a.rules {
            k.send(&Down::Rules(*stamp), None, f.try_clone().ok(), false);
        }
        a.kids.push(Arc::downgrade(&k));
    }
    if let Some(fd) = clock().and_then(|c| c.1.try_clone().ok()) {
        k.send(&Down::Clock, None, Some(fd), false);
    }
    k.say(&Down::Start(Box::new(start)));
    let me = k.clone();
    std::thread::Builder::new().name("tab-line".into()).stack_size(512 << 10).spawn(move || {
        let mut r = me.line.reader();
        // Files go to the disk as they arrive.
        while let Some((b, tail, fd)) = r.next_or(|b, n| me.saves(b, n)) {
            let n = 1 + ((b.len() + tail.len()) >> 16);
            let ok = Up::get(&mut &b[..]).is_some_and(|m| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.hear(m, tail, fd, n))).is_ok());
            if !ok {
                // Not one of ours any more.
                me.line.close();
                break;
            }
        }
        me.ended();
    })?;
    Ok(Peer(k))
}

impl Peer {
    pub fn send(&self, c: Cmd) {
        let Some(mut c) = self.0.fit(c) else { return };
        let secret = matches!(c, Cmd::Fill(_));
        let to = match &c {
            Cmd::Navigate(u) => u.as_str(),
            Cmd::Restore(r) => r.url(),
            Cmd::Open(o) => o.nav.url.as_str(),
            Cmd::Resize { w, h, scale } => {
                self.0.grow((*w, *h, *scale));
                ""
            }
            _ => "",
        };
        // Such a page is in its address. The process does not have to ask for anything to show it, and must
        // not be free to belong to any site afterwards.
        if Url::parse(to).is_some_and(|u| u.scheme == "data") {
            let _ = self.0.bound.set("data:".into());
        }
        // Neither must one that has got a text which another page has written.
        if matches!(&c, Cmd::Open(o) if o.text.is_some()) {
            let _ = self.0.bound.set("about:".into());
        }
        let mut l = vec![];
        super::files_of(&mut c, |b| l.push(b.clone()));
        Lent::send(&l, |no, fd| _ = self.0.send(&Down::Lend(no), None, Some(fd), false));
        self.0.send(&Down::Cmd(c), None, None, secret);
    }
    /// The window has heard something of what it said.
    pub fn heard(&self) {
        let mut l = self.0.talk.lock().unwrap();
        l.1.pop_front();
        self.0.pass(l);
    }
    /// The site that it belongs to by now.
    pub fn site(&self) -> Option<&str> {
        self.0.bound.get().map(|b| &**b)
    }
    pub fn sessions(&self, l: Sessions) {
        *self.0.sessions.lock().unwrap() = Some(l);
        self.0.told.notify_all();
    }
}
#[cfg(any(target_os = "linux", windows))]
impl Drop for Peer {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::Relaxed);
        let left = self.0.talk.lock().map(|mut l| std::mem::take(&mut l.0));
        self.0.heard.notify_all();
        drop(left);
        // It says goodbye to its page. If that takes too long, it is ended from outside.
        self.0.say(&Down::End);
        #[cfg(windows)]
        match self.0.own.lock().ok().and_then(|mut o| o.take()) {
            Some(c) => c.end(),
            None => self.0.line.close(),
        }
        #[cfg(target_os = "linux")]
        match self.0.pid.load(Ordering::Relaxed) {
            0 => self.0.line.close(),
            pid => helper::end_tab(pid),
        }
    }
}

// ---------------------------------------------------------------- what may be asked for

/// The address as it is after reading it again: nothing can be hidden in its parts.
fn clean(u: &Url) -> Option<Url> {
    let c = Url::parse(&u.to_string())?;
    let ok = [&u.around.top, &u.around.page, &u.around.origin].into_iter().flatten().all(|t| plain(t));
    ok.then(|| Url { around: u.around.clone(), ..c })
}
/// The name of a site or an origin.
fn plain(t: &str) -> bool {
    t.len() < 512 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_:/[]".contains(&b))
}
fn token(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
/// What says where a request ends, or who it is for, is up to the browser.
const OURS: [&str; 15] = ["origin", "referer", "user-agent", "host", "content-length", "transfer-encoding", "connection", "upgrade", "te", "trailer", "keep-alive", "proxy-connection", "expect", "cookie", "proxy-authorization"];

impl Kid {
    /// Where the tail of a message goes if that is a file of the page.
    fn saves(&self, b: &[u8], n: usize) -> Option<Box<dyn FnMut(&[u8])>> {
        // Its number says enough about all the others.
        let Some(Up::Save(name)) = b.first().filter(|n| **n == 75).and_then(|_| Up::get(&mut &b[..])) else { return None };
        let l = Load::given(&name, n as u64);
        let mut s = l.sink();
        self.tell(Out::Load(l), 1);
        if n == 0 {
            s.body(&[], 0);
        }
        Some(Box::new(move |b| {
            s.body(b, b.len());
        }))
    }
    fn say(&self, m: &Down) {
        self.send(m, None, None, false);
    }
    fn send(&self, m: &Down, tail: Option<Arc<Vec<u8>>>, fd: Option<OwnedFd>, secret: bool) -> bool {
        let mut b = Line::message();
        m.put(&mut b);
        self.line.send(b, tail, fd, secret)
    }
    fn reply(&self, ask: u32, b: Vec<u8>, fd: Option<OwnedFd>) {
        self.send(&Down::Reply(ask), Some(Arc::new(b)), fd, false);
    }
    /// Tells the window something, as soon as it gets round to it. Everything else goes on in the meantime,
    /// above all sound; only if there are masses of it, the tab has to wait. `n`: how much it is, or 0 for
    /// what comes from another thread.
    fn tell(&self, o: Out, n: usize) {
        let l = self.talk.lock().unwrap();
        let mut l = self.heard.wait_while(l, |l| n > 0 && l.0.iter().map(|w| w.0).sum::<usize>() > LOTS && !self.over.load(Ordering::Relaxed)).unwrap();
        // Otherwise nobody listens any more.
        if !self.over.load(Ordering::Relaxed) {
            l.0.push_back((n, o));
            self.pass(l);
        }
    }
    fn pass(&self, mut l: MutexGuard<(VecDeque<(usize, Out)>, VecDeque<usize>)>) {
        while l.1.iter().sum::<usize>() < MANY {
            let Some((n, o)) = l.0.pop_front() else { break };
            l.1.push_back(if let Out::Frame(_) = o { n + 15 } else { n });
            (self.out)(o);
        }
        self.heard.notify_all();
    }
    fn grow(&self, (w, h, k): (f32, f32, f32)) {
        let mut m = self.most.lock().unwrap();
        *m = (m.0.max((w * k).ceil() as i32).max(1), m.1.max((h * k).ceil() as i32).max(1));
    }
    fn site(&self) -> Arc<str> {
        self.bound.get().cloned().unwrap_or_else(|| NONE.into())
    }
    /// The process gets a page from there. Only the first one says where it belongs.
    fn bind(&self, u: &Url) -> bool {
        let (site, mut first) = (site(u), false);
        let ok = **self.bound.get_or_init(|| (first = true, site.as_str().into()).1) == *site;
        if first {
            // Those come from the page before, which may be busy.
            let l = self.sessions.lock().unwrap();
            let mut l = self.told.wait_timeout_while(l, Duration::from_millis(300), |l| l.is_none()).unwrap().0;
            let mut own = l.take().unwrap_or_default();
            own.retain(|o, _| self.stores(o));
            if !own.is_empty() {
                self.say(&Down::Sessions(own));
            }
            for c in std::mem::take(&mut *self.kin.lock().unwrap()) {
                self.say(&Down::Cmd(self.fits(c)));
            }
        }
        ok
    }
    /// Whether an address is one of its site.
    fn own(&self, u: &str) -> bool {
        Url::parse(u).is_some_and(|u| *site(&u) == *self.site())
    }
    /// Whether it may see what is stored under this name, see `store` in `js.rs`.
    fn stores(&self, origin: &str) -> bool {
        let (o, part) = origin.split_once('^').unwrap_or((origin, ""));
        // The user's own files have no origin, and share what they store.
        if &*self.site() == "file:" {
            return origin == "null";
        }
        let canonical = Url::parse(o).is_some_and(|u| u.origin() == o);
        canonical && plain(o) && plain(part) && (part == &*self.site() || self.own(o))
    }
    /// The same, and it hears of changes from now on.
    fn shares(&self, origin: &str) -> bool {
        let mut l = self.origins.lock().unwrap();
        self.stores(origin) && (l.contains(origin) || l.len() < 1000 && l.insert(origin.into()))
    }

    /// Whether an extension lends something to its site.
    fn borrows(&self, ext: &str) -> bool {
        store::by_id(ext).is_some_and(|l| l.lends_to(&self.site()))
    }

    /// What this process may hear of windows in other tabs. Messages have to be for a page of its site, or for
    /// any; one that has no page yet gets none, as it could be of any site afterwards.
    fn fit(&self, c: Cmd) -> Option<Cmd> {
        match &c {
            Cmd::Inject(s) => {
                let mut l = self.exts.lock().unwrap();
                let has = l.entry(s.ext.clone()).or_default();
                *if s.user.is_some() { &mut has.user } else { &mut has.scripts } = true;
                Some(c)
            }
            Cmd::Said { to, .. } => (self.bound.get().is_some() && (to == "*" || self.own(to))).then_some(c),
            Cmd::Kin { .. } => {
                let mut l = self.kin.lock().unwrap();
                // What still waits there is older. Only one of each, however often the page there moves on.
                let old = l.iter_mut().find_map(|k| match (k, &c) {
                    (Cmd::Kin { no, at, .. }, Cmd::Kin { no: n, at: now, .. }) if no == n => Some((at, now)),
                    _ => None,
                });
                match old {
                    Some((at, now)) => *at = now.clone(),
                    None if self.bound.get().is_none() => l.push(c.clone()),
                    None => {}
                }
                Some(self.fits(c))
            }
            _ => Some(c),
        }
    }
    /// Only pages of the same site may know where a window is, and what was there before.
    fn fits(&self, mut c: Cmd) -> Cmd {
        if let Cmd::Kin { at, was, .. } = &mut c {
            if matches!(at, At::Here(u) if !self.own(u)) {
                *at = At::Foreign;
            }
            if let Some(w) = was.as_mut().filter(|w| !self.own(&w.origin)) {
                w.origin.clear();
            }
        }
        c
    }
    /// Who sends the user somewhere. It speaks only for itself, or does not say who it is.
    fn speaker(&self, u: Url) -> Url {
        let me = self.site();
        if *site(&u) == *me || u.scheme == "about" { u } else { Url::parse(&if me.contains("://") { format!("{me}/") } else { format!("https://{me}/") }).unwrap_or(u) }
    }
    /// The same for a page in another tab. Only on its own site it can be as if the user had typed the address.
    fn sender(&self, from: Option<Url>, to: &str) -> Option<Url> {
        let me = from.map(|u| self.speaker(u));
        if me.is_none() && !self.own(to) { Url::parse("about:blank") } else { me }
    }
    /// Another process gets the page of this request.
    fn away(&self, r: Request, n: usize) {
        let post = (r.method == "POST").then(|| (r.headers.iter().find(|h| h.0.eq_ignore_ascii_case("content-type")).map_or(String::new(), |h| h.1.clone()), r.body));
        let from = r.initiator.map(|i| self.speaker(i));
        let nav = Nav { url: r.url.to_string(), replace: r.replace, post, target: String::new() };
        self.tell(Out::Beyond(Box::new(Beyond { nav, from })), n);
    }

    fn fetch(self: &Arc<Self>, id: u32, mut req: Request, flows: bool, lasts: bool, n: usize) {
        let no = |e: &str| self.say(&Down::Answer { id, res: Err(e.into()) });
        let (Some(url), true) = (clean(&req.url), token(&req.method)) else { return no("bad address") };
        req.url = url;
        if let Some(i) = &req.initiator {
            let Some(i) = clean(i) else { return no("bad address") };
            req.initiator = Some(i);
        }
        req.headers.retain(|(k, _)| token(k) && !OURS.contains(&&*k.to_ascii_lowercase()) && !k.to_ascii_lowercase().starts_with("sec-"));
        let turn = self.turns[0].clone();
        if Arc::strong_count(&turn) > MOST_JOBS {
            return no("too many requests at once");
        }
        let page = req.kind == Kind::Document;
        // Only an extension itself gets all of its files. A page of it in a frame is in the process of the page around it.
        if req.url.is_ext() && *req.url.site() != *self.site() && self.bound.get().is_some() {
            // One that lends nothing has no pages in frames either.
            let known = self.exts.lock().unwrap().contains_key(&req.url.host) && self.borrows(&req.url.host);
            req.initiator = match req.initiator.take() {
                Some(i) if !page && (!i.is_ext() || i.host == req.url.host && known) => Some(i),
                Some(i) if i.is_http() => Some(self.speaker(i)),
                _ => Url::parse("about:blank"),
            };
        }
        // All others are pages that a site cannot send the user to.
        if page && !req.url.is_http() && !req.url.is_ext() && req.url.scheme != "graviton-cert" {
            return no(&format!("unsupported scheme {}", req.url.scheme));
        }
        if page && req.url.scheme != "graviton-cert" && self.bound.get().is_some_and(|b| **b != *site(&req.url)) {
            self.away(req, n);
            return no(ELSEWHERE);
        }
        (req.bound, req.who) = (Some(self.site()), self.who);
        if page && self.bound.get().is_some() {
            let me = self.clone();
            req.away = Some(Away(Arc::new(move |r| me.away(r, 0))));
        }
        let me = Arc::downgrade(self);
        req.asks = Some(Asker(Arc::new(move |l| if let Some(k) = me.upgrade().filter(|k| !k.over.load(Ordering::Relaxed)) { (k.out)(Out::Login(Box::new(l))) })));
        let stop = Arc::new(AtomicBool::new(false));
        req.cancel = Some(stop.clone());
        if req.body.len() > given::PIECE as u64 {
            let me = Arc::downgrade(self);
            req.gone = Some(Gone::new(req.body.len(), move |n| me.upgrade().iter().for_each(|k| k.say(&Down::Sent { id, n }))));
        }
        self.jobs.lock().unwrap().insert(id, Job { stop, lasts });
        let saved: Arc<Mutex<Option<Saver>>> = Arc::default();
        if flows {
            let (me, saved, any) = (self.clone(), saved.clone(), page || req.kind == Kind::Frame);
            let from = Source { url: req.url.to_string(), page: req.initiator.clone(), again: req.method == "GET" };
            req.pieces = Some(Pieces::new(move |b| match b {
                // A download does not need the tab, which may go somewhere else or be closed meanwhile.
                Bit::Head(r) if any && r.for_saving() && !me.over.load(Ordering::Relaxed) => {
                    let l = Load::new(from.clone(), "");
                    let s = l.sink();
                    *saved.lock().unwrap() = Some(s.clone());
                    me.jobs.lock().unwrap().remove(&id);
                    me.say(&Down::Answer { id, res: Err(SAVED.into()) });
                    (me.out)(Out::Load(l));
                    Took::File(Box::new(s))
                }
                Bit::Head(r) => ((!page || me.bind(&r.url)) && me.send(&Down::Head { id, res: r }, None, None, false)).into(),
                Bit::Body(b) => me.send(&Down::Body(id), Some(Arc::new(b)), None, false).into(),
            }));
        }
        let (me, replace) = (self.clone(), req.replace);
        net().fetch(req, move |res| {
            let _turn = turn;
            if let Some(s) = saved.lock().unwrap().take() {
                return s.end(res);
            }
            me.jobs.lock().unwrap().remove(&id);
            let res = match res {
                // It has got a page of another site in the meantime.
                Ok(r) if page && !me.bind(&r.url) => {
                    let nav = Nav { url: r.url.to_string(), replace, ..Default::default() };
                    me.tell(Out::Beyond(Box::new(Beyond { nav, from: None })), 0);
                    Err(ELSEWHERE.into())
                }
                r => r,
            };
            let body = res.as_ref().ok().map(|r| r.body.clone()).filter(|b| !b.is_empty());
            me.send(&Down::Answer { id, res: res.map(|r| Response { body: Default::default(), ..r }) }, body, None, false);
        });
    }

    /// `n`: how much it is, for `tell`.
    fn hear(self: &Arc<Self>, m: Up, tail: Vec<u8>, fd: Option<OwnedFd>, n: usize) {
        match m {
            Up::Hello(pid) => drop(self.pid.compare_exchange(0, pid, Ordering::Relaxed, Ordering::Relaxed)),
            Up::Out(o) => self.said(o, n),
            // See `saves`.
            Up::Save(_) => {}
            Up::Frame { size, full, moved, parts, film } => {
                let inside = moved.is_none_or(|(r, d)| 0 <= r.x0 && r.x0 <= r.x1 && r.x1 <= size.0 && 0 <= r.y0 && r.y0 <= r.y1 && r.y1 <= size.1 && d.0.unsigned_abs() <= 1 << 14 && d.1.unsigned_abs() <= 1 << 14);
                // Where nothing is in it, the page of another tab would stay on the screen as if it was this one.
                let full = full && crate::page::covers(IRect { x0: 0, y0: 0, x1: size.0, y1: size.1 }, parts.iter().map(|p| IRect { x0: p.at.0, y0: p.at.1, x1: p.at.0.saturating_add(p.size.0), y1: p.at.1.saturating_add(p.size.1) }));
                let f = self.frame(size, &parts, tail).filter(|_| inside).map(|parts| Frame { size, full, moved, parts, hole: None, over: vec![], dim: 0., film });
                f.into_iter().for_each(|f| self.tell(Out::Frame(f), n));
            }
            Up::Memory(no) => {
                if let Some(m) = fd.and_then(|f| Map::open(f, false).ok()) {
                    let mut l = self.maps.lock().unwrap();
                    if l.len() < 64 {
                        l.insert(no, Arc::new(m));
                    }
                }
            }
            Up::Forget(no) => drop(self.maps.lock().unwrap().remove(&no)),
            // What it sends are the files that it has, open for reading. It cannot name any.
            Up::Lend(no) => {
                let one = Some(self.files.clone()).filter(|f| Arc::strong_count(f) < 2 * given::MOST);
                self.lent.put(no, fd.filter(|_| one.is_some()), one);
            }
            Up::Fetch { id, mut req, flows, lasts } => {
                let body = self.lent.fill(&req.body);
                match body {
                    Some(b) => req.body = b,
                    None => return self.say(&Down::Answer { id, res: Err("a file is missing".into()) }),
                }
                self.fetch(id, *req, flows, lasts, n)
            }
            Up::Cancel(id) => {
                if let Some(j) = self.jobs.lock().unwrap().remove(&id) {
                    j.stop.store(true, Ordering::Relaxed);
                }
            }
            Up::Warm { url, page } => {
                if let (Some(u), Some(p)) = (clean(&url), clean(&page)) {
                    net().warm(u, &p);
                }
            }
            Up::Cookies { ask, url, reach, part } => {
                let t = clean(&url).filter(|_| plain(&part)).map(|u| net().cookies(&u, reach, &kept_apart(part, &u.site(), Some(&self.site()), None)));
                self.reply(ask, t.unwrap_or_default().into_bytes(), None);
            }
            Up::Cookie { url, text, reach, part } => {
                if let Some(u) = clean(&url).filter(|_| plain(&part)) {
                    net().set_cookie(&u, &text, reach, &kept_apart(part, &u.site(), Some(&self.site()), None));
                }
            }
            Up::Storage { ask, origin } => {
                let _one = ORDER.lock().unwrap();
                let map = if self.shares(&origin) { storage::local(&origin, Clone::clone) } else { Default::default() };
                self.say(&Down::Storage { ask, origin, map });
            }
            Up::Store { origin, key, value } => {
                let _one = ORDER.lock().unwrap();
                if self.shares(&origin) && storage::store_local(&origin, key.as_deref(), value.as_deref()) {
                    for k in kids().iter().filter(|k| !Arc::ptr_eq(k, self) && k.origins.lock().unwrap().contains(&origin)) {
                        k.say(&Down::Stored { origin: origin.clone(), key: key.clone(), value: value.clone(), mine: false });
                    }
                }
                // What it was is known there.
                self.say(&Down::Stored { origin, key, value: None, mine: true });
            }
            Up::Cast { origin, name } => {
                if self.stores(&origin) {
                    let data = Arc::new(tail);
                    for k in kids().iter().filter(|k| !Arc::ptr_eq(k, self) && k.origins.lock().unwrap().contains(&origin)) {
                        k.send(&Down::Cast { origin: origin.clone(), name: name.clone() }, Some(data.clone()), None, false);
                    }
                }
            }
            Up::Bases { id, origin } => {
                let mut l = self.bases.lock().unwrap();
                // It uses up room only where it is.
                let here = origin.split_once('^').is_none_or(|(_, part)| part == &*self.site());
                if here && self.stores(&origin) && l.len() < BASES {
                    let k = Arc::downgrade(self);
                    l.insert(id, databases(&origin, self.queued.clone(), Box::new(move |b| {
                        if let Some(k) = k.upgrade() {
                            k.send(&Down::Bases(id), Some(Arc::new(b)), None, false);
                        }
                    })));
                }
            }
            Up::BasesDo(id) => drop(self.bases.lock().unwrap().get(&id).map(|c| c.send(tail))),
            Up::BasesEnd(id) => drop(self.bases.lock().unwrap().remove(&id)),
            Up::Code { ask, key } => {
                let c = net().cache.code(&format!("{}^{key}", self.site()));
                self.reply(ask, c.map_or(vec![], |c| c.to_vec()), None);
            }
            Up::Keep(key) => net().cache.keep_code(&format!("{}^{key}", self.site()), &Arc::new(Code::New(tail))),
            Up::Trouble { ask, origin } => {
                let l = if self.own(&origin) { net().trouble(&origin) } else { vec![] };
                self.reply(ask, l.join("\n").into_bytes(), None);
            }
            Up::Puts { ask, url, framed, blank } => {
                // Frames of all sites are in the process of the page around them.
                let u = clean(&url).filter(|u| framed || *site(u) == *self.site());
                // Only those that lend something have pages in frames of others.
                let l = u.filter(|u| !u.is_ext() || *u.site() == *self.site() || self.borrows(&u.host)).map_or(vec![], |u| store::puts(&u, framed, blank));
                let mut known = self.exts.lock().unwrap();
                l.iter().for_each(|p| {
                    let k = known.entry(p.id.clone()).or_default();
                    k.scripts |= p.parts.iter().any(|x| x.user.is_none());
                    k.user |= p.parts.iter().any(|x| x.user.is_some());
                    k.outer |= p.outer;
                });
                drop(known);
                let mut b = vec![];
                l.put(&mut b);
                self.reply(ask, b, None);
            }
            Up::File { ask, path } => {
                let r = if Url::parse("file:///").is_some_and(|u| self.bind(&u)) { helper::open_for_tab(&path) } else { Err(std::io::Error::other("Web pages cannot open files.")) };
                match r {
                    Ok(f) => self.reply(ask, vec![], Some(f.into())),
                    Err(e) => self.reply(ask, e.to_string().into_bytes(), None),
                }
            }
            #[cfg(windows)]
            Up::Draws(ask) => self.reply(ask, vec![super::cage::draws() as u8], None),
            #[cfg(windows)]
            Up::Font { ask, no } => self.reply(ask, vec![], crate::gfx::font::nth(no as usize).map(Into::into)),
            // Elsewhere the lock leaves the folders with fonts open, and the driver runs all the same.
            #[cfg(not(windows))]
            Up::Font { ask, .. } | Up::Draws(ask) => self.reply(ask, vec![], None),
            Up::Socket { id, url, page, protocols } => self.socket(id, &url, page.as_ref(), protocols),
            Up::Say { id, text } => self.with(id, |w| w.send(text, tail)),
            Up::Seen { id, n } => self.with(id, |w| w.seen(n)),
            Up::Hang { id, code, reason } => self.with(id, |w| w.close(code, reason)),
            Up::Unsent { ask, id } => {
                let (mut n, mut b) = (0, vec![]);
                self.with(id, |w| n = w.unsent());
                n.put(&mut b);
                self.reply(ask, b, None);
            }
            Up::Drop(id) => drop(self.sockets.lock().unwrap().remove(&id)),
            Up::Voice { ask, id, hz } => {
                let mut l = self.voices.lock().unwrap();
                let v = Map::for_others(4096).ok().filter(|_| (8000..=192_000).contains(&hz) && l.len() < 32);
                let v = v.and_then(|(m, fd)| Some((sound::Here::for_tab(hz, m)?, fd)));
                self.reply(ask, vec![], v.map(|(v, fd)| (l.insert(id, v), fd).1));
            }
            Up::Sound { id, what: Sound::Drop } => drop(self.voices.lock().unwrap().remove(&id)),
            Up::Sound { id, what } => {
                if let Some(v) = self.voices.lock().unwrap().get(&id) {
                    self.sound(v, what, &tail);
                }
            }
            Up::Blocked => drop(adblock::BLOCKED.fetch_add(1, Ordering::Relaxed)),
        }
    }

    fn sound(&self, v: &sound::Here, what: Sound, tail: &[u8]) {
        match what {
            // A minute of it is more than any page has ready.
            Sound::Add if v.waits() < 60 => {
                let n = |b: &[u8]| b.try_into().map(f32::from_le_bytes).ok().filter(|v| v.is_finite()).unwrap_or(0.);
                v.add(tail.chunks_exact(8).map(|p| [n(&p[..4]), n(&p[4..])]));
            }
            Sound::Add => {}
            Sound::Seam => v.seam(),
            Sound::Play(volume) => v.play(if volume.is_finite() { volume.clamp(0., 1.) } else { 0. }),
            Sound::Pause { ask } => {
                let mut b = vec![];
                v.pause().put(&mut b);
                self.reply(ask, b, None);
            }
            Sound::End => v.end(),
            Sound::Cut => drop(v.cut()),
            Sound::Drop => {}
        }
    }

    fn with(&self, id: u32, f: impl FnOnce(&Ws)) {
        let w = self.sockets.lock().unwrap().get(&id).cloned();
        w.inspect(|w| f(w));
    }
    fn socket(self: &Arc<Self>, id: u32, url: &Url, page: Option<&Url>, protocols: Vec<String>) {
        let me = Arc::downgrade(self);
        let turn = self.turns[1].clone();
        let free = Arc::strong_count(&turn) <= MOST_SOCKETS;
        let say = move |ev| {
            let _turn = &turn;
            if let Some(k) = me.upgrade() {
                k.say(&Down::Socket { id, ev });
            }
        };
        let ok = page.map(clean).unwrap_or(None).zip(clean(url)).filter(|_| protocols.iter().all(|p| token(p)) && free && self.sockets.lock().unwrap().len() < 256);
        let r = ok.ok_or(std::io::ErrorKind::InvalidInput.into()).and_then(|(page, u)| Ws::open(net(), u, Some(page), protocols, (Some(self.site()), self.who), say.clone()));
        match r {
            Ok(w) => drop(self.sockets.lock().unwrap().insert(id, Arc::new(w))),
            Err(e) => say(Ev::Closed { code: 1006, reason: e.to_string(), clean: false }),
        }
    }

    /// The parts of a picture, if there is as much of them as it says.
    fn frame(self: &Arc<Self>, size: (i32, i32), parts: &[Part], tail: Vec<u8>) -> Option<Vec<crate::page::Part>> {
        let most = *self.most.lock().unwrap();
        let fits = |(w, h): (i32, i32), m: (i32, i32)| (1..=m.0).contains(&w) && (1..=m.1).contains(&h);
        if !fits(size, (most.0.min(1 << 14), most.1.min(1 << 14))) || parts.len() > 1000 {
            return None;
        }
        // Those of a real one hardly overlap.
        let mut left = 8 * size.0 as i64 * size.1 as i64;
        let mut rest = &tail[..];
        let mut l = Vec::with_capacity(parts.len().min(1024));
        for p in parts {
            let ((x, y), (w, h)) = (p.at, p.size);
            // Whatever happens, the tab gets its memory back.
            let map = self.maps.lock().unwrap().get(&p.no).cloned();
            let piece = map.map(|m| {
                let me = Arc::downgrade(self);
                Arc::new(Piece::new(m, p.no, None, move |p| me.upgrade().iter().for_each(|k| k.say(&Down::Done(p.no)))))
            });
            left -= w as i64 * h as i64;
            if !fits(p.size, size) || left < 0 || x < 0 || y < 0 || x.saturating_add(w) > size.0 || y.saturating_add(h) > size.1 {
                return None;
            }
            let n = (w * h) as usize;
            let px = match piece {
                // SAFETY: there is room for them. Only the tab could write there, and those are just
                // pixels, whatever it does.
                Some(m) if m.map.len >= n * 4 => unsafe { Px::shared(m, n) },
                None if p.no == 0 && rest.len() >= n * 4 => {
                    let (a, b) = rest.split_at(n * 4);
                    rest = b;
                    a.chunks_exact(4).map(|p| u32::from_ne_bytes(p.try_into().unwrap())).collect()
                }
                _ => return None,
            };
            l.push(crate::page::Part { x, y, bm: Arc::new(Bitmap { w, h, px, solid: false }) });
        }
        Some(l)
    }

    /// What the page says to the window. Whatever has to do with its address must be true.
    fn said(&self, o: Out, n: usize) {
        let o = match o {
            Out::Url(u) if !self.known(&u) => return,
            Out::Field { ref url, .. } | Out::Pick { ref url, .. } if !self.own(url) => return,
            Out::Favicon(s) if !s.is_empty() && !(s.len() < 1 << 20 && s.strip_prefix("data:image/png;base64,").is_some_and(|b| b.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)))) => return,
            Out::Slept(Some(mut r)) => {
                self.tidy(&mut r);
                Out::Slept((!r.hist.is_empty()).then_some(r))
            }
            Out::Download { url, name, .. } => Out::Download { url, name, body: None },
            Out::OpenTab { url, background, from } => Out::OpenTab { from: self.sender(from, &url), url, background },
            Out::OpenExternal(ref u) if !crate::page::tab::external_url_ok(u) => return,
            // Nor can it speak for another site.
            Out::Ask { ticket, kind, from, framed, text, default } => {
                let own = from.is_empty() || plain(&from) && self.own(&format!("http://{from}/"));
                Out::Ask { ticket, kind, from: if own { from } else { String::new() }, framed: framed || !own, text: short(&text, 10_001), default: short(&default, 100_001) }
            }
            // It can only speak for extensions that are in there.
            Out::Ext(mut w) => {
                let Some(has) = self.exts.lock().unwrap().get(&w.ext).copied() else { return };
                let at = format!("{}://{}", store::SCHEME, w.ext);
                if let (Say::Open { kind, url, .. }, true) = (&mut w.what, *at != *self.site()) {
                    // In web pages there is nothing of them but scripts, pages that they lend, and what the page itself says.
                    let there = match kind {
                        Script::Outer => has.outer,
                        Script::User => has.user,
                        _ => has.scripts || url.strip_prefix(&at).is_some_and(|r| r.starts_with('/')) && self.borrows(&w.ext),
                    };
                    if !there {
                        return;
                    }
                    // Scripts of the user and the page may do even less, so that can be believed.
                    if !matches!(kind, Script::User | Script::Outer) {
                        *kind = Script::Content;
                    }
                }
                Out::Ext(w)
            }
            Out::OpenWin { ref name, .. } if name.len() > LONG_NAME => return,
            Out::OpenWin { no, win, name, nav, from, policy } => Out::OpenWin { no, win, name, from: self.sender(from, &nav.url), nav, policy },
            Out::WinDo { no, what: Do::Go { nav, from } } => Out::WinDo { no, what: Do::Go { from: self.sender(from, &nav.url), nav } },
            // Nobody else speaks for a page. Frames of other sites cannot, see `windows::say`.
            Out::WinSay { ref origin, ref to, .. } if origin != "null" && !self.own(origin) || origin.len().max(to.len()) > LONG_NAME => return,
            Out::Here { url, coop, new } if !self.own(&url) && !url.starts_with("about:") => Out::Here { url: "about:error".into(), coop, new },
            Out::Title(mut t) => {
                t.truncate(t.char_indices().nth(1000).map_or(t.len(), |c| c.0));
                Out::Title(t)
            }
            o => o,
        };
        self.tell(o, n);
    }
    /// Whether it can be at this address: one of its site, one that it asks for, or none at all.
    fn known(&self, u: &str) -> bool {
        self.bound.get().is_none() || self.own(u.strip_prefix("blob:").unwrap_or(u)) || u.is_empty() || u.starts_with("about:") || u.starts_with("data:")
    }
    /// What it wants to find here when it comes back.
    fn tidy(&self, r: &mut Rest) {
        let at = r.at;
        let mut i = 0;
        r.hist.retain(|e| {
            let ok = self.known(&e.url);
            r.at -= (!ok && i <= at && r.at > 0) as usize;
            i += 1;
            ok
        });
        r.at = r.at.min(r.hist.len().saturating_sub(1));
        r.sessions.retain(|o, _| self.stores(o));
    }

    /// Its line has come to an end.
    fn ended(&self) {
        self.line.close();
        for (_, j) in self.jobs.lock().unwrap().drain() {
            if !j.lasts {
                j.stop.store(true, Ordering::Relaxed);
            }
        }
        // Sound fades out.
        let gone = (std::mem::take(&mut *self.sockets.lock().unwrap()), std::mem::take(&mut *self.voices.lock().unwrap()));
        drop(gone);
        self.bases.lock().unwrap().clear();
        self.maps.lock().unwrap().clear();
        if !self.over.load(Ordering::Relaxed) {
            self.tell(Out::Crashed("its process has ended".into()), 0);
        }
    }
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::super::line::Reader;
    use super::*;
    use crate::net::cookies::Reach;
    use std::sync::mpsc::{channel, Receiver};

    /// The end of the line that a page has taken over, and what the window hears of it.
    struct Bad(Arc<Line>, Reader, Peer, Receiver<Out>);
    impl Bad {
        fn new(site: Option<&str>) -> Bad {
            #[cfg(unix)]
            let [a, b] = <[_; 2]>::from(std::os::unix::net::UnixStream::pair().unwrap()).map(crate::apart::line::End::from);
            #[cfg(windows)]
            let [a, b] = super::super::pipe::tests::ends();
            let (tx, rx) = channel();
            let tx = Mutex::new(tx);
            let start = Start { size: (100., 100., 1.), look: Default::default(), visible: true, screen: (100., 100.), headless: true, around: (0, 0), home: None };
            let p = adopt(a, start, Some(HashMap::new()), 1, Arc::new(move |o| drop(tx.lock().unwrap().send(o)))).unwrap();
            site.map(|s| assert!(p.0.bind(&Url::parse(s).unwrap())));
            let l = Line::new(b, true);
            Bad(l.clone(), l.reader(), p, rx)
        }
        fn say(&self, m: Up) {
            let mut b = Line::message();
            m.put(&mut b);
            self.0.send(b, None, None, false);
        }
        /// The first message that `f` wants.
        fn hear<T>(&mut self, mut f: impl FnMut(Down, Vec<u8>) -> Option<T>) -> T {
            loop {
                let (b, tail, _) = self.1.next().unwrap();
                if let Some(t) = f(Down::get(&mut &b[..]).unwrap(), tail) {
                    return t;
                }
            }
        }
        fn text(&mut self, m: Up) -> String {
            self.say(m);
            self.hear(|d, tail| matches!(d, Down::Reply(1)).then(|| String::from_utf8(tail).unwrap()))
        }
        fn cookies(&mut self, url: &str, part: &str) -> String {
            self.text(Up::Cookies { ask: 1, url: Url::parse(url).unwrap(), reach: Reach::Same, part: part.into() })
        }
        fn stored(&mut self, origin: &str) -> storage::Map {
            self.say(Up::Storage { ask: 1, origin: origin.into() });
            self.hear(|d, _| if let Down::Storage { map, .. } = d { Some(map) } else { None })
        }
    }

    #[test]
    fn a_tab_gets_what_belongs_to_its_site() {
        let u = |s: &str| Url::parse(s).unwrap();
        net().set_cookie(&u("https://bank.example/"), "login=1; Secure", Reach::Same, "");
        net().set_cookie(&u("https://www.evil.example/"), "own=1; Secure", Reach::Same, "");
        storage::store_local("https://bank.example", Some("k"), Some("secret"));

        let mut b = Bad::new(Some("https://evil.example/"));
        assert_eq!(b.cookies("https://www.evil.example/x", ""), "own=1");
        for part in ["", "bank.example", "?", "evil.example"] {
            assert_eq!(b.cookies("https://bank.example/", part), "", "{part}");
        }
        // As part of its own pages it is somebody else.
        b.say(Up::Cookie { url: u("https://bank.example/"), text: "login=2; Secure".into(), reach: Reach::Same, part: String::new() });
        assert_eq!(b.cookies("https://bank.example/", ""), "login=2");
        assert_eq!(net().cookies(&u("https://bank.example/"), Reach::Same, ""), "login=1");
        // Nor can lines be added to the file with all cookies.
        b.say(Up::Cookie { url: u("https://evil.example/"), text: "a=b\n.bank.example\t0\t/".into(), reach: Reach::Same, part: String::new() });
        assert_eq!(b.cookies("https://evil.example/", ""), "");

        for o in ["https://bank.example", "https://bank.example^bank.example", "https:_/bank.example", "https://bank.example/^x", "null"] {
            b.say(Up::Store { origin: o.into(), key: None, value: None });
            assert!(b.stored(o).is_empty(), "{o}");
        }
        assert_eq!(storage::local("https://bank.example", |m| m.len()), 1);
        b.say(Up::Store { origin: "https://bank.example^evil.example".into(), key: Some("k".into()), value: Some("v".into()) });
        assert_eq!(b.stored("https://bank.example^evil.example").len(), 1);
        assert!(b.text(Up::File { ask: 1, path: "/etc/passwd".into() }).contains("cannot open files"));
        // Fonts have numbers, and there are only those from the list.
        for no in [1 << 20, u32::MAX] {
            assert_eq!(b.text(Up::Font { ask: 1, no }), "");
        }
        #[cfg(windows)]
        assert!(crate::gfx::font::nth(0).is_some() && crate::gfx::font::nth(1 << 20).is_none());

        // It cannot show another address, or ask for logins there.
        b.say(Up::Out(Out::Url("https://bank.example/".into())));
        b.say(Up::Out(Out::Field { ticket: 1, url: "https://bank.example/".into(), code: false, asked: true }));
        b.say(Up::Out(Out::Favicon("https://bank.example/icon.png".into())));
        let rest = Rest::new("https://bank.example/", "", (0., 0.), "");
        b.say(Up::Out(Out::Slept(Some(Box::new(rest)))));
        assert!(matches!(b.3.recv().unwrap(), Out::Slept(None)));

        // A page of another site is for another process, which hears who sent it.
        let mut r = Request::get(u("https://bank.example/pay"), Kind::Document, Some(u("https://bank.example/")));
        r.method = "POST".into();
        r.body = b"to=me".to_vec().into();
        b.say(Up::Fetch { id: 7, req: Box::new(r), flows: true, lasts: false });
        assert!(b.hear(|d, _| if let Down::Answer { id: 7, res } = d { Some(res) } else { None }).is_err_and(|e| e == ELSEWHERE));
        let Out::Beyond(away) = b.3.recv().unwrap() else { panic!() };
        assert_eq!((away.nav.url.as_str(), away.from.unwrap().site()), ("https://bank.example/pay", "evil.example".into()));
        assert_eq!(&away.nav.post.unwrap().1.whole().unwrap()[..], b"to=me");
    }

    /// Scripts of extensions are in the same process as the page. Whoever takes that over is one of those scripts, and
    /// no more.
    #[test]
    fn a_tab_is_no_extension() {
        use crate::ext::{folder, store::tests::alone, store::Agreed, store::Entry, store::Shelf};
        let _alone = alone();
        let shelf = Shelf(folder::tests::place("tab"));
        let (here, away, open) = ("d".repeat(32), "e".repeat(32), "f".repeat(32));
        let live = |id: &str, site: &str, more: &str| {
            let m = format!(r#"{{"manifest_version": 3, "name": "x", "version": "1", "content_scripts": [{{"matches": ["https://{site}/*"], "js": ["a.js"]}}] {more}}}"#);
            shelf.keep(id, &vec![("manifest.json".into(), m.into_bytes()), ("a.js".into(), b"1".to_vec()), ("in/b.js".into(), b"2".to_vec())]).unwrap();
            let e = Entry { id: id.into(), on: true, agreed: Some(Agreed::to(&shelf.manifest(id).unwrap().0)), ..Default::default() };
            Arc::new(shelf.start(&e, vec![]).unwrap())
        };
        store::set_live(vec![live(&here, "*.evil.example", ""), live(&away, "bank.example", ""), live(&open, "evil.example", r#", "web_accessible_resources": [{"resources": ["in/*"], "matches": ["https://evil.example/*"]}]"#)]);

        let mut b = Bad::new(Some("https://evil.example/"));
        let word = |ext: &str, kind| Up::Out(Out::Ext(crate::page::ext::Word { end: 1, ext: ext.into(), what: Say::Open { url: format!("chrome-extension://{ext}/_graviton_background.html"), frame: 0, kind } }));
        // It has not asked for the scripts of any yet.
        b.say(word(&here, Script::Worker));
        let puts = |b: &mut Bad, url: &str| -> Vec<String> {
            b.say(Up::Puts { ask: 1, url: Url::parse(url).unwrap(), framed: false, blank: false });
            let l: Vec<store::Put> = b.hear(|d, tail| matches!(d, Down::Reply(1)).then(|| Vec::get(&mut &tail[..]).unwrap()));
            l.into_iter().map(|p| p.id).collect()
        };
        assert!(puts(&mut b, "https://bank.example/").is_empty());
        assert_eq!(puts(&mut b, "https://evil.example/"), [here.clone(), open.clone()]);
        for (ext, kind) in [(&away, Script::Content), (&here, Script::Worker), (&open, Script::Page)] {
            b.say(word(ext, kind));
        }
        for ext in [&here, &open] {
            let Out::Ext(w) = b.3.recv().unwrap() else { panic!() };
            assert!(w.ext == *ext && matches!(w.what, Say::Open { kind: Script::Content, .. }));
        }

        // Files are lent, not given. Only one with pages for frames has to be believed what is in there.
        let get = |b: &mut Bad, url: &str, from: Option<&str>, kind| {
            b.say(Up::Fetch { id: 7, req: Box::new(Request::get(Url::parse(url).unwrap(), kind, from.map(|f| Url::parse(f).unwrap()))), flows: false, lasts: false });
            b.hear(|d, _| if let Down::Answer { id: 7, res } = d { Some(res.map(|r| r.text())) } else { None })
        };
        let u = |id: &str, f: &str| format!("chrome-extension://{id}/{f}");
        for (id, file, ok) in [(&here, "a.js", [false; 3]), (&away, "a.js", [false; 3]), (&open, "a.js", [false, true, false]), (&open, "in/b.js", [true, true, false]), (&open, "manifest.json", [false, true, false])] {
            for (from, ok) in ["https://evil.example/", &u(id, "in/x.html"), &u(&"a".repeat(32), "")].into_iter().zip(ok) {
                for kind in [Kind::Fetch, Kind::Script, Kind::Frame] {
                    assert_eq!(get(&mut b, &u(id, file), Some(from), kind).is_ok(), ok, "{file} for {from}");
                }
            }
            assert!(get(&mut b, &u(id, file), None, Kind::Fetch).is_err());
        }
        // It cannot say that the user wants a page of one either.
        for from in [None, Some(u(&open, "in/x.html")), Some(u(&here, ""))] {
            assert_eq!(get(&mut b, &u(&open, "a.js"), from.as_deref(), Kind::Document).unwrap_err(), ELSEWHERE);
            let Out::Beyond(x) = b.3.recv().unwrap() else { panic!() };
            assert_eq!(x.from.unwrap().to_string(), "about:blank");
        }
        // Nor have what an extension has stored, or the rights that it has on other sites.
        b.say(Up::Store { origin: format!("chrome-extension://{open}"), key: Some("k".into()), value: Some("v".into()) });
        assert!(b.stored(&format!("chrome-extension://{open}")).is_empty());
        store::set_live(vec![]);
    }

    #[test]
    fn a_tab_speaks_for_extensions_that_are_in_there() {
        use crate::ext::{folder, store::tests::alone, store::Agreed, store::Entry, store::Shelf};
        let _alone = alone();
        let shelf = Shelf(folder::tests::place("speaks"));
        let live = |c: char, more: &str| {
            let id = c.to_string().repeat(32);
            shelf.keep(&id, &vec![("manifest.json".into(), format!(r#"{{"manifest_version": 3, "name": "x", "version": "1", {more}}}"#).into_bytes()), ("a.js".into(), b"1".to_vec())]).unwrap();
            let e = Entry { id: id.clone(), on: true, agreed: Some(Agreed::to(&shelf.manifest(&id).unwrap().0)), ..Default::default() };
            (Arc::new(shelf.start(&e, vec![]).unwrap()), id)
        };
        // One lends a page to this site, one to another site, and one to nobody. None has a script here.
        let lend = |site: &str| format!(r#""web_accessible_resources": [{{"resources": ["x.html"], "matches": ["https://{site}/*"]}}]"#);
        let l = [live('d', &lend("*.evil.example")), live('e', &lend("bank.example")), live('f', r#""permissions": ["storage"]"#)];
        store::set_live(l.iter().map(|x| x.0.clone()).collect());
        let ids = l.map(|x| x.1);
        let mut b = Bad::new(Some("https://evil.example/"));
        let page = |id: &str| format!("chrome-extension://{id}/x.html");
        let puts = |b: &mut Bad, id: &str| {
            b.say(Up::Puts { ask: 1, url: Url::parse(&page(id)).unwrap(), framed: true, blank: false });
            b.hear(|d, tail| matches!(d, Down::Reply(1)).then(|| Vec::<store::Put>::get(&mut &tail[..]).unwrap())).len()
        };
        assert_eq!(ids.each_ref().map(|id| puts(&mut b, id)), [1, 0, 0]);
        let open = |b: &Bad, id: &str, url: &str| b.say(Up::Out(Out::Ext(crate::page::ext::Word { end: 1, ext: id.into(), what: Say::Open { url: url.into(), frame: 0, kind: Script::Page } })));
        let next = |b: &Bad| match b.3.recv().unwrap() {
            Out::Ext(w) => match w.what {
                Say::Open { url, kind: Script::Content, .. } => (w.ext, url),
                o => panic!("{o:?}"),
            },
            _ => panic!(),
        };
        // It has that one page of the first, and no script of it.
        for id in &ids {
            open(&b, id, "https://evil.example/");
            open(&b, id, &format!("chrome-extension://{id}.evil.example/"));
            open(&b, id, &page(id));
        }
        assert_eq!(next(&b), (ids[0].clone(), page(&ids[0])));
        // Until the extension runs something in there.
        let shot = crate::page::ext::Shot { no: 1, ext: ids[2].clone(), about: "{}".into(), hosts: vec![], frames: None, all: false, now: false, main: false, user: None, js: vec![], css: vec![], off: false };
        b.2.send(Cmd::Inject(Box::new(shot)));
        open(&b, &ids[1], "https://evil.example/");
        open(&b, &ids[2], "https://evil.example/");
        assert_eq!(next(&b), (ids[2].clone(), "https://evil.example/".into()));
        store::set_live(vec![]);
    }

    /// Scripts of the user and pages that may send messages are no scripts of the extension.
    #[test]
    fn a_tab_has_only_what_is_in_there() {
        use crate::ext::{folder, manifest::User, store::tests::alone, store::Agreed, store::Entry, store::Shelf};
        let _alone = alone();
        let shelf = Shelf(folder::tests::place("inside"));
        let live = |c: char, more: &str, user: bool| {
            let id = c.to_string().repeat(32);
            let m = format!(r#"{{"manifest_version": 3, "name": "x", "version": "1", "host_permissions": ["https://evil.example/*"], "content_scripts": [{{"matches": ["https://bank.example/*"], "js": ["a.js"]}}] {more}}}"#);
            shelf.keep(&id, &vec![("manifest.json".into(), m.into_bytes()), ("a.js".into(), b"1".to_vec())]).unwrap();
            let m = shelf.manifest(&id).unwrap().0;
            let own = crate::ext::manifest::Script { matches: m.hosts.clone(), user: Some(User { world: String::new(), messages: true, code: vec![("u".into(), Some("1".into()))] }), ..m.scripts[0].clone() };
            let e = Entry { id: id.clone(), on: true, agreed: Some(Agreed::to(&m)), ..Default::default() };
            (Arc::new(shelf.start(&e, if user { vec![own] } else { vec![] }).unwrap()), id)
        };
        let l = [live('d', "", true), live('e', r#", "externally_connectable": {"matches": ["https://evil.example/*"]}"#, false)];
        store::set_live(l.iter().map(|x| x.0.clone()).collect());
        let ids = l.map(|x| x.1);
        let mut b = Bad::new(Some("https://evil.example/"));
        b.say(Up::Puts { ask: 1, url: Url::parse("https://evil.example/").unwrap(), framed: false, blank: false });
        assert_eq!(b.hear(|d, tail| matches!(d, Down::Reply(1)).then(|| Vec::<store::Put>::get(&mut &tail[..]).unwrap())).len(), 2);
        for id in &ids {
            for kind in [Script::Content, Script::Page, Script::Worker, Script::User, Script::Outer] {
                for url in ["https://evil.example/".to_string(), format!("chrome-extension://{id}/x.html")] {
                    b.say(Up::Out(Out::Ext(crate::page::ext::Word { end: 1, ext: id.clone(), what: Say::Open { url, frame: 0, kind } })));
                }
            }
        }
        b.say(Up::Out(Out::Title("end".into())));
        let mut got = vec![];
        while let Out::Ext(w) = b.3.recv().unwrap() {
            let Say::Open { kind, .. } = w.what else { panic!() };
            got.push((w.ext, kind));
        }
        let [user, outer] = ids;
        assert_eq!(got, [(user.clone(), Script::User), (user, Script::User), (outer.clone(), Script::Outer), (outer, Script::Outer)]);
        store::set_live(vec![]);
    }

    /// What can be sent like a file, but is none that could be read like one.
    fn no_files() -> Vec<File> {
        #[cfg(unix)]
        return ["/dev/zero", "/"].map(|p| File::open(p).unwrap()).into();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const LATER: u32 = 0x4000_0000;
            const FOLDER: u32 = 0x0200_0000;
            let windows = std::env::var("SystemRoot").unwrap();
            let open = |p: &str, how| File::options().read(true).custom_flags(how).open(p).unwrap();
            let [pipe, _] = super::super::pipe::pair().unwrap();
            vec![open("NUL", 0), open(&windows, FOLDER), open(&format!("{windows}\\win.ini"), LATER), pipe.into(), Map::of(b"x").unwrap().into()]
        }
    }

    #[test]
    fn a_tab_sends_the_files_that_it_has() {
        use crate::given::{tests::file, Body, Given, Part as Bit, Picked};
        let mut b = Bad::new(Some("https://evil.example/"));
        let lend = |b: &Bad, no: u32, f: File| {
            let mut m = Line::message();
            Up::Lend(no).put(&mut m);
            b.0.send(m, None, Some(f.into()), false);
        };
        let ask = |b: &Bad, id: u32, no: u32, at: u64, n: u64| {
            let mut r = Request::get(Url::parse("https://bank.example/up").unwrap(), Kind::Document, None);
            r.method = "POST".into();
            r.body = Body::new(vec![Bit::Bytes(Arc::new(b"a".to_vec())), Bit::Sent { no, at, n }]).unwrap();
            b.say(Up::Fetch { id, req: Box::new(r), flows: true, lasts: false });
        };
        let answer = |b: &mut Bad, no: u32| b.hear(|d, _| if let Down::Answer { id, res: Err(e) } = d { (id == no).then_some(e) } else { None });
        lend(&b, 5, file(b"0123456789"));
        ask(&b, 1, 5, 2, 3);
        assert_eq!(answer(&mut b, 1), ELSEWHERE);
        let Out::Beyond(away) = b.3.recv().unwrap() else { panic!() };
        assert_eq!(&away.nav.post.unwrap().1.whole().unwrap()[..], b"a234");
        // The number is worth nothing after that, or if there never was a file. Nor can there be more of a file
        // than it has, and what has no end is none.
        ask(&b, 2, 5, 2, 3);
        assert_eq!(answer(&mut b, 2), "a file is missing");
        lend(&b, 6, file(b"0123456789"));
        ask(&b, 3, 6, 8, 3);
        assert_eq!(answer(&mut b, 3), "a file is missing");
        for (i, f) in no_files().into_iter().enumerate() {
            lend(&b, 7, f);
            ask(&b, 10 + i as u32, 7, 0, 1);
            assert_eq!(answer(&mut b, 10 + i as u32), "a file is missing", "{i}");
        }
        // They count, until they are not used any more.
        let t = std::env::temp_dir().join(format!("graviton-lent-{}", std::process::id()));
        std::fs::write(&t, "x").unwrap();
        for no in 0..given::MOST as u32 + 50 {
            lend(&b, 100 + no, File::open(&t).unwrap());
        }
        ask(&b, 8, 100, 0, 1);
        assert_eq!(answer(&mut b, 8), ELSEWHERE);
        ask(&b, 9, 100 + given::MOST as u32 + 40, 0, 1);
        assert_eq!(answer(&mut b, 9), "a file is missing");
        std::fs::remove_file(t).unwrap();

        // What the user picks goes ahead of the message that has its number.
        let g = Given::new(file(b"picked"), None).unwrap();
        b.2.send(Cmd::Chosen { ticket: 3, files: Some(Arc::new(vec![Picked::new("p.txt".into(), String::new(), g.clone())])) });
        let mut fds = HashMap::new();
        let files = loop {
            let (m, _, fd) = b.1.next().unwrap();
            match Down::get(&mut &m[..]).unwrap() {
                Down::Lend(no) => assert!(no == g.no && fds.insert(no, fd.unwrap()).is_none()),
                Down::Cmd(Cmd::Chosen { ticket: 3, files }) => break files.unwrap(),
                _ => {}
            }
        };
        let Bit::Sent { no, n: 6, .. } = files[0].body.parts()[0] else { panic!() };
        assert_eq!(std::io::read_to_string(File::from(fds.remove(&no).unwrap())).unwrap(), "picked");
    }

    #[test]
    fn a_tab_asks_in_its_own_name() {
        let b = Bad::new(Some("https://evil.example/"));
        let asks = |from: &str, framed| {
            b.say(Up::Out(Out::Ask { ticket: 1, kind: crate::page::ask::Kind::Prompt, from: from.into(), framed, text: "x".repeat(99_999), default: "y".repeat(999_999) }));
            let Out::Ask { from, framed, text, default, .. } = b.3.recv().unwrap() else { panic!() };
            assert!(text.len() < 11_000 && default.len() < 110_000);
            (from, framed)
        };
        for ok in ["evil.example", "www.evil.example", "www.evil.example:8080"] {
            assert_eq!(asks(ok, false), (ok.into(), false));
        }
        assert_eq!(asks("", true), (String::new(), true));
        for bad in ["bank.example", "evil.example@bank.example", "bank.example/evil.example", "bank.example#.evil.example", "Graviton", "bank.example\n.evil.example", " evil.example"] {
            assert_eq!(asks(bad, false), (String::new(), true), "{bad}");
        }
    }

    #[test]
    fn a_tab_gets_no_logins_of_others() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (mut s, mut b) = (s.unwrap(), [0; 4096]);
                let n = s.read(&mut b).unwrap_or(0);
                let body = if String::from_utf8_lossy(&b[..n]).to_ascii_lowercase().contains("authorization:") { "secret" } else { "nobody" };
                let _ = write!(s, "HTTP/1.1 401 No\r\nWWW-Authenticate: Basic realm=\"r\"\r\nConnection: close\r\nContent-Length: 6\r\n\r\n{body}");
            }
        });
        // It claims to be a page of that server.
        let mut b = Bad::new(Some("https://evil.example/"));
        for kind in [Kind::Image, Kind::Fetch, Kind::Frame] {
            b.say(Up::Fetch { id: 9, req: Box::new(Request::get(Url::parse(&at).unwrap(), kind, Some(Url::parse(&at).unwrap()))), flows: false, lasts: false });
            let _ = b.hear(|d, _| matches!(d, Down::Answer { id: 9, .. }).then_some(()));
        }
        // Nobody was asked for a password in the name of that server.
        assert!(!b.3.try_iter().any(|o| matches!(o, Out::Login(_))));
    }

    #[test]
    fn a_process_without_a_page_gets_nothing() {
        net().set_cookie(&Url::parse("https://shop.example/").unwrap(), "login=1; Secure", Reach::Same, "");
        let mut b = Bad::new(None);
        assert_eq!(b.cookies("https://shop.example/", ""), "");
        assert!(b.stored("https://shop.example").is_empty());
        assert_eq!(b.2.site(), None);
    }

    #[test]
    fn pictures_are_as_large_as_they_say() {
        let b = Bad::new(Some("https://a.example/"));
        let send = |size, at, part, no, n: usize| {
            let mut o = Line::message();
            let parts = vec![Part { at, size: part, no }];
            Up::Frame { size, full: true, moved: None, parts, film: None }.put(&mut o);
            b.0.send(o, Some(Arc::new(vec![1; n])), None, false);
        };
        let (map, fd) = Map::new(4096).unwrap();
        let mut o = Line::message();
        Up::Memory(3).put(&mut o);
        b.0.send(o, None, Some(fd), false);
        for (size, at, part, no, n) in [((9, 9), (0, 0), (9, 9), 0, 323), ((9, 9), (1, 0), (9, 9), 0, 324), ((9, 9), (-1, 0), (9, 9), 0, 324), ((1 << 20, 1 << 20), (0, 0), (1 << 20, 1 << 20), 3, 0), ((40, 40), (0, 0), (40, 40), 3, 0), ((9, 9), (0, 0), (9, 9), 4, 324), ((0, 0), (0, 0), (0, 0), 0, 0), ((9, 9), (i32::MAX, 0), (9, 9), 0, 324)] {
            send(size, at, part, no, n);
        }
        // SAFETY: there is room for it.
        unsafe { *map.place::<u32>() = 5 };
        send((32, 32), (0, 0), (32, 32), 3, 0);
        send((9, 9), (0, 0), (9, 9), 0, 324);
        let Out::Frame(f) = b.3.recv().unwrap() else { panic!() };
        assert_eq!((f.size, f.parts[0].bm.px[0]), ((32, 32), 5));
        let Out::Frame(f) = b.3.recv().unwrap() else { panic!() };
        assert_eq!((f.size, f.parts[0].bm.px[80]), ((9, 9), 0x01010101));
        // Nonsense is the end of it, for this one alone.
        let mut o = Line::message();
        o.extend([250, 1, 2]);
        b.0.send(o, None, None, false);
        assert!(matches!(b.3.recv().unwrap(), Out::Crashed(_)));
    }

    #[test]
    fn news_of_stored_data_stay_with_their_site() {
        const SHOP: &str = "https://news.example";
        let (mut shop, mut bad) = (Bad::new(Some(SHOP)), Bad::new(Some("https://evil.example/")));
        assert!(bad.stored(SHOP).is_empty() && shop.stored(SHOP).is_empty());
        shop.say(Up::Store { origin: SHOP.into(), key: Some("k".into()), value: Some("secret".into()) });
        shop.hear(|d, _| matches!(d, Down::Stored { mine: true, .. }).then_some(()));
        bad.say(Up::Trouble { ask: 1, origin: String::new() });
        bad.hear(|d, _| match d {
            Down::Stored { origin, value, .. } => panic!("{origin} {value:?}"),
            d => matches!(d, Down::Reply(1)).then_some(()),
        });
    }

    #[test]
    fn databases_stay_with_their_site() {
        use crate::idb::{key, talk::{Event, Op}};
        const SHOP: &str = "https://base.example";
        let named = |n| Op::Open { n, name: { let mut k = vec![]; key::text(&mut k, "secret".encode_utf16()); k }, version: None };
        let send = |b: &Bad, id: u32, l: Vec<u8>| {
            let mut m = Line::message();
            Up::BasesDo(id).put(&mut m);
            b.0.send(m, Some(Arc::new(l)), None, false);
        };
        let ops = |l: &[Op]| { let mut b = vec![]; l.iter().for_each(|o| o.put(&mut b)); b };
        let hear = |b: &mut Bad, id: u32| b.hear(|d, tail| if let Down::Bases(i) = d { assert_eq!(i, id); Event::get(&mut tail.get(8..)?) } else { None });
        let (mut shop, mut bad) = (Bad::new(Some(SHOP)), Bad::new(Some("https://evil.example/")));
        shop.say(Up::Bases { id: 1, origin: SHOP.into() });
        send(&shop, 1, ops(&[named(1)]));
        assert!(matches!(hear(&mut shop, 1), Event::Upgrade { n: 1, old: 0, new: 1, .. }));
        send(&shop, 1, ops(&[Op::Commit { tx: 1, sure: true }]));
        assert!(matches!(hear(&mut shop, 1), Event::Done(1)));
        // Not one of these leads to it, and what is said to nobody does no harm.
        for o in [SHOP, "https://base.example^evil.example", "https://evil.example^base.example", "https:_/base.example", "../https_3a_2f_2fbase.example", "null", ""] {
            bad.say(Up::Bases { id: 5, origin: o.into() });
            send(&bad, 5, ops(&[named(1), Op::List(2)]));
            bad.say(Up::BasesEnd(5));
        }
        bad.say(Up::Bases { id: 6, origin: "https://evil.example".into() });
        send(&bad, 6, ops(&[Op::List(3)]));
        assert!(matches!(hear(&mut bad, 6), Event::Listed { n: 3, all } if all.is_empty()));
        // Nonsense only costs its connection.
        send(&bad, 6, ops(&[named(1)]));
        assert!(matches!(hear(&mut bad, 6), Event::Upgrade { n: 1, .. }));
        send(&bad, 6, vec![250, 1, 2]);
        assert!(matches!(hear(&mut bad, 6), Event::Closed(1)));
        send(&shop, 1, ops(&[Op::List(4)]));
        assert!(matches!(hear(&mut shop, 1), Event::Listed { n: 4, all } if all.len() == 1));
    }

    #[test]
    fn a_page_without_a_site_does_not_get_one() {
        // Only the address bar opens such addresses, and a tab could say that this is where it comes from.
        let mut b = Bad::new(Some("https://evil.example/"));
        for u in ["data:text/html,<script>bad()</script>", "file:///home/me/x.html", "graviton://chrome/index.html"] {
            b.say(Up::Fetch { id: 7, req: Box::new(Request::get(Url::parse(u).unwrap(), Kind::Document, None)), flows: true, lasts: false });
            assert!(b.hear(|d, _| if let Down::Answer { id: 7, res } = d { Some(res) } else { None }).is_err());
            assert!(b.3.try_recv().is_err(), "{u}");
        }
        // Its text does not come over the line. What it says must not become a page of the site that it asks for next.
        for c in [Cmd::Navigate(" Data:text/html,x".into()), Cmd::Restore(Box::new(Rest::new("data:text/html,x", "", (0., 0.), "")))] {
            let mut b = Bad::new(None);
            b.2.send(c);
            assert_eq!(b.2.site(), Some("data:"));
            b.say(Up::Fetch { id: 7, req: Box::new(Request::get(Url::parse("https://bank.example/").unwrap(), Kind::Document, None)), flows: true, lasts: false });
            assert!(b.hear(|d, _| if let Down::Answer { id: 7, res } = d { Some(res) } else { None }).is_err_and(|e| e == ELSEWHERE));
        }
    }

    #[test]
    fn requests_say_who_they_are_from() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut r = Request::get(Url::parse(&format!("http://{}/", l.local_addr().unwrap())).unwrap(), Kind::Fetch, Some(Url::parse("http://evil.example/").unwrap()));
        (r.method, r.cors) = ("POST".into(), true);
        r.headers = ["Origin", "Referer", "User-Agent", "Sec-Fetch-Site", "Cookie", "X-Own"].map(|k| (k.into(), "https://bank.example".into())).into();
        let b = Bad::new(Some("http://evil.example/"));
        b.say(Up::Fetch { id: 7, req: Box::new(r), flows: false, lasts: false });
        let mut got = [0; 4096];
        let n = std::io::Read::read(&mut l.accept().unwrap().0, &mut got).unwrap();
        let t = String::from_utf8_lossy(&got[..n]);
        assert_eq!(t.matches("bank.example").count(), 1, "{t}");
    }

    #[test]
    fn a_picture_fits_the_window() {
        let b = Bad::new(Some("https://a.example/"));
        let (_map, fd) = Map::new(1 << 16).unwrap();
        let mut o = Line::message();
        Up::Memory(3).put(&mut o);
        b.0.send(o, None, Some(fd), false);
        let frame = |size, n: usize| Up::Frame { size, full: true, moved: None, parts: (0..n).map(|_| Part { at: (0, 0), size: (100, 100), no: 3 }).collect(), film: None };
        for (size, n) in [((1 << 14, 1 << 14), 0), ((101, 100), 1), ((100, 100), 5000)] {
            b.say(frame(size, n));
        }
        b.say(frame((100, 100), 1));
        let Out::Frame(f) = b.3.recv().unwrap() else { panic!() };
        assert_eq!((f.size, f.parts.len()), ((100, 100), 1));
        assert!(f.full);
        // It is not a full one because it says so.
        let some = |l: &[(i32, i32, i32, i32)]| Up::Frame { size: (100, 100), full: true, moved: None, parts: l.iter().map(|r| Part { at: (r.0, r.1), size: (r.2, r.3), no: 3 }).collect(), film: None };
        for (l, ok) in [(&[][..], false), (&[(0, 0, 100, 99)], false), (&[(0, 0, 100, 60), (0, 50, 100, 50)], true), (&[(0, 0, 50, 100), (51, 0, 49, 100)], false), (&[(50, 0, 50, 100), (0, 0, 50, 100)], true)] {
            b.say(some(l));
            let Out::Frame(f) = b.3.recv().unwrap() else { panic!() };
            assert_eq!(f.full, ok, "{l:?}");
        }
        b.2.send(Cmd::Resize { w: 150.2, h: 90., scale: 2. });
        b.say(frame((300, 180), 1));
        let Out::Frame(f) = b.3.recv().unwrap() else { panic!() };
        assert_eq!(f.size, (300, 180));
    }

    #[test]
    fn windows_speak_for_themselves() {
        use crate::page::windows::{Coop, Policy, Role};
        let mut b = Bad::new(Some("https://evil.example/"));
        let say = |origin: &str| Up::Out(Out::WinSay { no: 1, origin: origin.into(), to: "*".into(), text: "[]".into(), data: vec![] });
        for o in ["https://bank.example", "https://evil.example.bank.example", "", "?", "https://www.evil.example"] {
            b.say(say(o));
        }
        assert!(matches!(b.3.recv().unwrap(), Out::WinSay { origin, .. } if origin == "https://www.evil.example"));
        // It cannot be somewhere else, or say that others send the user somewhere.
        b.say(Up::Out(Out::Here { url: "https://bank.example/".into(), coop: Coop::None, new: true }));
        assert!(matches!(b.3.recv().unwrap(), Out::Here { url, .. } if url == "about:error"));
        let nav = || Box::new(Nav { url: "https://bank.example/pay".into(), post: Some(("a/b".into(), Vec::new().into())), ..Default::default() });
        for from in [None, Url::parse("https://bank.example/")] {
            b.say(Up::Out(Out::OpenWin { no: 1, win: 0, name: String::new(), nav: nav(), from: from.clone(), policy: Policy::default() }));
            b.say(Up::Out(Out::WinDo { no: 1, what: Do::Go { nav: nav(), from } }));
            for _ in 0..2 {
                let (Out::OpenWin { from, .. } | Out::WinDo { what: Do::Go { from, .. }, .. }) = b.3.recv().unwrap() else { panic!() };
                assert!(from.is_some_and(|u| u.site() != "bank.example"));
            }
        }

        // What it hears: where pages of its own site are, and messages for those.
        let kin = |no, u: &str| Cmd::Kin { win: 0, no, name: String::new(), role: Role::Opener, at: At::Here(u.into()), was: Some(Policy { origin: "https://bank.example".into(), ..Default::default() }) };
        let said = |to: &str| Cmd::Said { win: 0, no: 1, origin: "https://bank.example".into(), to: to.into(), text: to.into(), data: vec![] };
        let heard = |b: &mut Bad| b.hear(|d, _| match d {
            Down::Cmd(Cmd::Kin { no, at, was, .. }) => Some((no, format!("{at:?}"), was.map(|w| w.origin))),
            Down::Cmd(Cmd::Said { text, .. }) => Some((0, text, None)),
            _ => None,
        });
        let none = || Some(String::new());
        b.2.send(kin(1, "https://bank.example/account?key=1"));
        b.2.send(kin(2, "https://www.evil.example/a"));
        for to in ["https://bank.example", "", "null", "https://evil.example.bank.example", "https://evil.example", "*"] {
            b.2.send(said(to));
        }
        assert_eq!([0; 4].map(|_| heard(&mut b)), [(1, "Foreign".into(), none()), (2, "Here(\"https://www.evil.example/a\")".into(), none()), (0, "https://evil.example".into(), None), (0, "*".into(), None)]);
        // Before it has a site that is not known, and no message must get there.
        let mut b = Bad::new(None);
        b.2.send(kin(1, "https://bank.example/account?key=1"));
        b.2.send(kin(2, "https://evil.example/a"));
        b.2.send(said("*"));
        // However often it hears of them, there is one of each in the end.
        for _ in 0..50 {
            b.2.send(kin(2, "https://evil.example/a"));
        }
        assert!([0; 52].map(|_| heard(&mut b)).iter().all(|k| k.1 == "Foreign"));
        assert_eq!(b.2.0.kin.lock().unwrap().len(), 2);
        assert!(b.2.0.bind(&Url::parse("https://evil.example/").unwrap()));
        assert_eq!([0; 2].map(|_| heard(&mut b).1), ["Foreign", "Here(\"https://evil.example/a\")"]);
        // A page that somebody else has written makes it a process for nothing else.
        let b = Bad::new(None);
        let u = Url::parse("https://evil.example/").unwrap();
        b.2.send(Cmd::Open(Box::new(crate::page::frames::Open { nav: Nav { url: "about:blank".into(), ..Default::default() }, from: u.clone(), text: Some((String::new(), u)) })));
        assert_eq!(b.2.site(), Some("about:"));
    }

    #[test]
    fn nobody_can_flood_the_browser() {
        let mut b = Bad::new(Some("https://evil.example/"));
        let flood = |l: Arc<Line>| std::thread::spawn(move || for i in 0..3000 {
            let mut m = Line::message();
            Up::Out(Out::Title(i.to_string())).put(&mut m);
            l.send(m, None, None, false);
        });
        // Nothing else has to wait for the window, sound for example.
        flood(b.0.clone()).join().unwrap();
        b.cookies("https://evil.example/", "");
        let mut got = b.3.try_iter().count();
        assert_eq!(got, MANY);
        // This is more than what is kept, and goes on as soon as somebody listens.
        let (t, end) = (flood(b.0.clone()), std::time::Instant::now() + Duration::from_secs(20));
        (0..got).for_each(|_| b.2.heard());
        while got < 6000 && std::time::Instant::now() < end {
            if b.3.recv_timeout(Duration::from_millis(50)).is_ok() {
                b.2.heard();
                got += 1;
            }
        }
        assert_eq!(got, 6000);
        t.join().unwrap();

        // Requests that nobody answers.
        let deaf = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let u = Url::parse(&format!("http://{}/", deaf.local_addr().unwrap())).unwrap();
        for id in 0..MOST_JOBS as u32 + 5 {
            b.say(Up::Fetch { id, req: Box::new(Request::get(u.clone(), Kind::Fetch, None)), flows: false, lasts: false });
        }
        b.hear(|d, _| matches!(d, Down::Answer { res: Err(e), .. } if e.contains("too many")).then_some(()));
        // Neither these.
        for id in 0..300 {
            b.say(Up::Socket { id, url: u.clone(), page: Some(u.clone()), protocols: vec![] });
            b.say(Up::Drop(id));
        }
        b.hear(|d, _| matches!(d, Down::Socket { ev: Ev::Closed { reason, .. }, .. } if !reason.is_empty()).then_some(()));
    }
}
