//! Files that are saved. Each goes to the disk as it arrives, under a name that ends with `.part` until it
//! is complete, so memory does not grow with it. After a break it goes on where it has stopped if the
//! server can do that. The helper makes, names and deletes the files (`helper.rs`), as this process may not.
use super::settings::now_ms;
use crate::ext::desk::{Loaded, Save};
use super::*;
use crate::net::pieces::{Pieces, Sink as Taker};
use crate::net::{Response, BLOCKED};
use crate::system;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// So many run at once, the others wait.
const AT_ONCE: usize = 8;
/// So many may wait, and so many that are done stay in the list.
const MOST: usize = 1000;
const OLD: usize = 100;
/// A page may save so many files after each click. Before more of them, the user is asked, and so many can
/// wait for that.
const FREE: u32 = 3;
const HELD: usize = 10;
/// How often the interface hears how far they are.
const TICK: Duration = Duration::from_millis(500);
/// How long to wait before trying again, one after the other.
const PAUSES: [u64; 6] = [1, 2, 4, 8, 15, 30];
/// This much is asked for once more when a file goes on, to see whether it is still the same one.
const TWICE: u64 = 4096;
/// Without a size there is a look at the disk now and then.
const LOOK: u64 = 16 << 20;

/// Reads exactly `b` at offset `at` without moving the file's position.
fn read_exact_at(f: &File, #[allow(unused_mut)] mut b: &mut [u8], #[allow(unused_mut)] mut at: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_exact_at(f, b, at);
    #[cfg(windows)]
    while !b.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_read(f, b, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        b = &mut b[n..];
        at += n as u64;
    }
    #[cfg(windows)]
    Ok(())
}
/// Writes all of `b` at offset `at` without moving the file's position.
fn write_all_at(f: &File, #[allow(unused_mut)] mut b: &[u8], #[allow(unused_mut)] mut at: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::write_all_at(f, b, at);
    #[cfg(windows)]
    while !b.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(f, b, at)?;
        b = &b[n..];
        at += n as u64;
    }
    #[cfg(windows)]
    Ok(())
}

/// Where a file comes from.
#[derive(Clone)]
pub struct Source {
    pub url: String,
    /// The page that wants it.
    pub page: Option<Url>,
    /// Whether that can be asked for once more. A form cannot.
    pub again: bool,
}
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    /// Has to wait for others.
    New,
    Runs,
    Paused,
    /// Something went wrong. It is tried again then.
    Waits(Instant),
    /// Complete, but the user has to agree first.
    Held,
    Failed(String),
    Done,
    Gone,
}
struct Status {
    phase: Phase,
    name: String,
    size: Option<u64>,
    /// Whether it can go on later.
    lasts: bool,
    /// How often it was tried since something has arrived, and how much there was then.
    tries: (usize, u64),
    stop: Arc<AtomicBool>,
}
/// What only the one who writes needs.
#[derive(Default)]
struct Target {
    file: Option<File>,
    part: String,
    at: u64,
    size: Option<u64>,
    /// What says whether the file at the server is still the same.
    tag: Option<String>,
    /// The server has begun to answer.
    begun: bool,
    /// What must come first, as it is here already.
    twice: Vec<u8>,
    look: u64,
    fault: Option<Fault>,
}
enum Fault {
    /// It is not the same file any more, or the server does not send what it was asked for.
    Changed,
    /// Nothing can be done about it.
    Final(String),
}

