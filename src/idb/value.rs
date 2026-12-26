//! Values as they are stored: a copy of what a script has given, as the standard wants it for storage.
//!
//! This is not what goes to frames and workers (`page/worker.rs`): that is the engine's own format, which
//! changes with the engine and has compiled expressions in it. What is on disk has to outlast that. So:
//! **the meaning of a token never changes**, new ones get new numbers, and `VERSION`, the first
//! byte, goes up when old readers could not cope. `old_values_stay_readable` has some to check with.
//!
//! The process of the tab writes and reads them (`page/idb.rs`). The engine here finds out what the keys
//! of its indexes are, and has to expect anything: a tab could have been taken over.
use super::key;

pub const VERSION: u8 = 1;
/// Ends a list, an object or `OTHER`.
pub const END: u8 = 0;
pub const UNDEFINED: u8 = 1;
pub const NULL: u8 = 2;
pub const FALSE: u8 = 3;
pub const TRUE: u8 = 4;
/// A whole number, as `zig`.
pub const INT: u8 = 5;
/// Eight bytes, the lowest first.
pub const NUM: u8 = 6;
/// A length and as many bytes of UTF-8.
pub const TEXT: u8 = 7;
/// For texts that are no Unicode: a length and as many units of UTF-16, the lower byte first.
pub const WIDE: u8 = 8;
/// A length, as many values, and then what else it has: names and values.
pub const LIST: u8 = 9;
/// In a list: nothing.
pub const HOLE: u8 = 10;
/// A list with many holes: a length, then names and values.
pub const SPARSE: u8 = 11;
/// Names and values.
pub const OBJECT: u8 = 12;
/// The object with this number: they are counted from 0 in the order in which they begin.
pub const AGAIN: u8 = 13;
/// Milliseconds as in `NUM`.
pub const DATE: u8 = 14;
/// An `ArrayBuffer`: a length and the bytes.
pub const BYTES: u8 = 15;
/// One that is stored for itself: its number among those of the value, and its length.
pub const FAR: u8 = 16;
/// A kind (see `page/idb.rs`), where it begins, how many elements, and then the buffer as a value.
pub const VIEW: u8 = 17;
/// Something else: a name as `TEXT`, and values. What they mean is up to `js/idb.js`.
pub const OTHER: u8 = 18;

/// The number in the place of a key that has yet to be made. Those of scripts look different.
pub const OPEN: u64 = 0x7ff8_0000_6b65_793f;

pub fn size(o: &mut Vec<u8>, mut n: u64) {
    while n > 127 {
        o.push(n as u8 | 128);
        n >>= 7;
    }
    o.push(n as u8);
}
pub fn read_size(i: &mut &[u8]) -> Option<u64> {
    let mut n = 0;
    for k in 0..10 {
        let (b, rest) = i.split_first()?;
        *i = rest;
        n |= (*b as u64 & 127) << (7 * k);
        if *b < 128 {
            return Some(n);
        }
    }
    None
}
pub fn zig(v: i32) -> u64 {
    (v as i64 * 2 ^ v as i64 >> 63) as u64
}
pub fn zag(n: u64) -> i32 {
    ((n >> 1) as i64 ^ -((n & 1) as i64)) as i32
}

