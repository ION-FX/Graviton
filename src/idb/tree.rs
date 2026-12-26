//! Keys and what belongs to them, in order. Trees of nodes of about 8 KB; each is a piece of the file
//! (`file.rs`), and whoever points to one knows its checksum. A transaction changes nodes only in memory
//! (`Link::Mem`), and what it has changed is written to new places. The trees that others see stay as they are.
use super::file::{Change, Fail, File, Piece, Result};
use super::value::{read_size, size};
use std::rc::Rc;

const FULL: usize = 8 << 10;
const SMALL: usize = 2 << 10;

#[derive(Clone)]
pub enum Link {
    Disk(Piece),
    Mem(Box<Node>),
}
#[derive(Clone)]
pub enum Node {
    Leaf(Leaf),
    Fork(Fork),
}
/// Each item: the lengths of key and value, the key, the value.
#[derive(Clone, Default)]
pub struct Leaf {
    data: Vec<u8>,
    at: Vec<u32>,
}
/// `keys[i]` is not above anything in `kids[i]`, and above everything in those before. The first is empty.
#[derive(Clone, Default)]
pub struct Fork {
    keys: Vec<Box<[u8]>>,
    kids: Vec<Link>,
}

fn item(mut b: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let (k, v) = (read_size(&mut b)? as usize, read_size(&mut b)? as usize);
    let (k, b) = b.split_at_checked(k)?;
    let (v, b) = b.split_at_checked(v)?;
    Some((k, v, b))
}
impl Leaf {
    fn get(&self, i: usize) -> (&[u8], &[u8]) {
        // They were looked at when they came in.
        let (k, v, _) = item(&self.data[self.at[i] as usize..]).unwrap();
        (k, v)
    }
    fn find(&self, key: &[u8]) -> std::result::Result<usize, usize> {
        self.at.binary_search_by(|a| item(&self.data[*a as usize..]).unwrap().0.cmp(key))
    }
    fn add(&mut self, i: usize, key: &[u8], val: &[u8]) {
        let mut head = vec![];
        size(&mut head, key.len() as u64);
        size(&mut head, val.len() as u64);
        let (n, old) = (head.len() + key.len() + val.len(), self.data.len());
        let at = self.at.get(i).map_or(old, |a| *a as usize);
        self.data.resize(old + n, 0);
        self.data.copy_within(at..old, at + n);
        let mut to = at;
        for b in [&head[..], key, val] {
            self.data[to..to + b.len()].copy_from_slice(b);
            to += b.len();
        }
        self.at[i..].iter_mut().for_each(|a| *a += n as u32);
        self.at.insert(i, at as u32);
    }
    fn cut(&mut self, i: usize) {
        let at = self.at.remove(i) as usize;
        let end = self.at.get(i).map_or(self.data.len(), |a| *a as usize);
        self.data.drain(at..end);
        self.at[i..].iter_mut().for_each(|a| *a -= (end - at) as u32);
    }
}
impl Fork {
    fn find(&self, key: &[u8]) -> usize {
        self.keys.partition_point(|k| **k <= *key).saturating_sub(1)
    }
}
/// The shortest that is above `a` and not above `b`.
fn between(a: &[u8], b: &[u8]) -> Box<[u8]> {
    let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    b[..(same + 1).min(b.len())].into()
}

