//! Service workers: scripts of a site that stand between its pages and the network, also when no page is there any more.
//! All of them are looked after here, in the browser's process. Each runs in a process of its own that belongs to
//! its site, or on a thread where tabs have none either.
//!
//! What pages and workers say comes from processes that are not to be trusted. A document or worker is only known as
//! the one with this number of that process, so nobody can speak for another. Which addresses a process has pages of
//! has been looked at before (`apart/outside.rs`).
mod jobs;
mod ports;
mod run;
mod shown;
mod store;
pub mod talk;
#[cfg(test)]
mod tests;

#[cfg(any(target_os = "linux", windows))]
pub use run::moved_in;
pub use shown::{front, noticed, set_shell, Want};

use crate::json::Json;
use crate::net::csp::Guard;
use crate::net::pieces::Pieces;
use crate::net::url::Url;
use crate::net::{Request, Response};
use crate::obj;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use talk::{number, By, Kind, Reply, Say, Tell, OPAQUE, OWN, SORT};

/// The other end of a process: how to say something to it.
pub type Sink = Box<dyn Fn(Tell, Option<Arc<Vec<u8>>>) + Send>;
/// A document or worker: the process, and its number there.
type Who = (u32, u32);
type Bytes = Arc<Vec<u8>>;
/// What a script does wrong: the name of the error and its text.
type Wrong = (String, String);

/// What an origin can have, and what can wait there.
const REGS: usize = 200;
const WAITING: usize = 200;
/// What can be on its way through workers at the same time, for all together.
const EVENTS: usize = 20_000;
const CLIENTS: usize = 20_000;
/// The same for one process.
const EACH: usize = 2000;
/// So many bytes can wait for workers.
const LOAD: usize = 512 << 20;
/// A larger body goes to the server without the worker.
const BODY: u64 = 64 << 20;
/// A worker without work ends after this.
const IDLE: Duration = Duration::from_secs(30);
/// So long it may take for one thing.
const LONG: Duration = Duration::from_secs(300);
/// A new script is asked for so long after a page has been opened.
const SOON: Duration = Duration::from_secs(1);
/// A script has to be asked for again after this, whatever the server has said.
const DAY: f64 = 86_400_000.;
/// Numbers of workers. Those of documents are below.
const RUNS: u32 = 0x8000_0000;

/// The name of an error that says: ask the server.
pub const NOBODY: &str = "no service worker";

/// Whether tabs have processes of their own, so that workers get them too.
pub static APART: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Parsed,
    Installing,
    Installed,
    Activating,
    Activated,
    Redundant,
}
impl State {
    fn name(self) -> &'static str {
        ["parsed", "installing", "installed", "activating", "activated", "redundant"][self as usize]
    }
}
/// When scripts may come out of the cache as they are looked through for changes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Via {
    Imports,
    All,
    None,
}
impl Via {
    const ALL: [(&str, Via); 3] = [("imports", Via::Imports), ("all", Via::All), ("none", Via::None)];
    fn of(s: &str) -> Via {
        Via::ALL.iter().find(|v| v.0 == s).map_or(Via::Imports, |v| v.1)
    }
    fn name(self) -> &'static str {
        Via::ALL.iter().find(|v| v.1 == self).unwrap().0
    }
}

/// A part of a site with its workers.
struct Reg {
    no: u32,
    scope: Url,
    via: Via,
    active: Option<u32>,
    waiting: Option<u32>,
    installing: Option<u32>,
    /// When the server was last asked for the script, in milliseconds since 1970.
    checked: f64,
    /// Pages are asked for while the worker starts, with this in a header.
    preload: bool,
    header: String,
    /// It has been taken back, and only goes on for the pages that have it.
    gone: bool,
    /// The server is going to be asked for the script.
    soon: bool,
}
impl Reg {
    /// Whether scripts may know of it. It is only being tried out as long as it has no worker.
    fn told(&self) -> bool {
        !self.gone && self.active.or(self.waiting).or(self.installing).is_some()
    }
}
/// A worker: one version of the script of a registration.
struct Ver {
    no: u32,
    reg: u32,
    url: Url,
    module: bool,
    state: State,
    /// The script itself and all that it has imported.
    scripts: Vec<(String, Arc<Response>)>,
    /// Those that could not be had as it was being looked for changes.
    lost: Vec<String>,
    /// Those that it has asked for while it was getting ready.
    used: HashSet<String>,
    /// They are complete: what is not in there does not come from the server any more.
    whole: bool,
    /// Whether it listens to requests.
    fetches: bool,
    skip: bool,
    run: Option<u32>,
    /// What it still has to do, in order.
    todo: VecDeque<u32>,
}
/// A worker that is running.
struct Run {
    ver: u32,
    who: Who,
    up: bool,
    /// Who waits for it to be up.
    wait: Vec<Box<dyn FnOnce(Result<(), Wrong>) + Send>>,
    /// How many events it has.
    busy: usize,
    since: Instant,
    own: Option<run::Own>,
}
type Done = Box<dyn FnOnce(&mut Hub, Result<Json, String>) + Send>;
/// Something that a worker has to do.
struct Event {
    ver: u32,
    what: Json,
    data: Option<Bytes>,
    /// The process that has sent it, and the tickets of the ends of channels that come along.
    ports: (u32, Vec<f64>),
    sent: bool,
    since: Instant,
    done: Option<Done>,
    /// For a request.
    asked: Option<Arc<Mutex<Ask>>>,
    cancel: Option<Arc<AtomicBool>>,
}
/// A request that a worker answers.
struct Ask {
    back: Option<Back>,
    pieces: Option<Arc<Pieces>>,
    head: Option<Response>,
    body: Vec<u8>,
    url: Url,
    /// What the page has ruled out.
    guard: Option<Arc<Guard>>,
    /// For a document or the script of a worker.
    new: bool,
    by: By,
}
type Back = Box<dyn FnOnce(Got) + Send>;
/// What comes of asking for something.
pub enum Got {
    /// Nobody here cares, or none was asked at all.
    Pass,
    None,
    No(String),
    With(Response),
}