pub struct Load {
    id: u32,
    from: Source,
    wish: String,
    s: Mutex<Status>,
    to: Mutex<Target>,
    /// What has arrived.
    got: AtomicU64,
    /// Changes with every new request: what the one before still sends is of no use then.
    run: AtomicU32,
    /// A page wants it, and the user has not agreed yet.
    hold: AtomicBool,
    /// Whoever wants it has chosen its name.
    named: AtomicBool,
    /// One that is here already.
    body: Mutex<Option<Arc<Vec<u8>>>>,
}
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static ASKS: OnceLock<Asker> = OnceLock::new();
fn wake() {
    WAKE.get().into_iter().for_each(|w| w());
}
/// Whether there is somebody who keeps files. Without a window there is not.
pub fn on() -> bool {
    WAKE.get().is_some()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// From, to and size of the whole, out of `Content-Range`.
fn range(r: &Response) -> Option<(u64, u64, Option<u64>)> {
    let (span, all) = r.header("content-range")?.trim().strip_prefix("bytes")?.trim().split_once('/')?;
    let (a, z) = span.split_once('-')?;
    Some((a.trim().parse().ok()?, z.trim().parse().ok()?, all.trim().parse().ok()))
}
fn length(r: &Response) -> Option<u64> {
    r.header("content-length").filter(|_| r.header("transfer-encoding").is_none()).and_then(|n| n.trim().parse().ok())
}
/// What people should read about an error of the disk.
fn trouble(e: std::io::Error) -> String {
    let e = e.to_string();
    let is = |n: i32| e.contains(&format!("os error {n})"));
    if system::FULL.iter().any(|n| is(*n)) {
        "There is not enough room on the disk".into()
    } else if is(system::TOO_LARGE) {
        "The file is too large for this disk".into()
    } else {
        e
    }
}

impl Load {
    pub fn new(from: Source, wish: &str) -> Arc<Load> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let s = Status { phase: Phase::New, name: crate::net::file_name(wish), size: None, lasts: false, tries: (0, 0), stop: Default::default() };
        Arc::new(Load { id: NEXT.fetch_add(1, Ordering::Relaxed), from, wish: wish.into(), s: Mutex::new(s), to: Default::default(), got: Default::default(), run: Default::default(), hold: Default::default(), named: Default::default(), body: Default::default() })
    }
    /// A file that a page has made, which arrives without a request.
    pub fn given(name: &str, size: u64) -> Arc<Load> {
        let l = Load::new(Source { url: String::new(), page: None, again: false }, name);
        l.hold.store(true, Ordering::Relaxed);
        lock(&l.s).size = Some(size);
        l
    }
    /// Takes what arrives, from now on and nobody else.
    pub fn sink(self: &Arc<Self>) -> Saver {
        let mut s = lock(&self.s);
        (s.phase, s.stop) = (Phase::Runs, Arc::default());
        Saver { no: self.run.fetch_add(1, Ordering::SeqCst) + 1, stop: s.stop.clone(), load: self.clone() }
    }
    fn phase(&self) -> Phase {
        lock(&self.s).phase.clone()
    }
    fn set(&self, p: Phase) {
        lock(&self.s).phase = p;
        wake();
    }

    /// Asks the server for it, or for the rest.
    fn go(self: &Arc<Self>) {
        let me = self.sink();
        if let Some(b) = lock(&self.body).clone() {
            let work = move || {
                let _ = b.chunks(1 << 20).chain(b.is_empty().then_some(&[][..])).all(|b| me.clone().body(b, b.len()));
                me.load.body.lock().unwrap().take();
            };
            if std::thread::Builder::new().name("download".into()).spawn(work).is_err() {
                self.set(Phase::Failed("Too much is going on".into()));
            }
            return;
        }
        let Some(u) = Url::parse(&self.from.url).filter(|_| self.from.again) else { return self.set(Phase::Failed("It can only be loaded again from its page".into())) };
        // Only what is a file somewhere. Asked for from here, the link of a certificate warning would approve
        // the certificate without the user having seen the warning.
        if !u.is_http() && u.scheme != "data" {
            return self.set(Phase::Failed(format!("unsupported scheme {}", u.scheme)));
        }
        let mut r = Request::get(u, Kind::Document, self.from.page.clone());
        // Files are mostly packed already, and only what is sent as it is can go on after a break.
        r.headers.push(("Accept-Encoding".into(), "identity".into()));
        let mut t = lock(&self.to);
        (t.begun, t.fault, t.twice) = (false, None, vec![]);
        if let (Some(tag), Some(f), 1..) = (&t.tag, &t.file, t.at) {
            let from = t.at.saturating_sub(TWICE);
            let mut b = vec![0; (t.at - from) as usize];
            if read_exact_at(&f, &mut b, from).is_ok() {
                r.headers.push(("Range".into(), format!("bytes={from}-")));
                r.headers.push(("If-Range".into(), tag.clone()));
                r.kept = crate::net::Kept::Never;
                t.twice = b;
            }
        }
        drop(t);
        r.pieces = Some(Pieces::file(me.clone()));
        r.asks = ASKS.get().cloned();
        net().fetch(r, move |res| me.end(res));
    }

    /// Stops it. What is there stays if it can go on.
    fn pause(&self) {
        let mut s = lock(&self.s);
        if matches!(s.phase, Phase::Runs | Phase::New | Phase::Waits(_)) {
            s.stop.store(true, Ordering::SeqCst);
            self.run.fetch_add(1, Ordering::SeqCst);
            s.phase = Phase::Paused;
        }
    }
    /// Stops it for good, and deletes what is there.
    fn cancel(&self, now: bool) {
        let mut s = lock(&self.s);
        let was = std::mem::replace(&mut s.phase, Phase::Gone);
        s.stop.store(true, Ordering::SeqCst);
        self.run.fetch_add(1, Ordering::SeqCst);
        drop(s);
        if was != Phase::Done {
            // Whoever writes at the moment stops after that.
            let mut t = lock(&self.to);
            t.file = None;
            let p = std::mem::take(&mut t.part);
            if !p.is_empty() {
                helper::discard(&p, now);
            }
        }
        lock(&self.body).take();
    }
    /// The user agrees, or need not be asked.
    fn allow(self: &Arc<Self>) {
        self.hold.store(false, Ordering::SeqCst);
        if self.phase() == Phase::Held {
            self.finish(&mut lock(&self.to));
        }
    }

    fn finish(&self, t: &mut Target) {
        if self.phase() == Phase::Gone {
            return;
        }
        // Whoever agrees in this moment does it after this.
        if self.hold.load(Ordering::SeqCst) {
            return self.set(Phase::Held);
        }
        let Some(f) = t.file.take() else { return };
        // What was set aside for more goes back.
        let _ = f.set_len(t.at);
        let name = lock(&self.s).name.clone();
        let r = helper::keep(&std::mem::take(&mut t.part), &name);
        let mut s = lock(&self.s);
        s.size = Some(t.at);
        self.got.store(t.at, Ordering::Relaxed);
        s.phase = match r {
            Ok(n) => {
                s.name = n;
                Phase::Done
            }
            Err(e) => Phase::Failed(trouble(e)),
        };
        drop(s);
        wake();
    }
    /// Makes the file, empty.
    fn open(&self, t: &mut Target, name: &str, size: Option<u64>) -> bool {
        (t.at, t.look) = (0, 0);
        t.twice.clear();
        self.got.store(0, Ordering::Relaxed);
        if let Some(f) = &t.file {
            t.fault = f.set_len(0).err().map(|e| Fault::Final(trouble(e)));
        } else {
            match helper::part(name, size.unwrap_or(0)) {
                Ok((f, p)) => (t.file, t.part) = (Some(f), p),
                Err(e) => t.fault = Some(Fault::Final(trouble(e))),
            }
            lock(&self.s).name = name.into();
        }
        t.size = size;
        t.fault.is_none()
    }
}

