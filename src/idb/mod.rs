//! IndexedDB: databases of the pages. They belong to the window's process, like everything else that is
//! stored, and pages ask for what they want (`talk.rs`). What a page sends is not to be trusted.
//!
//! Every origin has a thread for its databases as long as it uses them, and a folder with a file for each of them (`file.rs`,
//! `tree.rs`, `base.rs`). Without a folder everything stays in memory. Which transaction has its turn is decided here: they
//! begin in the order in which they were made, and one that writes has its stores for itself.
mod base;
mod file;
pub mod key;
pub mod talk;
mod tree;
pub mod value;

use crate::system;
use crate::apart::wire::Wire;
use base::{Base, Tx};
use file::{Disk, Fail, Piece, Sum};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use talk::{Event, Op};

/// What a site may use together with everything that it embeds, at most, and without a folder.
const MOST: u64 = 4 << 30;
const MOST_IN_MEMORY: u64 = 256 << 20;
/// Of what is free on the disk, it gets one part out of so many.
const SHARE: u64 = 4;
const DATABASES: usize = 1000;
/// Files that are open at the same time, for one origin and for all. In memory they are always open.
const OPEN: (usize, usize) = (100, 400);
/// What is complete is safe from power cuts after this time.
const SOON: Duration = Duration::from_secs(5);
/// A database that nobody uses is closed after this time.
const IDLE: Duration = Duration::from_secs(3);
/// Answers on their way to a page. When there are more, it has to look at them first.
const UNSEEN: u64 = 16 << 20;
/// Work that a tab has given us and that is not done yet. Pages wait long before.
const QUEUED: u64 = 512 << 20;
/// What a page keeps here counts for its tab like work that waits, as long as it is kept: so much for a transaction that
/// is open, and for a connection or the question for one. Otherwise there could be any number of them, as the bytes
/// that ask for them are worked off at once. No page may keep more than `KEPT`: a quarter of a million transactions that
/// are open at the same time, or two million connections, which is far more than pages have.
const LIVE: u64 = 512;
const ASKED: u64 = 64;
const KEPT: u64 = QUEUED / 4;
/// Files are read in parts of this size.
const PART: u32 = 1 << 20;
/// Nodes in memory, for all databases of an origin.
const CACHE: usize = 4 << 20;

static FILES: AtomicUsize = AtomicUsize::new(0);
/// Not zero while `clear` takes the folders away. Engines wait then: what a page has asked for would make a file again
/// in a folder that is to go, and the folder would stay.
static CLEARING: AtomicUsize = AtomicUsize::new(0);

/// What a site and everything that it embeds have stored.
pub struct Group {
    dir: Option<PathBuf>,
    used: AtomicU64,
    most: AtomicU64,
    /// What was counted for the files that are not open.
    files: Mutex<HashMap<PathBuf, u64>>,
}
impl Group {
    /// `site`: where the files are that pages make for themselves.
    pub fn new(dir: Option<PathBuf>, site: Option<PathBuf>) -> Group {
        let mut files = HashMap::new();
        let own: u64 = site.iter().flat_map(|d| list(d)).flat_map(|d| list(&d)).filter_map(|f| Some(std::fs::metadata(f).ok()?.len())).sum();
        for d in dir.iter().flat_map(|d| list(d)) {
            files.extend(list(&d).into_iter().filter_map(|f| Some((f.clone(), system::room(&std::fs::File::open(&f).ok()?)))));
        }
        let g = Group { dir, used: (files.values().sum::<u64>() + own).into(), most: 0.into(), files: files.into() };
        g.measure();
        g
    }
    /// How much there may be, as things are now.
    pub fn measure(&self) {
        let most = match &self.dir {
            None => MOST_IN_MEMORY,
            Some(d) => {
                let free = d.ancestors().find_map(system::free_space).unwrap_or(0);
                ((free + self.used.load(Relaxed)) / SHARE).min(MOST)
            }
        };
        self.most.store(most, Relaxed);
    }
    /// Room for files that pages make. False if there is not enough.
    pub fn take(&self, n: u64) -> bool {
        // Nobody needs more room for nothing, even if there is too much already.
        if n > 0 && self.used.fetch_add(n, Relaxed).saturating_add(n) > self.most.load(Relaxed) {
            self.used.fetch_sub(n, Relaxed);
            return false;
        }
        true
    }
    pub fn give(&self, n: u64) {
        self.used.fetch_sub(n, Relaxed);
    }
    fn delete(&self, path: Option<&Path>, open: Option<u64>) {
        let n = open.or_else(|| self.files.lock().unwrap().remove(path?));
        self.used.fetch_sub(n.unwrap_or(0), Relaxed);
        path.map(std::fs::remove_file);
    }
}
fn list(d: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(d).into_iter().flatten().filter_map(|e| Some(e.ok()?.path())).collect()
}

// ---------------------------------------------------------------- from outside

type Hear = Box<dyn Fn(Vec<u8>) + Send>;
enum In {
    Join(u32, Arc<AtomicU64>, Hear),
    Do(u32, Vec<u8>),
    Leave(u32),
    /// The user wants everything to be gone.
    Wipe(Sender<()>),
    /// The browser ends.
    Quit(Sender<()>),
}
#[derive(Default)]
struct All {
    dir: Option<PathBuf>,
    engines: BTreeMap<(String, String), Sender<In>>,
    groups: BTreeMap<String, Weak<Group>>,
    last: u32,
}
static ALL: Mutex<All> = Mutex::new(All { dir: None, engines: BTreeMap::new(), groups: BTreeMap::new(), last: 0 });
fn all() -> MutexGuard<'static, All> {
    ALL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the databases are. Without this they are only in memory.
pub fn set_dir(d: PathBuf) {
    all().dir = Some(d);
}
/// Origins as names of files, each with its own.
pub fn file_name(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-.".contains(&b) { (b as char).to_string() } else { format!("_{b:02x}") }).collect::<String>().replace("..", ".._")
}

/// What a site has stored, and where the files are that its pages make for themselves.
pub fn group(name: &str) -> (Arc<Group>, Option<PathBuf>) {
    let (mut a, name) = (all(), file_name(name));
    let site = a.site_files().map(|d| d.join(&name));
    (a.group(&name), site)
}
/// Where all those files are.
pub fn site_files() -> Option<PathBuf> {
    all().site_files()
}
impl All {
    fn site_files(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.with_file_name("site-files"))
    }
    fn group(&mut self, name: &str) -> Arc<Group> {
        let g = self.groups.get(name).and_then(Weak::upgrade).unwrap_or_else(|| Arc::new(Group::new(self.dir.as_ref().map(|d| d.join(name)), self.site_files().map(|d| d.join(name)))));
        self.groups.retain(|_, g| g.strong_count() > 0);
        self.groups.insert(name.into(), Arc::downgrade(&g));
        g
    }
}