/// A document or worker that can have a service worker.
struct Client {
    uid: String,
    url: Url,
    /// What it says its address is, if that is not one of a server.
    name: String,
    kind: Kind,
    held: Option<u32>,
    visible: bool,
    focused: bool,
    /// It is there. Before, only its address is on the way.
    here: bool,
    since: Instant,
    /// The registrations that its scripts know.
    knows: HashSet<u32>,
    /// Questions for `ready` without an answer yet.
    ready: Vec<f64>,
    /// What came for it before it was there.
    mail: Vec<(String, Option<Bytes>)>,
}

type After = Box<dyn FnOnce() + Send>;
#[derive(Default)]
pub struct Hub {
    dir: Option<PathBuf>,
    read: bool,
    last: u32,
    peers: HashMap<u32, Sink>,
    clients: HashMap<Who, Client>,
    regs: BTreeMap<u32, Reg>,
    vers: BTreeMap<u32, Ver>,
    runs: HashMap<u32, Run>,
    events: HashMap<u32, Event>,
    /// What is to be done for a scope, one after the other.
    jobs: HashMap<String, VecDeque<jobs::Job>>,
    later: Vec<(Instant, Box<dyn FnOnce(&mut Hub) + Send>)>,
    ticks: bool,
    /// How many bytes wait for workers.
    load: usize,
    /// The channels between processes.
    ways: ports::Ways,
    /// The window of the browser.
    shell: Option<shown::Shell>,
    notes: Vec<shown::Note>,
    /// The registrations of which the user has just clicked on a notice.
    clicks: HashMap<u32, Instant>,
    /// Origins with a document that may come to the front.
    fronts: Vec<(String, Instant)>,
    hopes: Vec<shown::Hope>,
    /// What is to be done without holding on to all this.
    after: Vec<After>,
}
static HUB: Mutex<Option<Hub>> = Mutex::new(None);

/// Does something here, and then what must not wait for others that want the same.
fn with<T>(f: impl FnOnce(&mut Hub) -> T) -> T {
    let mut l = HUB.lock().unwrap_or_else(|e| e.into_inner());
    let h = l.get_or_insert_with(Hub::default);
    if !h.read {
        h.read = true;
        h.load();
    }
    let r = f(h);
    let after = std::mem::take(&mut h.after);
    drop(l);
    after.into_iter().for_each(|a| a());
    r
}

/// Where workers are kept. Without this they are only in memory.
pub fn set_dir(d: PathBuf) {
    let mut l = HUB.lock().unwrap_or_else(|e| e.into_inner());
    l.get_or_insert_with(Hub::default).dir = Some(d);
}
/// The user has cleared what sites have stored.
pub fn clear() {
    with(|h| h.clear());
}
/// All workers end: the browser does.
pub fn end() {
    with(|h| {
        h.vers.values_mut().for_each(|v| v.todo.clear());
        let l: Vec<u32> = h.runs.keys().copied().collect();
        l.into_iter().for_each(|r| h.stop(r, "the browser ends"));
    });
}

fn now() -> f64 {
    UNIX_EPOCH.elapsed().map_or(0., |d| d.as_millis() as f64)
}
fn wrong(name: &str, text: impl Into<String>) -> Wrong {
    (name.into(), text.into())
}
/// A number that nobody can guess, as pages see it.
fn uid() -> String {
    let mut b = crate::crypto::random(16);
    (b[6], b[8]) = (b[6] & 15 | 64, b[8] & 63 | 128);
    let t: String = b.iter().map(|b| format!("{b:02x}")).collect();
    [&t[..8], &t[8..12], &t[12..16], &t[16..20], &t[20..]].join("-")
}
/// Workers are for what nobody on the way can have changed.
fn fits(u: &Url) -> bool {
    u.is_http() && u.is_secure()
}

// ---------------------------------------------------------------- processes

/// A process can be talked to from now on. The one that all this is in has the number 0.
pub fn join(to: Sink) -> u32 {
    static LAST: AtomicU32 = AtomicU32::new(1);
    let no = LAST.fetch_add(1, Ordering::Relaxed);
    with(|h| h.peers.insert(no, to));
    no
}
/// The pages of this process itself.
pub fn join_here(to: Sink) {
    with(|h| h.peers.insert(0, to));
}
pub fn leave(peer: u32) {
    with(|h| {
        h.peers.remove(&peer);
        h.ways.leave(peer);
        let l: Vec<u32> = h.runs.iter().filter(|r| r.1.who.0 == peer).map(|r| *r.0).collect();
        l.into_iter().for_each(|r| h.stop(r, "the service worker has ended"));
        let l: Vec<Who> = h.clients.keys().filter(|c| c.0 == peer).copied().collect();
        for c in l {
            h.lose(c);
            h.has_gone(c);
        }
    });
}

/// A document that was on its way comes from another site.
pub fn let_go(by: &By) {
    with(|h| {
        h.lose((by.peer, by.client));
        h.has_come((by.peer, by.client), false);
    });
    let who = (by.peer, by.client);
    with(|h| h.tell(who, Tell::Seat { id: who.1, held: String::new() }, None));
}

