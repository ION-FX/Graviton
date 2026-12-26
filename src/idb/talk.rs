//! What a page or worker and the engine say to each other. Both send bytes with several of these one behind the other. The
//! page chooses all numbers: of requests, connections (that of the request to open) and transactions
//! (an upgrade has that of the request as well). They are only its own.
use super::value::{read_size, size, Path};
use crate::apart::wire::{choices, records, Wire};

/// What stores there are. Stores and indexes have numbers that are never used again. Names are keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Defs {
    pub name: Vec<u8>,
    pub next: u32,
    pub stores: Vec<Store>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub id: u32,
    pub name: Vec<u8>,
    pub path: Path,
    /// Makes keys itself.
    pub auto: bool,
    pub indexes: Vec<Index>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Index {
    pub id: u32,
    pub name: Vec<u8>,
    pub path: Path,
    pub unique: bool,
    /// The elements of a list count one by one.
    pub many: bool,
}

/// All keys from `lo` on and below `hi`.
#[derive(Clone, Debug)]
pub struct Range {
    pub lo: Vec<u8>,
    pub hi: Vec<u8>,
}
pub const ALL: [u8; 1] = [super::key::ABOVE];

/// What to look for. `index` is 0 for the store itself.
#[derive(Clone, Debug)]
pub struct Find {
    pub store: u32,
    pub index: u32,
    pub range: Range,
    /// So many are passed over first.
    pub skip: u32,
    pub back: bool,
    /// Every key of an index only once.
    pub once: bool,
    /// With the values.
    pub values: bool,
    pub most: u32,
    /// So many bytes are enough at once.
    pub enough: u32,
    /// The rest is to come by itself.
    pub whole: bool,
}

pub enum Op {
    Open { n: u32, name: Vec<u8>, version: Option<u64> },
    Delete { n: u32, name: Vec<u8> },
    List(u32),
    Usage(u32),
    Close(u32),
    /// The connection has heard that somebody wants a new version.
    Told(u32),
    Begin { n: u32, conn: u32, write: bool, strict: bool, stores: Vec<u32> },
    /// `sure`: there is nothing under way that could fail. Otherwise it does not count if something has failed.
    Commit { tx: u32, sure: bool },
    Abort(u32),
    AddStore(u32, Store),
    DropStore(u32, u32),
    NameStore(u32, u32, Vec<u8>),
    AddIndex(u32, u32, Index),
    DropIndex(u32, u32),
    NameIndex(u32, u32, Vec<u8>),
    /// A large buffer is coming, in parts.
    Room { tx: u32, no: u32, len: u32 },
    Part { tx: u32, no: u32, bytes: Vec<u8> },
    Put { tx: u32, req: u32, store: u32, add: bool, key: Option<Vec<u8>>, value: Vec<u8>, far: Vec<u32> },
    Get { tx: u32, req: u32, find: Find },
    Count { tx: u32, req: u32, store: u32, index: u32, range: Range },
    Remove { tx: u32, req: u32, store: u32, range: Range },
    Clear { tx: u32, req: u32, store: u32 },
    /// So many bytes of answers have been used up.
    Seen(u64),
}
pub enum Event {
    Opened { n: u32, version: u64, defs: Defs },
    Upgrade { n: u32, old: u64, new: u64, defs: Defs },
    Blocked { n: u32, old: u64, new: Option<u64> },
    /// Somebody wants a new version, or none at all.
    Version { conn: u32, old: u64, new: Option<u64> },
    Deleted { n: u32, old: u64 },
    Listed { n: u32, all: Vec<(Vec<u8>, u64)> },
    Usage { n: u32, used: u64, most: u64 },
    /// A request has failed.
    Failed { n: u32, name: String, text: String },
    Done(u32),
    /// The engine has given up a transaction.
    Aborted { tx: u32, name: String, text: String },
    Key { req: u32, key: Vec<u8> },
    /// See `item`. `more`: that was not all.
    Got { req: u32, more: bool, items: Vec<u8> },
    Count { req: u32, n: u64 },
    Fine(u32),
    Room { no: u32, len: u32 },
    Part { no: u32, bytes: Vec<u8> },
    /// The connection is gone, and it was not the page.
    Closed(u32),
}
impl Op {
    /// The transaction in whose order it has to be done.
    pub fn tx(&self) -> Option<u32> {
        Some(match self {
            Op::Commit { tx, .. } | Op::Put { tx, .. } | Op::Get { tx, .. } | Op::Count { tx, .. } | Op::Remove { tx, .. } | Op::Clear { tx, .. } => *tx,
            Op::AddStore(tx, _) | Op::DropStore(tx, _) | Op::NameStore(tx, ..) | Op::AddIndex(tx, ..) | Op::DropIndex(tx, _) | Op::NameIndex(tx, ..) => *tx,
            _ => return None,
        })
    }
}