/// A page or a worker that uses databases. When it goes, its transactions and connections go.
pub struct Client {
    id: u32,
    to: Sender<In>,
    queued: Arc<AtomicU64>,
}
/// `group`: the site in whose tab all this is; `origin`: whose databases they are, there. `queued` counts what is waiting to be done for
/// a tab. `hear` gets a number of bytes that have been worked off, and events.
pub fn connect(group: &str, origin: &str, queued: Arc<AtomicU64>, hear: Hear) -> Client {
    let mut a = all();
    let a = &mut *a;
    a.last = a.last.wrapping_add(1);
    let (id, name) = (a.last, (file_name(group), file_name(origin)));
    let mut m = In::Join(id, queued.clone(), hear);
    if let Some(to) = a.engines.get(&name) {
        match to.send(m) {
            Ok(()) => return Client { id, to: to.clone(), queued },
            Err(e) => m = e.0,
        }
    }
    let dir = a.dir.as_ref().map(|d| d.join(&name.0));
    let g = a.group(&name.0);
    let (to, rx) = channel();
    let _ = to.send(m);
    a.engines.insert(name.clone(), to.clone());
    // Lists in lists are looked at with functions that call themselves.
    let _ = std::thread::Builder::new().name("databases".into()).stack_size(4 << 20).spawn(move || Engine::new(name.clone(), dir.map(|d| d.join(&name.1)), g, rx).run());
    Client { id, to, queued }
}
impl Client {
    pub fn send(&self, b: Vec<u8>) {
        let n = b.len() as u64;
        // A page that behaves waits before there is so much.
        let _ = self.to.send(if self.queued.fetch_add(n, Relaxed) + n > QUEUED {
            self.queued.fetch_sub(n, Relaxed);
            In::Leave(self.id)
        } else {
            In::Do(self.id, b)
        });
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.to.send(In::Leave(self.id));
    }
}
fn tell_all(m: impl Fn(Sender<()>) -> In, wait: Duration) -> MutexGuard<'static, All> {
    let a = all();
    let (tx, rx) = channel();
    a.engines.values().for_each(|e| drop(e.send(m(tx.clone()))));
    drop(tx);
    let end = Instant::now() + wait;
    while rx.recv_timeout(end.saturating_duration_since(Instant::now())).is_ok() {}
    a
}
/// Deletes everything. Pages that are open lose their connections.
pub fn clear() {
    CLEARING.fetch_add(1, Relaxed);
    // Nobody can begin with anything as long as we have this.
    let a = tell_all(In::Wipe, Duration::from_secs(2));
    if let Some(d) = &a.dir {
        // Taking a folder away stops at the first thing that does not go, and an engine that was busy until now may
        // still have a file open, or make one. So more than once, and not without a word if it is all in vain.
        let mut r = std::fs::remove_dir_all(d);
        for _ in 0..10 {
            if r.is_ok() || !d.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            r = std::fs::remove_dir_all(d);
        }
        if let (Err(e), true) = (r, d.exists()) {
            eprintln!("graviton: the databases are not all deleted: {e}");
        }
    }
    CLEARING.fetch_sub(1, Relaxed);
}
/// Makes sure that everything is on the disk. Afterwards nothing works any more.
pub fn quit() {
    drop(tell_all(In::Quit, Duration::from_secs(3)));
}

// ---------------------------------------------------------------- the engine of an origin

struct Page {
    hear: Hear,
    queued: Arc<AtomicU64>,
    /// What it has in there of `queued`, and what it has not been told yet of what is done.
    owes: u64,
    done: u64,
    /// What it has in there for what it keeps open (`KEPT`).
    kept: u64,
    out: Vec<u8>,
    unseen: u64,
    conns: HashMap<u32, u32>,
    txs: HashMap<u32, (u32, u64)>,
    /// The last number of a large buffer.
    last: u32,
}
impl Page {
    fn say(&mut self, e: &Event) {
        let n = self.out.len();
        e.put(&mut self.out);
        self.unseen += (self.out.len() - n) as u64;
        if self.out.len() > 256 << 10 {
            self.flush();
        }
    }
    fn worked(&mut self, n: u64) {
        self.owes -= n;
        self.done += n;
        self.queued.fetch_sub(n, Relaxed);
    }
    /// Counts something that it keeps open. False if that is too much.
    fn keep(&mut self, n: u64) -> bool {
        if self.kept + n > KEPT {
            return false;
        }
        self.kept += n;
        self.queued.fetch_add(n, Relaxed);
        true
    }
    fn free(&mut self, n: u64) {
        let n = n.min(self.kept);
        self.kept -= n;
        self.queued.fetch_sub(n, Relaxed);
    }
    fn flush(&mut self) {
        if self.out.is_empty() && self.done < 1 << 20 {
            return;
        }
        let mut b = std::mem::take(&mut self.done).to_le_bytes().to_vec();
        b.append(&mut self.out);
        (self.hear)(b);
    }
}
/// Somebody wants to open or delete a database.
struct Ask {
    page: u32,
    n: u32,
    /// None: to delete it.
    version: Option<Option<u64>>,
    asked: bool,
    blocked: bool,
}
struct Conn {
    page: u32,
    n: u32,
    /// It gets no new transactions, and is gone once the old ones are done.
    closing: bool,
    /// It has heard that it is in the way.
    told: bool,
}
enum Out {
    Say(Event),
    Far { no: u32, piece: Piece, at: u32, sum: Sum },
}
struct Live {
    page: u32,
    n: u32,
    conn: u32,
    write: bool,
    strict: bool,
    /// The version before, if it is an upgrade.
    up: Option<u64>,
    stores: Vec<u32>,
    started: bool,
    /// Some request has failed.
    failed: bool,
    ops: VecDeque<(Op, u64)>,
    out: VecDeque<Out>,
    tx: Tx,
    /// What its page has in `kept` for it.
    kept: u64,
}
/// A database.
#[derive(Default)]
struct Entry {
    name: Vec<u8>,
    path: Option<PathBuf>,
    /// 0: there is none, it could be about to come.
    version: u64,
    base: Option<Base>,
    asks: VecDeque<Ask>,
    conns: Vec<Conn>,
    txs: BTreeMap<u64, Live>,
    /// Since when there is something that a power cut would take.
    loose: Option<Instant>,
    idle: Option<Instant>,
    /// Something in its file is wrong.
    broken: bool,
}
struct Engine {
    name: (String, String),
    dir: Option<PathBuf>,
    group: Arc<Group>,
    rx: Receiver<In>,
    pages: HashMap<u32, Page>,
    bases: BTreeMap<u32, Entry>,
    names: HashMap<Vec<u8>, u32>,
    /// The highest number of a file that could not be opened when we began. It still has its number.
    taken: u32,
    last: u64,
    cache: Rc<Cell<usize>>,
    measured: Instant,
}
fn why(e: &Fail) -> (&'static str, String) {
    match e {
        Fail::Full => ("QuotaExceededError", "There is no more room for this site.".into()),
        Fail::Damaged => ("UnknownError", "The database is damaged.".into()),
        Fail::Index(e) => parts(e),
        Fail::Disk(e) => ("UnknownError", format!("The database cannot be used: {e}")),
    }
}
fn parts(e: &'static str) -> (&'static str, String) {
    let (name, text) = e.split_once(' ').unwrap_or((e, ""));
    (name, text.into())
}