/// The one request whose answer is written to a file.
#[derive(Clone)]
pub struct Saver {
    load: Arc<Load>,
    no: u32,
    stop: Arc<AtomicBool>,
}
impl Saver {
    fn target(&self) -> Option<MutexGuard<'_, Target>> {
        Some(lock(&self.load.to)).filter(|_| self.load.run.load(Ordering::SeqCst) == self.no)
    }
    fn begin(&self, r: &Response) -> bool {
        let Some(mut t) = self.target() else { return false };
        t.begun = true;
        let plain = r.header("content-encoding").is_none_or(|e| matches!(e.trim(), "" | "identity")) || r.stays_packed();
        if r.status == 206 {
            let from = t.at - t.twice.len() as u64;
            let ok = plain && t.file.is_some() && range(r).is_some_and(|(a, _, all)| a == from && (all.is_none() || t.size.is_none() || all == t.size));
            if !ok {
                t.fault = Some(Fault::Changed);
            }
            return ok;
        }
        let (len, l) = (length(r), &self.load);
        let first = t.file.is_none();
        let name = if !first { String::new() } else if l.named.load(Ordering::Relaxed) { crate::net::file_name(&l.wish) } else { r.file_name(&l.wish) };
        // A weak tag only says that it looks the same.
        let tag = r.header("etag").map(str::trim).filter(|t| t.starts_with('"')).or(r.header("last-modified"));
        t.tag = tag.filter(|_| plain && l.from.again && r.header("accept-ranges").is_none_or(|a| !a.trim().eq_ignore_ascii_case("none"))).map(Into::into);
        let ok = l.open(&mut t, &name, len.filter(|_| plain));
        let mut s = lock(&l.s);
        (s.size, s.lasts) = (len, t.tag.is_some());
        drop(s);
        wake();
        ok
    }
    fn write(&self, mut b: &[u8], raw: usize) -> bool {
        let Some(mut t) = self.target() else { return false };
        let t = &mut *t;
        if t.file.is_none() {
            // Nobody has said anything about this one: a page has made it.
            let size = lock(&self.load.s).size;
            if !self.load.open(t, &crate::net::file_name(&self.load.wish), size) {
                return self.fail(t);
            }
        }
        if !t.twice.is_empty() {
            let n = b.len().min(t.twice.len());
            if b[..n] != t.twice[..n] {
                t.fault = Some(Fault::Changed);
                return false;
            }
            t.twice.drain(..n);
            b = &b[n..];
        }
        if t.size.is_some_and(|s| t.at + b.len() as u64 > s) {
            t.fault = Some(Fault::Changed);
            return self.fail(t);
        }
        let Some(f) = &t.file else { return false };
        if t.size.is_none() && t.at >= t.look {
            t.look = t.at + LOOK;
            if helper::space(f).is_some_and(|s| s < helper::SPARE) {
                t.fault = Some(Fault::Final("There is not enough room on the disk".into()));
                return false;
            }
        }
        if let Err(e) = write_all_at(&f, b, t.at) {
            t.fault = Some(Fault::Final(trouble(e)));
            return self.fail(t);
        }
        t.at += b.len() as u64;
        // Those that are packed for the way are measured by that.
        let packed = t.size.is_none() && lock(&self.load.s).size.is_some();
        let got = if packed { self.load.got.load(Ordering::Relaxed) + raw as u64 } else { t.at };
        self.load.got.store(got, Ordering::Relaxed);
        if self.load.from.url.is_empty() && Some(t.at) == t.size {
            self.load.finish(t);
        }
        true
    }
    /// For those that no request belongs to, whose end would say it.
    fn fail(&self, t: &mut Target) -> bool {
        if self.load.from.url.is_empty() {
            self.load.set(Phase::Failed(match t.fault.take() {
                Some(Fault::Final(e)) => e,
                _ => "The page has sent something else than it said".into(),
            }));
        }
        false
    }

    /// The request is over.
    pub fn end(&self, res: Result<Response, String>) {
        // Some answers come as a whole: errors, short ones out of the cache, and addresses that are the file.
        let whole = |r: &Response| r.status < 400 && !matches!(r.status, 204 | 205 | 304) && self.begin(r) && (r.body.chunks(1 << 20).all(|b| self.write(b, b.len())));
        let took = self.target().is_some_and(|t| t.begun);
        if let (Ok(r), false) = (&res, took) {
            whole(r);
        }
        let l = &self.load;
        let Some(mut t) = self.target() else { return };
        let missing = t.size.is_some_and(|s| t.at < s);
        match (t.fault.take(), res) {
            (Some(Fault::Final(e)), _) => l.set(Phase::Failed(e)),
            (Some(Fault::Changed), _) => self.anew(&mut t),
            (None, Ok(r)) if r.status == 416 && t.file.is_some() => {
                // All of it had arrived, or it has become shorter.
                let all = r.header("content-range").and_then(|c| c.split_once("*/")).and_then(|c| c.1.trim().parse::<u64>().ok());
                if all == Some(t.at) && !missing { l.finish(&mut t) } else { self.anew(&mut t) }
            }
            (None, Ok(r)) if r.status >= 400 => {
                let e = format!("The server has answered with error {}", r.status);
                let later = t.file.is_some() && (r.status >= 500 || matches!(r.status, 408 | 429));
                self.later(&t, e, later)
            }
            (None, Ok(r)) if !t.begun => l.set(Phase::Failed(format!("The server has answered with {} and no file", r.status))),
            // It may send less than it was asked for.
            (None, Ok(_)) if missing => self.later(&t, "The server has sent only a part of it".into(), true),
            (None, Ok(_)) => l.finish(&mut t),
            (None, Err(e)) => {
                let begun = t.file.is_some();
                let e = if e == BLOCKED { "The ad blocker does not allow this address".into() } else if begun { "The connection was lost".into() } else { e };
                self.later(&t, e, begun)
            }
        }
    }
    /// From the beginning, as what is here is of no use. Counts as a try, as it could go on like that forever.
    fn anew(&self, t: &mut Target) {
        (t.tag, t.at, t.size) = (None, 0, None);
        t.twice.clear();
        self.load.got.store(0, Ordering::Relaxed);
        self.later(t, "The file keeps changing at the server".into(), true)
    }
    /// Tries once more after a while, or gives up. That is up to the user if much would be lost.
    fn later(&self, t: &Target, e: String, may: bool) {
        let mut s = lock(&self.load.s);
        // Somebody has just stopped it.
        if self.load.run.load(Ordering::SeqCst) != self.no {
            return;
        }
        if t.at > s.tries.1 {
            s.tries.0 = 0;
        }
        s.tries.1 = t.at;
        let cheap = t.tag.is_some() || t.at < 10 << 20;
        s.phase = match PAUSES.get(s.tries.0) {
            Some(n) if may && cheap && self.load.from.again => Phase::Waits(Instant::now() + Duration::from_millis(n * if cfg!(test) { 5 } else { 1000 })),
            _ => Phase::Failed(e),
        };
        s.tries.0 += 1;
        drop(s);
        wake();
    }
}
impl Taker for Saver {
    fn head(&mut self, r: &Response) -> bool {
        self.begin(r)
    }
    fn body(&mut self, b: &[u8], raw: usize) -> bool {
        self.write(b, raw)
    }
    fn stop(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }
}