/// Something that a process says.
pub fn hear(peer: u32, m: Say, data: Vec<u8>) {
    match m {
        Say::Client { id, url, kind, from, bare } => with(|h| h.arrive((peer, id), url, kind, from, bare)),
        Say::State { id, visible, focused } => with(|h| {
            if let Some(c) = h.clients.get_mut(&(peer, id)) {
                (c.visible, c.focused) = (visible, focused);
            }
        }),
        Say::Gone(id) => with(|h| {
            h.lose((peer, id));
            h.has_gone((peer, id));
        }),
        Say::Ask { id, what, ports } => {
            let Some(j) = crate::json::parse(&what) else { return };
            with(|h| h.asked((peer, id), j, data, ports));
        }
        Say::Note { id, what, icon } => {
            let Some(j) = crate::json::parse(&what) else { return };
            with(|h| h.note((peer, id), j, icon, data));
        }
        Say::Answer { run, ev, res } => with_ask(peer, run, ev, |a| a.head(res)),
        Say::Part { run, ev, last } => with_ask(peer, run, ev, |a| a.part(data, last)),
        Say::Port { key, ports } => with(|h| h.port(peer, key, ports, data)),
        Say::PortJoin(a, b) => with(|h| h.ways.join(peer, a, b)),
        Say::PortEnd(key) => with(|h| h.port_end(peer, key)),
    }
}
/// The request that is the event `ev` of this worker.
fn with_ask(peer: u32, run: u32, ev: u32, f: impl FnOnce(&mut Ask) -> Option<After>) {
    let a = with(|h| {
        let r = h.runs.get(&run).filter(|r| r.who.0 == peer)?;
        h.events.get(&ev).filter(|e| e.ver == r.ver)?.asked.clone()
    });
    // Whoever gets it may want something of us again.
    let after = a.and_then(|a| f(&mut a.lock().unwrap()));
    after.into_iter().for_each(|a| a());
}

impl Hub {
    fn number(&mut self) -> u32 {
        self.last = self.last.wrapping_add(1) % RUNS;
        self.last.max(1)
    }
    fn tell(&self, who: Who, m: Tell, data: Option<Bytes>) {
        if let Some(p) = self.peers.get(&who.0) {
            p(m, data);
        }
    }
    fn news(&mut self, who: Who, what: Json, data: Option<Bytes>) {
        let what = what.to_string();
        match self.clients.get_mut(&who) {
            Some(c) if !c.here => {
                if c.mail.len() < 1000 {
                    c.mail.push((what, data));
                }
            }
            _ => self.tell(who, Tell::News { id: who.1, what }, data),
        }
    }
    /// The answer to a question of a script.
    fn did(&mut self, who: Who, ask: f64, r: Result<Json, Wrong>) {
        // It has got one of its own.
        if r.as_ref().is_err_and(|e| e.0.is_empty()) {
            return;
        }
        self.news(who, match r {
            Ok(j) => obj! { "is": "did", "ask": ask, "ok": j },
            Err((name, text)) => obj! { "is": "did", "ask": ask, "name": name, "text": text },
        }, None);
    }

    // ---------------------------------------------------------------- documents

    /// The registration for an address: the one with the longest scope.
    fn find(&self, u: &Url) -> Option<u32> {
        if !fits(u) {
            return None;
        }
        let (origin, t) = (u.origin(), u.without_fragment().to_string());
        let fit = |r: &&Reg| !r.gone && t.starts_with(&r.scope.to_string()) && r.scope.origin() == origin;
        self.regs.values().filter(fit).max_by_key(|r| r.scope.to_string().len()).map(|r| r.no)
    }
    fn active(&self, reg: u32) -> Option<&Ver> {
        self.vers.get(&self.regs.get(&reg)?.active?)
    }
    /// Tells a document who its worker is. `new`: that has changed, and its scripts hear of it.
    fn seat(&mut self, who: Who, new: bool) {
        let Some(c) = self.clients.get_mut(&who) else { return };
        let held = c.held;
        c.knows.extend(held);
        let ver = held.and_then(|r| self.active(r)).map(|v| v.no);
        let held = match (held.and_then(|r| self.about(r)), ver) {
            (Some(reg), Some(no)) => obj! { "reg": reg, "no": no as usize }.to_string(),
            _ => String::new(),
        };
        self.tell(who, Tell::Seat { id: who.1, held }, None);
        if new {
            self.news(who, obj! { "is": "held" }, None);
        }
    }
    fn arrive(&mut self, who: Who, url: Url, kind: Kind, from: u32, bare: bool) {
        if who.1 >= RUNS || !self.clients.contains_key(&who) && !self.room(who.0) {
            return;
        }
        let maker = self.clients.get(&(who.0, from)).filter(|_| from > 0 && from != who.1).map(|c| (c.held, c.url.clone()));
        // One that has no address of its own is a part of the one that has made it.
        let (url, own, name) = match &maker {
            Some((_, u)) if !url.is_http() => (u.clone(), false, if url.scheme == "about" || url.origin() == u.origin() { url.to_string() } else { String::new() }),
            _ => (url, true, String::new()),
        };
        if !fits(&url) {
            return self.has_come(who, true);
        }
        let known = self.clients.get(&who).filter(|c| c.url.origin() == url.origin()).map(|c| c.held);
        let held = match known {
            _ if bare => None,
            Some(h) => h,
            None if !own => maker.and_then(|m| m.0),
            None => self.find(&url).filter(|r| self.active(*r).is_some()),
        }.filter(|r| self.regs.get(r).is_some_and(|r| r.scope.origin() == url.origin()));
        let c = self.clients.entry(who).or_insert_with(|| Client::new(url.clone(), kind));
        let was = std::mem::replace(&mut c.held, held);
        (c.url, c.name, c.kind, c.here) = (url, name, kind, true);
        let mail = std::mem::take(&mut c.mail);
        if known.is_none() || was != held {
            self.seat(who, false);
        }
        mail.into_iter().for_each(|(what, data)| self.tell(who, Tell::News { id: who.1, what }, data));
        was.filter(|_| was != held).into_iter().for_each(|r| self.left(r));
        self.has_come(who, true);
    }
    /// Whether a process can have another document.
    fn room(&self, peer: u32) -> bool {
        self.clients.len() < CLIENTS && self.clients.keys().filter(|c| c.0 == peer).count() < EACH
    }
    fn lose(&mut self, who: Who) {
        if let Some(r) = self.clients.remove(&who).and_then(|c| c.held) {
            self.left(r);
        }
    }
    /// A document that had this registration has gone.
    fn left(&mut self, reg: u32) {
        if self.clients.values().any(|c| c.held == Some(reg)) {
            return;
        }
        if self.regs.get(&reg).is_some_and(|r| r.gone) {
            self.drop_reg(reg);
        } else {
            self.advance(reg);
        }
    }