impl Engine {
    fn new(name: (String, String), dir: Option<PathBuf>, group: Arc<Group>, rx: Receiver<In>) -> Engine {
        let mut e = Engine { name, dir, group, rx, pages: HashMap::new(), bases: BTreeMap::new(), names: HashMap::new(), taken: 0, last: 0, cache: Rc::new(Cell::new(CACHE)), measured: Instant::now() };
        for p in e.dir.iter().flat_map(|d| list(d)) {
            let Some(id) = p.file_stem().and_then(|s| s.to_str()?.parse::<u32>().ok()) else { continue };
            // One that cannot be opened just now may be all right the next time. It stays, and nothing new gets its number.
            let Ok(f) = std::fs::File::open(&p) else {
                e.taken = e.taken.max(id);
                continue;
            };
            match Base::look(Disk::new(f)) {
                Some((name, version)) if !e.names.contains_key(&name) => {
                    e.names.insert(name.clone(), id);
                    e.bases.insert(id, Entry { name, path: Some(p), version, ..Entry::default() });
                }
                // The browser was gone before there was anything in it, or it is useless.
                _ => e.group.delete(Some(&p), None),
            }
        }
        e
    }
    fn run(mut self) {
        let mut late = None;
        loop {
            let busy = self.turn();
            self.pages.values_mut().for_each(Page::flush);
            let wait = if busy { Duration::ZERO } else { self.tend() };
            let mut m = if late.is_some() {
                late.take()
            } else if busy {
                self.rx.try_recv().ok()
            } else {
                match self.rx.recv_timeout(wait) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                }
            };
            let end = Instant::now() + Duration::from_millis(5);
            while let Some(i) = m {
                match i {
                    In::Join(id, queued, hear) => {
                        self.pages.insert(id, Page { hear, queued, owes: 0, done: 0, kept: 0, out: vec![], unseen: 0, conns: HashMap::new(), txs: HashMap::new(), last: 0 });
                    }
                    In::Do(id, b) => self.take(id, &b),
                    In::Leave(id) => self.leave(id),
                    In::Wipe(done) => {
                        self.wipe();
                        let _ = done.send(());
                        // Whoever clears goes on when no engine has this any more.
                        drop(done);
                        // Nothing is done before the folders are gone (`CLEARING`). Not for ever, should that never end.
                        let until = Instant::now() + Duration::from_secs(30);
                        while CLEARING.load(Relaxed) > 0 && Instant::now() < until {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                    }
                    In::Quit(done) => {
                        for e in self.bases.values_mut() {
                            let open: Vec<_> = e.txs.values().map(|t| t.tx.change()).collect();
                            let _ = e.base.as_mut().map(|b| b.file.sync(&open));
                        }
                        let _ = done.send(());
                        return;
                    }
                }
                m = if Instant::now() < end { self.rx.try_recv().ok() } else { None };
            }
            if self.pages.is_empty() && self.bases.values().all(|e| e.base.is_none()) {
                // Whoever comes now finds either us or nobody.
                let Ok(mut a) = ALL.try_lock() else { continue };
                match self.rx.try_recv() {
                    Ok(m) => late = Some(m),
                    Err(_) => {
                        a.engines.remove(&self.name);
                        return;
                    }
                }
            }
        }
    }
    /// What has to be done from time to time, and when to look again.
    fn tend(&mut self) -> Duration {
        let now = Instant::now();
        let mut next = Duration::from_secs(60);
        for e in self.bases.values_mut() {
            let Some(b) = &mut e.base else { continue };
            let open: Vec<_> = e.txs.values().map(|t| t.tx.change()).collect();
            if !b.file.loose {
                e.loose = None;
            } else if now >= *e.loose.get_or_insert(now) + SOON {
                // If it does not work now, it may work later.
                e.loose = b.file.sync(&open).err().map(|_| now);
            }
            if e.conns.is_empty() && e.asks.is_empty() && e.txs.is_empty() && self.dir.is_some() {
                if now >= *e.idle.get_or_insert(now) + IDLE {
                    let _ = b.file.sync(&[]);
                    e.close(&self.group);
                    continue;
                }
            } else {
                e.idle = None;
            }
            for d in [e.loose.map(|t| t + SOON), e.idle.map(|t| t + IDLE)].into_iter().flatten() {
                next = next.min(d.saturating_duration_since(now).max(Duration::from_millis(1)));
            }
        }
        next
    }
    fn say(&mut self, page: u32, e: Event) {
        if let Some(p) = self.pages.get_mut(&page) {
            p.say(&e);
        }
    }
    /// The answer to a question of which no connection has come.
    fn answer(&mut self, page: u32, e: Event) {
        if let Some(p) = self.pages.get_mut(&page) {
            p.free(ASKED);
            p.say(&e);
        }
    }

    // ---------------------------------------------------------------- what pages want

