//! One database: its stores and indexes as trees in a file, and what transactions do with them.
//!
//! In the tree of a store, a key has a record: `0`, how many large buffers, their pieces, and the value (`value.rs`); with
//! `1` in front there is a piece in the place of the value. In the tree of an index, the keys are
//! those of the index with those of the store behind them, and have nothing.
use super::file::{Change, Disk, Fail, File, Piece, Result, Sum};
use super::key;
use super::talk::{put_item, Defs, Find, Index, Range, Store, ALL};
use super::tree::Tree;
use super::value::{self, read_size, size, Path};
use super::Group;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

/// Values up to here stay with their key.
const NEAR: usize = 2 << 10;
/// A transaction keeps so much in memory.
const SPILL: usize = 4 << 20;
/// So many bytes of what was found go to a tab at once, at most, whatever it asks for.
const ENOUGH: u32 = 1 << 20;
/// The last key that a store makes.
const LAST: u64 = 1 << 53;

/// The tree of a store or an index, and the next key that the store makes.
#[derive(Clone, Default)]
struct Root {
    tree: Tree,
    next: u64,
}
struct Far {
    piece: Piece,
    sum: Sum,
    have: u32,
}
#[derive(Default)]
pub struct Tx {
    c: Change,
    roots: BTreeMap<u32, Root>,
    defs: Option<Rc<Defs>>,
    version: Option<u64>,
    far: HashMap<u32, Far>,
}
impl Tx {
    pub fn change(&self) -> &Change {
        &self.c
    }
}
pub struct Base {
    pub file: File,
    pub defs: Rc<Defs>,
    roots: BTreeMap<u32, Root>,
    group: Arc<Group>,
    /// What the group knows of how much there is.
    told: u64,
}
const EXISTS: &str = "ConstraintError Key already exists in the object store.";
const UNIQUE: &str = "ConstraintError Unable to add key to index: at least one key does not satisfy the uniqueness requirements.";
const SPENT: &str = "ConstraintError Maximum key generator value reached.";
const GONE: &str = "NotFoundError There is no such store or index.";
const TAKEN: &str = "ConstraintError This name cannot be used.";
const MANY: &str = "QuotaExceededError There are too many stores and indexes.";
/// Stores and indexes of a database, and the bytes that describe them.
const DEFS: (usize, usize) = (10_000, 4 << 20);
/// What a request comes to, if nothing is wrong with the database. An error is its name and a text.
pub type Answer<T> = Result<std::result::Result<T, &'static str>>;

struct Record {
    value: Vec<u8>,
    far: Vec<Piece>,
    /// Where the value is, if it is not with the key.
    apart: Option<Piece>,
}
fn read_record(f: &File, mut b: &[u8]) -> Result<Record> {
    let mut parse = || {
        let kind = read_size(&mut b)?;
        let far = (0..read_size(&mut b)?).map(|_| Piece::get(&mut b)).collect::<Option<Vec<_>>>()?;
        Some((far, if kind == 1 { Some(Piece::get(&mut b)?) } else { None }))
    };
    let (far, apart) = parse().ok_or(Fail::Damaged)?;
    Ok(Record { value: if let Some(p) = apart { f.read(p)? } else { b.to_vec() }, far, apart })
}
fn read_roots(b: &[u8]) -> Option<BTreeMap<u32, Root>> {
    let mut i = b;
    (0..read_size(&mut i)?).map(|_| {
        let (id, count, next) = (read_size(&mut i)? as u32, read_size(&mut i)?, read_size(&mut i)?);
        let p = Piece::get(&mut i)?;
        Some((id, Root { tree: Tree { root: (p.len > 0).then_some(super::tree::Link::Disk(p)), count }, next }))
    }).collect()
}
fn write_roots(l: &mut BTreeMap<u32, Root>, f: &mut File, c: &mut Change) -> Result<Vec<u8>> {
    let mut o = vec![];
    size(&mut o, l.len() as u64);
    for (id, r) in l {
        [*id as u64, r.tree.count, r.next].iter().for_each(|n| size(&mut o, *n));
        r.tree.save(f, c)?.put(&mut o);
    }
    Ok(o)
}
/// Whether something with this key of an index is there, but not with this key of the store.
fn taken(t: &Tree, f: &mut File, k: &[u8], prime: &[u8]) -> Result<bool> {
    let mut hit = false;
    t.scan(f, k, &[k, &ALL].concat(), false, &mut |at, _| {
        hit = at[k.len()..] != *prime;
        !hit
    })?;
    Ok(hit)
}

/// Whether one more can come.
fn roomy(d: &Defs, name: &[u8], path: &Path) -> bool {
    let size = |name: &[u8], p: &Path| name.len() + match p { Path::None => 0, Path::One(s) => s.len(), Path::Many(l) => l.iter().map(|s| s.len() + 8).sum() } + 16;
    // Every step of a path counts like a store or an index of its own: for each of them a value that is stored may be
    // looked through once more, and without this a path could have a few million of them.
    let steps = |p: &Path| match p { Path::None => 1, Path::One(s) => s.split('.').count(), Path::Many(l) => l.iter().map(|s| s.split('.').count()).sum::<usize>().max(1) };
    let (mut n, mut all) = (steps(path), size(name, path));
    for s in &d.stores {
        n += steps(&s.path) + s.indexes.iter().map(|x| steps(&x.path)).sum::<usize>();
        all += size(&s.name, &s.path) + s.indexes.iter().map(|x| size(&x.name, &x.path)).sum::<usize>();
    }
    n <= DEFS.0 && all < DEFS.1
}

