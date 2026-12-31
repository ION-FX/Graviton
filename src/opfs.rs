//! Files that the pages of an origin make for themselves (`navigator.storage.getDirectory()`). They have nothing to do with
//! those of the user. Like databases they belong to the browser's process, and pages ask for what they want. What a page
//! sends is not to be trusted: names are never names on the disk, there a file has a number, and the tree with
//! the names is in a file next to them.
//!
//! Every page or worker that uses them has a thread here, which does one thing after the other.
use crate::apart::wire::{choices, Wire};
use crate::idb::{self, Group};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// How many files and folders an origin can have, and how many folders can be in each other. Things in things are
/// looked at with functions that call themselves.
const ENTRIES: usize = 200_000;
const DEEP: usize = 300;
/// The longest name, in bytes.
pub const NAME: usize = 1000;
/// What is open at the same time, for one page.
const OPEN: usize = 2000;
/// Files that are really open all the time, for one page.
const HELD: usize = 100;
/// The most that is read at once.
const PART: u64 = 16 << 20;
/// Work that a tab has given us and that is not done yet, see `idb`.
const QUEUED: u64 = 512 << 20;
/// What a question counts for in there besides its bytes: some of them have hardly any.
const ASKED: u64 = 256;
/// Changes of the tree are on the disk after this time.
const SOON: Duration = Duration::from_millis(300);

pub enum Op {
    /// The file or folder with this name; `make`: it is made if there is none.
    Get { path: Vec<String>, dir: bool, make: bool },
    List(Vec<String>),
    /// `all`: with everything that is in it.
    Remove { path: Vec<String>, all: bool },
    Move { path: Vec<String>, to: Vec<String> },
    /// A file as it is now, for reading.
    See(Vec<String>),
    /// `mode` is one of `Mode`. A writer gets a file of its own, which takes the place of the old one in the end; `keep`: it
    /// begins with what is in there.
    Open { path: Vec<String>, mode: u8, keep: bool },
    /// What comes after it goes there.
    Put { no: u32, at: u64 },
    Take { no: u32, at: u64, n: u64 },
    Size(u32),
    Cut { no: u32, size: u64 },
    Flush(u32),
    Close(u32),
    /// What a writer has written is not wanted.
    Drop(u32),
    /// How many bytes the files of this origin have.
    Usage,
}
/// What comes back. Bytes come after it.
pub enum Answer {
    Fine,
    /// The name of a `DOMException` and its text.
    No { name: String, text: String },
    Number(u64),
    Bytes,
    /// Names, and whether they are folders.
    List(Vec<(String, bool)>),
    /// The file itself comes along, or its bytes. The time is in milliseconds since 1970.
    Seen { size: u64, time: u64 },
}
choices!(Op {
    1 Get { path, dir, make }, 2 List(a), 3 Remove { path, all }, 4 Move { path, to }, 5 See(a), 6 Open { path, mode, keep }, 7 Put { no, at }, 8 Take { no, at, n },
    9 Size(a), 10 Cut { no, size }, 11 Flush(a), 12 Close(a), 13 Drop(a), 14 Usage,
});
choices!(Answer { 1 Fine, 2 No { name, text }, 3 Number(a), 4 Bytes, 5 List(a), 6 Seen { size, time } });

/// Who uses a file. Only the same can go together, and of those only some.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    /// Writers that do not see each other. The last one wins.
    Siloed,
    Exclusive,
    /// These have the file itself.
    ReadWrite,
    ReadOnly,
    Unsafe,
}
impl Mode {
    fn of(n: u8) -> Option<Mode> {
        [Mode::Siloed, Mode::Exclusive, Mode::ReadWrite, Mode::ReadOnly, Mode::Unsafe].get(n as usize).copied()
    }
    fn with(self, o: Mode) -> bool {
        self == o && matches!(self, Mode::Siloed | Mode::ReadOnly | Mode::Unsafe)
    }
    fn writer(self) -> bool {
        matches!(self, Mode::Siloed | Mode::Exclusive)
    }
}

struct No(&'static str, &'static str);
type Res<T> = Result<T, No>;
const GONE: No = No("NotFoundError", "A requested file or directory could not be found at the time an operation was processed.");
const OTHER: No = No("TypeMismatchError", "The path supplied exists, but was not an entry of requested type.");
const USED: No = No("NoModificationAllowedError", "An attempt was made to modify an object where modifications are not allowed.");
const FULL: No = No("QuotaExceededError", "The operation failed because it would cause the application to exceed its storage quota.");
const CLOSED: No = No("InvalidStateError", "The file has been closed.");
const BAD: No = No("InvalidModificationError", "The object can not be modified in this way.");
const LATE: No = No("NotReadableError", "The file could not be read or written.");
impl From<io::Error> for No {
    fn from(e: io::Error) -> No {
        match e.kind() {
            ErrorKind::NotFound => GONE,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => FULL,
            _ => LATE,
        }
    }
}

// ---------------------------------------------------------------- contents