    /// Whoever sends something that no page would send is cut off.
    fn take(&mut self, id: u32, mut b: &[u8]) {
        let Some(p) = self.pages.get_mut(&id) else { return };
        p.owes += b.len() as u64;
        while !b.is_empty() {
            let had = b.len();
            let Some(op) = Op::get(&mut b) else { return self.leave(id) };
            let n = (had - b.len()) as u64;
            let ok = self.op(id, op, n);
            if !ok {
                return self.leave(id);
            }
        }
    }
    fn op(&mut self, id: u32, op: Op, size: u64) -> bool {
        let Some(p) = self.pages.get_mut(&id) else { return false };
        if let Some(tx) = op.tx() {
            // It could be one that we have given up.
            match p.txs.get(&tx).and_then(|(e, seq)| self.bases.get_mut(e)?.txs.get_mut(seq)) {
                Some(t) => t.ops.push_back((op, size)),
                None => p.worked(size),
            }
            return true;
        }
        p.worked(size);
        match op {
            Op::Open { n, name, version } => return !p.conns.contains_key(&n) && self.ask(id, n, name, Some(version)),
            Op::Delete { n, name } => return self.ask(id, n, name, None),
            Op::List(n) => {
                let all = self.bases.values().filter(|e| e.version > 0 && key::name(&e.name)).map(|e| (e.name.clone(), e.version)).collect();
                self.say(id, Event::Listed { n, all });
            }
            Op::Usage(n) => {
                self.group.measure();
                // Only what is its own. How much there may be depends on what others have, so it is not exact.
                let files = self.group.files.lock().unwrap();
                // How large the hidden ones are would tell how much other sites have answered.
                let used = self.bases.values().filter(|e| key::name(&e.name)).map(|e| e.base.as_ref().map_or_else(|| e.path.as_ref().and_then(|p| files.get(p).copied()).unwrap_or(0), |b| b.told())).sum();
                drop(files);
                let most = self.group.most.load(Relaxed);
                self.say(id, Event::Usage { n, used, most: if most == 0 { 0 } else { 1 << most.ilog2() } });
            }
            Op::Close(n) => {
                let at = p.conns.remove(&n);
                if at.is_some() {
                    p.free(ASKED);
                }
                if let Some(e) = at.and_then(|e| self.bases.get_mut(&e)) {
                    e.conns.iter_mut().filter(|c| (c.page, c.n) == (id, n)).for_each(|c| c.closing = true);
                    e.tidy();
                }
            }
            Op::Told(n) => {
                if let Some(e) = p.conns.get(&n).and_then(|e| self.bases.get_mut(e)) {
                    e.conns.iter_mut().filter(|c| (c.page, c.n) == (id, n)).for_each(|c| c.told = true);
                }
            }
            Op::Begin { n, conn, write, strict, stores } => {
                let Some(at) = p.conns.get(&conn).copied() else { return true };
                let Some(e) = self.bases.get_mut(&at) else { return true };
                // An upgrade has the database for itself: a second transaction would change the same trees, and free the
                // same pieces of the file. It is the first one there, as it only begins when there are no others.
                if p.txs.contains_key(&n) || e.txs.first_key_value().is_some_and(|(_, t)| t.up.is_some()) {
                    return false;
                }
                // A page names stores that are there, each of them once. These lists are looked through again and again
                // to see whose turn it is (`ready`), so none may be longer than that.
                let Some(b) = &e.base else { return true };
                let mut l = stores.clone();
                l.sort_unstable();
                if l.windows(2).any(|w| w[0] == w[1]) || b.defs.stores.iter().filter(|s| l.binary_search(&s.id).is_ok()).count() < l.len() {
                    return false;
                }
                let kept = LIVE + 4 * stores.len() as u64;
                if !p.keep(kept) {
                    p.say(&Event::Aborted { tx: n, name: "QuotaExceededError".into(), text: "Too many transactions are open.".into() });
                    return true;
                }
                self.last += 1;
                p.txs.insert(n, (at, self.last));
                e.txs.insert(self.last, Live { page: id, n, conn, write, strict, up: None, stores, started: false, failed: false, ops: VecDeque::new(), out: VecDeque::new(), tx: Tx::default(), kept });
                if self.measured.elapsed() > Duration::from_secs(2) {
                    self.group.measure();
                    self.measured = Instant::now();
                }
            }
            Op::Abort(n) => {
                if let Some((e, seq)) = p.txs.get(&n).copied() {
                    self.end(e, seq);
                }
            }
            // Large buffers go to the disk at once, whoever's turn it is.
            Op::Room { tx, no, len } => {
                if let Some((e, seq)) = p.txs.get(&tx).copied() {
                    self.with(e, seq, |b, t| b.room(&mut t.tx, no, len));
                }
            }
            Op::Part { tx, no, bytes } => {
                if let Some((e, seq)) = p.txs.get(&tx).copied() {
                    self.with(e, seq, |b, t| b.part(&mut t.tx, no, &bytes));
                }
            }
            Op::Seen(n) => p.unseen = p.unseen.saturating_sub(n),
            _ => return false,
        }
        true
    }
    fn ask(&mut self, page: u32, n: u32, name: Vec<u8>, version: Option<Option<u64>>) -> bool {
        if !key::name(&name) && !key::is_hidden(&name) || version == Some(Some(0)) {
            return false;
        }
        // It waits here until it is answered, and a connection that comes of it stays.
        if !self.pages.get_mut(&page).is_some_and(|p| p.keep(ASKED)) {
            let (name, text) = why(&Fail::Full);
            self.say(page, Event::Failed { n, name: name.into(), text });
            return true;
        }
        let at = match self.names.get(&name) {
            Some(at) => *at,
            None => {
                if self.bases.len() >= DATABASES || name.len() > 64 << 10 {
                    let (name, text) = why(&Fail::Full);
                    self.answer(page, Event::Failed { n, name: name.into(), text });
                    return true;
                }
                let at = u32::max(self.bases.last_key_value().map_or(1, |(k, _)| k + 1), self.taken.saturating_add(1));
                self.names.insert(name.clone(), at);
                self.bases.insert(at, Entry { name, path: self.dir.as_ref().map(|d| d.join(format!("{at}.db"))), ..Entry::default() });
                at
            }
        };
        self.bases.get_mut(&at).unwrap().asks.push_back(Ask { page, n, version, asked: false, blocked: false });
        true
    }
    fn leave(&mut self, id: u32) {
        let Some(p) = self.pages.remove(&id) else { return };
        p.queued.fetch_sub(p.owes + p.kept, Relaxed);
        // All that are its own, wherever they are: none may stay behind and keep its stores, or the whole database.
        let mut l = vec![];
        for (at, e) in &self.bases {
            l.extend(e.txs.iter().filter(|(_, t)| t.page == id).map(|(seq, _)| (*at, *seq)));
        }
        l.into_iter().for_each(|(e, seq)| self.end(e, seq));
        for e in self.bases.values_mut() {
            e.asks.retain(|a| a.page != id);
            e.conns.retain(|c| c.page != id);
        }
        // Tells a page that it has been cut off, unless it is gone anyway.
        for n in p.conns.into_keys() {
            let mut b = 0u64.to_le_bytes().to_vec();
            Event::Closed(n).put(&mut b);
            (p.hear)(b);
        }
    }
    fn wipe(&mut self) {
        let l: Vec<u32> = self.bases.keys().copied().collect();
        for at in l {
            self.shut(at, "AbortError", "The user has deleted the data of this site.");
            let e = self.bases.get_mut(&at).unwrap();
            e.delete(&self.group);
            if e.asks.is_empty() {
                self.names.remove(&e.name);
                self.bases.remove(&at);
            }
        }
    }
    /// Takes a database away from the pages that use it.
    fn shut(&mut self, at: u32, name: &str, text: &str) {
        let Some(e) = self.bases.get_mut(&at) else { return };
        let (conns, txs): (Vec<Conn>, Vec<u64>) = (std::mem::take(&mut e.conns), e.txs.keys().copied().collect());
        txs.into_iter().for_each(|seq| self.give_up(at, seq, name, text));
        for c in conns {
            if let Some(p) = self.pages.get_mut(&c.page) {
                if p.conns.remove(&c.n).is_some() {
                    p.free(ASKED);
                    p.say(&Event::Closed(c.n));
                }
            }
        }
        // Whatever was asked before has to be asked again.
        if let Some(e) = self.bases.get_mut(&at) {
            e.asks.iter_mut().for_each(|a| a.asked = false);
        }
    }