#[derive(Clone, Copy, Debug)]
pub enum Tok<'a> {
    End,
    Undefined,
    Null,
    Bool(bool),
    Int(i32),
    Num(f64),
    Text(&'a str),
    Wide(&'a [u8]),
    List(usize),
    Hole,
    Sparse(usize),
    Object,
    Again(usize),
    Date(f64),
    Bytes(&'a [u8]),
    Far(usize, usize),
    View(u8, usize, usize),
    Other,
}
fn take<'a>(i: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (a, b) = i.split_at_checked(n)?;
    *i = b;
    Some(a)
}
pub fn next<'a>(i: &mut &'a [u8]) -> Option<Tok<'a>> {
    let n = |i: &mut &'a [u8]| read_size(i).and_then(|n| usize::try_from(n).ok());
    let f = |i: &mut &'a [u8]| take(i, 8).map(|b| f64::from_le_bytes(b.try_into().unwrap()));
    Some(match take(i, 1)?[0] {
        END => Tok::End,
        UNDEFINED => Tok::Undefined,
        NULL => Tok::Null,
        FALSE => Tok::Bool(false),
        TRUE => Tok::Bool(true),
        INT => Tok::Int(zag(read_size(i)?)),
        NUM => Tok::Num(f(i)?),
        TEXT => {
            let n = n(i)?;
            Tok::Text(std::str::from_utf8(take(i, n)?).ok()?)
        }
        WIDE => {
            let n = n(i)?.checked_mul(2)?;
            Tok::Wide(take(i, n)?)
        }
        LIST => Tok::List(n(i)?),
        HOLE => Tok::Hole,
        SPARSE => Tok::Sparse(n(i)?),
        OBJECT => Tok::Object,
        AGAIN => Tok::Again(n(i)?),
        DATE => Tok::Date(f(i)?),
        BYTES => {
            let n = n(i)?;
            Tok::Bytes(take(i, n)?)
        }
        FAR => Tok::Far(n(i)?, n(i)?),
        VIEW => Tok::View(take(i, 1)?[0], n(i)?, n(i)?),
        OTHER => Tok::Other,
        _ => return None,
    })
}
/// Goes past a value.
fn skip(i: &mut &[u8]) -> Option<()> {
    let mut deep = 0usize;
    loop {
        match next(i)? {
            Tok::List(_) | Tok::Sparse(_) | Tok::Object | Tok::Other => deep += 1,
            Tok::End => deep = deep.checked_sub(1)?,
            // Its buffer belongs to it.
            Tok::View(..) => continue,
            _ => {}
        }
        if deep == 0 {
            return Some(());
        }
    }
}
/// The object with a number.
fn again(all: &[u8], mut n: usize) -> Option<&[u8]> {
    let mut i = all;
    loop {
        let at = i;
        if matches!(next(&mut i)?, Tok::List(_) | Tok::Sparse(_) | Tok::Object | Tok::Date(_) | Tok::Bytes(_) | Tok::Far(..) | Tok::View(..) | Tok::Other) {
            if n == 0 {
                return Some(at);
            }
            n -= 1;
        }
    }
}
pub fn units(b: &[u8]) -> impl Iterator<Item = u16> + '_ {
    b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))
}

/// What a key path leads to: bytes that begin with a value, or something that is not in there.
enum Place<'a> {
    At(&'a [u8]),
    Number(f64),
}
/// The value of a property. `all`: where the numbers of objects begin.
fn property<'a>(all: &'a [u8], at: &'a [u8], name: &str) -> Option<Place<'a>> {
    let mut i = at;
    let mut first = next(&mut i)?;
    if let Tok::Again(n) = first {
        i = again(all, n)?;
        first = next(&mut i)?;
    }
    let named = |mut i: &'a [u8]| loop {
        let hit = match next(&mut i)? {
            Tok::Text(t) => t == name,
            Tok::Wide(_) => false,
            _ => return None,
        };
        if hit {
            return Some(Place::At(i));
        }
        skip(&mut i)?;
    };
    match first {
        Tok::Text(t) if name == "length" => Some(Place::Number(t.encode_utf16().count() as f64)),
        Tok::Wide(b) if name == "length" => Some(Place::Number(b.len() as f64 / 2.)),
        Tok::List(n) | Tok::Sparse(n) if name == "length" => Some(Place::Number(n as f64)),
        Tok::Object | Tok::Sparse(_) => named(i),
        Tok::List(n) => {
            let no = name.parse::<usize>().ok().filter(|k| *k < n && (*k == 0 || !name.starts_with('0')) && !name.starts_with('+'));
            for _ in 0..no.unwrap_or(n) {
                skip(&mut i)?;
            }
            if no.is_some() { Some(Place::At(i)).filter(|_| i.first() != Some(&HOLE)) } else { named(i) }
        }
        // `["blob", type, buffer]` and `["file", type, buffer, name, time]`.
        Tok::Other => {
            let Tok::Text(kind @ ("blob" | "file")) = next(&mut i)? else { return None };
            let no = match (kind, name) {
                (_, "type") => 0,
                (_, "size") => 1,
                ("file", "name") => 2,
                ("file", "lastModified") => 3,
                _ => return None,
            };
            for _ in 0..no {
                skip(&mut i)?;
            }
            if no != 1 {
                return Some(Place::At(i));
            }
            let mut b = i;
            if let Tok::Again(n) = next(&mut i)? {
                b = again(all, n)?;
            }
            match next(&mut b)? {
                Tok::Bytes(b) => Some(Place::Number(b.len() as f64)),
                Tok::Far(_, n) => Some(Place::Number(n as f64)),
                _ => None,
            }
        }
        _ => None,
    }
}
fn walk<'a>(v: &'a [u8], path: &str) -> Option<Place<'a>> {
    let all = v.strip_prefix(&[VERSION])?;
    let mut at = Place::At(all);
    if !path.is_empty() {
        for name in path.split('.') {
            let Place::At(b) = at else { return None };
            at = property(all, b, name)?;
        }
    }
    Some(at)
}