// ---------------------------------------------------------------- the list

struct Item {
    load: Arc<Load>,
    /// When it has begun, and the extension that wants it.
    at: f64,
    by: Option<String>,
    /// The page that wants it, by its tab.
    tab: u32,
    /// The user has to agree.
    held: bool,
    /// People have heard how it went.
    told: bool,
    /// Bytes in a second, and what there was when that was measured.
    speed: f64,
    seen: (Instant, u64),
}
#[derive(Default)]
pub struct Loads {
    list: Vec<Item>,
    news: bool,
    tick: Option<Instant>,
    /// People have heard that there are too many.
    full: bool,
    /// How many files have come for tabs that are not there, since the user has done something in a page.
    pub(super) stray: u32,
}
impl Loads {
    /// How many would be lost now, and whether any of them is under way.
    pub fn open(&self) -> (usize, bool) {
        let open = |p: &Phase| matches!(p, Phase::New | Phase::Runs | Phase::Paused | Phase::Waits(_) | Phase::Held);
        let l: Vec<Phase> = self.list.iter().map(|i| i.load.phase()).filter(open).collect();
        (l.len(), l.iter().any(|p| !matches!(p, Phase::Paused)))
    }
    pub fn news(&mut self) {
        self.news = true;
    }
    /// When to look again.
    pub fn due(&self) -> Option<Instant> {
        self.list.iter().filter_map(|i| match i.load.phase() {
            Phase::Runs => self.tick.map(|t| t + TICK),
            Phase::Waits(t) => Some(t),
            _ => None,
        }).min()
    }
}