/// The bytes of a file if there is no folder for them, and when they were changed.
type Memory = Arc<Mutex<(Vec<u8>, u64)>>;
/// A file that can be read and written.
enum Thing {
    Disk(File),
    Memory(Memory),
}
fn now() -> u64 {
    UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as u64)
}
impl Thing {
    fn len(&self) -> io::Result<u64> {
        match self {
            Thing::Disk(f) => Ok(f.metadata()?.len()),
            Thing::Memory(m) => Ok(lock(m).0.len() as u64),
        }
    }
    fn cut(&self, n: u64) -> io::Result<()> {
        match self {
            Thing::Disk(f) => f.set_len(n),
            Thing::Memory(m) => {
                let mut m = lock(m);
                m.0.resize(n as usize, 0);
                m.1 = now();
                Ok(())
            }
        }
    }
    fn write(&self, mut b: &[u8], mut at: u64) -> io::Result<()> {
        match self {
            Thing::Disk(f) => {
                while !b.is_empty() {
                    #[cfg(unix)]
                    let n = std::os::unix::fs::FileExt::write_at(f, b, at)?;
                    #[cfg(windows)]
                    let n = std::os::windows::fs::FileExt::seek_write(f, b, at)?;
                    if n == 0 {
                        return Err(ErrorKind::WriteZero.into());
                    }
                    (b, at) = (&b[n..], at + n as u64);
                }
            }
            Thing::Memory(m) => {
                let mut m = lock(m);
                let (at, end) = (at as usize, at as usize + b.len());
                if m.0.len() < end {
                    m.0.resize(end, 0);
                }
                m.0[at..end].copy_from_slice(b);
                m.1 = now();
            }
        }
        Ok(())
    }
    /// Adds up to `n` bytes to `to`, fewer only at the end of the file.
    fn read(&self, at: u64, n: u64, to: &mut Vec<u8>) -> io::Result<()> {
        let n = n.min(self.len()?.saturating_sub(at)) as usize;
        match self {
            Thing::Disk(f) => {
                let from = to.len();
                to.resize(from + n, 0);
                let mut have = 0;
                while have < n {
                    let (b, at) = (&mut to[from + have..], at + have as u64);
                    #[cfg(unix)]
                    let k = std::os::unix::fs::FileExt::read_at(f, b, at)?;
                    #[cfg(windows)]
                    let k = std::os::windows::fs::FileExt::seek_read(f, b, at)?;
                    if k == 0 {
                        break;
                    }
                    have += k;
                }
                to.truncate(from + have);
            }
            Thing::Memory(m) => to.extend(lock(m).0.iter().skip(at as usize).take(n)),
        }
        Ok(())
    }
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A file in the tree: its number, and what is in it if that is not on the disk.
#[derive(Clone)]
struct Leaf {
    no: u64,
    memory: Option<Memory>,
}
enum Node {
    Dir(BTreeMap<String, Node>),
    File(Leaf),
}
impl Node {
    fn leaves(&self, f: &mut impl FnMut(&Leaf)) {
        match self {
            Node::Dir(l) => l.values().for_each(|n| n.leaves(f)),
            Node::File(l) => f(l),
        }
    }
    fn count(&self) -> usize {
        1 + if let Node::Dir(l) = self { l.values().map(Node::count).sum() } else { 0 }
    }
    fn deep(&self) -> usize {
        1 + if let Node::Dir(l) = self { l.values().map(Node::deep).max().unwrap_or(0) } else { 0 }
    }
    /// As it is on the disk: a file is its number, and a folder 0 and what is in it.
    fn put(&self, o: &mut Vec<u8>) {
        match self {
            Node::File(l) => l.no.put(o),
            Node::Dir(l) => {
                0u64.put(o);
                l.len().put(o);
                l.iter().for_each(|(k, n)| (k.put(o), n.put(o)).1);
            }
        }
    }
    fn get(i: &mut &[u8], deep: usize) -> Option<Node> {
        let no = u64::get(i)?;
        if no != 0 {
            return Some(Node::File(Leaf { no, memory: None }));
        }
        let n = usize::get(i)?;
        (deep <= DEEP + 1).then_some(())?;
        (0..n).map(|_| Some((String::get(i)?, Node::get(i, deep + 1)?))).collect::<Option<_>>().map(Node::Dir)
    }
}

// ---------------------------------------------------------------- an origin

struct Tree {
    root: BTreeMap<String, Node>,
    count: usize,
    /// The last number that a file has got.
    last: u64,
    locks: Vec<(Vec<String>, Mode)>,
    /// Since when it differs from what is on the disk.
    dirty: Option<Instant>,
    /// How often the user has cleared everything. What was open before that is gone.
    age: u32,
}
struct Place {
    dir: Option<PathBuf>,
    group: Arc<Group>,
    /// What its files have together.
    used: AtomicU64,
    tree: Mutex<Tree>,
}
const INDEX: &str = "tree";
impl Place {
    fn new(group: Arc<Group>, dir: Option<PathBuf>) -> Place {
        let mut t = Tree { root: BTreeMap::new(), count: 0, last: 0, locks: vec![], dirty: None, age: 0 };
        let read = dir.as_ref().and_then(|d| std::fs::read(d.join(INDEX)).ok());
        // The first byte is the version of this.
        if let Some(Node::Dir(l)) = read.as_ref().and_then(|b| b.strip_prefix(&[1])).and_then(|mut b| Node::get(&mut b, 0)) {
            let all = Node::Dir(l);
            t.count = all.count() - 1;
            all.leaves(&mut |l| t.last = t.last.max(l.no));
            if let Node::Dir(l) = all {
                t.root = l;
            }
        }
        // What was written and never became part of it, because the browser came to its end.
        let mut used = 0;
        if let Some(d) = &dir {
            let mut known = HashSet::new();
            t.root.values().for_each(|n| n.leaves(&mut |l| known.extend([l.no.to_string()])));
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let name = e.file_name().into_string().unwrap_or_default();
                let n = e.metadata().map_or(0, |m| m.len());
                if known.contains(&name) {
                    used += n;
                } else if name != INDEX && std::fs::remove_file(e.path()).is_ok() {
                    group.give(n);
                }
            }
        }
        Place { dir, group, used: used.into(), tree: Mutex::new(t) }
    }
    fn give(&self, n: u64) {
        self.used.fetch_sub(n, Relaxed);
        self.group.give(n);
    }
    /// Does something that needs so much more room, if there is any left.
    fn grow(&self, n: u64, f: impl FnOnce() -> io::Result<()>) -> Res<()> {
        if !self.group.take(n) {
            return Err(FULL);
        }
        self.used.fetch_add(n, Relaxed);
        f().inspect_err(|_| self.give(n)).map_err(Into::into)
    }
    fn path(&self, l: &Leaf) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(l.no.to_string()))
    }
    fn open(&self, l: &Leaf, write: bool) -> io::Result<Thing> {
        Ok(match (&l.memory, self.path(l)) {
            (Some(m), _) => Thing::Memory(m.clone()),
            (None, Some(p)) => Thing::Disk(if write { File::options().read(true).write(true).open(p)? } else { File::open(p)? }),
            (None, None) => return Err(ErrorKind::NotFound.into()),
        })
    }
    /// An empty file with a new number.
    fn fresh(&self, t: &mut Tree) -> io::Result<Leaf> {
        t.last += 1;
        let l = Leaf { no: t.last, memory: self.dir.is_none().then(|| Arc::new(Mutex::new((vec![], now())))) };
        if let Some(p) = self.path(&l) {
            if let Some(d) = &self.dir {
                std::fs::create_dir_all(d)?;
            }
            File::create(p)?;
        }
        Ok(l)
    }
    /// Nobody needs its contents any more.
    fn delete(&self, l: &Leaf) {
        let n = self.open(l, false).and_then(|f| f.len()).unwrap_or(0);
        self.give(n);
        self.path(l).map(std::fs::remove_file);
    }
    fn changed(&self, t: &mut Tree) {
        if self.dir.is_some() {
            t.dirty.get_or_insert_with(Instant::now);
        }
    }
    /// Puts the tree on the disk. `sure`: it is there even if the power fails now.
    fn save(&self, t: &mut Tree, sure: bool) -> io::Result<()> {
        let (Some(d), Some(_)) = (&self.dir, t.dirty) else { return Ok(()) };
        if t.root.is_empty() && !d.exists() {
            t.dirty = None;
            return Ok(());
        }
        let mut b = vec![1];
        let all = Node::Dir(std::mem::take(&mut t.root));
        all.put(&mut b);
        if let Node::Dir(l) = all {
            t.root = l;
        }
        let new = d.join("new");
        std::fs::create_dir_all(d)?;
        let mut f = File::create(&new)?;
        io::Write::write_all(&mut f, &b)?;
        if sure {
            f.sync_all()?;
        }
        drop(f);
        std::fs::rename(new, d.join(INDEX))?;
        t.dirty = None;
        Ok(())
    }
}
impl Tree {
    /// What is in a folder.
    fn dir(&mut self, path: &[String]) -> Res<&mut BTreeMap<String, Node>> {
        let mut at = &mut self.root;
        for p in path {
            at = match at.get_mut(p).ok_or(GONE)? {
                Node::Dir(l) => l,
                Node::File(_) => return Err(OTHER),
            };
        }
        Ok(at)
    }
    fn file(&mut self, path: &[String]) -> Res<Leaf> {
        let (name, dir) = path.split_last().ok_or(OTHER)?;
        match self.dir(dir)?.get(name).ok_or(GONE)? {
            Node::File(l) => Ok(l.clone()),
            Node::Dir(_) => Err(OTHER),
        }
    }
    /// Whether somebody uses this, or something in it.
    fn used(&self, path: &[String]) -> bool {
        self.locks.iter().any(|(p, _)| p.starts_with(path))
    }
    fn unlock(&mut self, path: &[String], mode: Mode) {
        if let Some(i) = self.locks.iter().position(|(p, m)| p == path && *m == mode) {
            self.locks.swap_remove(i);
        }
    }
}
/// Names that could stand for something else than a file in this folder.
fn good(path: &[String]) -> bool {
    path.len() <= DEEP && path.iter().all(|n| !n.is_empty() && n != "." && n != ".." && n.len() <= NAME && !n.contains(['/', '\\', '\0']))
}