/// One thing that was found: its key in the index or store, its key in the store, the value and
/// the numbers of its large buffers.
pub fn put_item(o: &mut Vec<u8>, key: &[u8], prime: &[u8], value: &[u8], far: &[u32]) {
    for b in [key, prime, value] {
        size(o, b.len() as u64);
        o.extend(b);
    }
    size(o, far.len() as u64);
    far.iter().for_each(|n| size(o, *n as u64));
}
pub struct Item<'a> {
    pub key: &'a [u8],
    pub prime: &'a [u8],
    pub value: &'a [u8],
    pub far: Vec<u32>,
}
pub fn item<'a>(i: &mut &'a [u8]) -> Option<Item<'a>> {
    let mut part = || {
        let n = usize::try_from(read_size(i)?).ok()?;
        let (a, b) = i.split_at_checked(n)?;
        *i = b;
        Some(a)
    };
    let (key, prime, value) = (part()?, part()?, part()?);
    let far = (0..read_size(i)?).map(|_| read_size(i).map(|n| n as u32)).collect::<Option<_>>()?;
    Some(Item { key, prime, value, far })
}

records! {
    Defs { name, next, stores }
    Store { id, name, path, auto, indexes }
    Index { id, name, path, unique, many }
    Range { lo, hi }
    Find { store, index, range, skip, back, once, values, most, enough, whole }
}
choices!(Path { 0 None, 1 One(p), 2 Many(l) });
choices!(Op {
    1 Open { n, name, version },
    2 Delete { n, name },
    3 List(n),
    4 Usage(n),
    5 Close(n),
    6 Told(n),
    7 Begin { n, conn, write, strict, stores },
    8 Commit { tx, sure },
    9 Abort(tx),
    10 AddStore(tx, s),
    11 DropStore(tx, id),
    12 NameStore(tx, id, name),
    13 AddIndex(tx, store, x),
    14 DropIndex(tx, id),
    15 NameIndex(tx, id, name),
    16 Room { tx, no, len },
    17 Part { tx, no, bytes },
    18 Put { tx, req, store, add, key, value, far },
    19 Get { tx, req, find },
    20 Count { tx, req, store, index, range },
    21 Remove { tx, req, store, range },
    22 Clear { tx, req, store },
    23 Seen(n),
});
choices!(Event {
    1 Opened { n, version, defs },
    2 Upgrade { n, old, new, defs },
    3 Blocked { n, old, new },
    4 Version { conn, old, new },
    5 Deleted { n, old },
    6 Listed { n, all },
    7 Usage { n, used, most },
    8 Failed { n, name, text },
    9 Done(n),
    10 Aborted { tx, name, text },
    11 Key { req, key },
    12 Got { req, more, items },
    13 Count { req, n },
    14 Fine(n),
    15 Room { no, len },
    16 Part { no, bytes },
    17 Closed(n),
});

// ---------------------------------------------------------------- on disk

fn bytes(o: &mut Vec<u8>, b: &[u8]) {
    size(o, b.len() as u64);
    o.extend(b);
}
fn read_bytes<'a>(i: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = usize::try_from(read_size(i)?).ok()?;
    let (a, b) = i.split_at_checked(n)?;
    *i = b;
    Some(a)
}
/// 0 for none, 1 for one, and one more than there are for several.
fn put_path(o: &mut Vec<u8>, p: &Path) {
    let (n, l) = match p {
        Path::None => (0, &[][..]),
        Path::One(p) => (1, std::slice::from_ref(p)),
        Path::Many(l) => (l.len() as u64 + 1, &l[..]),
    };
    size(o, n);
    l.iter().for_each(|p| bytes(o, p.as_bytes()));
}
fn read_path(i: &mut &[u8]) -> Option<Path> {
    let n = read_size(i)?;
    let mut text = || String::from_utf8(read_bytes(i)?.to_vec()).ok();
    Some(match n {
        0 => Path::None,
        1 => Path::One(text()?),
        n => Path::Many((1..n).map(|_| text()).collect::<Option<_>>()?),
    })
}
impl Defs {
    /// As it is stored. The first byte is the version of this.
    pub fn bytes(&self) -> Vec<u8> {
        let mut o = vec![1];
        bytes(&mut o, &self.name);
        size(&mut o, self.next as u64);
        size(&mut o, self.stores.len() as u64);
        for s in &self.stores {
            size(&mut o, s.id as u64);
            bytes(&mut o, &s.name);
            put_path(&mut o, &s.path);
            o.push(s.auto as u8);
            size(&mut o, s.indexes.len() as u64);
            for x in &s.indexes {
                size(&mut o, x.id as u64);
                bytes(&mut o, &x.name);
                put_path(&mut o, &x.path);
                o.push(x.unique as u8 | (x.many as u8) << 1);
            }
        }
        o
    }
    pub fn read(b: &[u8]) -> Option<Defs> {
        let i = &mut b.strip_prefix(&[1])?;
        let id = |i: &mut &[u8]| read_size(i).map(|n| n as u32);
        let flags = |i: &mut &[u8]| read_size(i);
        let (name, next, n) = (read_bytes(i)?.to_vec(), id(i)?, read_size(i)?);
        let mut stores = vec![];
        for _ in 0..n {
            let mut s = Store { id: id(i)?, name: read_bytes(i)?.to_vec(), path: read_path(i)?, auto: flags(i)? == 1, indexes: vec![] };
            for _ in 0..read_size(i)? {
                let x = Index { id: id(i)?, name: read_bytes(i)?.to_vec(), path: read_path(i)?, ..Index::default() };
                let f = flags(i)?;
                s.indexes.push(Index { unique: f & 1 == 1, many: f & 2 == 2, ..x });
            }
            stores.push(s);
        }
        Some(Defs { name, next, stores })
    }
    pub fn store(&self, id: u32) -> Option<&Store> {
        self.stores.iter().find(|s| s.id == id)
    }
}
