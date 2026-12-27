//! The file of a database: pieces of it that are never changed. What is new goes where nothing is, and then a
//! small head says where everything begins. So whatever happens in between, what the last
//! head describes is still there, complete.
//!
//! There are two kinds of heads. After every transaction one is just written: if the browser is killed, the system
//! still has it all. A little later all of it is sent to the disk, and only then a head follows that
//! counts even if the power goes (`sync`). Nothing that such a head needs is overwritten before the next one is
//! there. After an accident the newest of all heads is used of which every piece is as it should be, and pieces have
//! checksums to tell that.
use super::tree::Node;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;

/// Positional reads and writes without moving the file's cursor, on Linux and on Windows alike.
trait FileAt {
    fn read_at(&self, b: &mut [u8], at: u64) -> std::io::Result<usize>;
    fn read_exact_at(&self, b: &mut [u8], at: u64) -> std::io::Result<()>;
    fn write_all_at(&self, b: &[u8], at: u64) -> std::io::Result<()>;
}
impl FileAt for std::fs::File {
    #[cfg(unix)]
    fn read_at(&self, b: &mut [u8], at: u64) -> std::io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(self, b, at)
    }
    #[cfg(windows)]
    fn read_at(&self, b: &mut [u8], at: u64) -> std::io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(self, b, at)
    }
    #[cfg(unix)]
    fn read_exact_at(&self, b: &mut [u8], at: u64) -> std::io::Result<()> {
        std::os::unix::fs::FileExt::read_exact_at(self, b, at)
    }
    #[cfg(windows)]
    fn read_exact_at(&self, mut b: &mut [u8], mut at: u64) -> std::io::Result<()> {
        while !b.is_empty() {
            let n = std::os::windows::fs::FileExt::seek_read(self, b, at)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            b = &mut b[n..];
            at += n as u64;
        }
        Ok(())
    }
    #[cfg(unix)]
    fn write_all_at(&self, b: &[u8], at: u64) -> std::io::Result<()> {
        std::os::unix::fs::FileExt::write_all_at(self, b, at)
    }
    #[cfg(windows)]
    fn write_all_at(&self, mut b: &[u8], mut at: u64) -> std::io::Result<()> {
        while !b.is_empty() {
            let n = std::os::windows::fs::FileExt::seek_write(self, b, at)?;
            b = &b[n..];
            at += n as u64;
        }
        Ok(())
    }
}

use std::rc::Rc;

/// Everything begins at a multiple of this.
pub const BLOCK: u64 = 1024;
/// Blocks for heads: the first two for those that last, and two for the others.
const HEADS: u32 = 4;
/// Goes up when the layout changes.
const MAGIC: &[u8; 8] = b"GRVdb\0\0\x01";
/// Free space from here on goes back to the disk, in blocks.
const HOLE: u32 = 64;

#[derive(Debug)]
pub enum Fail {
    /// No more room for this site, or on the disk.
    Full,
    /// Something in the file is not as it was written.
    Damaged,
    /// What a store or index should become is not possible.
    Index(&'static str),
    Disk(std::io::Error),
}
impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        match (e.kind(), e.raw_os_error()) {
            // No space, over the quota, file too large.
            (_, Some(28 | 122 | 27)) => Fail::Full,
            (ErrorKind::UnexpectedEof, _) => Fail::Damaged,
            _ => Fail::Disk(e),
        }
    }
}
pub type Result<T> = std::result::Result<T, Fail>;

/// A piece of the file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Piece {
    /// Its first block.
    pub at: u32,
    pub len: u32,
    pub sum: u64,
}
impl Piece {
    pub const SIZE: usize = 16;
    pub fn blocks(&self) -> u32 {
        (self.len as u64).div_ceil(BLOCK) as u32
    }
    pub fn put(&self, o: &mut Vec<u8>) {
        o.extend(self.at.to_le_bytes());
        o.extend(self.len.to_le_bytes());
        o.extend(self.sum.to_le_bytes());
    }
    pub fn get(i: &mut &[u8]) -> Option<Piece> {
        let (a, b) = i.split_at_checked(Piece::SIZE)?;
        *i = b;
        Some(Piece { at: u32::from_le_bytes(a[..4].try_into().ok()?), len: u32::from_le_bytes(a[4..8].try_into().ok()?), sum: u64::from_le_bytes(a[8..].try_into().ok()?) })
    }
}