impl Browser {
    pub(super) fn loads_start(&self) {
        let tx = self.tx.clone();
        let _ = WAKE.set(Box::new(move || drop(tx.send(Ev::Load))));
        let tx = Mutex::new(self.tx.clone());
        let _ = ASKS.set(Asker(Arc::new(move |l| drop(lock(&tx).send(Ev::Login(l))))));
    }
    /// Something is to be saved, for a tab.
    pub(super) fn download(&mut self, id: u32, url: String, name: String, body: Option<Arc<Vec<u8>>>) {
        let l = if let Some(b) = body {
            let l = Load::given(&name, b.len() as u64);
            *lock(&l.body) = Some(b);
            l
        } else {
            Load::new(Source { page: self.wants(id), url, again: true }, &name)
        };
        self.saving(id, l);
    }
    /// The page that asks for a file through a tab, as this process knows it by itself: the tab is not asked.
    /// Without one the request would count as the user's own, with all cookies of the site it goes to. So one
    /// that cannot be told for sure is a stranger to every site.
    fn wants(&self, id: u32) -> Option<Url> {
        // While another page is on its way, the address is that one's already.
        let page = self.get(id).filter(|t| t.coming.is_none()).and_then(|t| {
            let u = Url::parse(&t.url)?;
            match &t.live {
                Some(Page::Process(p)) if p.site().is_none_or(|s| *s != *outside::site(&u)) => None,
                Some(_) => Some(u),
                None => None,
            }
        });
        page.or_else(|| Url::parse("about:blank"))
    }
    /// A file has begun to arrive, or can.
    pub(super) fn saving(&mut self, id: u32, load: Arc<Load>) {
        let l = &mut self.loads;
        l.news = true;
        let waits = l.list.iter().filter(|i| i.held && i.tab == id).count();
        if l.open().0 >= MOST || waits >= HELD {
            load.cancel(false);
            if !std::mem::replace(&mut l.full, true) {
                self.toast("toast", "Download failed: too many at once");
            }
            return;
        }
        // Forgets the oldest of those that are done.
        while l.list.iter().filter(|i| i.told).count() > OLD {
            let i = l.list.iter().position(|i| i.told).unwrap();
            l.list.remove(i);
        }
        let held = self.saves_much(id);
        if held == Some(false) {
            return load.cancel(false);
        }
        let held = held.is_some();
        if !held {
            load.allow();
        } else if load.phase() != Phase::Runs || !load.from.url.is_empty() {
            // What a page has made would not come again. That stops when it is complete.
            load.pause();
        }
        let got = load.got.load(Ordering::Relaxed);
        self.loads.list.push(Item { load, at: now_ms(), by: None, tab: id, held, told: false, speed: 0., seen: (Instant::now(), got) });
        if held {
            self.ask_saving(id);
        }
    }
    /// Something is to be saved for an extension, which has the right to do that.
    pub(super) fn save_for(&mut self, s: Save) -> Option<u32> {
        if self.loads.open().0 >= MOST {
            return None;
        }
        let load = if let Some(b) = s.data {
            let l = Load::given(&s.name, b.len() as u64);
            *lock(&l.body) = Some(Arc::new(b));
            l
        } else {
            Load::new(Source { url: s.url, page: None, again: true }, &s.name)
        };
        load.named.store(s.named, Ordering::Relaxed);
        load.allow();
        let no = load.id;
        self.loads.list.push(Item { load, at: now_ms(), by: Some(s.by), tab: 0, held: false, told: false, speed: 0., seen: (Instant::now(), 0) });
        self.loads.news = true;
        Some(no)
    }
    /// All of them, for extensions.
    pub(super) fn loaded(&self) -> Vec<Loaded> {
        let dir = helper::downloads_dir();
        self.loads.list.iter().map(|i| {
            let s = lock(&i.load.s);
            let (state, error) = match &s.phase {
                Phase::Done => ("complete", ""),
                Phase::Failed(e) => ("interrupted", e.as_str()),
                _ => ("in_progress", ""),
            };
            Loaded {
                no: i.load.id, url: i.load.from.url.clone(), path: dir.join(&s.name).to_string_lossy().into_owned(), state, error: error.into(), paused: s.phase == Phase::Paused || i.held,
                got: i.load.got.load(Ordering::Relaxed), size: s.size, at: i.at, by: i.by.clone(),
            }
        }).collect()
    }
    /// The user has said whether a page may save more.
    pub(super) fn may_save(&mut self, id: u32, yes: bool) {
        self.loads.news = true;
        for i in self.loads.list.iter_mut().filter(|i| i.held && i.tab == id) {
            i.held = false;
            if yes {
                i.load.allow();
                let mut s = lock(&i.load.s);
                if s.phase == Phase::Paused {
                    s.phase = Phase::New;
                }
            } else {
                i.load.cancel(false);
            }
        }
    }