/// Longer ones are no keys.
const LONGEST: usize = 8 << 20;
/// So many bytes may be looked through for objects that are used again, or a small value could keep us busy for hours.
const EFFORT: usize = 64 << 20;

struct Reader<'a> {
    all: &'a [u8],
    left: usize,
}
impl<'a> Reader<'a> {
    fn again(&mut self, n: usize) -> Option<&'a [u8]> {
        let at = again(self.all, n)?;
        self.left = self.left.checked_sub(self.all.len() - at.len() + 1)?;
        Some(at)
    }
    /// A key out of a value. False if it is none.
    fn key(&mut self, i: &mut &'a [u8], o: &mut Vec<u8>, deep: usize) -> Option<bool> {
        if deep > key::DEEP || o.len() > LONGEST {
            return Some(false);
        }
        match next(i)? {
            Tok::Int(v) => key::number(o, key::NUMBER, v as f64),
            Tok::Num(v) if !v.is_nan() => key::number(o, key::NUMBER, v),
            Tok::Date(v) if !v.is_nan() => key::number(o, key::DATE, v),
            Tok::Text(t) => key::text(o, t.encode_utf16()),
            Tok::Wide(b) => key::text(o, units(b)),
            Tok::Bytes(b) => key::bytes(o, b),
            Tok::View(kind, from, n) => {
                let mut b = *i;
                if let Tok::Again(n) = next(&mut { b })? {
                    b = self.again(n)?;
                }
                skip(i)?;
                let n = n.checked_mul(ELEMENT.get(kind as usize).copied()?)?;
                match next(&mut b)? {
                    Tok::Bytes(b) => key::bytes(o, b.get(from..from.checked_add(n)?)?),
                    _ => return Some(false),
                }
            }
            Tok::Again(n) => {
                let mut at = self.again(n)?;
                return self.key(&mut at, o, deep + 1);
            }
            Tok::List(n) => {
                o.push(key::LIST);
                for _ in 0..n {
                    if !self.key(i, o, deep + 1)? {
                        return Some(false);
                    }
                }
                o.push(0);
                while !matches!(next(i)?, Tok::End) {
                    skip(i)?;
                }
            }
            _ => return Some(false),
        }
        Some(true)
    }
}
/// Bytes of the elements of views, by their kind: those of the engine, and `DataView`.
pub const ELEMENT: [usize; 13] = [1, 1, 1, 2, 2, 4, 4, 8, 8, 2, 4, 8, 1];