/// Checksum. Parts of something have to be multiples of 8 bytes, up to the last.
#[derive(Clone, Copy, Default)]
pub struct Sum(u64);
impl Sum {
    pub fn add(&mut self, b: &[u8]) {
        let mut mix = |w: u64| {
            self.0 = (self.0 ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            self.0 ^= self.0 >> 29;
        };
        let mut l = b.chunks_exact(8);
        l.by_ref().for_each(|w| mix(u64::from_le_bytes(w.try_into().unwrap())));
        let r = l.remainder();
        if !r.is_empty() {
            let mut w = [0; 8];
            w[..r.len()].copy_from_slice(r);
            mix(u64::from_le_bytes(w));
        }
    }
    pub fn end(mut self, len: usize) -> u64 {
        self.add(&(len as u64 + 1).to_le_bytes());
        self.0
    }
    pub fn of(b: &[u8]) -> u64 {
        let mut s = Sum::default();
        s.add(b);
        s.end(b.len())
    }
}

/// Free blocks, found by their place and by how many there are together.
#[derive(Default)]
struct Space {
    at: BTreeMap<u32, u32>,
    size: BTreeSet<(u32, u32)>,
    all: u32,
}
impl Space {
    fn cut(&mut self, at: u32, n: u32) {
        self.at.remove(&at);
        self.size.remove(&(n, at));
        self.all -= n;
    }
    fn set(&mut self, at: u32, n: u32) {
        self.at.insert(at, n);
        self.size.insert((n, at));
        self.all += n;
    }
    fn take(&mut self, n: u32) -> Option<u32> {
        let (have, at) = *self.size.range((n, 0)..).next()?;
        self.cut(at, have);
        if have > n {
            self.set(at + n, have - n);
        }
        Some(at)
    }
    fn give(&mut self, mut at: u32, mut n: u32) {
        if let Some((a, k)) = self.at.range(..at).next_back().map(|(a, k)| (*a, *k)).filter(|(a, k)| a + k == at) {
            self.cut(a, k);
            (at, n) = (a, n + k);
        }
        if let Some(k) = self.at.get(&(at + n)).copied() {
            self.cut(at + n, k);
            n += k;
        }
        self.set(at, n);
    }
}

/// What a transaction has done to the file.
#[derive(Default)]
pub struct Change {
    /// Pieces that it has written, and nobody else knows: their blocks by where they begin.
    made: HashMap<u32, u32>,
    /// Pieces that are not needed once it is complete.
    gone: Vec<Piece>,
    /// How much of it is only in memory, roughly.
    pub fresh: usize,
}
impl Change {
    pub fn is_empty(&self) -> bool {
        self.made.is_empty() && self.gone.is_empty()
    }
}

/// What a head says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Head {
    pub version: u64,
    /// What stores there are, and where their trees are.
    pub defs: Piece,
    pub roots: Piece,
    seq: u64,
    end: u32,
    /// The free blocks. Only heads that last have this.
    list: Piece,
}
impl Head {
    fn bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        o.extend(self.seq.to_le_bytes());
        o.extend(self.version.to_le_bytes());
        o.extend((self.end as u64).to_le_bytes());
        [self.defs, self.roots, self.list].iter().for_each(|p| p.put(&mut o));
        o.extend(Sum::of(&o).to_le_bytes());
        o
    }
    fn read(b: &[u8]) -> Option<Head> {
        let (b, sum) = b.get(..8 * 4 + Piece::SIZE * 3 + 8)?.split_last_chunk::<8>()?;
        let mut i = b.strip_prefix(MAGIC).filter(|_| Sum::of(b).to_le_bytes() == *sum)?;
        let mut n = || {
            let (a, b) = i.split_first_chunk::<8>()?;
            i = b;
            Some(u64::from_le_bytes(*a))
        };
        let (seq, version, end) = (n()?, n()?, n()? as u32);
        Some(Head { version, seq, end, defs: Piece::get(&mut i)?, roots: Piece::get(&mut i)?, list: Piece::get(&mut i)? })
    }
}

#[cfg(unix)]
extern "C" {
    fn fallocate(fd: i32, mode: i32, from: i64, n: i64) -> i32;
}