    // ---------------------------------------------------------------- opening

    /// Opens and deletes, in the order in which that was asked for, as far as it is possible now.
    fn asks(&mut self, at: u32) {
        while let Some(e) = self.bases.get_mut(&at) {
            if e.txs.values().any(|t| t.up.is_some()) {
                return;
            }
            let Some(a) = e.asks.front() else {
                if e.version == 0 && e.conns.is_empty() {
                    e.delete(&self.group);
                    self.names.remove(&e.name);
                    self.bases.remove(&at);
                }
                return;
            };
            let (page, n, old) = (a.page, a.n, e.version);
            // The page gives the numbers. With one that it still uses, a connection or a transaction would take the place
            // of another, which then nobody could end.
            if self.pages.get(&page).is_some_and(|p| p.conns.contains_key(&n) || p.txs.contains_key(&n)) {
                e.asks.pop_front();
                self.answer(page, Event::Failed { n, name: "InvalidStateError".into(), text: "The number of this request is in use.".into() });
                continue;
            }
            let mut new = None;
            if let Some(want) = a.version {
                let r = if e.base.is_some() || old == 0 { Ok(()) } else { e.load(&self.group, &self.cache) };
                if let Err(f) = r {
                    e.asks.pop_front();
                    let (name, text) = why(&f);
                    self.answer(page, Event::Failed { n, name: name.into(), text });
                    continue;
                }
                let old = e.version;
                let v = want.unwrap_or(old.max(1));
                if v < old {
                    e.asks.pop_front();
                    self.answer(page, Event::Failed { n, name: "VersionError".into(), text: format!("The requested version ({v}) is less than the existing version ({old}).") });
                    continue;
                }
                if v == old {
                    e.asks.pop_front();
                    e.conns.push(Conn { page, n, closing: false, told: false });
                    let defs = (*e.base.as_ref().unwrap().defs).clone();
                    if let Some(p) = self.pages.get_mut(&page) {
                        p.conns.insert(n, at);
                        p.say(&Event::Opened { n, version: v, defs });
                    }
                    continue;
                }
                new = Some(v);
            }
            // Everybody else has to go first.
            let (a, old) = (e.asks.front_mut().unwrap(), e.version);
            if !std::mem::replace(&mut a.asked, true) {
                for c in &mut e.conns {
                    c.told = c.closing;
                    if let Some(p) = self.pages.get_mut(&c.page).filter(|_| !c.closing) {
                        p.say(&Event::Version { conn: c.n, old, new });
                    }
                }
            }
            // Transactions have connections. Should one ever be without, it has to end first all the same.
            if !e.conns.is_empty() || !e.txs.is_empty() {
                if e.conns.iter().all(|c| c.told || c.closing) && !std::mem::replace(&mut a.blocked, true) {
                    self.say(page, Event::Blocked { n, old, new });
                }
                return;
            }
            // No new file while the folders are taken away. It goes on when we have heard of that ourselves (`In::Wipe`).
            if new.is_some() && e.base.is_none() && CLEARING.load(Relaxed) > 0 {
                return;
            }
            e.asks.pop_front();
            let Some(v) = new else {
                e.delete(&self.group);
                self.answer(page, Event::Deleted { n, old });
                continue;
            };
            if e.base.is_none() {
                if let Err(f) = e.create(&self.group, &self.cache) {
                    let (name, text) = why(&f);
                    self.answer(page, Event::Failed { n, name: name.into(), text });
                    continue;
                }
            }
            let b = e.base.as_ref().unwrap();
            self.last += 1;
            e.conns.push(Conn { page, n, closing: false, told: false });
            e.txs.insert(self.last, Live { page, n, conn: n, write: true, strict: false, up: Some(old), stores: vec![], started: true, failed: false, ops: VecDeque::new(), out: VecDeque::new(), tx: b.upgrade(v), kept: 0 });
            let defs = (*b.defs).clone();
            if let Some(p) = self.pages.get_mut(&page) {
                p.conns.insert(n, at);
                p.txs.insert(n, (at, self.last));
                p.say(&Event::Upgrade { n, old, new: v, defs });
            }
            return;
        }
    }

    // ---------------------------------------------------------------- transactions