/// Where the key of an object is.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Path {
    #[default]
    None,
    One(String),
    Many(Vec<String>),
}
#[derive(Debug, PartialEq)]
pub enum Found {
    Key(Vec<u8>),
    /// There is nothing in that place.
    Nothing,
    /// There is something, but it cannot be a key.
    Bad,
    /// The place is kept for a key that has yet to be made, which is a number.
    Open,
}
fn find_one(v: &[u8], path: &str, o: &mut Vec<u8>) -> Found {
    match walk(v, path) {
        None => Found::Nothing,
        Some(Place::Number(n)) => {
            key::number(o, key::NUMBER, n);
            Found::Key(vec![])
        }
        Some(Place::At(b)) if b.first() == Some(&UNDEFINED) => Found::Nothing,
        Some(Place::At(b)) if b.starts_with(&[NUM]) && b.get(1..9) == Some(&OPEN.to_le_bytes()) => Found::Open,
        Some(Place::At(mut b)) => match (Reader { all: &v[1..], left: EFFORT }).key(&mut b, o, 0) {
            Some(true) => Found::Key(vec![]),
            _ => Found::Bad,
        },
    }
}
/// The key of a value.
pub fn find(v: &[u8], path: &Path) -> Found {
    let mut o = vec![];
    let r = match path {
        Path::None => Found::Nothing,
        Path::One(p) => find_one(v, p, &mut o),
        Path::Many(l) => {
            o.push(key::LIST);
            let bad = l.iter().map(|p| find_one(v, p, &mut o)).find(|f| !matches!(f, Found::Key(_)));
            o.push(0);
            bad.unwrap_or(Found::Key(vec![]))
        }
    };
    if let Found::Key(_) = r { Found::Key(o) } else { r }
}
/// The keys of a value in an index. `many`: the elements of a list count one by one.
pub fn keys(v: &[u8], path: &Path, many: bool) -> Vec<Vec<u8>> {
    if let (true, Path::One(p)) = (many, path) {
        let list = || -> Option<Vec<Vec<u8>>> {
            let Place::At(mut i) = walk(v, p)? else { return None };
            let mut r = Reader { all: &v[1..], left: EFFORT };
            let mut first = next(&mut i)?;
            if let Tok::Again(n) = first {
                i = r.again(n)?;
                first = next(&mut i)?;
            }
            let Tok::List(n) = first else { return None };
            let mut l = vec![];
            for _ in 0..n {
                let (mut at, mut o) = (i, vec![]);
                skip(&mut i)?;
                if r.key(&mut at, &mut o, 1) == Some(true) {
                    l.push(o);
                }
            }
            l.sort();
            l.dedup();
            Some(l)
        };
        if let Some(l) = list() {
            return l;
        }
    }
    if let Found::Key(k) = find(v, path) { vec![k] } else { vec![] }
}
/// Puts a new key into the place that was kept for it.
pub fn fill(v: &mut [u8], path: &Path, n: f64) -> bool {
    let Path::One(p) = path else { return false };
    let Some(Place::At(b)) = walk(v, p) else { return false };
    let at = v.len() - b.len();
    if !b.starts_with(&[NUM]) || b.len() < 9 {
        return false;
    }
    v[at + 1..at + 9].copy_from_slice(&n.to_le_bytes());
    true
}

#[cfg(test)]
pub mod tests {
    use super::super::key::tests::{num, txt};
    use super::*;

    pub fn word(t: &str) -> Vec<u8> {
        let mut o = vec![TEXT];
        size(&mut o, t.len() as u64);
        [o, t.as_bytes().to_vec()].concat()
    }
    pub fn int(v: i32) -> Vec<u8> {
        let mut o = vec![INT];
        size(&mut o, zig(v));
        o
    }
    pub fn obj(l: &[(&str, Vec<u8>)]) -> Vec<u8> {
        [vec![OBJECT], l.iter().flat_map(|(k, v)| [word(k), v.clone()].concat()).collect(), vec![END]].concat()
    }
    pub fn list(l: &[Vec<u8>]) -> Vec<u8> {
        [vec![LIST, l.len() as u8], l.concat(), vec![END]].concat()
    }
    pub fn whole(v: Vec<u8>) -> Vec<u8> {
        [vec![VERSION], v].concat()
    }
    fn one(v: &[u8], p: &str) -> Found {
        find(v, &Path::One(p.into()))
    }