/// The system's file. Tests note what is done to it.
pub struct Disk {
    f: std::fs::File,
    #[cfg(test)]
    pub log: Option<std::rc::Rc<std::cell::RefCell<Vec<Done>>>>,
}
#[cfg(test)]
#[derive(Clone)]
pub enum Done {
    Write(u64, Vec<u8>),
    Sync,
    Length(u64),
    Hole(u64, u64),
}
impl Disk {
    pub fn new(f: std::fs::File) -> Disk {
        Disk { f, #[cfg(test)] log: None }
    }
    #[cfg(test)]
    fn note(&self, d: Done) {
        self.log.iter().for_each(|l| l.borrow_mut().push(d.clone()));
    }
    fn write(&self, at: u64, b: &[u8]) -> std::io::Result<()> {
        #[cfg(test)]
        self.note(Done::Write(at, b.to_vec()));
        self.f.write_all_at(b, at)
    }
    fn sync(&self) -> std::io::Result<()> {
        #[cfg(test)]
        self.note(Done::Sync);
        self.f.sync_data()
    }
    fn length(&self, n: u64) {
        #[cfg(test)]
        self.note(Done::Length(n));
        let _ = self.f.set_len(n);
    }
    /// Gives room back that is in the middle. Not every file system can do that, and none has to.
    fn hole(&self, at: u64, n: u64) {
        #[cfg(test)]
        self.note(Done::Hole(at, n));
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: a plain system call. 3: the length of the file stays.
            unsafe { fallocate(self.f.as_raw_fd(), 3, at as i64, n as i64) };
        }
        #[cfg(windows)]
        let _ = (at, n);
    }
}