    // ---------------------------------------------------------------- what scripts see

    fn about_ver(&self, no: Option<u32>) -> Json {
        no.and_then(|n| self.vers.get(&n)).map_or(Json::Null, |v| obj! { "no": v.no as usize, "url": v.url.to_string(), "state": v.state.name() })
    }
    fn about(&self, reg: u32) -> Option<Json> {
        let r = self.regs.get(&reg)?;
        Some(obj! {
            "reg": reg as usize, "scope": r.scope.to_string(), "via": r.via.name(),
            "active": self.about_ver(r.active), "waiting": self.about_ver(r.waiting), "installing": self.about_ver(r.installing),
        })
    }
    /// The same for somebody who hears of all changes from now on.
    fn show(&mut self, who: Who, reg: u32) -> Json {
        if let Some(c) = self.clients.get_mut(&who) {
            c.knows.insert(reg);
        }
        self.about(reg).unwrap_or(Json::Null)
    }
    /// Everybody who knows a registration: documents, and its own workers.
    fn fans(&self, reg: u32) -> Vec<Who> {
        let docs = self.clients.iter().filter(|c| c.1.knows.contains(&reg)).map(|c| *c.0);
        docs.chain(self.runs.values().filter(|r| self.vers.get(&r.ver).is_some_and(|v| v.reg == reg)).map(|r| r.who)).collect()
    }
    fn say_all(&mut self, reg: u32, what: Json) {
        for w in self.fans(reg) {
            self.news(w, what.clone(), None);
        }
    }
    fn changed(&mut self, reg: u32) {
        if let Some(a) = self.about(reg) {
            self.say_all(reg, obj! { "is": "reg", "reg": a });
        }
    }
    fn turn(&mut self, ver: u32, to: State) {
        let Some(v) = self.vers.get_mut(&ver).filter(|v| v.state != to) else { return };
        v.state = to;
        let reg = v.reg;
        self.say_all(reg, obj! { "is": "state", "no": ver as usize, "state": to.name() });
    }

    // ---------------------------------------------------------------- from one worker to the next