impl Base {
    pub fn new(disk: Disk, cache: Rc<Cell<usize>>, group: Arc<Group>, name: Vec<u8>) -> Base {
        Base { file: File::new(disk, cache), defs: Rc::new(Defs { name, next: 1, stores: vec![] }), roots: BTreeMap::new(), group, told: 0 }
    }
    /// Reads what is there, up to the last transaction that is complete and unharmed. `all`: something is wrong
    /// with it, so everything has to be looked at. `told`: what the group has counted for it.
    pub fn open(disk: Disk, cache: Rc<Cell<usize>>, group: Arc<Group>, told: u64, all: bool) -> Result<Base> {
        let mut file = File::new(disk, cache);
        for h in file.heads() {
            let mut go = || {
                file.open(h, |f| Base::pieces(f, read_roots(&f.read(h.roots)?).ok_or(Fail::Damaged)?))?;
                let roots = read_roots(&file.read(h.roots)?).ok_or(Fail::Damaged)?;
                let defs = Defs::read(&file.read(h.defs)?).ok_or(Fail::Damaged)?;
                if all {
                    Base::pieces(&mut file, roots.clone())?;
                }
                Ok((roots, defs))
            };
            match go() {
                Ok((roots, defs)) => {
                    let mut b = Base { file, defs: Rc::new(defs), roots, group, told };
                    let _ = b.count(&mut Tx::default());
                    return Ok(b);
                }
                Err(Fail::Damaged) => {}
                Err(e) => return Err(e),
            }
        }
        Err(Fail::Damaged)
    }
    /// Its name and version, without reading more than that.
    pub fn look(disk: Disk) -> Option<(Vec<u8>, u64)> {
        let f = File::new(disk, Default::default());
        f.heads().iter().find_map(|h| {
            Some((Defs::read(&f.look(h).ok()?)?.name, h.version))
        })
    }
    /// All pieces that the trees need. Everything is read to see whether it is as it should be.
    fn pieces(f: &mut File, roots: BTreeMap<u32, Root>) -> Result<Vec<Piece>> {
        let (mut l, mut records) = (vec![], vec![]);
        for r in roots.values() {
            r.tree.walk(f, &mut |p| l.push(p), &mut |_, v| {
                let mut b = v;
                if let (Some(kind), Some(n)) = (read_size(&mut b), read_size(&mut b)) {
                    records.extend((0..n + (kind == 1) as u64).map_while(|_| Piece::get(&mut b)));
                }
            })?;
        }
        for p in &records {
            let (mut sum, mut at) = (Sum::default(), 0);
            while at < p.len {
                let b = f.read_part(*p, at, 1 << 20)?;
                sum.add(&b);
                at += b.len() as u32;
            }
            if sum.end(p.len as usize) != p.sum {
                return Err(Fail::Damaged);
            }
        }
        l.append(&mut records);
        Ok(l)
    }
    pub fn cache(&self) -> &Rc<Cell<usize>> {
        self.file.cache()
    }
    /// What the group has counted for it.
    pub fn told(&self) -> u64 {
        self.told
    }
    pub fn version(&self) -> u64 {
        self.file.head().version
    }

    // ---------------------------------------------------------------- transactions