// ---------------------------------------------------------------- from outside

static PLACES: Mutex<BTreeMap<(String, String), Arc<Place>>> = Mutex::new(BTreeMap::new());

/// Gets what is to be said to the page, and the file that goes with it.
pub type Back = Box<dyn FnOnce(Vec<u8>, Option<File>) + Send>;
struct Do(Vec<u8>, Back);
/// A page or a worker that uses such files. When it goes, what it has open is closed, and nobody gets to see what its writers have written.
pub struct Client {
    to: Option<Sender<Do>>,
    queued: Arc<AtomicU64>,
}
/// `group`: the site in whose tab all this is; `origin`: whose files they are, there. `queued` counts what is waiting to
/// be done for a tab.
pub fn connect(group: &str, origin: &str, queued: Arc<AtomicU64>) -> Client {
    let (to, rx) = channel();
    let (name, q) = ((group.to_string(), origin.to_string()), queued.clone());
    let _ = std::thread::Builder::new().name("site files".into()).stack_size(4 << 20).spawn(move || run(name, q, rx));
    Client { to: Some(to), queued }
}
impl Client {
    /// `b` is an `Op`, and what is to be written.
    pub fn ask(&mut self, b: Vec<u8>, back: Back) {
        let n = b.len() as u64 + ASKED;
        if self.queued.fetch_add(n, Relaxed) + n > QUEUED {
            self.queued.fetch_sub(n, Relaxed);
            // A page that behaves waits before there is so much.
            self.to = None;
        }
        match &self.to {
            Some(to) => {
                if let Err(e) = to.send(Do(b, back)) {
                    self.queued.fetch_sub(n, Relaxed);
                    refuse(e.0 .1);
                }
            }
            None => refuse(back),
        }
    }
}
/// An answer for somebody who gets nothing here.
pub fn refuse(back: Back) {
    let mut o = vec![];
    Answer::from(No("InvalidStateError", "The files of this origin cannot be used here.")).put(&mut o);
    back(o, None);
}
impl From<No> for Answer {
    fn from(n: No) -> Answer {
        Answer::No { name: n.0.into(), text: n.1.into() }
    }
}
/// Deletes everything.
pub fn clear() {
    let l = lock(&PLACES);
    // Nobody can change anything as long as we have these.
    let mut all: Vec<_> = l.values().map(|p| (p, lock(&p.tree))).collect();
    for (p, t) in &mut all {
        std::mem::take(&mut t.root).values().for_each(|n| n.leaves(&mut |l| p.delete(l)));
        (t.count, t.dirty) = (0, None);
        t.locks.clear();
        t.age += 1;
    }
    if let Some(d) = idb::site_files() {
        let _ = std::fs::remove_dir_all(d);
    }
}
/// Makes sure that the trees are on the disk.
pub fn quit() {
    lock(&PLACES).values().for_each(|p| drop(p.save(&mut lock(&p.tree), true)));
}

