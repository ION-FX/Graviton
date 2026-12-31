//! Keys of IndexedDB as bytes that have the order of the keys: numbers, then dates, texts, binaries and
//! lists. None is the beginning of another one, so that keys can be put one behind the other, and
//! `key + ABOVE` comes after everything that begins with `key`.
pub const NUMBER: u8 = 0x10;
pub const DATE: u8 = 0x20;
pub const TEXT: u8 = 0x30;
pub const BYTES: u8 = 0x40;
pub const LIST: u8 = 0x50;
/// Larger than what any key begins with.
pub const ABOVE: u8 = 0xff;
/// Lists in lists.
pub const DEEP: usize = 1000;

pub fn number(o: &mut Vec<u8>, tag: u8, v: f64) {
    let b = (v + 0.).to_bits();
    o.push(tag);
    o.extend((if b >> 63 == 1 { !b } else { b | 1 << 63 }).to_be_bytes());
}
/// Texts have the order of their UTF-16 units. Those of ASCII take one byte.
pub fn text(o: &mut Vec<u8>, units: impl Iterator<Item = u16>) {
    o.push(TEXT);
    for u in units {
        match u {
            0..=0x7e => o.push(u as u8 + 1),
            0x7f..=0x407e => o.extend((u - 0x7f | 0x8000).to_be_bytes()),
            _ => o.extend([0xc0, (u >> 8) as u8, u as u8]),
        }
    }
    o.push(0);
}
pub fn bytes(o: &mut Vec<u8>, b: &[u8]) {
    o.push(BYTES);
    for c in b {
        o.push(*c);
        if *c == 0 {
            o.push(0xff);
        }
    }
    o.extend([0, 0]);
}