    pub fn upgrade(&self, version: u64) -> Tx {
        Tx { defs: Some(self.defs.clone()), version: Some(version), ..Tx::default() }
    }
    fn root<'a>(&self, tx: &'a mut Tx, id: u32) -> &'a mut Root {
        tx.roots.entry(id).or_insert_with(|| self.roots.get(&id).cloned().unwrap_or_default())
    }
    /// The store, and one of its indexes. A tab should ask only for what is there.
    fn def<'a>(&self, defs: &'a Defs, store: u32, index: u32) -> std::result::Result<(&'a Store, Option<&'a Index>), &'static str> {
        let s = defs.store(store).ok_or(GONE)?;
        let x = s.indexes.iter().find(|x| x.id == index);
        if index != 0 && x.is_none() { Err(GONE) } else { Ok((s, x)) }
    }
    fn defs(&self, tx: &Tx) -> Rc<Defs> {
        tx.defs.as_ref().unwrap_or(&self.defs).clone()
    }
    /// Counts what is needed, and stops when it is too much for the site.
    fn count(&mut self, tx: &mut Tx) -> Result<()> {
        let now = self.file.used() + tx.c.fresh as u64;
        self.group.used.fetch_add(now.wrapping_sub(self.told), Relaxed);
        self.told = now;
        if self.group.used.load(Relaxed) > self.group.most.load(Relaxed) {
            return Err(Fail::Full);
        }
        if tx.c.fresh > SPILL {
            tx.roots.values_mut().try_for_each(|r| r.tree.save(&mut self.file, &mut tx.c).map(drop))?;
            tx.c.fresh = 0;
        }
        Ok(())
    }
    pub fn commit(&mut self, tx: &mut Tx) -> Result<()> {
        if tx.c.is_empty() && tx.version.is_none() && tx.roots.iter().all(|(id, r)| r.tree.is_saved() && self.roots.get(id).is_some_and(|o| o.next == r.next)) {
            return Ok(());
        }
        for f in std::mem::take(&mut tx.far).into_values() {
            self.file.free(&mut tx.c, f.piece);
        }
        let defs = self.defs(tx);
        let mut roots = self.roots.clone();
        roots.extend(std::mem::take(&mut tx.roots));
        roots.retain(|id, _| defs.stores.iter().any(|s| s.id == *id || s.indexes.iter().any(|x| x.id == *id)));
        let b = write_roots(&mut roots, &mut self.file, &mut tx.c)?;
        let new = tx.defs.is_some().then(|| defs.bytes());
        // What describes the stores takes room like everything else, also that of a database that is new. Only more of it
        // is refused: a site that is full can still take stores away.
        if new.as_ref().is_some_and(|n| n.len() > self.file.head().defs.len as usize && self.group.used.load(Relaxed) + n.len() as u64 > self.group.most.load(Relaxed)) {
            return Err(Fail::Full);
        }
        self.file.commit(&mut tx.c, tx.version.unwrap_or(self.version()), new.as_deref(), &b)?;
        (self.roots, self.defs) = (roots, defs);
        tx.c.fresh = 0;
        self.count(tx).or(Ok(()))
    }
    pub fn abort(&mut self, tx: &mut Tx) {
        self.file.undo(&mut tx.c);
        *tx = Tx::default();
        let _ = self.count(tx);
    }

    // ---------------------------------------------------------------- stores and indexes

    pub fn add_store(&mut self, tx: &mut Tx, s: Store) -> Answer<()> {
        let defs = Rc::make_mut(tx.defs.get_or_insert_with(|| self.defs.clone()));
        // A list of no paths cannot be written down: it would be read as one path (`talk.rs`), and nothing after it would fit.
        if s.id < defs.next || s.id == u32::MAX || !key::name(&s.name) || !s.indexes.is_empty() || s.path == Path::Many(vec![]) || defs.stores.iter().any(|o| o.name == s.name) {
            return Ok(Err(TAKEN));
        }
        if !roomy(defs, &s.name, &s.path) {
            return Ok(Err(MANY));
        }
        defs.next = s.id + 1;
        tx.roots.insert(s.id, Root { next: 1, ..Root::default() });
        defs.stores.push(s);
        Ok(Ok(()))
    }
    fn drop_tree(&mut self, tx: &mut Tx, id: u32) -> Result<()> {
        let t = std::mem::take(&mut self.root(tx, id).tree);
        let (mut l, mut far) = (vec![], vec![]);
        t.walk(&mut self.file, &mut |p| l.push(p), &mut |_, v| {
            let mut b = v;
            if let (Some(kind), Some(n)) = (read_size(&mut b), read_size(&mut b)) {
                far.extend((0..n + (kind == 1) as u64).map_while(|_| Piece::get(&mut b)));
            }
        })?;
        l.append(&mut far);
        l.into_iter().for_each(|p| self.file.free(&mut tx.c, p));
        Ok(())
    }
    pub fn drop_store(&mut self, tx: &mut Tx, id: u32) -> Answer<()> {
        self.clear(tx, id)?.ok();
        let defs = Rc::make_mut(tx.defs.get_or_insert_with(|| self.defs.clone()));
        defs.stores.retain(|s| s.id != id);
        Ok(Ok(()))
    }
    pub fn name_store(&mut self, tx: &mut Tx, id: u32, name: Vec<u8>) -> Answer<()> {
        let defs = Rc::make_mut(tx.defs.get_or_insert_with(|| self.defs.clone()));
        if !key::name(&name) || defs.stores.iter().any(|s| s.name == name) {
            return Ok(Err(TAKEN));
        }
        // A new name counts like the name of something new, or there would be no end to how long names can get.
        if !roomy(defs, &name, &Path::None) {
            return Ok(Err(MANY));
        }
        defs.stores.iter_mut().filter(|s| s.id == id).for_each(|s| s.name = name.clone());
        Ok(Ok(()))
    }
    /// Also puts everything into it that the store has.
    pub fn add_index(&mut self, tx: &mut Tx, store: u32, x: Index) -> Answer<()> {
        let defs = Rc::make_mut(tx.defs.get_or_insert_with(|| self.defs.clone()));
        let (next, roomy) = (defs.next, roomy(defs, &x.name, &x.path));
        let Some(s) = defs.stores.iter_mut().find(|s| s.id == store) else { return Ok(Err(GONE)) };
        if x.id < next || x.id == u32::MAX || !key::name(&x.name) || x.path == Path::None || x.path == Path::Many(vec![]) || s.indexes.iter().any(|o| o.name == x.name) {
            return Ok(Err(TAKEN));
        }
        if !roomy {
            return Ok(Err(MANY));
        }
        s.indexes.push(x.clone());
        defs.next = x.id + 1;
        let all = self.root(tx, store).tree.clone();
        tx.roots.insert(x.id, Root::default());
        let mut from = vec![];
        loop {
            let (mut l, mut n) = (vec![], 0);
            all.scan(&mut self.file, &from, &ALL, false, &mut |k, v| {
                l.push((k.to_vec(), v.to_vec()));
                n += v.len();
                n < 1 << 20
            })?;
            let Some((last, _)) = l.last() else { return Ok(Ok(())) };
            from = [&last[..], &ALL].concat();
            for (prime, v) in l {
                let v = read_record(&self.file, &v)?.value;
                for k in value::keys(&v, &x.path, x.many) {
                    let t = &mut tx.roots.get_mut(&x.id).unwrap().tree;
                    if x.unique && taken(t, &mut self.file, &k, &prime)? {
                        return Ok(Err(UNIQUE));
                    }
                    t.put(&mut self.file, &mut tx.c, &[&k[..], &prime].concat(), &[])?;
                }
                self.count(tx)?;
            }
        }
    }
    pub fn drop_index(&mut self, tx: &mut Tx, id: u32) -> Answer<()> {
        self.drop_tree(tx, id)?;
        let defs = Rc::make_mut(tx.defs.get_or_insert_with(|| self.defs.clone()));
        defs.stores.iter_mut().for_each(|s| s.indexes.retain(|x| x.id != id));
        Ok(Ok(()))
    }
    pub fn name_index(&mut self, tx: &mut Tx, id: u32, name: Vec<u8>) -> Answer<()> {
        let defs = Rc::make_mut(tx.defs.get_or_insert_with(|| self.defs.clone()));
        let roomy = roomy(defs, &name, &Path::None);
        let Some(s) = defs.stores.iter_mut().find(|s| s.indexes.iter().any(|x| x.id == id)) else { return Ok(Ok(())) };
        if !key::name(&name) || s.indexes.iter().any(|x| x.name == name) {
            return Ok(Err(TAKEN));
        }
        if !roomy {
            return Ok(Err(MANY));
        }
        s.indexes.iter_mut().filter(|x| x.id == id).for_each(|x| x.name = name.clone());
        Ok(Ok(()))
    }

    // ---------------------------------------------------------------- records

    pub fn room(&mut self, tx: &mut Tx, no: u32, len: u32) -> Result<()> {
        // First the question whether it is too much, then the room.
        let most = self.group.most.load(Relaxed).saturating_sub(self.group.used.load(Relaxed));
        // One without bytes would take a block of the file and be a piece that has none, so the block would never be given
        // back as its own. Tabs send only large ones.
        if len == 0 || len as u64 > most || tx.far.contains_key(&no) {
            return Err(Fail::Full);
        }
        let piece = self.file.room(&mut tx.c, len as usize)?;
        tx.far.insert(no, Far { piece: Piece { len, ..piece }, sum: Sum::default(), have: 0 });
        self.count(tx)
    }
    pub fn part(&mut self, tx: &mut Tx, no: u32, b: &[u8]) -> Result<()> {
        let Some(f) = tx.far.get_mut(&no).filter(|f| f.have % 8 == 0 && b.len() <= (f.piece.len - f.have) as usize) else { return Err(Fail::Damaged) };
        self.file.write_part(f.piece, f.have, b)?;
        f.sum.add(b);
        f.have += b.len() as u32;
        Ok(())
    }
    /// Takes a record out of the indexes, except for `keep`, and frees what it had.
    fn forget(&mut self, tx: &mut Tx, s: &Store, prime: &[u8], old: &[u8], keep: &[(u32, Vec<u8>)]) -> Result<()> {
        let kind = old.first().copied();
        if s.indexes.is_empty() && old.get(1) == Some(&0) && kind == Some(0) {
            return Ok(());
        }
        let r = read_record(&self.file, old)?;
        for x in &s.indexes {
            for k in value::keys(&r.value, &x.path, x.many) {
                if !keep.iter().any(|(id, o)| *id == x.id && *o == k) {
                    self.root(tx, x.id);
                    tx.roots.get_mut(&x.id).unwrap().tree.cut(&mut self.file, &mut tx.c, &[&k[..], prime].concat())?;
                }
            }
        }
        r.far.into_iter().chain(r.apart).for_each(|p| self.file.free(&mut tx.c, p));
        Ok(())
    }
    pub fn put(&mut self, tx: &mut Tx, store: u32, add: bool, key: Option<Vec<u8>>, mut v: Vec<u8>, far: &[u32]) -> Answer<Vec<u8>> {
        let defs = self.defs(tx);
        let s = match self.def(&defs, store, 0) {
            Ok((s, _)) => s,
            Err(e) => return Ok(Err(e)),
        };
        let (next, mut made) = (self.root(tx, store).next, false);
        let prime = match key {
            Some(k) => {
                if !key::good(&k) {
                    return Ok(Err("DataError This is not a valid key."));
                }
                if let Some(n) = key::as_number(&k).filter(|n| s.auto && *n >= next as f64) {
                    self.root(tx, store).next = n.min(LAST as f64) as u64 + 1;
                    made = true;
                }
                k
            }
            None => {
                if !s.auto || next > LAST {
                    return Ok(Err(SPENT));
                }
                // What it made is only its own once the record is in.
                self.root(tx, store).next = next + 1;
                value::fill(&mut v, &s.path, next as f64);
                let mut k = vec![];
                key::number(&mut k, key::NUMBER, next as f64);
                made = true;
                k
            }
        };
        // Whether it is refused is decided before anything is written, so that a key that was made stays free.
        for x in &s.indexes {
            if x.unique {
                self.root(tx, x.id);
                for k in value::keys(&v, &x.path, x.many) {
                    if taken(&tx.roots[&x.id].tree, &mut self.file, &k, &prime)? {
                        if made {
                            self.root(tx, store).next = next;
                        }
                        return Ok(Err(UNIQUE));
                    }
                }
            }
        }
        if add && self.root(tx, store).tree.get(&mut self.file, &prime)?.is_some() {
            if made {
                self.root(tx, store).next = next;
            }
            return Ok(Err(EXISTS));
        }
        let mut keys = vec![];
        for x in &s.indexes {
            for k in value::keys(&v, &x.path, x.many) {
                self.root(tx, x.id);
                keys.push((x.id, k));
            }
        }
        // From here on it either works, or the whole transaction has failed.
        let apart = v.len() > NEAR;
        let mut b = vec![apart as u8];
        size(&mut b, far.len() as u64);
        for no in far {
            let f = tx.far.remove(no).filter(|f| f.have == f.piece.len).ok_or(Fail::Damaged)?;
            Piece { sum: f.sum.end(f.have as usize), ..f.piece }.put(&mut b);
        }
        if apart {
            tx.c.fresh += 32;
            self.file.write(&mut tx.c, &v)?.put(&mut b);
        } else {
            b.extend(&v);
        }
        self.root(tx, store);
        if let Some(old) = tx.roots.get_mut(&store).unwrap().tree.put(&mut self.file, &mut tx.c, &prime, &b)? {
            self.forget(tx, s, &prime, &old, &keys)?;
        }
        for (id, k) in keys {
            tx.roots.get_mut(&id).unwrap().tree.put(&mut self.file, &mut tx.c, &[&k[..], &prime].concat(), &[])?;
        }
        self.count(tx)?;
        Ok(Ok(prime))
    }
    pub fn remove(&mut self, tx: &mut Tx, store: u32, r: &Range) -> Answer<()> {
        let defs = self.defs(tx);
        let s = match self.def(&defs, store, 0) {
            Ok((s, _)) => s,
            Err(e) => return Ok(Err(e)),
        };
        loop {
            let mut l = vec![];
            self.root(tx, store).tree.scan(&mut self.file, &r.lo, &r.hi, false, &mut |k, _| {
                l.push(k.to_vec());
                l.len() < 1000
            })?;
            for k in &l {
                if let Some(old) = tx.roots.get_mut(&store).unwrap().tree.cut(&mut self.file, &mut tx.c, k)? {
                    self.forget(tx, s, k, &old, &[])?;
                }
            }
            self.count(tx).or_else(|e| if matches!(e, Fail::Full) { Ok(()) } else { Err(e) })?;
            if l.len() < 1000 {
                return Ok(Ok(()));
            }
        }
    }
    pub fn clear(&mut self, tx: &mut Tx, store: u32) -> Answer<()> {
        let defs = self.defs(tx);
        let s = match self.def(&defs, store, 0) {
            Ok((s, _)) => s,
            Err(e) => return Ok(Err(e)),
        };
        for id in s.indexes.iter().map(|x| x.id).chain([store]) {
            self.drop_tree(tx, id)?;
        }
        Ok(Ok(()))
    }
    pub fn number(&mut self, tx: &mut Tx, store: u32, index: u32, r: &Range) -> Answer<u64> {
        if let Err(e) = self.def(&self.defs(tx), store, index) {
            return Ok(Err(e));
        }
        let t = &self.root(tx, if index == 0 { store } else { index }).tree;
        if r.lo.is_empty() && r.hi == ALL {
            return Ok(Ok(t.count));
        }
        let mut n = 0;
        t.scan(&mut self.file, &r.lo, &r.hi, false, &mut |_, _| {
            n += 1;
            true
        })?;
        Ok(Ok(n))
    }
    /// Looks for records, puts them into `o`, and says what is still to be done. `far` gets the large buffers and
    /// gives them numbers.
    pub fn find(&mut self, tx: &mut Tx, q: &Find, o: &mut Vec<u8>, far: &mut dyn FnMut(Piece) -> u32) -> Answer<Option<Find>> {
        let defs = self.defs(tx);
        if let Err(e) = self.def(&defs, q.store, q.index) {
            return Ok(Err(e));
        }
        let of = if q.index == 0 { q.store } else { q.index };
        for id in [q.store, of] {
            self.root(tx, id);
        }
        let (store, t) = (&tx.roots[&q.store].tree, &tx.roots[&of].tree);
        let (mut q, mut n) = (q.clone(), 0);
        // The tab says how much it wants at once, and tabs ask for half of this at most. More is not put together here.
        q.enough = q.enough.min(ENOUGH);
        while q.most > 0 && q.range.lo < q.range.hi {
            // As many as fit, but values that are elsewhere only when it is their turn.
            let (mut l, mut size) = (vec![], 0);
            let (index, once, most) = (q.index != 0, q.once && q.index != 0, (q.most as usize).saturating_add(q.skip as usize));
            t.scan(&mut self.file, &q.range.lo, &q.range.hi, q.back, &mut |k, v| {
                size += k.len() + if q.values && !index { v.len() } else { 0 };
                l.push((k.to_vec(), if q.values && !index { v.to_vec() } else { vec![] }));
                !once && l.len() < most && size < 256 << 10
            })?;
            if l.is_empty() {
                return Ok(Ok(None));
            }
            for (mut at, mut v) in l {
                let mut cut = if index { key::split(&at).ok_or(Fail::Damaged)?.0.len() } else { at.len() };
                if once && q.back {
                    // Of several with the same key the first one counts, even when it goes backwards.
                    let k = at[..cut].to_vec();
                    t.scan(&mut self.file, &k, &[&k[..], &ALL].concat(), false, &mut |a, _| {
                        at = a.to_vec();
                        false
                    })?;
                    cut = k.len();
                }
                let (k, prime) = (&at[..cut], if index { &at[cut..] } else { &at[..] });
                let skip = q.skip > 0;
                if index && q.values && !skip {
                    v = store.get(&mut self.file, prime)?.ok_or(Fail::Damaged)?;
                }
                if skip {
                    q.skip -= 1;
                } else {
                    let r = if q.values { read_record(&self.file, &v)? } else { Record { value: vec![], far: vec![], apart: None } };
                    let l: Vec<u32> = r.far.iter().map(|p| {
                        n += p.len as usize;
                        far(*p)
                    }).collect();
                    let before = o.len();
                    put_item(o, k, prime, &r.value, &l);
                    n += o.len() - before;
                    q.most -= 1;
                }
                match (q.back, once) {
                    (false, false) => q.range.lo = [&at[..], &ALL].concat(),
                    (false, true) => q.range.lo = [k, &ALL].concat(),
                    (true, false) => q.range.hi = at,
                    (true, true) => q.range.hi = k.to_vec(),
                }
                if n > q.enough as usize {
                    return Ok(Ok(Some(q).filter(|q| q.most > 0)));
                }
            }
        }
        Ok(Ok(None))
    }
}