    /// Does something for a while. Returns whether there is more to do.
    fn turn(&mut self) -> bool {
        let end = Instant::now() + Duration::from_millis(5);
        let l: Vec<u32> = self.bases.iter().filter(|(_, e)| !e.txs.is_empty() || !e.asks.is_empty() || e.version == 0).map(|(k, _)| *k).collect();
        for at in l {
            loop {
                self.asks(at);
                let Some(seq) = self.ready(at) else { break };
                if !self.step(at, seq, end) {
                    return true;
                }
            }
        }
        false
    }
    /// The first transaction that may run and has something to do.
    fn ready(&mut self, at: u32) -> Option<u64> {
        let e = self.bases.get_mut(&at)?;
        // Sets, as a database can have thousands of stores, and every transaction can name them all.
        let (mut read, mut written) = (HashSet::<u32>::new(), HashSet::<u32>::new());
        // Those after so many others have time.
        for (seq, t) in e.txs.iter_mut().take(100) {
            t.started = t.started || t.stores.iter().all(|s| !written.contains(s) && !(t.write && read.contains(s)));
            if t.started && !(t.ops.is_empty() && t.out.is_empty()) && self.pages.get(&t.page).is_some_and(|p| p.unseen < UNSEEN) {
                return Some(*seq);
            }
            if t.write { &mut written } else { &mut read }.extend(&t.stores);
        }
        None
    }
    /// Works on a transaction until it has nothing to do. False if the time is up before.
    fn step(&mut self, at: u32, seq: u64, end: Instant) -> bool {
        loop {
            let Some(e) = self.bases.get_mut(&at) else { return true };
            let (Some(t), Some(b)) = (e.txs.get_mut(&seq), &mut e.base) else { return true };
            let Some(p) = self.pages.get_mut(&t.page) else { return true };
            if p.unseen >= UNSEEN {
                return true;
            }
            let r = if let Some(o) = t.out.pop_front() {
                match o {
                    Out::Say(e) => {
                        p.say(&e);
                        Ok(())
                    }
                    Out::Far { no, piece, at, mut sum } => {
                        if at == 0 {
                            p.say(&Event::Room { no, len: piece.len });
                        }
                        b.file.read_part(piece, at, PART).and_then(|bytes| {
                            sum.add(&bytes);
                            let at = at + bytes.len() as u32;
                            if at < piece.len {
                                t.out.push_front(Out::Far { no, piece, at, sum });
                            } else if sum.end(at as usize) != piece.sum {
                                return Err(Fail::Damaged);
                            }
                            p.say(&Event::Part { no, bytes });
                            Ok(())
                        })
                    }
                }
            } else {
                let Some((op, size)) = t.ops.pop_front() else { return true };
                p.worked(size);
                if let Op::Commit { sure, .. } = op {
                    if t.failed && !sure {
                        continue;
                    }
                    let strict = t.strict;
                    match b.commit(&mut t.tx).and_then(|_| if strict { b.file.sync(&[]) } else { Ok(()) }) {
                        Ok(()) => {
                            e.version = b.version();
                            let (page, n, kept) = (t.page, t.n, t.kept);
                            p.say(&Event::Done(n));
                            p.txs.remove(&n);
                            p.free(kept);
                            e.txs.remove(&seq);
                            e.tidy();
                            debug_assert!(self.pages.contains_key(&page));
                        }
                        Err(f) => self.trouble(at, seq, f),
                    }
                    return Instant::now() < end;
                }
                do_op(b, t, p, op)
            };
            if let Err(f) = r {
                self.trouble(at, seq, f);
                return Instant::now() < end;
            }
            if Instant::now() >= end {
                return false;
            }
        }
    }
    fn with(&mut self, at: u32, seq: u64, go: impl FnOnce(&mut Base, &mut Live) -> file::Result<()>) {
        let Some(e) = self.bases.get_mut(&at) else { return };
        let (Some(b), Some(t)) = (&mut e.base, e.txs.get_mut(&seq)) else { return };
        if let Err(f) = go(b, t) {
            self.trouble(at, seq, f);
        }
    }
    fn trouble(&mut self, at: u32, seq: u64, f: Fail) {
        let (name, text) = why(&f);
        self.give_up(at, seq, name, &text);
        if let Fail::Damaged = f {
            // The next one who opens it gets what is still good.
            self.shut(at, name, &text);
            if let Some(e) = self.bases.get_mut(&at) {
                e.close(&self.group);
                e.broken = true;
            }
        }
    }
    fn give_up(&mut self, at: u32, seq: u64, name: &str, text: &str) {
        let Some((page, n)) = self.bases.get(&at).and_then(|e| e.txs.get(&seq)).map(|t| (t.page, t.n)) else { return };
        self.end(at, seq);
        self.say(page, Event::Aborted { tx: n, name: name.into(), text: text.into() });
    }
    /// Takes back what a transaction has done.
    fn end(&mut self, at: u32, seq: u64) {
        let Some(e) = self.bases.get_mut(&at) else { return };
        let Some(mut t) = e.txs.remove(&seq) else { return };
        if let Some(b) = &mut e.base {
            b.abort(&mut t.tx);
        }
        let up = t.up.is_some();
        if up {
            e.conns.retain(|c| (c.page, c.n) != (t.page, t.n));
        }
        e.tidy();
        if let Some(p) = self.pages.get_mut(&t.page) {
            p.txs.remove(&t.n);
            p.worked(t.ops.iter().map(|o| o.1).sum());
            p.free(t.kept);
            if up && p.conns.remove(&t.n).is_some() {
                p.free(ASKED);
            }
        }
    }
}
fn do_op(b: &mut Base, t: &mut Live, p: &mut Page, op: Op) -> file::Result<()> {
    let (up, write) = (t.up.is_some(), t.write);
    let mine = |s: &u32| up || t.stores.contains(s);
    let (req, r) = match op {
        Op::Get { tx, req, find } if mine(&find.store) => {
            let (mut items, mut far) = (vec![], vec![]);
            let r = b.find(&mut t.tx, &find, &mut items, &mut |piece| {
                p.last = p.last.wrapping_add(1);
                far.push(Out::Far { no: p.last, piece, at: 0, sum: Sum::default() });
                p.last
            })?;
            (req, r.map(|more| {
                t.out.extend(far);
                t.out.push_back(Out::Say(Event::Got { req, more: more.is_some(), items }));
                // The others ask again if they need more.
                if let Some(find) = more.filter(|f| f.whole) {
                    t.ops.push_front((Op::Get { tx, req, find }, 0));
                }
                None
            }))
        }
        Op::Count { req, store, index, range, .. } if mine(&store) => (req, b.number(&mut t.tx, store, index, &range)?.map(|n| Some(Event::Count { req, n }))),
        Op::Put { req, store, add, key, value, far, .. } if write && mine(&store) => (req, b.put(&mut t.tx, store, add, key, value, &far)?.map(|key| Some(Event::Key { req, key }))),
        Op::Remove { req, store, range, .. } if write && mine(&store) => (req, b.remove(&mut t.tx, store, &range)?.map(|_| Some(Event::Fine(req)))),
        Op::Clear { req, store, .. } if write && mine(&store) => (req, b.clear(&mut t.tx, store)?.map(|_| Some(Event::Fine(req)))),
        op if up => {
            let r = match op {
                Op::AddStore(_, s) => b.add_store(&mut t.tx, s),
                Op::DropStore(_, id) => b.drop_store(&mut t.tx, id),
                Op::NameStore(_, id, name) => b.name_store(&mut t.tx, id, name),
                Op::AddIndex(_, store, x) => b.add_index(&mut t.tx, store, x),
                Op::DropIndex(_, id) => b.drop_index(&mut t.tx, id),
                Op::NameIndex(_, id, name) => b.name_index(&mut t.tx, id, name),
                _ => Ok(Ok(())),
            }?;
            // Nobody waits for these, so the whole transaction has failed.
            return r.map_err(Fail::Index);
        }
        // No page would ask for this.
        _ => return Ok(()),
    };
    match r {
        Ok(e) => e.iter().for_each(|e| p.say(e)),
        Err(e) => {
            let (name, text) = parts(e);
            t.failed = true;
            p.say(&Event::Failed { n: req, name: name.into(), text });
        }
    }
    Ok(())
}
impl Entry {
    fn load(&mut self, g: &Arc<Group>, cache: &Rc<Cell<usize>>) -> file::Result<()> {
        let Some(p) = &self.path else { return Err(Fail::Damaged) };
        room_for_file(cache, OPEN.0)?;
        let f = match std::fs::OpenOptions::new().read(true).write(true).open(p) {
            Ok(f) => f,
            Err(e) => {
                opened(cache, false);
                return Err(e.into());
            }
        };
        let told = g.files.lock().unwrap().remove(p).unwrap_or(0);
        match Base::open(Disk::new(f), cache.clone(), g.clone(), told, self.broken) {
            Ok(b) => {
                self.version = b.version();
                self.base = Some(b);
                self.broken = false;
            }
            Err(e) => {
                g.files.lock().unwrap().insert(p.clone(), told);
                opened(cache, false);
                let Fail::Damaged = e else { return Err(e) };
                // Nothing in it can be saved. There is none, then.
                self.delete(g);
            }
        }
        Ok(())
    }
    fn create(&mut self, g: &Arc<Group>, cache: &Rc<Cell<usize>>) -> file::Result<()> {
        room_for_file(cache, if self.path.is_some() { OPEN.0 } else { OPEN.1 })?;
        let f = match &self.path {
            Some(p) => std::fs::create_dir_all(p.parent().unwrap()).and_then(|_| std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(p)),
            None => system::unnamed_file(),
        };
        match f {
            Ok(f) => self.base = Some(Base::new(Disk::new(f), cache.clone(), g.clone(), self.name.clone())),
            Err(e) => {
                opened(cache, false);
                return Err(e.into());
            }
        }
        Ok(())
    }
    fn close(&mut self, g: &Group) {
        if let Some(b) = self.base.take() {
            opened(b.cache(), false);
            if let Some(p) = &self.path {
                g.files.lock().unwrap().insert(p.clone(), b.told());
            }
        }
        (self.idle, self.loose) = (None, None);
    }
    fn delete(&mut self, g: &Group) {
        let open = self.base.take().map(|b| {
            opened(b.cache(), false);
            b.told()
        });
        g.delete(self.path.as_deref(), open);
        (self.version, self.broken) = (0, false);
    }
    /// Forgets connections that are closed and have nothing more to do.
    fn tidy(&mut self) {
        let txs = &self.txs;
        self.conns.retain(|c| !c.closing || txs.values().any(|t| (t.page, t.conn) == (c.page, c.n)));
    }
}
/// Another file is open, or one less. All share the memory for nodes.
fn opened(cache: &Rc<Cell<usize>>, more: bool) {
    if more { FILES.fetch_add(1, Relaxed) } else { FILES.fetch_sub(1, Relaxed) };
    let n = if more { Rc::strong_count(cache) } else { Rc::strong_count(cache).saturating_sub(2) };
    cache.set(CACHE / n.max(1));
}
fn room_for_file(cache: &Rc<Cell<usize>>, most: usize) -> file::Result<()> {
    if Rc::strong_count(cache) > most || FILES.load(Relaxed) >= OPEN.1 {
        return Err(Fail::Full);
    }
    opened(cache, true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use talk::{Defs, Find, Range, Store};

    struct Tab(Client, Receiver<Event>, Arc<AtomicU64>);
    impl Tab {
        fn new(group: &str, origin: &str) -> Tab {
            let (tx, rx) = channel();
            let q = Arc::new(AtomicU64::new(0));
            Tab(connect(group, origin, q.clone(), Box::new(move |b| {
                let mut b = &b[8..];
                while !b.is_empty() {
                    let _ = tx.send(Event::get(&mut b).unwrap());
                }
            })), rx, q)
        }
        fn say(&self, l: &[Op]) {
            let mut b = vec![];
            l.iter().for_each(|o| o.put(&mut b));
            self.0.send(b);
        }
        fn hear(&self) -> Event {
            self.1.recv_timeout(Duration::from_secs(20)).unwrap()
        }
        fn quiet(&self) -> bool {
            self.1.recv_timeout(Duration::from_millis(60)).is_err()
        }
        /// Opens a database with a store 1 in it.
        fn open(&self, n: u32, version: Option<u64>) -> Defs {
            self.say(&[Op::Open { n, name: text("db"), version }]);
            match self.hear() {
                Event::Upgrade { defs, .. } => {
                    self.say(&[Op::AddStore(n, Store { id: 1, name: text("s"), path: value::Path::None, auto: false, indexes: vec![] }), Op::Commit { tx: n, sure: true }]);
                    assert!(matches!(self.hear(), Event::Done(_)));
                    defs
                }
                Event::Opened { defs, .. } => defs,
                _ => panic!(),
            }
        }
        fn usage(&self) -> (u64, u64) {
            self.say(&[Op::Usage(99)]);
            loop {
                if let Event::Usage { used, most, .. } = self.hear() {
                    return (used, most);
                }
            }
        }
    }
    fn text(s: &str) -> Vec<u8> {
        let mut k = vec![];
        key::text(&mut k, s.encode_utf16());
        k
    }
    fn begin(n: u32, write: bool) -> Op {
        Op::Begin { n, conn: 1, write, strict: false, stores: vec![1] }
    }
    fn put(tx: u32, k: &str, n: usize) -> Op {
        // An empty list, and what is after it does not matter here.
        Op::Put { tx, req: 7, store: 1, add: false, key: Some(text(k)), value: [&[1, 9, 0, 0][..], &vec![0; n]].concat(), far: vec![] }
    }
    fn every() -> Range {
        Range { lo: vec![], hi: talk::ALL.to_vec() }
    }
    fn count(tx: u32) -> Op {
        Op::Count { tx, req: 8, store: 1, index: 0, range: every() }
    }

    #[test]
    fn one_after_the_other() {
        let (a, b) = (Tab::new("turns", "o"), Tab::new("turns", "o"));
        a.open(1, None);
        b.open(1, None);
        // Those who read do not wait for each other, and one who writes waits for all before.
        a.say(&[begin(2, false), count(2)]);
        assert!(matches!(a.hear(), Event::Count { n: 0, .. }));
        b.say(&[begin(2, false), count(2), begin(3, true), put(3, "k", 9)]);
        assert!(matches!(b.hear(), Event::Count { n: 0, .. }));
        assert!(b.quiet());
        // Whoever reads after that waits, too, and sees what was written.
        a.say(&[begin(4, false), count(4)]);
        a.say(&[Op::Commit { tx: 2, sure: true }]);
        assert!(matches!(a.hear(), Event::Done(2)) && b.quiet());
        b.say(&[Op::Commit { tx: 2, sure: true }]);
        assert!(matches!(b.hear(), Event::Done(2)));
        assert!(matches!(b.hear(), Event::Key { .. }) && a.quiet());
        // A page that is gone in the middle takes with it what it did.
        drop(b);
        assert!(matches!(a.hear(), Event::Count { n: 0, .. }));
    }

    #[test]
    fn whoever_is_in_the_way_hears_it() {
        let (a, b) = (Tab::new("way", "o"), Tab::new("way", "o"));
        a.open(1, None);
        b.say(&[Op::Open { n: 1, name: text("db"), version: Some(3) }]);
        assert!(matches!(a.hear(), Event::Version { conn: 1, old: 1, new: Some(3) }) && b.quiet());
        a.say(&[Op::Told(1)]);
        assert!(matches!(b.hear(), Event::Blocked { old: 1, new: Some(3), .. }));
        a.say(&[begin(2, true), put(2, "k", 1), Op::Close(1)]);
        assert!(matches!(a.hear(), Event::Key { .. }) && b.quiet());
        a.say(&[Op::Commit { tx: 2, sure: true }]);
        assert!(matches!(b.hear(), Event::Upgrade { old: 1, new: 3, .. }));
        // The upgrade does not come to an end, so there is still the old version.
        b.say(&[Op::Abort(1)]);
        a.say(&[Op::Delete { n: 5, name: text("db") }]);
        assert!(matches!(a.hear(), Event::Done(2)));
        assert!(matches!(a.hear(), Event::Deleted { n: 5, old: 1 }));
        assert_eq!(a.usage().0, 0);
    }

    #[test]
    fn nobody_gets_more_than_there_is() {
        let (a, b) = (Tab::new("full", "a"), Tab::new("full", "b"));
        a.open(1, None);
        b.open(1, None);
        a.say(&[begin(2, true)]);
        for i in 0..8 {
            a.say(&[put(2, &i.to_string(), 24 << 20)]);
        }
        (0..8).for_each(|_| assert!(matches!(a.hear(), Event::Key { .. })));
        a.say(&[Op::Commit { tx: 2, sure: true }]);
        assert!(matches!(a.hear(), Event::Done(2)));
        // What others in the same tab have counts, but one does not hear how much that is.
        let (used, most) = b.usage();
        assert!(used < 1 << 20 && most == MOST_IN_MEMORY, "{used} {most}");
        assert!(a.usage().0 > 190 << 20);
        b.say(&[begin(2, true)]);
        for i in 0..3 {
            b.say(&[put(2, &i.to_string(), 24 << 20)]);
        }
        let e = (0..3).map(|_| b.hear()).find(|e| !matches!(e, Event::Key { .. }));
        assert!(matches!(e, Some(Event::Aborted { tx: 2, name, .. }) if name == "QuotaExceededError"));
        b.say(&[begin(3, false), count(3)]);
        assert!(matches!(b.hear(), Event::Count { n: 0, .. }));
        // Only what it keeps open still counts: a connection, and a transaction with one store.
        assert_eq!(b.2.load(Relaxed), ASKED + LIVE + 4);
        b.say(&[Op::Commit { tx: 3, sure: true }, Op::Close(1)]);
        assert!(matches!(b.hear(), Event::Done(3)));
        b.usage();
        assert_eq!(b.2.load(Relaxed), 0);
    }

    #[test]
    fn what_stays_open_counts() {
        let a = Tab::new("open", "o");
        a.open(1, None);
        // As many transactions as a page may have open, and one more.
        let most = ((KEPT - ASKED) / (LIVE + 4)) as u32;
        a.say(&(0..most + 1).map(|i| begin(i + 2, false)).collect::<Vec<_>>());
        assert!(matches!(a.hear(), Event::Aborted { tx, name, .. } if tx == most + 2 && name == "QuotaExceededError"));
        assert!(a.2.load(Relaxed) <= KEPT);
        // The others are as they were.
        a.say(&[count(2), Op::Commit { tx: 2, sure: true }]);
        assert!(matches!(a.hear(), Event::Count { n: 0, .. }));
        assert!(matches!(a.hear(), Event::Done(2)));
    }

    #[test]
    fn hidden_ones_are_told_to_nobody() {
        let a = Tab::new("hidden", "o");
        let (before, _) = a.usage();
        a.say(&[Op::Open { n: 1, name: key::hidden("db"), version: Some(1) }]);
        assert!(matches!(a.hear(), Event::Upgrade { n: 1, old: 0, .. }));
        a.say(&[Op::AddStore(1, Store { id: 1, name: text("s"), path: value::Path::None, auto: false, indexes: vec![] }), Op::Commit { tx: 1, sure: true }]);
        assert!(matches!(a.hear(), Event::Done(1)));
        a.say(&[begin(2, true), put(2, "k", 100_000), Op::Commit { tx: 2, sure: true }]);
        assert!(matches!(a.hear(), Event::Key { .. }));
        assert!(matches!(a.hear(), Event::Done(2)));
        // One with the name that a page can give is another one.
        a.open(3, None);
        a.say(&[Op::List(4)]);
        assert!(matches!(a.hear(), Event::Listed { all, .. } if all.len() == 1 && all[0].0 == text("db")));
        assert!(a.usage().0 < before + 100_000);
        // Other things than these are no names.
        let mut n = vec![];
        key::number(&mut n, key::NUMBER, 1.);
        a.say(&[Op::Open { n: 5, name: n, version: None }]);
        assert!(matches!(a.hear(), Event::Closed(_)));
    }

    #[test]
    fn an_upgrade_is_alone() {
        let a = Tab::new("alone", "o");
        // A number that is in use opens nothing, and the first stays what it was.
        a.say(&[Op::Open { n: 1, name: text("db"), version: None }, Op::Open { n: 1, name: text("other"), version: None }]);
        assert!(matches!(a.hear(), Event::Upgrade { n: 1, old: 0, .. }));
        assert!(matches!(a.hear(), Event::Failed { n: 1, .. }));
        // A second transaction in a database that is upgraded: no page asks for that.
        a.say(&[begin(2, true)]);
        assert!(matches!(a.hear(), Event::Closed(1)));
        assert_eq!(a.2.load(Relaxed), 0);
        // Nothing of it is left, so somebody else can have the database.
        let b = Tab::new("alone", "o");
        b.open(1, None);
        // Stores that are not there, or the same one twice: no page asks for that either.
        for stores in [vec![1, 2], vec![1, 1]] {
            let c = Tab::new("alone", "o");
            c.open(1, None);
            c.say(&[Op::Begin { n: 2, conn: 1, write: false, strict: false, stores }]);
            assert!(matches!(c.hear(), Event::Closed(1)));
        }
    }

    #[test]
    fn nonsense_ends_it() {
        let find = |most, range| Op::Get { tx: 2, req: 1, find: Find { store: 1, index: 0, range, skip: 0, back: false, once: false, values: true, most, enough: 0, whole: true } };
        let a = Tab::new("odd", "o");
        a.open(1, None);
        // Stores that it has not named, others' transactions, ranges the wrong way round.
        a.say(&[begin(2, false), put(2, "k", 1), Op::Clear { tx: 2, req: 3, store: 9 }, Op::Commit { tx: 77, sure: true }, Op::Close(44), Op::Abort(45), Op::Seen(u64::MAX)]);
        a.say(&[find(0, every()), find(u32::MAX, Range { lo: text("z"), hi: text("a") }), Op::DropStore(2, 1), count(2)]);
        let mut n = 0;
        while !matches!(a.hear(), Event::Count { n: 0, .. }) {
            n += 1;
        }
        assert!(n < 4);
        a.0.send(vec![251; 9]);
        assert!(matches!(a.hear(), Event::Closed(1)));
        assert_eq!(a.2.load(Relaxed), 0);
        a.say(&[Op::List(1)]);
        assert!(a.quiet());
    }
}
