//! The browser's end of the line to the process of a tab. It does what the page there asks for as far
//! as that is the business of the page's site, and believes nothing of what the process says about itself:
//! a page may have taken it over.
use super::line::Line;
use super::shared::{Map, Piece};
use super::wire::Wire;
use super::{Beyond, Down, Part, Settings, Sound, Start, Up, ELSEWHERE, SAVED};
use crate::gfx::px::Px;
use crate::gfx::Bitmap;
use crate::media::sound;
use crate::net::cache::Code;
use crate::net::pieces::{Piece as Bit, Pieces};
use crate::net::url::Url;
use crate::net::ws::{Ev, Ws};
use crate::net::{kept_apart, net, Away, Kind, Request, Response};
use crate::page::host::Nav;
use crate::page::rest::Rest;
use crate::page::{storage, Cmd, Frame, Out, Sink};
use crate::shell::{adblock, helper};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::Result;
use std::os::fd::OwnedFd;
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

/// A tab in a process of its own. Dropping this ends it.
pub struct Peer(Arc<Kid>);

struct Kid {
    line: Arc<Line>,
    out: Sink,
    /// What the window is to hear next, and how much each of those is that it has been given and not heard yet.
    talk: Mutex<(VecDeque<(usize, Out)>, VecDeque<usize>)>,
    heard: Condvar,
    pid: AtomicU32,
    /// The site whose pages it shows, once there has been one.
    bound: OnceLock<Arc<str>>,
    /// The browser does not want it any more.
    over: AtomicBool,
    jobs: Mutex<HashMap<u32, Job>>,
    /// Every request and every WebSocket has one of these as long as anything is left of it.
    turns: [Arc<()>; 2],
    maps: Mutex<HashMap<u32, Arc<Map>>>,
    sockets: Mutex<HashMap<u32, Arc<Ws>>>,
    voices: Mutex<HashMap<u32, sound::Here>>,
    /// The largest size that its pictures can have by now.
    most: Mutex<(i32, i32)>,
    /// Whose stored data it has a copy of.
    origins: Mutex<HashSet<String>>,
    /// What the tab has in `sessionStorage`, of all sites. `None` while that is still to come.
    sessions: Mutex<Option<Sessions>>,
    told: Condvar,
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
    rules: Option<(File, u64)>,
}
static ALL: Mutex<All> = Mutex::new(All { kids: vec![], settings: Settings { blocks: false, hides: false, avoid_av1: false }, rules: None });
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
/// There are new filter rules, in this file.
pub fn rules(f: File, stamp: u64) {
    for k in kids() {
        k.send(&Down::Rules(stamp), None, f.try_clone().ok().map(Into::into), false);
    }
    ALL.lock().unwrap().rules = Some((f, stamp));
}
/// The user has cleared what pages have stored.
pub fn cleared() {
    let _one = ORDER.lock().unwrap();
    storage::clear();
    for k in kids() {
        for origin in k.origins.lock().unwrap().iter() {
            k.say(&Down::Stored { origin: origin.clone(), key: None, value: None, mine: false });
        }
    }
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
pub fn memory_mb() -> f64 {
    kids().iter().map(|k| of_process(k.pid.load(Ordering::Relaxed))).sum()
}
fn of_process(pid: u32) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    // Pictures are in the memory of the browser as well.
    s.lines().find_map(|l| l.strip_prefix("RssAnon:")?.trim().split(' ').next()?.parse::<f64>().ok()).unwrap_or(0.) / 1024.
}

/// The site that a process belongs to if it shows this page.
pub fn site(u: &Url) -> String {
    if u.is_http() { u.site() } else { format!("{}:", u.scheme) }
}