impl Node {
    pub fn read(b: Vec<u8>) -> Option<Node> {
        let mut i = b.get(1..)?;
        let n = read_size(&mut i)? as usize;
        let start = b.len() - i.len();
        if n == 0 || n > b.len() {
            return None;
        }
        match b[0] {
            1 => {
                let mut at = Vec::with_capacity(n);
                for _ in 0..n {
                    at.push((b.len() - i.len() - start) as u32);
                    i = item(i)?.2;
                }
                let mut data = b;
                data.drain(..start);
                Some(Node::Leaf(Leaf { data, at }))
            }
            2 => {
                let mut f = Fork::default();
                for _ in 0..n {
                    let k = read_size(&mut i)? as usize;
                    let (k, rest) = i.split_at_checked(k)?;
                    i = rest;
                    f.keys.push(k.into());
                    f.kids.push(Link::Disk(Piece::get(&mut i)?));
                }
                Some(Node::Fork(f))
            }
            _ => None,
        }
    }
    fn bytes(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(self.size() + 8);
        match self {
            Node::Leaf(l) => {
                o.push(1);
                size(&mut o, l.at.len() as u64);
                o.extend(&l.data);
            }
            Node::Fork(f) => {
                o.push(2);
                size(&mut o, f.kids.len() as u64);
                for (k, l) in f.keys.iter().zip(&f.kids) {
                    size(&mut o, k.len() as u64);
                    o.extend(&k[..]);
                    // `save` has written them all.
                    if let Link::Disk(p) = l {
                        p.put(&mut o);
                    }
                }
            }
        }
        o
    }
    fn size(&self) -> usize {
        match self {
            Node::Leaf(l) => l.data.len(),
            Node::Fork(f) => f.keys.iter().map(|k| k.len() + Piece::SIZE + 2).sum(),
        }
    }
    fn len(&self) -> usize {
        match self {
            Node::Leaf(l) => l.at.len(),
            Node::Fork(f) => f.kids.len(),
        }
    }
    /// Halves a node that has got too large through this key. Whoever puts things in order at the end gets full
    /// nodes, not half ones.
    fn split(&mut self, key: &[u8]) -> Option<(Box<[u8]>, Node)> {
        let n = self.len();
        if self.size() <= FULL || n < 2 {
            return None;
        }
        match self {
            Node::Leaf(l) => {
                let i = match l.find(key) {
                    Ok(i) if i == n - 1 => i,
                    _ => l.at.partition_point(|a| (*a as usize) < l.data.len() / 2).clamp(1, n - 1),
                };
                let by = between(l.get(i - 1).0, l.get(i).0);
                let mut at = l.at.split_off(i);
                let start = at[0];
                at.iter_mut().for_each(|a| *a -= start);
                Some((by, Node::Leaf(Leaf { data: l.data.split_off(start as usize), at })))
            }
            Node::Fork(f) => {
                let i = if f.find(key) >= n - 2 { n - 1 } else { n / 2 };
                let mut keys = f.keys.split_off(i);
                let by = std::mem::take(&mut keys[0]);
                Some((by, Node::Fork(Fork { keys, kids: f.kids.split_off(i) })))
            }
        }
    }
    fn join(&mut self, by: Box<[u8]>, right: Node) {
        match (self, right) {
            (Node::Leaf(l), Node::Leaf(r)) => {
                let n = l.data.len() as u32;
                l.at.extend(r.at.iter().map(|a| a + n));
                l.data.extend(r.data);
            }
            (Node::Fork(l), Node::Fork(mut r)) => {
                r.keys[0] = by;
                l.keys.append(&mut r.keys);
                l.kids.append(&mut r.kids);
            }
            // All leaves are equally deep.
            _ => unreachable!(),
        }
    }
    fn put(&mut self, f: &mut File, c: &mut Change, key: &[u8], val: &[u8]) -> Result<Option<Vec<u8>>> {
        match self {
            Node::Leaf(l) => {
                c.fresh += key.len() + val.len() + 8;
                Ok(match l.find(key) {
                    Ok(i) => {
                        let old = l.get(i).1.to_vec();
                        l.cut(i);
                        l.add(i, key, val);
                        Some(old)
                    }
                    Err(i) => {
                        l.add(i, key, val);
                        None
                    }
                })
            }
            Node::Fork(k) => {
                let i = k.find(key);
                let kid = k.kids[i].own(f, c)?;
                let old = kid.put(f, c, key, val)?;
                if let Some((by, right)) = kid.split(key) {
                    k.keys.insert(i + 1, by);
                    k.kids.insert(i + 1, Link::Mem(Box::new(right)));
                }
                Ok(old)
            }
        }
    }
    /// The key has to be there.
    fn cut(&mut self, f: &mut File, c: &mut Change, key: &[u8]) -> Result<()> {
        match self {
            Node::Leaf(l) => l.cut(l.find(key).map_err(|_| Fail::Damaged)?),
            Node::Fork(k) => {
                let i = k.find(key);
                let kid = k.kids[i].own(f, c)?;
                kid.cut(f, c, key)?;
                let size = kid.size();
                if kid.len() == 0 {
                    k.keys.remove(i);
                    k.kids.remove(i);
                    if let Some(k) = k.keys.first_mut() {
                        *k = Box::default();
                    }
                } else if size < SMALL {
                    let near = [i.checked_sub(1), Some(i + 1)].into_iter().flatten().find(|j| k.kids.get(*j).is_some_and(|n| n.size() + size < FULL * 3 / 4));
                    if let Some(j) = near {
                        let at = i.max(j);
                        k.kids[at - 1].own(f, c)?;
                        k.kids[at].own(f, c)?;
                        if let (by, Link::Mem(right)) = (k.keys.remove(at), k.kids.remove(at)) {
                            k.kids[at - 1].own(f, c)?.join(by, *right);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
impl Link {
    fn size(&self) -> usize {
        match self {
            Link::Disk(p) => p.len as usize,
            Link::Mem(n) => n.size(),
        }
    }
    /// The node, to be changed.
    fn own(&mut self, f: &mut File, c: &mut Change) -> Result<&mut Node> {
        if let Link::Disk(p) = *self {
            let n = f.node(p)?;
            f.free(c, p);
            c.fresh += p.len as usize;
            *self = Link::Mem(Box::new(Rc::try_unwrap(n).unwrap_or_else(|n| (*n).clone())));
        }
        match self {
            Link::Mem(n) => Ok(n),
            Link::Disk(_) => unreachable!(),
        }
    }
    fn save(&mut self, f: &mut File, c: &mut Change) -> Result<()> {
        if let Link::Mem(n) = self {
            if let Node::Fork(k) = &mut **n {
                k.kids.iter_mut().try_for_each(|k| k.save(f, c))?;
            }
            let p = f.write(c, &n.bytes())?;
            if let Link::Mem(n) = std::mem::replace(self, Link::Disk(p)) {
                f.keep(p, Rc::new(*n));
            }
        }
        Ok(())
    }
    fn with<R>(&self, f: &mut File, go: impl FnOnce(&Node, &mut File) -> Result<R>) -> Result<R> {
        match self {
            Link::Mem(n) => go(n, f),
            Link::Disk(p) => {
                let n = f.node(*p)?;
                go(&n, f)
            }
        }
    }
    fn scan(&self, f: &mut File, lo: &[u8], hi: &[u8], back: bool, see: &mut dyn FnMut(&[u8], &[u8]) -> bool) -> Result<bool> {
        self.with(f, |n, f| {
            let (from, to) = match n {
                Node::Leaf(l) => [lo, hi].map(|k| l.find(k).unwrap_or_else(|i| i)).into(),
                Node::Fork(k) => (k.find(lo), k.keys.partition_point(|k| **k < *hi)),
            };
            for i in from..to {
                let i = if back { to - 1 - (i - from) } else { i };
                if !match n {
                    Node::Leaf(l) => {
                        let (k, v) = l.get(i);
                        see(k, v)
                    }
                    Node::Fork(k) => k.kids[i].scan(f, lo, hi, back, see)?,
                } {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }
    fn walk(&self, f: &mut File, piece: &mut dyn FnMut(Piece), see: &mut dyn FnMut(&[u8], &[u8])) -> Result<()> {
        if let Link::Disk(p) = self {
            piece(*p);
        }
        self.with(f, |n, f| match n {
            Node::Leaf(l) => {
                (0..l.at.len()).map(|i| l.get(i)).for_each(|(k, v)| see(k, v));
                Ok(())
            }
            Node::Fork(k) => k.kids.iter().try_for_each(|k| k.walk(f, piece, see)),
        })
    }
}

#[derive(Clone, Default)]
pub struct Tree {
    pub root: Option<Link>,
    pub count: u64,
}
impl Tree {
    pub fn get(&self, f: &mut File, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut r = None;
        let above = [key, &[super::key::ABOVE]].concat();
        self.scan(f, key, &above, false, &mut |_, v| {
            r = Some(v.to_vec());
            false
        })?;
        Ok(r)
    }
    /// Nothing of it is only in memory.
    pub fn is_saved(&self) -> bool {
        !matches!(self.root, Some(Link::Mem(_)))
    }
    /// Returns what was there before.
    pub fn put(&mut self, f: &mut File, c: &mut Change, key: &[u8], val: &[u8]) -> Result<Option<Vec<u8>>> {
        let root = self.root.get_or_insert_with(|| Link::Mem(Box::new(Node::Leaf(Leaf::default()))));
        let n = root.own(f, c)?;
        let old = n.put(f, c, key, val)?;
        if let Some((by, right)) = n.split(key) {
            let left = std::mem::replace(root, Link::Mem(Box::new(Node::Fork(Fork::default()))));
            *root = Link::Mem(Box::new(Node::Fork(Fork { keys: vec![Box::default(), by], kids: vec![left, Link::Mem(Box::new(right))] })));
        }
        self.count += old.is_none() as u64;
        Ok(old)
    }
    pub fn cut(&mut self, f: &mut File, c: &mut Change, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let old = self.get(f, key)?;
        if let (Some(_), Some(root)) = (&old, &mut self.root) {
            let n = root.own(f, c)?;
            n.cut(f, c, key)?;
            self.count = self.count.saturating_sub(1);
            if n.len() == 0 {
                self.root = None;
            } else {
                while let Link::Mem(n) = self.root.as_mut().unwrap() {
                    let Node::Fork(k) = &mut **n else { break };
                    if k.kids.len() > 1 {
                        break;
                    }
                    self.root = k.kids.pop();
                }
            }
        }
        Ok(old)
    }
    /// Shows all from `lo` on and below `hi`, until `see` has had enough.
    pub fn scan(&self, f: &mut File, lo: &[u8], hi: &[u8], back: bool, see: &mut dyn FnMut(&[u8], &[u8]) -> bool) -> Result<()> {
        if let (Some(r), true) = (&self.root, lo < hi) {
            r.scan(f, lo, hi, back, see)?;
        }
        Ok(())
    }
    /// The pieces of all nodes, and everything in them.
    pub fn walk(&self, f: &mut File, piece: &mut dyn FnMut(Piece), see: &mut dyn FnMut(&[u8], &[u8])) -> Result<()> {
        self.root.iter().try_for_each(|r| r.walk(f, piece, see))
    }
    /// Writes what is only in memory.
    pub fn save(&mut self, f: &mut File, c: &mut Change) -> Result<Piece> {
        match &mut self.root {
            None => Ok(Piece::default()),
            Some(r) => {
                r.save(f, c)?;
                match r {
                    Link::Disk(p) => Ok(*p),
                    Link::Mem(_) => unreachable!(),
                }
            }
        }
    }
}