pub struct File {
    pub disk: Disk,
    /// Blocks of the file.
    end: u32,
    space: Space,
    /// Blocks that only the last head that lasts still needs.
    held: Vec<(u32, u32)>,
    /// Pieces that head knows nothing of.
    young: HashSet<u32>,
    head: Head,
    /// Something is complete, but not safe if the power goes.
    pub loose: bool,
    nodes: HashMap<u32, (Piece, Rc<Node>, u32)>,
    kept: usize,
    tick: u32,
    /// So many bytes of them stay in memory.
    cache: Rc<Cell<usize>>,
}
impl File {
    pub fn new(disk: Disk, cache: Rc<Cell<usize>>) -> File {
        File { disk, cache, end: HEADS, space: Space::default(), held: vec![], young: Default::default(), head: Head::default(), loose: false, nodes: HashMap::new(), kept: 0, tick: 0 }
    }
    /// The heads that make sense, beginning with the newest.
    pub fn heads(&self) -> Vec<Head> {
        let mut l: Vec<Head> = (0..HEADS).filter_map(|i| {
            let mut b = [0; 128];
            let n = self.disk.f.read_at(&mut b, i as u64 * BLOCK).ok()?;
            // Those of the first two last.
            Head::read(&b[..n]).filter(|h| (h.list.len > 0) == (i < 2) && h.end >= HEADS)
        }).collect();
        l.sort_by_key(|h| std::cmp::Reverse(h.seq));
        l
    }
    /// Goes on from a head. `used` finds all pieces that belong to it if it does not say what is free, and
    /// makes sure that they are all right.
    pub fn open(&mut self, h: Head, used: impl FnOnce(&mut File) -> Result<Vec<Piece>>) -> Result<()> {
        // Some that are newer may be there, but broken. They must not look newer than what comes now.
        let seq = self.heads().first().map_or(0, |h| h.seq);
        let disk = Disk { #[cfg(test)] log: self.disk.log.clone(), f: self.disk.f.try_clone()? };
        *self = File { head: Head { seq, ..h }, end: h.end, ..File::new(disk, self.cache.clone()) };
        if h.list.len > 0 {
            let b = self.read(h.list)?;
            for r in b.chunks_exact(8) {
                let n = |i: usize| u32::from_le_bytes(r[i..i + 4].try_into().unwrap());
                if n(4) > 0 {
                    if n(0) < HEADS || n(0).checked_add(n(4)).is_none_or(|e| e > h.end) {
                        return Err(Fail::Damaged);
                    }
                    self.space.give(n(0), n(4));
                }
            }
            return Ok(());
        }
        let mut l: Vec<(u32, u32)> = used(self)?.iter().chain([&h.defs, &h.roots]).map(|p| (p.at, p.blocks())).collect();
        l.sort();
        let mut at = HEADS;
        for (a, n) in l {
            if a < at || a.checked_add(n).is_none_or(|e| e > h.end) {
                return Err(Fail::Damaged);
            }
            if a > at {
                self.space.give(at, a - at);
            }
            at = a + n;
        }
        if h.end > at {
            self.space.give(at, h.end - at);
        }
        // Until it lasts itself, there may be an older one that does and needs what looks free.
        let free = std::mem::take(&mut self.space);
        self.held = free.at.into_iter().collect();
        self.loose = true;
        self.sync(&[])
    }
    /// What a head says about the stores, and nothing else.
    pub fn look(&self, h: &Head) -> Result<Vec<u8>> {
        self.read_within(h.defs, h.end)
    }
    pub fn cache(&self) -> &Rc<Cell<usize>> {
        &self.cache
    }
    pub fn head(&self) -> Head {
        self.head
    }
    /// Bytes that are in use.
    pub fn used(&self) -> u64 {
        (self.end - HEADS - self.space.all) as u64 * BLOCK
    }

    // ---------------------------------------------------------------- pieces

    pub fn read(&self, p: Piece) -> Result<Vec<u8>> {
        self.read_within(p, self.end)
    }
    fn read_within(&self, p: Piece, end: u32) -> Result<Vec<u8>> {
        if p.at < HEADS || p.at as u64 + p.blocks() as u64 > end as u64 {
            return Err(Fail::Damaged);
        }
        let mut b = vec![0; p.len as usize];
        self.disk.f.read_exact_at(&mut b, p.at as u64 * BLOCK)?;
        if Sum::of(&b) == p.sum { Ok(b) } else { Err(Fail::Damaged) }
    }
    /// A part of a large piece. Whoever puts them together looks at the sum.
    pub fn read_part(&self, p: Piece, from: u32, n: u32) -> Result<Vec<u8>> {
        let mut b = vec![0; n.min(p.len.saturating_sub(from)) as usize];
        self.disk.f.read_exact_at(&mut b, p.at as u64 * BLOCK + from as u64)?;
        Ok(b)
    }
    /// Finds room for a piece. Its sum is still missing.
    pub fn room(&mut self, c: &mut Change, len: usize) -> Result<Piece> {
        let p = Piece { at: 0, len: u32::try_from(len.max(1)).map_err(|_| Fail::Full)?, sum: 0 };
        let n = p.blocks();
        let at = match self.space.take(n) {
            Some(at) => at,
            None => {
                let at = self.end;
                self.end = at.checked_add(n).ok_or(Fail::Full)?;
                at
            }
        };
        c.made.insert(at, n);
        Ok(Piece { at, ..p })
    }
    pub fn write_part(&self, p: Piece, from: u32, b: &[u8]) -> Result<()> {
        Ok(self.disk.write(p.at as u64 * BLOCK + from as u64, b)?)
    }
    pub fn write(&mut self, c: &mut Change, b: &[u8]) -> Result<Piece> {
        let p = self.room(c, b.len())?;
        self.write_part(p, 0, b)?;
        Ok(Piece { sum: Sum::of(b), ..p })
    }
    pub fn free(&mut self, c: &mut Change, p: Piece) {
        if let Some(n) = c.made.remove(&p.at) {
            self.space.give(p.at, n);
            self.forget(p.at);
        } else {
            c.gone.push(p);
        }
    }

    pub fn node(&mut self, p: Piece) -> Result<Rc<Node>> {
        self.tick += 1;
        if let Some(n) = self.nodes.get_mut(&p.at).filter(|n| n.0 == p) {
            n.2 = self.tick;
            return Ok(n.1.clone());
        }
        let n = Rc::new(Node::read(self.read(p)?).ok_or(Fail::Damaged)?);
        self.keep(p, n.clone());
        Ok(n)
    }
    pub fn keep(&mut self, p: Piece, n: Rc<Node>) {
        self.forget(p.at);
        self.kept += p.len as usize;
        self.nodes.insert(p.at, (p, n, self.tick));
        if self.kept > self.cache.get() {
            // Half of them go, those that have not been used for the longest time.
            let mut l: Vec<u32> = self.nodes.values().map(|n| n.2).collect();
            let m = l.len() / 2;
            let old = *l.select_nth_unstable(m).1;
            self.nodes.retain(|_, n| n.2 > old);
            self.kept = self.nodes.values().map(|n| n.0.len as usize).sum();
        }
    }
    fn forget(&mut self, at: u32) {
        if let Some(n) = self.nodes.remove(&at) {
            self.kept -= n.0.len as usize;
        }
    }

    // ---------------------------------------------------------------- transactions

    /// A transaction is complete: from here on this is what is there.
    pub fn commit(&mut self, c: &mut Change, version: u64, defs: Option<&[u8]>, roots: &[u8]) -> Result<()> {
        let old = self.head;
        let mut new = Head { version, seq: old.seq + 1, list: Piece::default(), ..old };
        if let Some(b) = defs {
            new.defs = self.write(c, b)?;
        }
        new.roots = self.write(c, roots)?;
        new.end = self.end;
        self.disk.write((2 + new.seq % 2) * BLOCK, &new.bytes())?;
        (self.head, self.loose) = (new, true);
        self.young.extend(c.made.drain().map(|m| m.0));
        let mut gone = std::mem::take(&mut c.gone);
        gone.extend([(old.defs, defs.is_some()), (old.roots, true)].iter().filter(|(p, no)| *no && p.len > 0).map(|p| p.0));
        for p in gone {
            self.forget(p.at);
            if self.young.remove(&p.at) { self.space.give(p.at, p.blocks()) } else { self.held.push((p.at, p.blocks())) }
        }
        Ok(())
    }
    /// It never was.
    pub fn undo(&mut self, c: &mut Change) {
        for (at, n) in c.made.drain() {
            self.space.give(at, n);
            self.forget(at);
        }
        c.gone.clear();
    }
    /// Makes sure that what is complete stays, even if the power goes now. `open`: transactions that are not.
    pub fn sync(&mut self, open: &[&Change]) -> Result<()> {
        if !self.loose {
            return Ok(());
        }
        let old = self.head.list;
        // What nothing will need once this is done. The list itself takes room as well, and only
        // from what is free already.
        let lost: Vec<(u32, u32)> = open.iter().flat_map(|c| c.made.iter().map(|(a, n)| (*a, *n))).collect();
        let most = (self.space.at.len() + self.held.len() + lost.len() + 3) * 8;
        let mut c = Change::default();
        let p = self.room(&mut c, most)?;
        let mut b = Vec::with_capacity(most);
        let whole = (old.len > 0).then(|| (old.at, old.blocks()));
        for (at, n) in self.space.at.iter().map(|(a, n)| (*a, *n)).chain(self.held.iter().copied()).chain(lost).chain(whole) {
            b.extend(at.to_le_bytes());
            b.extend(n.to_le_bytes());
        }
        b.resize(most, 0);
        let done = (|| {
            self.write_part(p, 0, &b)?;
            self.disk.sync()?;
            let new = Head { seq: self.head.seq + 1, end: self.end, list: Piece { sum: Sum::of(&b), ..p }, ..self.head };
            // The other one of the two that last, so that there is always one.
            let at = self.heads().iter().find(|h| h.list.len > 0).map_or(0, |h| h.seq % 2 ^ 1);
            let new = Head { seq: new.seq + (new.seq % 2 ^ at), ..new };
            self.disk.write(at * BLOCK, &new.bytes())?;
            self.disk.sync()?;
            Ok(new)
        })();
        match done {
            Ok(new) => self.head = new,
            Err(e) => {
                self.undo(&mut c);
                return Err(e);
            }
        }
        self.loose = false;
        self.young.clear();
        let mut free: Vec<(u32, u32)> = std::mem::take(&mut self.held);
        free.extend(whole);
        for (at, n) in &free {
            self.space.give(*at, *n);
        }
        // Room at the end goes, and large holes are given back.
        if let Some((at, n)) = self.space.at.last_key_value().map(|(a, n)| (*a, *n)).filter(|(a, n)| a + n == self.end) {
            self.space.cut(at, n);
            self.end = at;
            self.disk.length(at as u64 * BLOCK);
        }
        let mut last = 0;
        free.sort();
        for (at, _) in free {
            let Some((a, n)) = self.space.at.range(..=at).next_back().map(|(a, n)| (*a, *n)).filter(|(a, n)| a + n > at && *n >= HOLE && *a >= last) else { continue };
            self.disk.hole(a as u64 * BLOCK, n as u64 * BLOCK);
            last = a + n;
        }
        Ok(())
    }
}