#[cfg(test)]
mod tests {
    use super::super::file::{Done, FileAt};
    use super::super::key::tests::{num, txt};
    use super::super::value::tests::{int, list, obj, whole, word};
    use super::super::MOST;
    use super::*;
    use std::cell::RefCell;

    fn group() -> Arc<Group> {
        let g = Group::new(None, None);
        g.most.store(MOST, Relaxed);
        Arc::new(g)
    }
    fn file() -> std::fs::File {
        crate::system::unnamed_file().unwrap()
    }
    fn cache() -> Rc<Cell<usize>> {
        Rc::new(Cell::new(100_000))
    }
    /// With a store that has two indexes: of `a`, and of the elements of `l`.
    fn base(f: std::fs::File, log: Option<Rc<RefCell<Vec<Done>>>>) -> Base {
        let mut b = {
            let mut d = Disk::new(f);
            d.log = log;
            Base::new(d, cache(), group(), txt("test"))
        };
        let mut t = b.upgrade(1);
        let store = |id, path, auto| Store { id, name: txt(&id.to_string()), path, auto, indexes: vec![] };
        b.add_store(&mut t, store(1, Path::None, true)).unwrap().unwrap();
        b.add_index(&mut t, 1, Index { id: 2, name: txt("a"), path: Path::One("a".into()), unique: false, many: false }).unwrap().unwrap();
        b.add_index(&mut t, 1, Index { id: 3, name: txt("l"), path: Path::One("l".into()), unique: false, many: true }).unwrap().unwrap();
        b.add_store(&mut t, store(4, Path::One("id".into()), true)).unwrap().unwrap();
        b.commit(&mut t).unwrap();
        b
    }
    fn value(n: i32, len: usize) -> Vec<u8> {
        whole(obj(&[("a", int(n % 7)), ("l", list(&[int(n % 3), word("x"), int(n % 5)])), ("t", word(&"v".repeat(len)))]))
    }
    fn all(b: &mut Base, t: &mut Tx, q: Find) -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let (mut l, mut next) = (vec![], Some(q));
        while let Some(q) = next {
            let mut o = vec![];
            next = b.find(t, &q, &mut o, &mut |_| 0).unwrap().unwrap();
            let mut i = &o[..];
            while !i.is_empty() {
                let x = super::super::talk::item(&mut i).unwrap();
                l.push((x.key.to_vec(), x.prime.to_vec(), x.value.to_vec()));
            }
        }
        l
    }
    fn every(store: u32, index: u32) -> Find {
        Find { store, index, range: Range { lo: vec![], hi: ALL.to_vec() }, skip: 0, back: false, once: false, values: true, most: u32::MAX, enough: 1000, whole: true }
    }
    /// The same with maps, to compare with.
    type Model = BTreeMap<Vec<u8>, Vec<u8>>;
    fn same(b: &mut Base, m: &Model) {
        let mut t = Tx::default();
        let l = all(b, &mut t, every(1, 0));
        assert_eq!(l.len(), m.len());
        assert!(l.iter().zip(m).all(|(a, b)| a.0 == *b.0 && a.2 == *b.1));
        assert_eq!(b.number(&mut t, 1, 0, &every(1, 0).range).unwrap().unwrap(), m.len() as u64);
        for (index, path, many) in [(2, "a", false), (3, "l", true)] {
            let mut keys: Vec<_> = m.iter().flat_map(|(k, v)| value::keys(v, &Path::One(path.into()), many).into_iter().map(|x| (x, k.clone(), v.clone()))).collect();
            keys.sort();
            assert!(all(b, &mut t, every(1, index)) == keys);
            let mut back = all(b, &mut t, Find { back: true, ..every(1, index) });
            back.reverse();
            assert!(back == keys);
            keys.dedup_by(|a, b| a.0 == b.0);
            assert!(all(b, &mut t, Find { once: true, ..every(1, index) }) == keys);
            let mut back = all(b, &mut t, Find { once: true, back: true, ..every(1, index) });
            back.reverse();
            assert!(back == keys);
        }
    }
    struct Dice(u64);
    impl Dice {
        fn next(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }
    /// Something by chance in a transaction. Returns what there is then.
    fn some(b: &mut Base, d: &mut Dice, m: &Model, most: u64) -> Model {
        let (mut t, mut new) = (Tx::default(), m.clone());
        for _ in 0..d.next(most) + 1 {
            let k = num(d.next(300) as f64);
            match d.next(20) {
                0 => {
                    let hi = num(d.next(300) as f64);
                    let r = Range { lo: k.clone(), hi: hi.clone() };
                    b.remove(&mut t, 1, &r).unwrap().unwrap();
                    new.retain(|x, _| *x < k || *x >= hi);
                }
                1 if d.next(10) == 0 => {
                    b.clear(&mut t, 1).unwrap().unwrap();
                    new.clear();
                }
                2..=6 => {
                    b.remove(&mut t, 1, &Range { hi: [&k[..], &ALL].concat(), lo: k.clone() }).unwrap().unwrap();
                    new.remove(&k);
                }
                _ => {
                    let len = [10, 100, 1000, 3000, 20_000][d.next(5) as usize];
                    let v = value(d.next(1000) as i32, len);
                    b.put(&mut t, 1, false, Some(k.clone()), v.clone(), &[]).unwrap().unwrap();
                    new.insert(k, v);
                }
            }
        }
        if d.next(5) == 0 {
            b.abort(&mut t);
            return m.clone();
        }
        b.commit(&mut t).unwrap();
        new
    }
    /// Nothing in the file is lost: all of it is either needed or free.
    fn tight(b: &mut Base) {
        b.file.sync(&[]).unwrap();
        let roots = b.roots.clone();
        let need: u64 = Base::pieces(&mut b.file, roots).unwrap().iter().chain([&b.file.head().defs, &b.file.head().roots]).map(|p| p.blocks() as u64 * 1024).sum();
        let list = b.file.used() - need;
        assert!(list > 0 && list < 40 << 10, "{list}");
    }

    #[test]
    fn like_a_map() {
        let f = file();
        let (mut b, mut m, mut d) = (base(f.try_clone().unwrap(), None), Model::new(), Dice(77));
        for i in 0..400 {
            m = some(&mut b, &mut d, &m, 40);
            if i % 20 == 0 {
                same(&mut b, &m);
                tight(&mut b);
            }
            if i % 50 == 7 {
                // With and without knowing what is free.
                if i % 100 == 7 {
                    b.file.sync(&[]).unwrap();
                }
                b = Base::open(Disk::new(f.try_clone().unwrap()), cache(), group(), 0, i % 3 == 0).unwrap();
                same(&mut b, &m);
            }
        }
        // Everything goes, and so does the room.
        let mut t = Tx::default();
        b.clear(&mut t, 1).unwrap().unwrap();
        b.commit(&mut t).unwrap();
        tight(&mut b);
        let there = crate::system::room(&f);
        assert!(b.file.used() < 50 << 10 && there < 600 << 10, "{} {there}", b.file.used());
    }
    #[test]
    fn many_in_order_fill_their_nodes() {
        let f = file();
        let mut b = base(f, None);
        let mut t = Tx::default();
        for i in 0..20_000 {
            b.put(&mut t, 4, true, None, whole(obj(&[("id", [vec![value::NUM], value::OPEN.to_le_bytes().to_vec()].concat()), ("n", int(i))])), &[]).unwrap().unwrap();
        }
        b.commit(&mut t).unwrap();
        assert!(b.file.used() < 1_100_000, "{}", b.file.used());
        let mut t = Tx::default();
        let l = all(&mut b, &mut t, every(4, 0));
        assert_eq!(l.len(), 20_000);
        assert!(l.iter().enumerate().all(|(i, x)| x.0 == num(i as f64 + 1.) && value::find(&x.2, &Path::One("id".into())) == value::Found::Key(x.0.clone())));
        let r = Range { lo: num(100.), hi: num(200.) };
        assert_eq!(b.number(&mut t, 4, 0, &r).unwrap().unwrap(), 100);
        // The number goes on after what was given, and not back after something was taken away.
        b.put(&mut t, 4, true, Some(num(30_000.5)), whole(obj(&[("id", int(1))])), &[]).unwrap().unwrap();
        b.clear(&mut t, 4).unwrap().unwrap();
        assert_eq!(b.put(&mut t, 4, true, None, whole(obj(&[])), &[]).unwrap().unwrap(), num(30_001.));
        b.put(&mut t, 4, true, Some(num(1e300)), whole(obj(&[])), &[]).unwrap().unwrap();
        assert!(b.put(&mut t, 4, true, None, whole(obj(&[])), &[]).unwrap().is_err());
    }
    #[test]
    fn unique_and_changing_stores() {
        let mut b = base(file(), None);
        let mut t = Tx::default();
        for i in 0..10 {
            b.put(&mut t, 1, false, Some(num(i as f64)), value(i, 5), &[]).unwrap().unwrap();
        }
        b.commit(&mut t).unwrap();
        let x = |id, path: &str| Index { id, name: txt(path), path: Path::One(path.into()), unique: true, many: false };
        let mut t = b.upgrade(2);
        // Two have the same `a`.
        assert!(b.add_index(&mut t, 1, x(5, "a.b")).unwrap().is_ok());
        assert!(b.add_index(&mut t, 1, x(6, "a")).unwrap().is_err());
        b.abort(&mut t);
        let mut t = b.upgrade(2);
        b.remove(&mut t, 1, &Range { lo: num(7.), hi: ALL.to_vec() }).unwrap().unwrap();
        b.drop_index(&mut t, 2).unwrap().unwrap();
        b.add_index(&mut t, 1, x(5, "a")).unwrap().unwrap();
        assert!(b.put(&mut t, 1, false, Some(num(50.)), value(3, 5), &[]).unwrap().is_err());
        assert!(b.put(&mut t, 1, false, Some(num(3.)), value(3, 6), &[]).unwrap().is_ok());
        assert!(b.put(&mut t, 1, true, Some(num(3.)), value(3, 6), &[]).unwrap().is_err());
        b.name_store(&mut t, 4, txt("new")).unwrap().unwrap();
        // Names count for what may be there, also new ones for what is there already, and so does every step of a path.
        let long = txt(&"n".repeat(5 << 20));
        assert_eq!(b.name_store(&mut t, 4, long.clone()).unwrap(), Err(MANY));
        assert_eq!(b.name_index(&mut t, 5, long).unwrap(), Err(MANY));
        assert_eq!(b.add_index(&mut t, 1, x(7, &"a.".repeat(10_000))).unwrap(), Err(MANY));
        // A list of no paths is no path.
        assert_eq!(b.add_index(&mut t, 1, Index { path: Path::Many(vec![]), ..x(7, "none") }).unwrap(), Err(TAKEN));
        b.commit(&mut t).unwrap();
        assert_eq!((b.version(), b.defs.stores[1].name.clone(), b.defs.stores[0].indexes.len()), (2, txt("new"), 2));
        assert_eq!(all(&mut b, &mut Tx::default(), every(1, 5)).len(), 7);
        let mut t = b.upgrade(3);
        b.drop_store(&mut t, 1).unwrap().unwrap();
        b.commit(&mut t).unwrap();
        tight(&mut b);
        assert!(b.file.used() < 20 << 10);
    }
    #[test]
    fn large_buffers() {
        let f = file();
        let mut b = base(f.try_clone().unwrap(), None);
        let mut t = Tx::default();
        let data: Vec<u8> = (0..300_001u32).map(|i| (i * 7 >> 3) as u8).collect();
        b.room(&mut t, 9, data.len() as u32).unwrap();
        data.chunks(100_000).for_each(|c| b.part(&mut t, 9, c).unwrap());
        assert!(b.part(&mut t, 9, &[1]).is_err());
        b.put(&mut t, 1, false, Some(num(1.)), whole(vec![value::FAR, 0, 5]), &[9]).unwrap().unwrap();
        // One that nobody takes.
        b.room(&mut t, 10, 1 << 20).unwrap();
        // One without bytes is none.
        assert!(matches!(b.room(&mut t, 11, 0), Err(Fail::Full)));
        b.commit(&mut t).unwrap();
        let (mut o, mut l) = (vec![], vec![]);
        b.find(&mut Tx::default(), &every(1, 0), &mut o, &mut |p| (l.push(p), 7).1).unwrap().unwrap();
        assert!(b.file.read(l[0]).unwrap() == data);
        tight(&mut b);
        assert!(b.file.used() < 400 << 10);
        // Too much for the site.
        b.group.most.store(b.file.used() + 5000, Relaxed);
        assert!(matches!(b.room(&mut Tx::default(), 1, 100_000), Err(Fail::Full)));
        let mut t = Tx::default();
        assert!((0..100).any(|i| matches!(b.put(&mut t, 1, false, Some(num(i as f64)), value(1, 1000), &[]), Err(Fail::Full))));
        b.abort(&mut t);
        // Also for a store that would have to be described.
        let mut t = b.upgrade(2);
        b.add_store(&mut t, Store { id: 9, name: txt(&"n".repeat(6000)), path: Path::None, auto: false, indexes: vec![] }).unwrap().unwrap();
        assert!(matches!(b.commit(&mut t), Err(Fail::Full)));
        b.abort(&mut t);
        // A bit that has turned.
        let at = l[0].at as u64 * 1024 + 200_000;
        f.write_all_at(&[data[200_000] ^ 4], at).unwrap();
        assert!(matches!(b.file.read(l[0]), Err(Fail::Damaged)));
        assert!(Base::open(Disk::new(f.try_clone().unwrap()), cache(), group(), 0, true).is_err());
    }
    /// Everything that was done to the file, up to some moment. If the power goes, what was not sent to the disk may be there or not.
    fn accident(log: &[Done], power: Option<&mut Dice>) -> std::fs::File {
        let f = file();
        let safe = log.iter().rposition(|d| matches!(d, Done::Sync)).unwrap_or(0);
        let mut dice = power;
        for (i, d) in log.iter().enumerate() {
            let lost = i > safe && dice.as_mut().is_some_and(|d| d.next(2) == 0);
            match d {
                _ if lost => {}
                Done::Write(at, b) => f.write_all_at(b, *at).unwrap(),
                Done::Length(n) => f.set_len(*n).unwrap(),
                Done::Hole(at, n) => f.write_all_at(&vec![0; *n as usize], *at).unwrap(),
                Done::Sync => {}
            }
        }
        f
    }
    #[test]
    fn accidents() {
        let mut d = Dice(4711);
        for round in 0..6 {
            let log = Rc::new(RefCell::new(vec![]));
            let mut b = base(file(), Some(log.clone()));
            // What there was after each transaction, and from which moment on; and since when that is safe.
            let (mut m, mut then, mut safe) = (Model::new(), vec![(log.borrow().len(), Model::new())], vec![]);
            for i in 0..60 {
                m = some(&mut b, &mut d, &m, 12);
                then.push((log.borrow().len(), m.clone()));
                if d.next(6 + round) == 0 {
                    b.file.sync(&[]).unwrap();
                    safe.push((log.borrow().len(), i + 1));
                }
            }
            let log = log.borrow();
            let start = then[0].0;
            for _ in 0..150 {
                let n = start + d.next((log.len() - start) as u64) as usize;
                // Killed: everything that was complete is there, and nothing of the rest.
                let mut b = Base::open(Disk::new(accident(&log[..n], None)), cache(), group(), 0, false).unwrap();
                let i = then.iter().rposition(|t| t.0 <= n).unwrap();
                // The head may have been written, but it was not yet said so.
                let next = then.get(i + 1).map(|t| t.1.clone());
                let is = |b: &mut Base, m: &Model| all(b, &mut Tx::default(), every(1, 0)).iter().map(|x| (x.0.clone(), x.2.clone())).collect::<Model>() == *m;
                let same_as = if is(&mut b, &then[i].1) { then[i].1.clone() } else { next.unwrap() };
                same(&mut b, &same_as);
                tight(&mut b);
                // No power: some state that was complete, and not older than what was safe.
                let Ok(mut b) = Base::open(Disk::new(accident(&log[..n], Some(&mut d))), cache(), group(), 0, false) else {
                    assert!(safe.first().is_none_or(|s| s.0 > n));
                    continue;
                };
                let from = safe.iter().filter(|s| s.0 <= n).map(|s| s.1).max().unwrap_or(0);
                let hit = then[from..(i + 2).min(then.len())].iter().find(|t| is(&mut b, &t.1)).expect("something in between").1.clone();
                same(&mut b, &hit);
                // It goes on from there.
                let m = some(&mut b, &mut d, &hit, 12);
                same(&mut b, &m);
                tight(&mut b);
            }
        }
    }
    #[test]
    fn damaged_files() {
        let mut d = Dice(99);
        let f = file();
        let (mut b, mut m) = (base(f.try_clone().unwrap(), None), Model::new());
        for _ in 0..30 {
            m = some(&mut b, &mut d, &m, 40);
        }
        b.file.sync(&[]).unwrap();
        let mut whole = vec![0; f.metadata().unwrap().len() as usize];
        f.read_exact_at(&mut whole, 0).unwrap();
        let mut good = 0;
        for i in 0..300 {
            let mut c = whole.clone();
            for _ in 0..d.next(4) + 1 {
                let at = d.next(c.len() as u64) as usize;
                match d.next(3) {
                    0 => c[at] ^= 1 << d.next(8),
                    1 => c.truncate(at.max(10)),
                    _ => {
                        let n = (at + 5000).min(c.len());
                        c[at..n].fill(d.next(256) as u8);
                    }
                }
            }
            let f = file();
            f.write_all_at(&c, 0).unwrap();
            Base::look(Disk::new(f.try_clone().unwrap()));
            if let Ok(mut b) = Base::open(Disk::new(f), cache(), group(), 0, i % 2 == 0) {
                let mut t = Tx::default();
                for x in [0, 2, 3] {
                    let mut next = Some(every(1, x));
                    while let Some(q) = next.take() {
                        if let Ok(Ok(n)) = b.find(&mut t, &q, &mut vec![], &mut |_| 0) {
                            next = n;
                            good += 1;
                        } else {
                            assert!(i % 2 == 1);
                        }
                    }
                }
                let _ = b.put(&mut t, 1, false, Some(num(3.)), value(3, 3), &[]).is_ok() && b.commit(&mut t).is_ok();
            }
        }
        assert!(good > 100);
    }
    /// What versions before have written. If this fails, users lose what their sites have stored.
    #[test]
    fn old_values_stay_readable() {
        let f = file();
        f.write_all_at(include_bytes!("old.db"), 0).unwrap();
        let mut b = Base::open(Disk::new(f), cache(), group(), 0, true).unwrap();
        assert_eq!((b.defs.name.clone(), b.version(), b.defs.stores.len()), (txt("test"), 1, 2));
        assert_eq!(b.defs.stores[0].indexes[1], Index { id: 3, name: txt("l"), path: Path::One("l".into()), unique: false, many: true });
        same(&mut b, &(0..12).map(|i| (num(i as f64), value(i, i as usize * 300))).collect());
        assert_eq!(b.roots[&4].next, 3);
    }
    /// Writes `old.db`. Only for a new version of the format, and then under a new name.
    #[test]
    fn write_old() {
        let Ok(p) = std::env::var("OLD") else { return };
        let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(p).unwrap();
        let mut b = base(f, None);
        let mut t = Tx::default();
        for i in 0..12 {
            b.put(&mut t, 1, false, Some(num(i as f64)), value(i, i as usize * 300), &[]).unwrap().unwrap();
        }
        for _ in 0..2 {
            b.put(&mut t, 4, true, None, whole(obj(&[])), &[]).unwrap().unwrap();
        }
        b.commit(&mut t).unwrap();
        b.file.sync(&[]).unwrap();
    }
    #[test]
fn a_refused_record_leaves_the_generator() {
        let f = file();
        let (mut b, mut t) = (base(f.try_clone().unwrap(), None), Tx::default());
        let same = |v: i32, a: i32| whole(obj(&[("id", int(v)), ("a", int(a))]));
        // An explicit key that is ahead moves the generator, but only once the record is in.
        b.put(&mut t, 4, false, Some(num(20.)), same(20, 1), &[]).unwrap().unwrap();
        assert_eq!(b.root(&mut t, 4).next, 21);
        let u = Index { id: 9, name: txt("u"), path: Path::One("a".into()), unique: true, many: false };
        b.add_index(&mut t, 4, u).unwrap().unwrap();
        b.commit(&mut t).unwrap();
        let mut t = Tx::default();
        // A unique index says no, and it stays where it was.
        assert_eq!(b.put(&mut t, 4, true, Some(num(30.)), same(30, 1), &[]).unwrap(), Err(UNIQUE));
        assert_eq!(b.put(&mut t, 4, false, Some(num(30.)), same(30, 1), &[]).unwrap(), Err(UNIQUE));
        // One that is made takes the place that is still free.
        assert_eq!(b.put(&mut t, 4, true, None, whole(obj(&[])), &[]).unwrap().unwrap(), num(21.));
        // The same place again is refused, and a made key never says no.
        assert_eq!(b.put(&mut t, 4, true, Some(num(21.)), same(21, 2), &[]).unwrap(), Err(EXISTS));
        assert_eq!(b.put(&mut t, 4, true, None, whole(obj(&[])), &[]).unwrap().unwrap(), num(22.));
    }

}