/// Starts a tab that shows nothing yet. One with a new-tab page is only for that.
/// Without `sessions` those will follow.
pub fn spawn(start: Start, sessions: Option<Sessions>, out: Sink) -> Result<Peer> {
    adopt(helper::tab()?, start, sessions, out)
}
fn adopt(fd: OwnedFd, start: Start, sessions: Option<Sessions>, out: Sink) -> Result<Peer> {
    let line = Line::new(fd, false);
    let k = Arc::new(Kid { line: line.clone(), out, talk: Default::default(), heard: Condvar::new(), pid: AtomicU32::new(0), bound: OnceLock::new(), over: AtomicBool::new(false), jobs: Default::default(), turns: Default::default(), maps: Default::default(), sockets: Default::default(), voices: Default::default(), most: Default::default(), origins: Default::default(), sessions: Mutex::new(sessions), told: Condvar::new() });
    k.grow(start.size);
    if start.home.is_some() {
        let _ = k.bound.set("graviton:".into());
    }
    {
        let mut a = ALL.lock().unwrap();
        k.say(&Down::Settings(a.settings.clone()));
        if let Some((f, stamp)) = &a.rules {
            k.send(&Down::Rules(*stamp), None, f.try_clone().ok().map(Into::into), false);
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
        while let Some((b, tail, fd)) = r.next() {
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
impl Drop for Peer {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::Relaxed);
        let left = self.0.talk.lock().map(|mut l| std::mem::take(&mut l.0));
        self.0.heard.notify_all();
        drop(left);
        // It says goodbye to its page. If that takes too long, the helper ends it.
        self.0.say(&Down::End);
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
    let ok = [&u.around.top, &u.around.origin].into_iter().flatten().all(|t| plain(t));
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

    /// Who sends the user somewhere. It speaks only for itself, or does not say who it is.
    fn speaker(&self, u: Url) -> Url {
        let me = self.site();
        if *site(&u) == *me || u.scheme == "about" { u } else { Url::parse(&format!("https://{me}/")).unwrap_or(u) }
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
        // All others are pages that a site cannot send the user to.
        if page && !req.url.is_http() {
            return no(&format!("unsupported scheme {}", req.url.scheme));
        }
        if page && self.bound.get().is_some_and(|b| **b != *site(&req.url)) {
            self.away(req, n);
            return no(ELSEWHERE);
        }
        req.bound = Some(self.site());
        if page && self.bound.get().is_some() {
            let me = self.clone();
            req.away = Some(Away(Arc::new(move |r| me.away(r, 0))));
        }
        let stop = Arc::new(AtomicBool::new(false));
        req.cancel = Some(stop.clone());
        self.jobs.lock().unwrap().insert(id, Job { stop, lasts });
        let saved = Arc::new(AtomicBool::new(false));
        if flows {
            let (me, saved, any) = (self.clone(), saved.clone(), page || req.kind == Kind::Frame);
            req.pieces = Some(Pieces::new(move |b| match b {
                // A download does not need the tab, which may go somewhere else or be closed meanwhile.
                Bit::Head(r) if any && r.for_saving() => {
                    saved.store(true, Ordering::Relaxed);
                    me.jobs.lock().unwrap().remove(&id);
                    me.say(&Down::Answer { id, res: Err(SAVED.into()) });
                    if r.takes_long() {
                        (me.out)(Out::Notify(format!("Downloading {}…", r.file_name(""))));
                    }
                    false
                }
                Bit::Head(r) => (!page || me.bind(&r.url)) && me.send(&Down::Head { id, res: r }, None, None, false),
                Bit::Body(b) => me.send(&Down::Body(id), Some(Arc::new(b)), None, false),
            }));
        }
        let (me, replace) = (self.clone(), req.replace);
        net().fetch(req, move |res| {
            let _turn = turn;
            if saved.load(Ordering::Relaxed) {
                return (me.out)(match res {
                    Ok(r) => Out::Download { url: r.url.to_string(), name: r.file_name(""), body: Some(r.body) },
                    Err(e) => Out::Notify(format!("Download failed: {e}")),
                });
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
            Up::Out(o) => self.said(o, tail, n),
            Up::Frame { size, full, moved, parts, film } => {
                let inside = moved.is_none_or(|(r, d)| 0 <= r.x0 && r.x0 <= r.x1 && r.x1 <= size.0 && 0 <= r.y0 && r.y0 <= r.y1 && r.y1 <= size.1 && d.0.unsigned_abs() <= 1 << 14 && d.1.unsigned_abs() <= 1 << 14);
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
            Up::Fetch { id, req, flows, lasts } => self.fetch(id, *req, flows, lasts, n),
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
            Up::Code { ask, key } => {
                let c = net().cache.code(&format!("{}^{key}", self.site()));
                self.reply(ask, c.map_or(vec![], |c| c.to_vec()), None);
            }
            Up::Keep(key) => net().cache.keep_code(&format!("{}^{key}", self.site()), &Arc::new(Code::New(tail))),
            Up::Trouble { ask, origin } => {
                let l = if self.own(&origin) { net().trouble(&origin) } else { vec![] };
                self.reply(ask, l.join("\n").into_bytes(), None);
            }
            Up::File { ask, path } => {
                let r = if Url::parse("file:///").is_some_and(|u| self.bind(&u)) { helper::open(&path) } else { Err(std::io::Error::other("Web pages cannot open files.")) };
                match r {
                    Ok(f) => self.reply(ask, vec![], Some(f.into())),
                    Err(e) => self.reply(ask, e.to_string().into_bytes(), None),
                }
            }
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
        let r = ok.ok_or(std::io::ErrorKind::InvalidInput.into()).and_then(|(page, u)| Ws::open(net(), u, Some(page), protocols, Some(self.site()), say.clone()));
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
    fn said(&self, o: Out, tail: Vec<u8>, n: usize) {
        let o = match o {
            Out::Url(u) if !self.known(&u) => return,
            Out::Field { ref url, .. } | Out::Pick { ref url, .. } if !self.own(url) => return,
            Out::Favicon(s) if !s.is_empty() && !(s.len() < 1 << 20 && s.strip_prefix("data:image/png;base64,").is_some_and(|b| b.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)))) => return,
            Out::Slept(Some(mut r)) => {
                self.tidy(&mut r);
                Out::Slept((!r.hist.is_empty()).then_some(r))
            }
            Out::Download { url, name, body } => Out::Download { url, name, body: body.map(|_| Arc::new(tail)) },
            Out::OpenTab { url, background, from } => Out::OpenTab { url, background, from: from.map(|u| self.speaker(u)) },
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
        self.maps.lock().unwrap().clear();
        if !self.over.load(Ordering::Relaxed) {
            self.tell(Out::Crashed("its process has ended".into()), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::line::Reader;
    use super::*;
    use crate::net::cookies::Reach;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::{channel, Receiver};

    /// The end of the line that a page has taken over, and what the window hears of it.
    struct Bad(Arc<Line>, Reader, Peer, Receiver<Out>);
    impl Bad {
        fn new(site: Option<&str>) -> Bad {
            let (a, b) = UnixStream::pair().unwrap();
            let (tx, rx) = channel();
            let tx = Mutex::new(tx);
            let start = Start { size: (100., 100., 1.), look: Default::default(), visible: true, screen: (100., 100.), headless: true, around: (0, 0), home: None };
            let p = adopt(a.into(), start, Some(HashMap::new()), Arc::new(move |o| drop(tx.lock().unwrap().send(o)))).unwrap();
            site.map(|s| assert!(p.0.bind(&Url::parse(s).unwrap())));
            let l = Line::new(b.into(), true);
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
        r.body = b"to=me".to_vec();
        b.say(Up::Fetch { id: 7, req: Box::new(r), flows: true, lasts: false });
        assert!(b.hear(|d, _| if let Down::Answer { id: 7, res } = d { Some(res) } else { None }).is_err_and(|e| e == ELSEWHERE));
        let Out::Beyond(away) = b.3.recv().unwrap() else { panic!() };
        assert_eq!((away.nav.url.as_str(), away.from.unwrap().site()), ("https://bank.example/pay", "evil.example".into()));
        assert_eq!(away.nav.post.unwrap().1, b"to=me");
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
        b.2.send(Cmd::Resize { w: 150.2, h: 90., scale: 2. });
        b.say(frame((300, 180), 1));
        let Out::Frame(f) = b.3.recv().unwrap() else { panic!() };
        assert_eq!(f.size, (300, 180));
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