/// What a key consists of. A list goes on until its `End`.
#[derive(Debug, PartialEq)]
pub enum Tok {
    Number(f64),
    Date(f64),
    Text(Vec<u16>),
    Bytes(Vec<u8>),
    List,
    End,
}
fn take(i: &mut &[u8]) -> Option<u8> {
    let (a, b) = i.split_first()?;
    *i = b;
    Some(*a)
}
pub fn next(i: &mut &[u8]) -> Option<Tok> {
    let tag = take(i)?;
    Some(match tag {
        NUMBER | DATE => {
            let (a, b) = i.split_at_checked(8)?;
            *i = b;
            let n = u64::from_be_bytes(a.try_into().ok()?);
            let v = f64::from_bits(if n >> 63 == 1 { n & !(1 << 63) } else { !n });
            if v.is_nan() {
                return None;
            }
            if tag == NUMBER { Tok::Number(v) } else { Tok::Date(v) }
        }
        TEXT => {
            let mut t = vec![];
            loop {
                t.push(match take(i)? {
                    0 => return Some(Tok::Text(t)),
                    b @ ..0x80 => b as u16 - 1,
                    b @ ..0xc0 => ((b as u16 & 0x3f) << 8 | take(i)? as u16) + 0x7f,
                    0xc0 => (take(i)? as u16) << 8 | take(i)? as u16,
                    _ => return None,
                });
            }
        }
        BYTES => {
            let mut t = vec![];
            loop {
                match take(i)? {
                    0 => match take(i)? {
                        0 => return Some(Tok::Bytes(t)),
                        0xff => t.push(0),
                        _ => return None,
                    },
                    b => t.push(b),
                }
            }
        }
        LIST => Tok::List,
        0 => Tok::End,
        _ => return None,
    })
}
/// The first key of these bytes, and what comes after it.
pub fn split(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let (mut i, mut deep) = (b, 0);
    loop {
        match next(&mut i)? {
            Tok::List => deep += 1,
            Tok::End => deep = usize::checked_sub(deep, 1)?,
            _ => {}
        }
        if deep == 0 {
            return Some(b.split_at(b.len() - i.len()));
        }
        if deep > DEEP {
            return None;
        }
    }
}
/// Whether this is one key and nothing else. A tab can send anything.
pub fn good(b: &[u8]) -> bool {
    split(b).is_some_and(|(_, rest)| rest.is_empty())
}
/// What the browser itself calls a database that a page must not know of. No page can say that.
pub fn hidden(name: &str) -> Vec<u8> {
    let mut o = vec![];
    bytes(&mut o, name.as_bytes());
    o
}
pub fn is_hidden(b: &[u8]) -> bool {
    b.first() == Some(&BYTES) && good(b)
}
/// The name of a database, store or index is a text and nothing else.
pub fn name(b: &[u8]) -> bool {
    b.first() == Some(&TEXT) && good(b)
}
pub fn as_number(b: &[u8]) -> Option<f64> {
    if let Tok::Number(v) = next(&mut &b[..])? { Some(v) } else { None }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn num(v: f64) -> Vec<u8> {
        let mut o = vec![];
        number(&mut o, NUMBER, v);
        o
    }
    pub fn txt(s: &str) -> Vec<u8> {
        let mut o = vec![];
        text(&mut o, s.encode_utf16());
        o
    }
    fn bin(b: &[u8]) -> Vec<u8> {
        let mut o = vec![];
        bytes(&mut o, b);
        o
    }
    fn list(l: &[Vec<u8>]) -> Vec<u8> {
        [vec![LIST], l.concat(), vec![0]].concat()
    }

    #[test]
    fn bytes_have_the_order_of_keys() {
        let date = |v| {
            let mut o = vec![];
            number(&mut o, DATE, v);
            o
        };
        let l = [
            num(f64::NEG_INFINITY), num(-1e300), num(-2.5), num(-1.), num(-1e-300), num(0.), num(1e-300), num(1.), num(2.), num(10.), num(f64::INFINITY),
            date(-5.), date(0.), date(1e12),
            txt(""), txt("\0"), txt("\0a"), txt("A"), txt("a"), txt("a\0"), txt("aa"), txt("b"), txt("~"), txt("\u{7f}"), txt("ä"), txt("äa"), txt("\u{407e}"), txt("\u{407f}"), txt("😀"), txt("\u{ffff}"),
            bin(&[]), bin(&[0]), bin(&[0, 0]), bin(&[0, 1]), bin(&[1]), bin(&[1, 0]), bin(&[255]), bin(&[255, 255]),
            list(&[]), list(&[num(1.)]), list(&[num(1.), num(1.)]), list(&[num(2.)]), list(&[txt("a")]), list(&[txt("a"), num(0.)]), list(&[txt("aa")]), list(&[list(&[])]), list(&[list(&[]), num(1.)]),
        ];
        for (i, a) in l.iter().enumerate() {
            assert!(good(a), "{i}");
            for b in &l[i + 1..] {
                assert!(a < b && !b.starts_with(a), "{a:x?} {b:x?}");
                assert!([&a[..], &[ABOVE]].concat() < *b);
                assert_eq!(split(&[&a[..], b].concat()), Some((&a[..], &b[..])));
            }
        }
        assert_eq!(num(-0.), num(0.));
    }
    #[test]
    fn there_and_back() {
        for u in 0..=0xffffu16 {
            let mut o = vec![];
            text(&mut o, [u, 65].into_iter());
            assert_eq!(next(&mut &o[..]), Some(Tok::Text(vec![u, 65])));
        }
        for v in [0., -1.5, 3e9, f64::MIN, f64::MAX, f64::INFINITY] {
            assert_eq!(as_number(&num(v)), Some(v));
        }
        assert_eq!(next(&mut &bin(&[0, 5, 0, 255])[..]), Some(Tok::Bytes(vec![0, 5, 0, 255])));
    }
    #[test]
    fn nonsense_is_no_key() {
        let k = list(&[txt("aä"), num(3.), bin(&[0, 1]), list(&[])]);
        for n in 0..k.len() {
            assert!(!good(&k[..n]));
            let mut c = k.clone();
            c[n] ^= 0xff;
            let _ = good(&c);
        }
        assert!(!good(&[k.clone(), vec![0]].concat()) && !good(&[0]) && !good(&[LIST; 5000]) && !name(&num(1.)) && name(&txt("a")));
    }
}