    #[test]
    fn numbers() {
        for v in [0, 1, -1, 63, 64, i32::MIN, i32::MAX] {
            let b = int(v);
            assert!(matches!(next(&mut &b[..]), Some(Tok::Int(w)) if w == v));
        }
    }
    #[test]
    fn paths() {
        let date = |v: f64| [vec![DATE], v.to_le_bytes().to_vec()].concat();
        let v = whole(obj(&[
            ("skip", obj(&[("id", int(9)), ("l", list(&[int(1), list(&[])]))])),
            ("a", obj(&[("b", word("x")), ("d", date(5.))])),
            ("l", list(&[int(3), vec![HOLE], word("z"), vec![NULL], int(3)])),
            ("u", vec![UNDEFINED]),
            ("same", vec![AGAIN, 4]),
            ("n", [vec![NUM], f64::NAN.to_le_bytes().to_vec()].concat()),
            ("f", [vec![OTHER], word("file"), word("text/plain"), vec![BYTES, 2, 0, 1], word("n.txt"), int(77), vec![END]].concat()),
            ("v", [vec![VIEW, 4, 2, 1], vec![BYTES, 4, 9, 8, 7, 6]].concat()),
            ("me", vec![AGAIN, 0]),
        ]));
        assert_eq!(one(&v, "a.b"), Found::Key(txt("x")));
        assert_eq!(one(&v, "same.b"), Found::Key(txt("x")));
        assert_eq!(one(&v, "me.me.a.b.length"), Found::Key(num(1.)));
        assert_eq!(one(&v, "l.length"), Found::Key(num(5.)));
        assert_eq!(one(&v, "l.2"), Found::Key(txt("z")));
        for p in ["l.1", "l.9", "l.02", "u", "id", "a.b.c", "x.y", "a.b.length.x"] {
            assert_eq!(one(&v, p), Found::Nothing, "{p}");
        }
        for p in ["", "a", "l", "n", "me"] {
            assert_eq!(one(&v, p), Found::Bad, "{p}");
        }
        assert_eq!([one(&v, "f.size"), one(&v, "f.name"), one(&v, "f.type"), one(&v, "f.lastModified")], [num(2.), txt("n.txt"), txt("text/plain"), num(77.)].map(Found::Key));
        let mut b = vec![];
        key::bytes(&mut b, &[7, 6]);
        assert_eq!(one(&v, "v"), Found::Key(b));
        let mut d = vec![];
        key::number(&mut d, key::DATE, 5.);
        assert_eq!(find(&v, &Path::Many(vec!["a.b".into(), "a.d".into()])), Found::Key([vec![key::LIST], txt("x"), d, vec![0]].concat()));
        assert_eq!(find(&v, &Path::Many(vec!["a.b".into(), "zz".into()])), Found::Nothing);
        // Elements count one by one, without what is no key, and once.
        assert_eq!(keys(&v, &Path::One("l".into()), true), [num(3.), txt("z")]);
        assert_eq!(keys(&v, &Path::One("a.b".into()), true), [txt("x")]);
        assert!(keys(&v, &Path::One("l".into()), false).is_empty());
        assert_eq!(one(&whole(int(4)), ""), Found::Key(num(4.)));
        // Whatever is cut or wrong, nothing falls over.
        for n in 0..v.len() {
            for p in ["me.a.b", "v", "l.4", "f.lastModified", "same"] {
                let _ = (one(&v[..n], p), keys(&v[..n], &Path::One(p.into()), true));
                for x in [1, 2, 13, 0x80, 0xff] {
                    let mut c = v.clone();
                    c[n] ^= x;
                    let _ = (one(&c, p), keys(&c, &Path::One(p.into()), true), fill(&mut c, &Path::One(p.into()), 1.));
                }
            }
        }
    }
    #[test]
    fn lists_in_themselves_are_no_keys() {
        let v = whole([vec![LIST, 1], vec![AGAIN, 0], vec![END]].concat());
        assert_eq!(one(&v, ""), Found::Bad);
        assert!(keys(&v, &Path::One(String::new()), true).is_empty());
    }
    #[test]
    fn new_keys_get_their_place() {
        let mut v = whole(obj(&[("a", obj(&[("id", [vec![NUM], OPEN.to_le_bytes().to_vec()].concat())])), ("b", int(1))]));
        let p = Path::One("a.id".into());
        assert_eq!(find(&v, &p), Found::Open);
        assert!(fill(&mut v, &p, 7.));
        assert_eq!(find(&v, &p), Found::Key(num(7.)));
        assert!(!fill(&mut v, &Path::One("b".into()), 7.));
    }
}