    pub(super) fn loads_turn(&mut self) {
        let now = Instant::now();
        let l = &mut self.loads;
        if l.list.is_empty() && !l.news || !l.news && l.due().is_none_or(|d| d > now) {
            return;
        }
        let (mut say, mut runs) = (vec![], l.list.iter().filter(|i| i.load.phase() == Phase::Runs).count());
        l.list.retain(|i| i.load.phase() != Phase::Gone);
        for i in &mut l.list {
            match i.load.phase() {
                Phase::New if runs < AT_ONCE && !i.held => {
                    runs += 1;
                    i.load.go();
                }
                Phase::Waits(t) if t <= now => i.load.go(),
                Phase::Done if !i.told => {
                    say.push(("download", format!("Saved {}", lock(&i.load.s).name)));
                    i.told = true;
                }
                Phase::Failed(e) if !i.told => {
                    say.push(("failed", format!("Download failed: {e}")));
                    i.told = true;
                }
                _ => {}
            }
            let (got, for_) = (i.load.got.load(Ordering::Relaxed), i.seen.0.elapsed());
            if for_ >= TICK / 2 {
                let v = got.saturating_sub(i.seen.1) as f64 / for_.as_secs_f64();
                i.speed = if i.speed == 0. { v } else { i.speed * 0.7 + v * 0.3 };
                i.seen = (now, got);
            }
        }
        l.full &= l.open().0 > 0;
        (l.news, l.tick) = (false, Some(now));
        let v: Vec<Json> = l.list.iter().rev().map(Item::json).collect();
        self.emit("ui:loads", v.into());
        say.into_iter().for_each(|(k, t)| self.toast(k, &t));
        if self.exts.hub.hears_loads() {
            self.exts(|h, b| h.loads(b));
        }
    }
    /// What the user does with them.
    pub(super) fn load_do(&mut self, what: &str, id: u32) {
        self.loads.news = true;
        if what == "clear" {
            return self.loads.list.retain(|i| !i.told);
        }
        if what == "forget" {
            return self.loads.list.retain(|i| !i.told || i.load.id != id);
        }
        let Some(i) = self.loads.list.iter_mut().find(|i| i.load.id == id) else { return };
        match what {
            "pause" => i.load.pause(),
            "go" if matches!(i.load.phase(), Phase::Paused | Phase::Failed(_) | Phase::Waits(_)) && !i.held => {
                i.told = false;
                (i.speed, i.seen) = (0., (Instant::now(), i.load.got.load(Ordering::Relaxed)));
                let mut s = lock(&i.load.s);
                (s.phase, s.tries.0) = (Phase::New, 0);
            }
            "cancel" => i.load.cancel(false),
            _ => {}
        }
    }
    /// Nothing is left behind.
    pub(super) fn loads_end(&mut self) {
        self.loads.list.drain(..).filter(|i| i.load.phase() != Phase::Done).for_each(|i| i.load.cancel(true));
    }
    /// `None` if a page may save one more file, or whether the user has to be asked: he may have said no.
    fn saves_much(&mut self, id: u32) -> Option<bool> {
        // Nobody can be asked about a tab that is gone, so there are no more than the free ones for all of them.
        if self.get(id).is_none() {
            self.loads.stray += 1;
            return (self.loads.stray > FREE).then_some(false);
        }
        let t = &mut self.get_mut(id)?.told;
        t.saves += 1;
        if t.saves > FREE && t.saver != Some(true) { Some(t.saver.is_none()) } else { None }
    }
}
impl Item {
    /// For the interface.
    fn json(&self) -> Json {
        let s = lock(&self.load.s);
        let host = Url::parse(&self.load.from.url).map_or(String::new(), |u| u.host_port());
        let (state, text) = match &s.phase {
            _ if self.held => ("held", ""),
            Phase::New => ("new", ""),
            Phase::Runs => ("runs", ""),
            Phase::Paused => ("paused", ""),
            Phase::Waits(_) => ("waits", ""),
            Phase::Held => ("held", ""),
            Phase::Failed(e) => ("failed", e.as_str()),
            Phase::Done | Phase::Gone => ("done", ""),
        };
        obj! {
            "id": self.load.id as f64, "name": s.name.as_str(), "host": host, "state": state, "text": text, "got": self.load.got.load(Ordering::Relaxed) as f64,
            "size": s.size.map_or(Json::Null, |n| (n as f64).into()), "speed": self.speed, "lasts": s.lasts, "again": self.load.from.again,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{Shutdown, TcpListener};

    /// Bytes that depend on their place.
    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }
    /// The answer to a request, given its path, its headers and how many have come for that path before,
    /// and how much of it is sent before the server hangs up.
    type Answer = fn(&str, &str, usize) -> (Vec<u8>, usize);
    fn server(f: Answer) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let (s, seen) = (s.unwrap(), seen.clone());
                std::thread::spawn(move || {
                    let (mut r, mut h) = (BufReader::new(&s), String::new());
                    while !h.ends_with("\r\n\r\n") {
                        if r.read_line(&mut h).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let path = h.split(' ').nth(1).unwrap().to_string();
                    let n = {
                        let mut l = seen.lock().unwrap();
                        l.push(path.clone());
                        l.iter().filter(|p| **p == path).count() - 1
                    };
                    let (b, cut) = f(&path, &h, n);
                    let _ = (&s).write_all(&b[..cut.min(b.len())]);
                    let _ = s.shutdown(Shutdown::Both);
                });
            }
        });
        at
    }
    fn say(status: &str, head: &str, body: &[u8]) -> Vec<u8> {
        [format!("HTTP/1.1 {status}\r\nConnection: close\r\n{head}\r\n").as_bytes(), body].concat()
    }
    fn header<'a>(h: &'a str, k: &str) -> Option<&'a str> {
        h.lines().find_map(|l| l.split_once(": ").filter(|(n, _)| n.eq_ignore_ascii_case(k)).map(|l| l.1.trim()))
    }
    /// A good server: says so many bytes, has ranges.
    fn good(h: &str, all: &[u8], tag: &str) -> Vec<u8> {
        let from = header(h, "range").and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok()).filter(|_| header(h, "if-range") == Some(tag));
        match from {
            Some(a) => say("206 Partial Content", &format!("ETag: {tag}\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{}/{}\r\n", all.len() - a, all.len() - 1, all.len()), &all[a..]),
            None => say("200 OK", &format!("ETag: {tag}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n", all.len()), all),
        }
    }
    fn helper() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let d = helper::downloads_dir().join("profile");
            // It is named after the process, and an earlier one can have had the same number.
            let _ = std::fs::remove_dir_all(helper::downloads_dir());
            std::fs::create_dir_all(&d).unwrap();
            helper::start(helper::Setup { dir: d, urls: vec![], folders: vec![], exts: vec![], listen: false }, false).unwrap();
        });
    }
    fn load(url: &str) -> Arc<Load> {
        helper();
        Load::new(Source { url: url.into(), page: None, again: true }, "")
    }
    /// Does what the browser does, until it is over.
    fn run(l: &Arc<Load>) -> Result<Vec<u8>, String> {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            match l.phase() {
                Phase::New => l.go(),
                Phase::Waits(t) if t <= Instant::now() => l.go(),
                Phase::Done => return Ok(std::fs::read(helper::downloads_dir().join(&lock(&l.s).name)).unwrap()),
                Phase::Failed(e) => return Err(e),
                Phase::Paused | Phase::Held => return Err(format!("{:?}", l.phase())),
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        panic!("it takes too long")
    }
    fn there(n: &str) -> bool {
        helper::downloads_dir().join(n).exists()
    }

    #[test]
    fn servers_of_all_kinds() {
        const N: usize = 300_000;
        let at = server(|path, h, n| {
            let all = data(N);
            let whole = usize::MAX;
            let len = format!("Content-Length: {N}\r\n");
            match path {
                "/good.bin" => (good(h, &all, "\"1\""), whole),
                // It breaks off twice, and goes on where it was.
                "/breaks.bin" => (good(h, &all, "\"1\""), if n < 2 { 120_000 } else { whole }),
                "/date.bin" => match header(h, "if-range") {
                    None => (say("200 OK", &format!("{len}Last-Modified: Tue, 01 Dec 2026 10:00:00 GMT\r\n"), &all), 100_000),
                    Some(d) => {
                        assert_eq!(d, "Tue, 01 Dec 2026 10:00:00 GMT");
                        let a: usize = header(h, "range").unwrap()[6..].trim_end_matches('-').parse().unwrap();
                        (say("206 Partial Content", &format!("Content-Range: bytes {a}-{}/{N}\r\n", N - 1), &all[a..]), whole)
                    }
                },
                // It has no ranges, or does as if.
                "/none.bin" => (say("200 OK", &format!("{len}ETag: \"1\"\r\n"), &all), if n < 1 { 200_000 } else { whole }),
                "/start.bin" => (if n == 1 { say("206 Partial Content", &format!("Content-Range: bytes 0-{}/{N}\r\n", N - 1), &all) } else { good(h, &all, "\"1\"") }, if n < 1 { 200_000 } else { whole }),
                // It says that this is the right part, and sends another one.
                "/lies.bin" => (if n == 1 { good(h, &[&all[1000..], &all[..1000]].concat(), "\"1\"") } else { good(h, &all, "\"1\"") }, if n < 1 { 200_000 } else { whole }),
                // There is a new one meanwhile.
                "/new.bin" => if n == 0 { (good(h, &vec![1; N + 5000], "\"old\""), 200_000) } else { (good(h, &all, "\"new\""), whole) },
                // Smaller parts than asked for.
                "/crumbs.bin" => match header(h, "range") {
                    None => (good(h, &all, "\"1\""), 50_000),
                    Some(r) => {
                        let a: usize = r[6..].trim_end_matches('-').parse().unwrap();
                        let z = (a + 90_000).min(N);
                        (say("206 Partial Content", &format!("Content-Length: {}\r\nContent-Range: bytes {a}-{}/{N}\r\n", z - a, z - 1), &all[a..z]), whole)
                    }
                },
                "/open.bin" => (say("200 OK", "", &all), whole),
                "/chunks.bin" => (say("200 OK", "Transfer-Encoding: chunked\r\n", &[format!("{N:x}\r\n").as_bytes(), &all, b"\r\n0\r\n\r\n"].concat()), whole),
                // The length is wrong every time.
                "/long.bin" => (say("200 OK", &format!("Content-Length: {}\r\n", N + 1000), &all), whole),
                "/huge.bin" => (say("200 OK", "Content-Length: 1125899906842624\r\n", &all), whole),
                "/busy.bin" => if n == 1 { (say("503 Busy", "Content-Length: 4\r\n", b"wait"), whole) } else { (good(h, &all, "\"1\""), if n < 1 { 200_000 } else { whole }) },
                "/empty.bin" => (say("200 OK", "Content-Length: 0\r\n", b""), whole),
                _ => (say("404 No", "Content-Length: 4\r\n", b"none"), whole),
            }
        });
        for p in ["good", "breaks", "date", "none", "start", "lies", "new", "crumbs", "open", "chunks", "busy"] {
            let l = load(&format!("{at}/{p}.bin"));
            let r = run(&l);
            assert!(r.as_ref().is_ok_and(|b| *b == data(N)), "{p}: {:?}", r.map(|b| b.len()));
            assert!(!there(&format!("{p}.bin.part")), "{p}");
        }
        assert_eq!(run(&load(&format!("{at}/empty.bin"))).unwrap(), b"");
        // It never writes over what is there.
        let l = load(&format!("{at}/good.bin"));
        run(&l).unwrap();
        assert_eq!(lock(&l.s).name, "good (1).bin");
        assert!(run(&load(&format!("{at}/missing"))).unwrap_err().contains("404"));
        let e = run(&load(&format!("{at}/huge.bin"))).unwrap_err();
        assert!(e.contains("room"), "{e}");
        assert!(!there("huge.bin.part") && !there("huge.bin"));
        // What is not complete is never called by its name, and goes away when nobody wants it.
        let l = load(&format!("{at}/long.bin"));
        assert_eq!(run(&l).unwrap_err(), "The connection was lost");
        assert!(there("long.bin.part") && !there("long.bin"));
        l.cancel(true);
        assert!(!there("long.bin.part"));
    }

    #[test]
    fn only_files() {
        // The link of a certificate warning is for the tab that shows the warning. Here it is never asked for.
        let e = run(&load(&format!("graviton-cert:{}", "a".repeat(64)))).unwrap_err();
        assert!(e.contains("unsupported scheme"), "{e}");
    }

    #[test]
    fn packed_ones() {
        let at = server(|path, _, _| {
            let text = b"The same line again and again.\n".repeat(3000);
            let z = miniz_oxide::deflate::compress_to_vec(&text, 6);
            let gz = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &z, &[0; 8]].concat();
            let ty = if path.ends_with("gz") { "application/gzip" } else { "text/plain" };
            (say("200 OK", &format!("Content-Type: {ty}\r\nContent-Encoding: gzip\r\nETag: \"1\"\r\nContent-Length: {}\r\n", gz.len()), &gz), usize::MAX)
        });
        // A file that is packed itself is what people want, and all others as they are.
        assert_eq!(run(&load(&format!("{at}/a.tar.gz"))).unwrap()[..2], [0x1f, 0x8b]);
        let l = load(&format!("{at}/a.txt"));
        assert_eq!(run(&l).unwrap(), b"The same line again and again.\n".repeat(3000));
        // Nobody can say where to go on in the middle of one that is unpacked here.
        assert!(!lock(&l.s).lasts);
    }

    #[test]
    fn stopping_and_going_on() {
        static SENT: AtomicU64 = AtomicU64::new(0);
        let at = server(|_, h, n| {
            if n > 0 {
                SENT.store(header(h, "range").map_or(0, |r| r[6..].trim_end_matches('-').parse().unwrap()), Ordering::SeqCst);
            }
            // The first time it is slow, as it hangs up only after a while.
            (good(h, &data(3_000_000), "\"1\""), if n == 0 { 2_000_000 } else { usize::MAX })
        });
        let l = load(&format!("{at}/pause.bin"));
        l.go();
        while l.got.load(Ordering::Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        l.pause();
        assert_eq!(l.phase(), Phase::Paused);
        std::thread::sleep(Duration::from_millis(50));
        let got = l.got.load(Ordering::Relaxed);
        assert!(got <= 2_000_000 && there("pause.bin.part"));
        lock(&l.s).phase = Phase::New;
        assert_eq!(run(&l).unwrap(), data(3_000_000));
        assert_eq!(SENT.load(Ordering::SeqCst), got - TWICE.min(got));
        // What is still on its way does no harm to one that has been given up.
        let l = load(&format!("{at}/cancel.bin"));
        l.go();
        while l.got.load(Ordering::Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        l.cancel(true);
        std::thread::sleep(Duration::from_millis(50));
        assert!(l.phase() == Phase::Gone && !there("cancel.bin.part") && !there("cancel.bin"));
    }

    #[test]
    fn what_pages_have_made() {
        helper();
        let l = Load::given("a/../b\u{202e}.txt", 6);
        let s = l.sink();
        assert!(s.write(b"abc", 3) && s.write(b"def", 3));
        // It is complete, but nobody has agreed.
        assert!(l.phase() == Phase::Held && !there("a_b.txt"));
        l.allow();
        assert_eq!(run(&l).unwrap(), b"abcdef");
        // More than it has said.
        let l = Load::given("more.txt", 3);
        l.allow();
        assert!(!l.sink().write(b"abcd", 4) && !there("more.txt"));
        l.cancel(true);
        assert!(!there("more.txt.part"));
        for b in [vec![], data(3 << 20)] {
            let l = Load::given("whole.bin", b.len() as u64);
            *lock(&l.body) = Some(Arc::new(b.clone()));
            l.allow();
            assert_eq!(run(&l).unwrap(), b);
        }
    }
}