// ---------------------------------------------------------------- what a page wants

struct Held {
    path: Vec<String>,
    mode: Mode,
    leaf: Leaf,
    /// None: it is opened whenever it is needed.
    thing: Option<Thing>,
    age: u32,
}
struct Work {
    place: Arc<Place>,
    held: HashMap<u32, Held>,
    last: u32,
}
fn run(name: (String, String), queued: Arc<AtomicU64>, rx: Receiver<Do>) {
    let place = lock(&PLACES).entry(name.clone()).or_insert_with(|| {
        let (group, dir) = idb::group(&name.0);
        Arc::new(Place::new(group, dir.map(|d| d.join(idb::file_name(&name.1)))))
    }).clone();
    place.group.measure();
    let mut w = Work { place, held: HashMap::new(), last: 0 };
    loop {
        let wait = lock(&w.place.tree).dirty.map(|t| SOON.saturating_sub(t.elapsed()));
        let r = if let Some(t) = wait { rx.recv_timeout(t) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match r {
            Ok(Do(b, back)) => {
                let (mut o, mut rest) = (vec![], vec![]);
                let mut i = &b[..];
                let r = match Op::get(&mut i) {
                    Some(op) => w.work(op, i, &mut rest),
                    None => Err(BAD),
                };
                queued.fetch_sub(b.len() as u64 + ASKED, Relaxed);
                let (a, f) = r.unwrap_or_else(|e| (e.into(), None));
                a.put(&mut o);
                o.append(&mut rest);
                back(o, f);
            }
            Err(RecvTimeoutError::Timeout) => {
                let mut t = lock(&w.place.tree);
                if w.place.save(&mut t, false).is_err() {
                    // Perhaps later.
                    t.dirty = Some(Instant::now() + Duration::from_secs(5));
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let held: Vec<u32> = w.held.keys().copied().collect();
    held.into_iter().for_each(|n| drop(w.close(n, false)));
    let mut l = lock(&PLACES);
    // Who comes now waits for the list, and then reads what is on the disk.
    if Arc::strong_count(&w.place) == 2 {
        let _ = w.place.save(&mut lock(&w.place.tree), true);
        // Without a folder this is all there is.
        if w.place.dir.is_some() {
            l.remove(&name);
        }
    }
}
type Out = Res<(Answer, Option<File>)>;
fn fine() -> Out {
    Ok((Answer::Fine, None))
}
impl Work {
    fn work(&mut self, op: Op, bytes: &[u8], rest: &mut Vec<u8>) -> Out {
        let p = self.place.clone();
        match op {
            Op::Get { path, .. } | Op::List(path) | Op::Remove { path, .. } | Op::See(path) | Op::Open { path, .. } if !good(&path) => Err(BAD),
            Op::Get { path, dir, make } => {
                let t = &mut *lock(&p.tree);
                let Some((name, up)) = path.split_last() else { return fine() };
                let full = t.count >= ENTRIES;
                match t.dir(up)?.get(name) {
                    Some(n) if matches!(n, Node::Dir(_)) == dir => return fine(),
                    Some(_) => return Err(OTHER),
                    None if !make => return Err(GONE),
                    None if full => return Err(FULL),
                    None => {}
                }
                let n = if dir { Node::Dir(BTreeMap::new()) } else { Node::File(p.fresh(t)?) };
                t.dir(up)?.insert(name.clone(), n);
                t.count += 1;
                p.changed(t);
                fine()
            }
            Op::List(path) => {
                let t = &mut *lock(&p.tree);
                Ok((Answer::List(t.dir(&path)?.iter().map(|(k, n)| (k.clone(), matches!(n, Node::Dir(_)))).collect()), None))
            }
            Op::Remove { path, all } => {
                let t = &mut *lock(&p.tree);
                let used = t.used(&path);
                let old = match path.split_last() {
                    Some((name, up)) => {
                        let l = t.dir(up)?;
                        match l.get(name).ok_or(GONE)? {
                            _ if used => return Err(USED),
                            Node::Dir(l) if !all && !l.is_empty() => return Err(BAD),
                            _ => l.remove(name).ok_or(GONE)?,
                        }
                    }
                    None if used => return Err(USED),
                    // The folder of the origin itself goes with everything.
                    None => {
                        // It is not in anything that could be one entry less.
                        t.count += 1;
                        Node::Dir(std::mem::take(&mut t.root))
                    }
                };
                t.count -= old.count();
                old.leaves(&mut |l| p.delete(l));
                p.changed(t);
                fine()
            }
            Op::Move { path, to } => {
                if !good(&path) || !good(&to) {
                    return Err(BAD);
                }
                let t = &mut *lock(&p.tree);
                let (Some((name, up)), Some((new, into))) = (path.split_last(), to.split_last()) else { return Err(BAD) };
                let dir = matches!(t.dir(up)?.get(name).ok_or(GONE)?, Node::Dir(_));
                if t.used(&path) {
                    return Err(USED);
                }
                if path == to {
                    return fine();
                }
                // Nothing can be in itself.
                if to.starts_with(&path) {
                    return Err(BAD);
                }
                match t.dir(into)?.get(new) {
                    Some(Node::File(_)) if !dir => {}
                    Some(_) => return Err(BAD),
                    None => {}
                }
                if t.used(&to) {
                    return Err(USED);
                }
                let deep = t.dir(up)?.get(name).map_or(0, Node::deep);
                if into.len() + deep > DEEP {
                    return Err(BAD);
                }
                let n = t.dir(up)?.remove(name).ok_or(GONE)?;
                if let Some(Node::File(l)) = t.dir(into)?.insert(new.clone(), n) {
                    p.delete(&l);
                    t.count -= 1;
                }
                p.changed(t);
                fine()
            }
            Op::See(path) => {
                let leaf = lock(&p.tree).file(&path)?;
                match p.open(&leaf, false)? {
                    Thing::Memory(m) => {
                        let m = lock(&m);
                        rest.extend(&m.0);
                        Ok((Answer::Seen { size: m.0.len() as u64, time: m.1 }, None))
                    }
                    Thing::Disk(f) => {
                        let m = f.metadata()?;
                        let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
                        Ok((Answer::Seen { size: m.len(), time }, Some(f)))
                    }
                }
            }
            Op::Open { path, mode, keep } => {
                let mode = Mode::of(mode).ok_or(BAD)?;
                let t = &mut *lock(&p.tree);
                let mut leaf = t.file(&path)?;
                if t.locks.iter().any(|(q, m)| *q == path && !m.with(mode)) {
                    return Err(USED);
                }
                if self.held.len() >= OPEN {
                    return Err(FULL);
                }
                if mode.writer() {
                    let old = leaf;
                    leaf = p.fresh(t)?;
                    if keep {
                        let r = self.copy(&old, &leaf);
                        if r.is_err() {
                            p.delete(&leaf);
                        }
                        r?;
                    }
                }
                let few = self.held.values().filter(|h| h.thing.is_some()).count() < HELD;
                let thing = if few && !mode.writer() { Some(p.open(&leaf, true)?) } else { None };
                t.locks.push((path.clone(), mode));
                self.last = self.last.checked_add(1).ok_or(FULL)?;
                self.held.insert(self.last, Held { path, mode, leaf, thing, age: t.age });
                Ok((Answer::Number(self.last as u64), None))
            }
            Op::Put { no, at } => self.with(no, true, |f| {
                let end = at.checked_add(bytes.len() as u64).filter(|e| *e < 1 << 52).ok_or(FULL)?;
                let more = end.saturating_sub(f.len()?);
                p.grow(more, || f.write(bytes, at))?;
                Ok((Answer::Number(bytes.len() as u64), None))
            }),
            Op::Take { no, at, n } => self.with(no, false, |f| {
                f.read(at, n.min(PART), rest)?;
                Ok((Answer::Bytes, None))
            }),
            Op::Size(no) => self.with(no, false, |f| Ok((Answer::Number(f.len()?), None))),
            Op::Cut { no, size } => self.with(no, true, |f| {
                let old = f.len()?;
                if size >= 1 << 52 {
                    return Err(FULL);
                }
                p.grow(size.saturating_sub(old), || f.cut(size))?;
                p.give(old.saturating_sub(size));
                fine()
            }),
            Op::Flush(no) => {
                self.with(no, false, |f| {
                    if let Thing::Disk(f) = f {
                        f.sync_data()?;
                    }
                    fine()
                })?;
                // It is of no use without its name.
                p.save(&mut lock(&p.tree), true)?;
                fine()
            }
            Op::Close(no) => self.close(no, true),
            Op::Drop(no) => self.close(no, false),
            Op::Usage => Ok((Answer::Number(p.used.load(Relaxed)), None)),
        }
    }
    /// Does something with a file that is open. `write`: which changes it.
    fn with(&self, no: u32, write: bool, f: impl FnOnce(&Thing) -> Out) -> Out {
        let h = self.held.get(&no).ok_or(CLOSED)?;
        if lock(&self.place.tree).age != h.age {
            return Err(GONE);
        }
        if write && h.mode == Mode::ReadOnly {
            return Err(USED);
        }
        match &h.thing {
            Some(t) => f(t),
            None => f(&self.place.open(&h.leaf, true)?),
        }
    }
    fn copy(&self, from: &Leaf, to: &Leaf) -> Res<()> {
        let p = &self.place;
        let n = p.open(from, false)?.len()?;
        p.grow(n, || match (p.path(from), p.path(to), &from.memory, &to.memory) {
            (Some(a), Some(b), ..) => std::fs::copy(a, b).map(|_| ()),
            (_, _, Some(a), Some(b)) => {
                let bytes = lock(a).0.clone();
                lock(b).0 = bytes;
                Ok(())
            }
            _ => Err(ErrorKind::NotFound.into()),
        })
    }
    /// `keep`: what a writer has written is in the file from now on.
    fn close(&mut self, no: u32, keep: bool) -> Out {
        let h = self.held.remove(&no).ok_or(CLOSED)?;
        let p = self.place.clone();
        let t = &mut *lock(&p.tree);
        if t.age != h.age {
            p.delete(&h.leaf);
            return Err(GONE);
        }
        t.unlock(&h.path, h.mode);
        if !h.mode.writer() {
            return fine();
        }
        let old = if keep { t.file(&h.path) } else { Err(GONE) };
        let Ok(old) = old else {
            p.delete(&h.leaf);
            return if keep { Err(GONE) } else { fine() };
        };
        let (name, up) = h.path.split_last().ok_or(GONE)?;
        t.dir(up)?.insert(name.clone(), Node::File(h.leaf));
        p.delete(&old);
        p.changed(t);
        fine()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn way(s: &str) -> Vec<String> {
        s.split('/').filter(|p| !p.is_empty()).map(Into::into).collect()
    }
    impl Work {
        fn of(p: &Arc<Place>) -> Work {
            Work { place: p.clone(), held: HashMap::new(), last: 0 }
        }
        /// What comes back in a few words.
        fn go(&mut self, op: Op, bytes: &[u8]) -> String {
            let mut rest = vec![];
            match self.work(op, bytes, &mut rest) {
                Err(No(name, _)) => name.trim_end_matches("Error").into(),
                Ok((Answer::Fine, _)) => "fine".into(),
                Ok((Answer::Number(n), _)) => n.to_string(),
                Ok((Answer::List(l), _)) => l.iter().map(|(n, d)| n.clone() + if *d { "/" } else { "" }).collect::<Vec<_>>().join(" "),
                Ok((Answer::Seen { size, .. }, f)) => {
                    let text = f.map_or(rest, |f| io::Read::bytes(f).map(|b| b.unwrap()).collect());
                    assert_eq!(size, text.len() as u64);
                    String::from_utf8(text).unwrap()
                }
                Ok(_) => String::from_utf8(rest).unwrap(),
            }
        }
        fn get(&mut self, p: &str, dir: bool, make: bool) -> String {
            self.go(Op::Get { path: way(p), dir, make }, b"")
        }
        fn open(&mut self, p: &str, mode: Mode, keep: bool) -> String {
            self.go(Op::Open { path: way(p), mode: mode as u8, keep }, b"")
        }
        fn put(&mut self, no: u32, at: u64, b: &str) -> String {
            self.go(Op::Put { no, at }, b.as_bytes())
        }
        fn see(&mut self, p: &str) -> String {
            self.go(Op::See(way(p)), b"")
        }
        fn list(&mut self, p: &str) -> String {
            self.go(Op::List(way(p)), b"")
        }
    }
    /// The same with a folder on the disk, and without one.
    fn both(name: &str, f: impl Fn(&Arc<Place>)) {
        let d = std::env::temp_dir().join(format!("graviton-opfs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for dir in [None, Some(d.join("origin"))] {
            let g = Arc::new(Group::new(dir.as_ref().map(|_| d.join("databases")), None));
            let p = Arc::new(Place::new(g, dir));
            f(&p);
            // Whatever there is has been counted, and nothing else.
            let mut l = vec![];
            lock(&p.tree).root.values().for_each(|n| n.leaves(&mut |x| l.push(p.open(x, false).unwrap().len().unwrap())));
            assert_eq!(p.used.load(Relaxed), l.iter().sum::<u64>());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn files_and_folders() {
        both("tree", |p| {
            let w = &mut Work::of(p);
            assert_eq!([w.get("a", true, false), w.get("a", true, true), w.get("a", true, true), w.get("a", false, true), w.get("a/b", false, true), w.get("a/b/c", false, true), w.get("x/y", false, true)], ["NotFound", "fine", "fine", "TypeMismatch", "fine", "TypeMismatch", "NotFound"]);
            assert_eq!([w.list(""), w.list("a"), w.list("a/b"), w.list("c")], ["a/", "b", "TypeMismatch", "NotFound"]);
            assert_eq!(w.open("a/b", Mode::Siloed, false), "1");
            assert_eq!([w.put(1, 3, "def"), w.put(1, 0, "abc"), w.see("a/b"), w.go(Op::Close(1), b""), w.see("a/b"), w.go(Op::Close(1), b"")], ["3", "3", "", "fine", "abcdef", "InvalidState"]);
            // Of two writers the last one wins, and what one of them does not want is nowhere.
            assert_eq!([w.open("a/b", Mode::Siloed, true), w.open("a/b", Mode::Siloed, false), w.open("a/b", Mode::Siloed, true)], ["2", "3", "4"]);
            assert_eq!([w.put(2, 6, "g"), w.go(Op::Cut { no: 3, size: 2 }, b""), w.put(4, 0, "no"), w.go(Op::Drop(4), b""), w.go(Op::Close(3), b""), w.see("a/b"), w.go(Op::Close(2), b""), w.see("a/b")], ["1", "fine", "2", "fine", "fine", "\0\0", "fine", "abcdefg"]);
            assert_eq!([w.go(Op::Move { path: way("a/b"), to: way("a/c") }, b""), w.go(Op::Move { path: way("a"), to: way("a/d") }, b""), w.go(Op::Move { path: way("a"), to: way("e") }, b""), w.go(Op::Move { path: way("a"), to: way("f") }, b""), w.see("e/c")], ["fine", "InvalidModification", "fine", "NotFound", "abcdefg"]);
            assert_eq!([w.get("g", false, true), w.go(Op::Move { path: way("e/c"), to: way("g") }, b""), w.see("g"), w.go(Op::Move { path: way("g"), to: way("e") }, b""), w.list("e"), w.go(Op::Usage, b"")], ["fine", "fine", "abcdefg", "InvalidModification", "", "7"]);
            assert_eq!([w.get("e/h", false, true), w.go(Op::Remove { path: way("e"), all: false }, b""), w.go(Op::Remove { path: way("e"), all: true }, b""), w.go(Op::Remove { path: way("e"), all: true }, b""), w.list("")], ["fine", "InvalidModification", "fine", "NotFound", "g"]);
            assert_eq!(lock(&p.tree).count, 1);
            assert_eq!([w.go(Op::Remove { path: vec![], all: false }, b""), w.list(""), w.go(Op::Usage, b"")], ["fine", "", "0"]);
        });
    }
    #[test]
    fn who_uses_a_file_together() {
        both("locks", |p| {
            let (a, b) = (&mut Work::of(p), &mut Work::of(p));
            assert_eq!(a.get("d", true, true) + &a.get("d/f", false, true), "finefine");
            let all = [Mode::Siloed, Mode::Exclusive, Mode::ReadWrite, Mode::ReadOnly, Mode::Unsafe];
            for (i, m) in all.into_iter().enumerate() {
                let no: u32 = a.open("d/f", m, false).parse().unwrap();
                for (k, n) in all.into_iter().enumerate() {
                    let r = b.open("d/f", n, false);
                    assert_eq!(r.parse::<u32>().is_ok(), i == k && i != 1 && i != 2, "{m:?} {n:?} {r}");
                    let _ = r.parse().map(|n| b.close(n, false));
                }
                assert_eq!([b.go(Op::Remove { path: way("d"), all: true }, b""), b.go(Op::Move { path: way("d/f"), to: way("g") }, b"")], ["NoModificationAllowed"; 2]);
                assert_eq!(a.go(Op::Close(no), b""), "fine");
            }
            // Both see what the other one does, except who only reads.
            let (x, y): (u32, u32) = (a.open("d/f", Mode::Unsafe, false).parse().unwrap(), b.open("d/f", Mode::Unsafe, false).parse().unwrap());
            assert_eq!([a.put(x, 0, "0123"), b.go(Op::Take { no: y, at: 1, n: 9 }, b""), b.go(Op::Size(y), b""), b.go(Op::Cut { no: y, size: 2 }, b""), a.go(Op::Take { no: x, at: 0, n: 9 }, b""), a.go(Op::Take { no: x, at: 9, n: 9 }, b""), a.go(Op::Flush(x), b"")], ["4", "123", "4", "fine", "01", "", "fine"]);
            assert_eq!(a.go(Op::Close(x), b"") + &b.go(Op::Close(y), b""), "finefine");
            let x: u32 = a.open("d/f", Mode::ReadOnly, false).parse().unwrap();
            assert_eq!([a.put(x, 0, "x"), a.go(Op::Cut { no: x, size: 0 }, b""), a.go(Op::Take { no: x, at: 0, n: 9 }, b"")], ["NoModificationAllowed", "NoModificationAllowed", "01"]);
            assert_eq!(a.go(Op::Close(x), b""), "fine");
        });
    }
    #[test]
    fn what_no_page_that_behaves_asks_for() {
        both("bad", |p| {
            let w = &mut Work::of(p);
            for n in ["..", ".", "", "a/b", "..\\x", "C:\\x", "x\0", &"n".repeat(NAME + 1)] {
                assert_eq!([w.go(Op::Get { path: vec![n.into()], dir: false, make: true }, b""), w.go(Op::Move { path: way("a"), to: vec![n.into()] }, b"")], ["InvalidModification"; 2], "{n}");
            }
            assert_eq!([w.go(Op::Get { path: vec!["d".into(); DEEP + 1], dir: true, make: true }, b""), w.go(Op::Move { path: vec![], to: way("a") }, b""), w.see(""), w.open("", Mode::Siloed, false), w.go(Op::Open { path: way("a"), mode: 9, keep: false }, b"")], ["InvalidModification", "InvalidModification", "TypeMismatch", "TypeMismatch", "InvalidModification"]);
            assert_eq!([w.get("a", false, true), w.open("a", Mode::Siloed, false)], ["fine", "1"]);
            for n in [1 << 40, 1 << 60, u64::MAX] {
                assert_eq!([w.go(Op::Cut { no: 1, size: n }, b""), w.put(1, n, "x"), w.go(Op::Cut { no: 7, size: n }, b"")], ["QuotaExceeded", "QuotaExceeded", "InvalidState"]);
            }
            assert_eq!([w.go(Op::Take { no: 1, at: u64::MAX, n: u64::MAX }, b""), w.put(1, 0, "x"), w.go(Op::Drop(1), b"")], ["", "1", "fine"]);
            // Deeper than any path when it is moved.
            let deep = |n| "d/".repeat(n);
            for i in 1..=DEEP {
                assert_eq!(w.get(&deep(i), true, true), "fine");
            }
            assert_eq!([w.get("e", true, true), w.go(Op::Move { path: way("d"), to: way("e/d") }, b""), w.go(Op::Move { path: way("d/d"), to: way("e/d") }, b"")], ["fine", "InvalidModification", "fine"]);
            assert_eq!(w.go(Op::Remove { path: way("e"), all: true }, b""), "fine");
        });
        assert!(Op::get(&mut &[200u8, 1, 2][..]).is_none());
    }
    #[test]
    fn it_is_there_the_next_time() {
        let d = std::env::temp_dir().join(format!("graviton-opfs-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let place = || Arc::new(Place::new(Arc::new(Group::new(Some(d.join("databases")), Some(d.join("g")))), Some(d.join("g").join("o"))));
        let p = place();
        let w = &mut Work::of(&p);
        // Names that would be something else on some disk.
        for n in ["CON", "a ", "A ", "\u{e5}\u{202e}", "x:y", "tree", "1"] {
            assert_eq!(w.get(n, false, true), "fine");
            let no: u32 = w.open(n, Mode::Siloed, false).parse().unwrap();
            assert_eq!([w.put(no, 0, n), w.go(Op::Close(no), b"")], [n.len().to_string(), "fine".into()]);
        }
        assert_eq!(w.get("d", true, true) + &w.get("d/e", true, true), "finefine");
        // One that has not come to its end is not there afterwards.
        let no: u32 = w.open("1", Mode::Exclusive, false).parse().unwrap();
        assert_eq!(w.put(no, 0, "lost"), "4");
        p.save(&mut lock(&p.tree), false).unwrap();
        let names = std::fs::read_dir(d.join("g").join("o")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>();
        assert!(names.len() == 9 && names.iter().all(|n| n == INDEX || n.parse::<u64>().is_ok()), "{names:?}");
        let q = place();
        let v = &mut Work::of(&q);
        assert_eq!(v.list("").split(' ').count(), 10);
        assert_eq!([v.see("CON"), v.see("a "), v.see("A "), v.see("1"), v.see("x:y"), v.list("d")], ["CON", "a ", "A ", "1", "x:y", "e/"]);
        assert_eq!((v.go(Op::Usage, b""), std::fs::read_dir(d.join("g").join("o")).unwrap().count()), ("20".into(), 8));
        // A new file does not get the number of an old one, and nonsense in place of the tree is an empty one.
        assert_eq!(v.get("new", false, true) + &v.see("CON"), "fineCON");
        std::fs::write(d.join("g").join("o").join(INDEX), [1, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 1]).unwrap();
        let q = place();
        assert_eq!([Work::of(&q).list(""), Work::of(&q).go(Op::Usage, b"")], ["", "0"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