    /// The waiting worker takes over as soon as nobody has the old one any more, or if it does not want to wait.
    fn advance(&mut self, reg: u32) {
        let Some(r) = self.regs.get(&reg) else { return };
        let (Some(next), old) = (r.waiting, r.active) else { return };
        if let Some(o) = old.and_then(|o| self.vers.get(&o)) {
            let used = self.clients.values().any(|c| c.held == Some(reg));
            if o.state == State::Activating || used && !self.vers.get(&next).is_some_and(|v| v.skip) || self.busy(o.no) {
                return;
            }
        }
        if let Some(o) = old {
            self.retire(o);
        }
        let r = self.regs.get_mut(&reg).unwrap();
        (r.active, r.waiting) = (Some(next), None);
        self.changed(reg);
        self.turn(next, State::Activating);
        let l: Vec<Who> = self.clients.iter().filter(|c| c.1.held == Some(reg)).map(|c| *c.0).collect();
        l.into_iter().for_each(|w| self.seat(w, true));
        self.answer_ready(reg);
        self.fire(next, obj! { "type": "activate" }, None, Box::new(move |h, _| {
            // Whatever comes of it.
            if h.vers.get(&next).is_some_and(|v| v.state == State::Activating) {
                h.turn(next, State::Activated);
                h.save();
                h.pump(next);
                h.advance(reg);
            }
        }));
        self.save();
    }
    /// Those that wait for `ready` have it now.
    fn answer_ready(&mut self, reg: u32) {
        let l: Vec<Who> = self.clients.iter().filter(|c| !c.1.ready.is_empty() && self.find(&c.1.url) == Some(reg)).map(|c| *c.0).collect();
        for w in l {
            let j = self.show(w, reg);
            let asks = self.clients.get_mut(&w).map(|c| std::mem::take(&mut c.ready)).unwrap_or_default();
            asks.into_iter().for_each(|a| self.did(w, a, Ok(j.clone())));
        }
    }
    /// Whether a worker has something to do that is not about itself.
    fn busy(&self, ver: u32) -> bool {
        self.events.values().any(|e| e.ver == ver && e.what.s("type") != "activate")
    }
    /// A worker is not needed any more.
    fn retire(&mut self, ver: u32) {
        self.turn(ver, State::Redundant);
        if let Some(r) = self.vers.get(&ver).and_then(|v| v.run) {
            self.stop(r, "the service worker has been replaced");
        }
        self.vers.remove(&ver);
        self.forget(ver);
    }
    /// The end of a registration.
    fn drop_reg(&mut self, reg: u32) {
        let Some(r) = self.regs.get_mut(&reg) else { return };
        r.gone = true;
        let l = [r.installing.take(), r.waiting.take(), r.active.take()];
        self.changed(reg);
        l.into_iter().flatten().for_each(|v| self.retire(v));
        self.end_notes(reg);
        self.clicks.remove(&reg);
        self.regs.remove(&reg);
        self.save();
    }
    fn clear(&mut self) {
        let l: Vec<u32> = self.regs.keys().copied().collect();
        for c in self.clients.values_mut() {
            c.held = None;
        }
        let l2: Vec<Who> = self.clients.keys().copied().collect();
        l2.into_iter().for_each(|w| self.seat(w, false));
        l.into_iter().for_each(|r| self.drop_reg(r));
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    // ---------------------------------------------------------------- what scripts want

    fn asked(&mut self, who: Who, j: Json, data: Vec<u8>, ports: Vec<f64>) {
        if who.1 >= RUNS {
            return self.asked_by_worker(who, j, data, ports);
        }
        let ask = j.n("ask");
        let Some(c) = self.clients.get(&who) else { return self.did(who, ask, Err(wrong("InvalidStateError", "The document is in an invalid state."))) };
        let url = c.url.clone();
        let mine = |h: &Hub| h.regs.get(&number(&j, "reg")).filter(|r| r.scope.origin() == url.origin()).map(|r| r.no);
        let gone = || Err(wrong("InvalidStateError", "The registration does not exist any more."));
        let r = match j.s("do") {
            "register" => match self.wanted(&j, &url) {
                Ok(job) => return self.queue(jobs::Job { who: Some((who, ask)), ..job }),
                Err(e) => Err(e),
            },
            "update" | "unregister" => match mine(self) {
                Some(r) => {
                    let out = j.s("do") == "unregister";
                    return self.queue(self.job(r, Some((who, ask)), out));
                }
                // It is gone already.
                None if j.s("do") == "unregister" => Ok(Json::Bool(false)),
                None => gone(),
            },
            "get" => match Url::parse(j.s("url")).filter(|u| u.origin() == url.origin()) {
                Some(u) => Ok(self.find(&u).filter(|r| self.regs.get(r).is_some_and(Reg::told)).map_or(Json::Null, |r| self.show(who, r))),
                None => Err(wrong("SecurityError", "The origin of the provided documentURL does not match the current origin.")),
            },
            "all" => {
                let l: Vec<u32> = self.regs.values().filter(|r| r.told() && r.scope.origin() == url.origin()).map(|r| r.no).collect();
                Ok(Json::Arr(l.into_iter().map(|r| self.show(who, r)).collect()))
            }
            "ready" => match self.find(&url).filter(|r| self.active(*r).is_some()) {
                Some(r) => Ok(self.show(who, r)),
                None => {
                    let l = &mut self.clients.get_mut(&who).unwrap().ready;
                    if l.len() < 1000 {
                        l.push(ask);
                    }
                    return;
                }
            },
            "preload" => match mine(self) {
                Some(r) => self.preload(r, &j),
                None => gone(),
            },
            "notes" | "noteData" | "unnote" => match mine(self) {
                Some(r) => self.noted(who, r, &j),
                None => Ok(if j.s("do") == "notes" { Json::Arr(vec![]) } else { Json::Null }),
            },
            // Messages have no answer.
            "post" => {
                let to = self.vers.get(&number(&j, "to")).filter(|v| v.url.origin() == url.origin()).map(|v| v.no);
                let from = self.about_client(who);
                if let Some(to) = to {
                    self.mail(to, obj! { "type": "message", "from": from }, data, (who.0, ports));
                }
                return;
            }
            _ => return,
        };
        self.did(who, ask, r);
    }
    /// What `register()` wants, if it may.
    fn wanted(&self, j: &Json, from: &Url) -> Result<jobs::Job, Wrong> {
        let (Some(mut url), Some(mut scope)) = (Url::parse(j.s("url")), Url::parse(j.s("scope"))) else { return Err(wrong("TypeError", "The URL is invalid.")) };
        (url.fragment, scope.fragment) = (None, None);
        for (u, what) in [(&url, "script"), (&scope, "scope")] {
            if !u.is_http() {
                return Err(wrong("TypeError", format!("The URL protocol of the {what} ('{u:.200}') is not supported.")));
            }
            if u.origin() != from.origin() {
                return Err(wrong("SecurityError", format!("The origin of the provided {what} URL ('{}') does not match the current origin ('{}').", u.origin(), from.origin())));
            }
            let p = u.path.to_ascii_lowercase();
            if p.contains("%2f") || p.contains("%5c") {
                return Err(wrong("TypeError", format!("The provided {what} URL ('{u:.200}') includes a disallowed escape character.")));
            }
        }
        let origin = from.origin();
        if self.regs.values().filter(|r| r.scope.origin() == origin).count() >= REGS || scope.to_string().len() > 4096 || url.to_string().len() > 4096 {
            return Err(wrong("QuotaExceededError", "The site has too many service workers."));
        }
        Ok(jobs::Job { who: None, what: jobs::What::Register, reg: None, url, scope, module: j.s("type") == "module", via: Via::of(j.s("via")), from: from.clone() })
    }
    /// A job for a registration that is there.
    fn job(&self, reg: u32, who: Option<(Who, f64)>, out: bool) -> jobs::Job {
        let r = &self.regs[&reg];
        let newest = self.newest(r);
        let url = newest.map_or_else(|| r.scope.clone(), |v| v.url.clone());
        jobs::Job { who, what: if out { jobs::What::Unregister } else { jobs::What::Update }, reg: Some(reg), scope: r.scope.clone(), module: newest.is_some_and(|v| v.module), via: r.via, from: url.clone(), url }
    }
    fn newest(&self, r: &Reg) -> Option<&Ver> {
        self.vers.get(&r.installing.or(r.waiting).or(r.active)?)
    }
    fn preload(&mut self, reg: u32, j: &Json) -> Result<Json, Wrong> {
        let r = self.regs.get_mut(&reg).unwrap();
        if j.b("see") {
            return Ok(obj! { "enabled": r.preload, "headerValue": r.header.as_str() });
        }
        if r.active.is_none() {
            return Err(wrong("InvalidStateError", "The registration does not have an active worker."));
        }
        if let Some(v) = j.get("header").and_then(Json::as_str) {
            if v.len() > 4096 || v.chars().any(|c| matches!(c, '\r' | '\n' | '\0') || c as u32 > 255) {
                return Err(wrong("TypeError", "The string provided to setHeaderValue ('...') is not a valid HTTP header field value."));
            }
            r.header = v.trim_matches([' ', '\t']).into();
        }
        if let Some(on) = j.get("on").and_then(Json::as_bool) {
            r.preload = on;
        }
        self.save();
        Ok(Json::Null)
    }
    /// A client as workers see it.
    fn about_client(&self, who: Who) -> Json {
        self.clients.get(&who).map_or(Json::Null, |c| {
            let kind = if c.kind == Kind::Worker { "worker" } else { "window" };
            let frame = ["top-level", "nested", "none"][c.kind as usize];
            obj! { "id": c.uid.as_str(), "url": if c.name.is_empty() { c.url.to_string() } else { c.name.clone() }, "type": kind, "frame": frame, "visible": c.visible, "focused": c.focused }
        })
    }

    fn asked_by_worker(&mut self, who: Who, j: Json, data: Vec<u8>, ports: Vec<f64>) {
        let Some(ver) = self.runs.get(&who.1).filter(|r| r.who == who).map(|r| r.ver) else { return };
        let Some((reg, url)) = self.vers.get(&ver).map(|v| (v.reg, v.url.clone())) else { return };
        let (ask, origin) = (j.n("ask"), url.origin());
        let r = match j.s("do") {
            "up" => return self.up(who.1, &j),
            "done" => return self.finished(who.1, number(&j, "ev"), &j),
            "skip" => {
                self.vers.get_mut(&ver).unwrap().skip = true;
                self.advance(reg);
                // Scripts go on once it has been told to get ready, if it could begin with that.
                return self.after.push(Box::new(move || with(|h| h.did(who, ask, Ok(Json::Null)))));
            }
            "claim" => self.claim(ver, reg),
            "clients" => {
                let kind = j.s("type");
                let fit = |c: &&Client| c.here && c.url.origin() == origin && (j.b("all") || c.held == Some(reg) && self.regs[&reg].active == Some(ver));
                let mut l: Vec<(&Who, &Client)> = self.clients.iter().filter(|c| fit(&c.1) && match kind {
                    "worker" => c.1.kind == Kind::Worker,
                    "all" => true,
                    "sharedworker" => false,
                    _ => c.1.kind != Kind::Worker,
                }).collect();
                // The one that was used last comes first, and then the order in which they were made.
                l.sort_by_key(|c| (c.1.kind == Kind::Worker, !c.1.focused, c.1.since, c.0 .1));
                let l: Vec<Who> = l.into_iter().map(|c| *c.0).collect();
                Ok(Json::Arr(l.into_iter().map(|w| self.about_client(w)).collect()))
            }
            "client" => {
                let w = self.clients.iter().find(|c| c.1.uid == j.s("id") && c.1.url.origin() == origin).map(|c| *c.0);
                Ok(w.map_or(Json::Null, |w| self.about_client(w)))
            }
            // To a document.
            "tell" => {
                let to = self.clients.iter().find(|c| c.1.uid == j.s("to") && c.1.url.origin() == origin).map(|c| *c.0);
                let about = self.about(reg);
                if let (Some(to), Some(about)) = (to, about) {
                    self.clients.get_mut(&to).unwrap().knows.insert(reg);
                    self.hand(who.0, to.0, ports);
                    self.news(to, obj! { "is": "msg", "reg": about, "no": ver as usize }, Some(Arc::new(data)));
                }
                return;
            }
            // To a worker, maybe this one itself.
            "post" => {
                let to = self.vers.get(&number(&j, "to")).filter(|v| v.url.origin() == origin).map(|v| v.no);
                if let (Some(to), Some(about)) = (to, self.about(reg)) {
                    self.mail(to, obj! { "type": "message", "reg": about, "no": ver as usize }, data, (who.0, ports));
                }
                return;
            }
            "update" => match self.vers[&ver].state {
                State::Installing => Err(wrong("InvalidStateError", "Failed to update a ServiceWorker: it is still installing.")),
                _ if self.regs.get(&reg).is_some_and(|r| !r.gone) => return self.queue(self.job(reg, Some((who, ask)), false)),
                _ => Err(wrong("InvalidStateError", "The registration does not exist any more.")),
            },
            "unregister" => return self.queue(self.job(reg, Some((who, ask)), true)),
            "preload" => self.preload(reg, &j),
            "notes" | "noteData" | "unnote" => self.noted(who, reg, &j),
            "open" | "focus" | "go" => match self.windows(who, (reg, ver), &url, &j) {
                Some(r) => r,
                None => return,
            },
            _ => return,
        };
        self.did(who, ask, r);
    }
    /// A message for a worker.
    fn mail(&mut self, to: u32, what: Json, data: Vec<u8>, ports: (u32, Vec<f64>)) {
        let ev = self.fire(to, what, Some(Arc::new(data)), Box::new(|_, _| {}));
        if let Some(e) = self.events.get_mut(&ev) {
            e.ports = ports;
        }
    }
    /// The worker takes all documents that it is for.
    fn claim(&mut self, ver: u32, reg: u32) -> Result<Json, Wrong> {
        if self.regs.get(&reg).and_then(|r| r.active) != Some(ver) {
            return Err(wrong("InvalidStateError", "Only the active worker can claim clients."));
        }
        let l: Vec<(Who, Option<u32>)> = self.clients.iter().filter(|c| c.1.here && c.1.held != Some(reg) && self.find(&c.1.url) == Some(reg)).map(|c| (*c.0, c.1.held)).collect();
        for (w, was) in l {
            self.clients.get_mut(&w).unwrap().held = Some(reg);
            self.seat(w, true);
            was.into_iter().for_each(|r| self.left(r));
        }
        Ok(Json::Null)
    }
}
impl Client {
    fn new(url: Url, kind: Kind) -> Client {
        Client { uid: uid(), url, name: String::new(), kind, held: None, visible: false, focused: false, here: false, since: Instant::now(), knows: HashSet::new(), ready: vec![], mail: vec![] }
    }
}

// ---------------------------------------------------------------- requests

/// Asks the service worker of who wants something, if there is one. `back` hears what comes of it, maybe at once.
pub fn ask(req: &Request, back: impl FnOnce(Got) + Send + 'static) {
    let by = req.by.as_deref().cloned().unwrap_or_default();
    let back: Back = Box::new(back);
    if by.part {
        return run::script(&by, req, back);
    }
    // Reading files takes a while.
    let mut body = None;
    let fits = req.body.len() <= BODY;
    if fits && !req.body.is_empty() && with(|h| h.server(&by, &req.url).is_some()) {
        body = req.body.whole().ok();
    }
    with(|h| h.ask(req, by, body, fits, back));
}
impl Hub {
    /// The worker that a request goes to.
    fn server(&self, by: &By, url: &Url) -> Option<&Ver> {
        let reg = if by.new { self.find(url)? } else { self.clients.get(&(by.peer, by.client))?.held? };
        self.active(reg)
    }
    fn ask(&mut self, req: &Request, by: By, body: Option<Bytes>, small: bool, back: Back) {
        let who = (by.peer, by.client);
        let ver = self.server(&by, &req.url).filter(|v| v.url.origin() == req.url.origin() || !by.new).map(|v| (v.no, v.reg, v.fetches));
        if by.new && by.client < RUNS && self.room(who.0) {
            let kind = match req.kind {
                crate::net::Kind::Document => Kind::Page,
                crate::net::Kind::Frame => Kind::Frame,
                _ => Kind::Worker,
            };
            if kind != Kind::Worker {
                self.comes(who, by.from);
            }
            // If it was sent on from another address, it may have got another worker there.
            self.lose(who);
            self.clients.insert(who, Client { held: ver.map(|v| v.1), ..Client::new(req.url.without_fragment(), kind) });
            self.seat(who, false);
            if let Some((_, reg, _)) = ver {
                self.look(reg);
            }
        }
        let Some((ver, reg, _)) = ver.filter(|v| v.2 && small && self.events.len() < EVENTS) else {
            self.after.push(Box::new(move || back(Got::None)));
            return;
        };
        let page = matches!(req.kind, crate::net::Kind::Document | crate::net::Kind::Frame);
        let maker = self.clients.get(&(by.peer, by.from)).map_or(String::new(), |c| c.uid.clone());
        let me = self.clients.get(&who).map_or(String::new(), |c| c.uid.clone());
        let headers: Vec<Json> = req.headers.iter().map(|(k, v)| Json::Arr(vec![k.as_str().into(), v.as_str().into()])).collect();
        let r = obj! {
            "url": req.url.to_string(), "method": req.method.as_str(), "headers": headers, "dest": by.dest.as_str(), "mode": by.mode.as_str(), "credentials": by.credentials.as_str(),
            "cache": by.cache.as_str(), "redirect": by.redirect.as_str(), "referrer": by.referrer.as_str(), "integrity": by.integrity.as_str(), "keep": by.keep, "reload": by.reload, "history": by.history,
        };
        let preload = self.regs.get(&reg).filter(|r| page && r.preload && req.method == "GET").map(|r| r.header.clone());
        let what = obj! {
            "type": "fetch", "req": r, "client": if page { String::new() } else if by.new { maker.clone() } else { me.clone() }, "result": if by.new { me } else { String::new() },
            "replaces": if page && by.new { maker } else { String::new() }, "preload": preload.is_some(),
        };
        let cancel = req.cancel.clone();
        let new = by.new;
        let a = Ask { back: Some(back), pieces: req.pieces.clone(), head: None, body: vec![], url: req.url.clone(), guard: req.guard.clone(), new, by };
        let a = Arc::new(Mutex::new(a));
        let end = a.clone();
        let ev = self.fire(ver, what, body, Box::new(move |h, r| {
            // If the worker could not even begin, the server is asked instead.
            let after = end.lock().unwrap().over(r.err());
            h.after.extend(after);
        }));
        if let Some(e) = self.events.get_mut(&ev) {
            (e.asked, e.cancel) = (Some(a), cancel);
        }
        if let Some(v) = preload {
            let mut q = req.clone();
            (q.by, q.pieces, q.note, q.track, q.gone) = (None, None, None, None, None);
            q.follow = false;
            q.headers.push(("Service-Worker-Navigation-Preload".into(), v));
            self.after.push(Box::new(move || {
                crate::net::net().fetch(q, move |r| with(|h| h.preloaded(ev, r)));
            }));
        }
    }
    /// The answer of the server that was asked at the same time as the worker.
    fn preloaded(&mut self, ev: u32, r: Result<Response, String>) {
        let Some(e) = self.events.get(&ev) else { return };
        let Some(run) = self.vers.get(&e.ver).and_then(|v| v.run) else { return };
        let who = self.runs[&run].who;
        let (what, data) = match r {
            Ok(r) => {
                let headers: Vec<Json> = r.headers.iter().map(|(k, v)| Json::Arr(vec![k.as_str().into(), v.as_str().into()])).collect();
                (obj! { "is": "preload", "ev": ev as usize, "status": r.status as usize, "text": r.status_text.as_str(), "headers": headers, "url": r.url.to_string() }, Some(r.body.clone()))
            }
            Err(e) => (obj! { "is": "preload", "ev": ev as usize, "err": e }, None),
        };
        self.tell(who, Tell::News { id: who.1, what: what.to_string() }, data);
    }
    /// The server is asked for the script in a moment, as somebody has opened a page.
    fn look(&mut self, reg: u32) {
        let Some(r) = self.regs.get_mut(&reg).filter(|r| !r.soon) else { return };
        r.soon = true;
        self.later.push((Instant::now() + SOON, Box::new(move |h| {
            if let Some(r) = h.regs.get_mut(&reg) {
                r.soon = false;
                if !r.gone && r.installing.is_none() {
                    let j = h.job(reg, None, false);
                    h.queue(j);
                }
            }
        })));
        self.tick();
    }
}
impl Ask {
    /// The worker has answered, or does not want to.
    fn head(&mut self, res: Reply) -> Option<After> {
        self.head.is_none().then_some(())?;
        let r = match res {
            Reply::Pass => return self.give(Got::Pass),
            Reply::Fail(e) => return self.give(Got::No(e)),
            Reply::With(r) => r,
        };
        let (sort, by) = (r.times.sw.clamp(1, SORT.len() as u8 - 1), &self.by);
        let bad = match () {
            _ if sort == OPAQUE && (self.new || by.mode != "no-cors") => "an \"opaque\" response was used for a request whose type is not no-cors",
            _ if sort == 3 && by.mode == "same-origin" => "a \"cors\" response was used for a request whose mode is \"same-origin\"",
            _ if sort == 5 && by.redirect != "manual" => "an \"opaqueredirect\" type response was used for a request whose redirect mode is not \"manual\"",
            _ if r.redirected && by.redirect != "follow" => "a redirected response was used for a request whose redirect mode is not \"follow\"",
            _ => "",
        };
        if !bad.is_empty() {
            return self.give(Got::No(format!("the service worker's answer cannot be used: {bad}")));
        }
        // Nor can one from where the page may not have anything from.
        if let Some(e) = self.guard.as_ref().filter(|_| sort != OWN && !self.new && r.url != self.url).and_then(|g| g.turn(&r.url).err()) {
            return self.give(Got::No(e));
        }
        // A document has the address that was asked for, whatever the worker has given it.
        let url = if self.new { self.url.clone() } else { r.url.clone() };
        let mut r = Response { url, ..r };
        r.times.sw = sort;
        let leads = matches!(r.status, 301 | 302 | 303 | 307 | 308);
        if !leads && self.pieces.as_ref().is_some_and(|p| !p.start(&r)) {
            self.pieces = None;
        }
        self.head = Some(r);
        None
    }
    fn part(&mut self, b: Vec<u8>, last: bool) -> Option<After> {
        self.head.as_ref()?;
        match &self.pieces {
            Some(p) if !b.is_empty() => {
                self.head.iter_mut().for_each(|h| h.times.whole += b.len() as u64);
                p.feed(b)
            }
            Some(_) => {}
            None if self.body.is_empty() => self.body = b,
            None if self.body.len() + b.len() > crate::net::MAX_BODY => return self.give(Got::No("response too large".into())),
            None => self.body.extend(b),
        }
        if !last {
            return None;
        }
        let mut r = self.head.take()?;
        r.body = Arc::new(std::mem::take(&mut self.body));
        r.times.whole = r.times.whole.max(r.body.len() as u64);
        self.give(Got::With(r))
    }
    /// The worker has done all that it had to for this, or has ended.
    fn over(&mut self, e: Option<String>) -> Option<After> {
        let begun = self.head.is_some();
        match e {
            Some(e) if e == NOBODY && !begun => self.give(Got::Pass),
            Some(e) => self.give(Got::No(e)),
            None => self.give(Got::No("the service worker has not answered".into())),
        }
    }
    fn give(&mut self, g: Got) -> Option<After> {
        let back = self.back.take()?;
        Some(Box::new(move || back(g)))
    }
}
