//! Header compression for HTTP/2 (RFC 7541).
use std::collections::VecDeque;
use std::sync::OnceLock;

type Field = (String, String);

/// Entries that every connection starts with.
const STATIC: [(&str, &str); 61] = [
    (":authority", ""), (":method", "GET"), (":method", "POST"), (":path", "/"), (":path", "/index.html"), (":scheme", "http"), (":scheme", "https"),
    (":status", "200"), (":status", "204"), (":status", "206"), (":status", "304"), (":status", "400"), (":status", "404"), (":status", "500"),
    ("accept-charset", ""), ("accept-encoding", "gzip, deflate"), ("accept-language", ""), ("accept-ranges", ""), ("accept", ""),
    ("access-control-allow-origin", ""), ("age", ""), ("allow", ""), ("authorization", ""), ("cache-control", ""), ("content-disposition", ""),
    ("content-encoding", ""), ("content-language", ""), ("content-length", ""), ("content-location", ""), ("content-range", ""), ("content-type", ""),
    ("cookie", ""), ("date", ""), ("etag", ""), ("expect", ""), ("expires", ""), ("from", ""), ("host", ""), ("if-match", ""), ("if-modified-since", ""),
    ("if-none-match", ""), ("if-range", ""), ("if-unmodified-since", ""), ("last-modified", ""), ("link", ""), ("location", ""), ("max-forwards", ""),
    ("proxy-authenticate", ""), ("proxy-authorization", ""), ("range", ""), ("referer", ""), ("refresh", ""), ("retry-after", ""), ("server", ""),
    ("set-cookie", ""), ("strict-transport-security", ""), ("transfer-encoding", ""), ("user-agent", ""), ("vary", ""), ("via", ""), ("www-authenticate", ""),
];
/// Length of the Huffman code of each byte. The codes are canonical, so they follow from it.
const BITS: [u8; 257] = [
    13, 23, 28, 28, 28, 28, 28, 28, 28, 24, 30, 28, 28, 30, 28, 28, 28, 28, 28, 28, 28, 28, 30, 28, 28, 28, 28, 28, 28, 28, 28, 28, 6, 10, 10, 12, 13,
    6, 8, 11, 10, 10, 8, 11, 8, 6, 6, 6, 5, 5, 5, 6, 6, 6, 6, 6, 6, 6, 7, 8, 15, 6, 12, 10, 13, 6, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7,
    7, 7, 7, 7, 7, 8, 7, 8, 13, 19, 13, 14, 6, 15, 5, 6, 5, 6, 5, 6, 6, 6, 5, 7, 7, 6, 6, 6, 5, 6, 7, 6, 5, 5, 6, 7, 7, 7, 7, 7, 15, 11, 14, 13, 28,
    20, 22, 20, 20, 22, 22, 22, 23, 22, 23, 23, 23, 23, 23, 24, 23, 24, 24, 22, 23, 24, 23, 23, 23, 23, 21, 22, 23, 22, 23, 23, 24, 22, 21, 20, 22,
    22, 23, 23, 21, 23, 22, 22, 24, 21, 22, 23, 23, 21, 21, 22, 21, 23, 22, 23, 23, 20, 22, 22, 22, 23, 22, 22, 23, 26, 26, 20, 19, 22, 23, 22, 25,
    26, 26, 26, 27, 27, 26, 24, 25, 19, 21, 26, 27, 27, 26, 27, 24, 21, 21, 26, 26, 28, 27, 27, 27, 20, 24, 20, 21, 22, 21, 21, 23, 22, 22, 25, 25,
    24, 24, 26, 23, 26, 27, 26, 26, 27, 27, 27, 27, 27, 28, 27, 27, 27, 27, 27, 26, 30,
];
/// Size of the dynamic table, which both sides keep in step.
const TABLE: usize = 4096;
/// More than this in one block is not a sane set of headers.
const LIMIT: usize = 512 << 10;

struct Huffman {
    /// By code length: the first code, and which symbols have codes of that length.
    first: [u32; 31],
    range: [(usize, usize); 31],
    syms: Vec<u16>,
}

fn huffman() -> &'static Huffman {
    static H: OnceLock<Huffman> = OnceLock::new();
    H.get_or_init(|| {
        let mut h = Huffman { first: [0; 31], range: [(0, 0); 31], syms: vec![] };
        let mut code = 0;
        for len in 1..31 {
            code <<= 1;
            h.first[len] = code;
            let at = h.syms.len();
            h.syms.extend((0..257u16).filter(|&s| BITS[s as usize] as usize == len));
            h.range[len] = (at, h.syms.len() - at);
            code += (h.syms.len() - at) as u32;
        }
        h
    })
}

fn unhuffman(b: &[u8]) -> Option<Vec<u8>> {
    let h = huffman();
    let mut out = Vec::with_capacity(b.len() * 8 / 5);
    let (mut code, mut len) = (0u32, 0);
    for bit in b.iter().flat_map(|x| (0..8).rev().map(move |i| x >> i & 1)) {
        code = code << 1 | bit as u32;
        len += 1;
        if len > 30 {
            return None;
        }
        let k = code.wrapping_sub(h.first[len]) as usize;
        if k < h.range[len].1 {
            out.push(u8::try_from(h.syms[h.range[len].0 + k]).ok()?);
            (code, len) = (0, 0);
        }
    }
    // What is left must be padding: the start of a code of nothing but ones.
    (len < 8 && code == (1 << len) - 1).then_some(out)
}

/// The dynamic table: the newest entry comes first.
struct Table {
    list: VecDeque<Field>,
    size: usize,
    max: usize,
}
impl Table {
    fn new() -> Self {
        Table { list: VecDeque::new(), size: 0, max: TABLE }
    }
    fn cost(f: &Field) -> usize {
        f.0.len() + f.1.len() + 32
    }
    fn shrink(&mut self, to: usize) {
        while self.size > to {
            self.size -= self.list.pop_back().map_or(self.size, |f| Self::cost(&f));
        }
    }
    fn add(&mut self, f: Field) {
        let n = Self::cost(&f);
        self.shrink(self.max.saturating_sub(n));
        if n <= self.max {
            self.size += n;
            self.list.push_front(f);
        }
    }
    fn get(&self, i: usize) -> Option<Field> {
        match STATIC.get(i.checked_sub(1)?) {
            Some((k, v)) => Some((k.to_string(), v.to_string())),
            None => self.list.get(i - 1 - STATIC.len()).cloned(),
        }
    }
}

pub struct Decoder(Table);
impl Decoder {
    pub fn new() -> Self {
        Decoder(Table::new())
    }
    /// `None` means that the connection can no longer be used.
    pub fn decode(&mut self, mut b: &[u8]) -> Option<Vec<Field>> {
        let (mut out, mut total) = (vec![], 0);
        while let Some(&c) = b.first() {
            let f = if c & 0x80 != 0 {
                self.0.get(int(&mut b, 7)?)?
            } else if c & 0xe0 == 0x20 {
                let n = int(&mut b, 5)?;
                if n > TABLE {
                    return None;
                }
                self.0.max = n;
                self.0.shrink(n);
                continue;
            } else {
                let add = c & 0x40 != 0;
                let i = int(&mut b, if add { 6 } else { 4 })?;
                let k = if i == 0 { text(&mut b)? } else { self.0.get(i)?.0 };
                let f = (k, text(&mut b)?);
                if add {
                    self.0.add(f.clone());
                }
                f
            };
            total += Table::cost(&f);
            if total > LIMIT {
                return None;
            }
            out.push(f);
        }
        Some(out)
    }
}

fn int(b: &mut &[u8], bits: u32) -> Option<usize> {
    let max = (1usize << bits) - 1;
    let mut n = *b.first()? as usize & max;
    *b = &b[1..];
    if n == max {
        for i in 0.. {
            let c = *b.first()? as usize;
            *b = &b[1..];
            if i > 3 {
                return None;
            }
            n += (c & 0x7f) << (7 * i);
            if c & 0x80 == 0 {
                break;
            }
        }
    }
    Some(n)
}

fn text(b: &mut &[u8]) -> Option<String> {
    let packed = b.first()? & 0x80 != 0;
    let n = int(b, 7)?;
    let s = b.get(..n)?;
    *b = &b[n..];
    let s = if packed { unhuffman(s)? } else { s.to_vec() };
    Some(String::from_utf8(s).unwrap_or_else(|e| e.into_bytes().iter().map(|&c| c as char).collect()))
}

pub struct Encoder {
    table: Table,
    /// The table's size has changed and the other side must be told.
    resized: bool,
}
impl Encoder {
    pub fn new() -> Self {
        Encoder { table: Table::new(), resized: false }
    }
    pub fn set_max(&mut self, n: usize) {
        let n = n.min(TABLE);
        if n != self.table.max {
            self.table.max = n;
            self.table.shrink(n);
            self.resized = true;
        }
    }
    /// Headers that are the same in most requests are sent once and referred to afterwards.
    pub fn encode<K: AsRef<str>, V: AsRef<str>>(&mut self, list: &[(K, V)]) -> Vec<u8> {
        let mut o = Vec::with_capacity(256);
        if std::mem::take(&mut self.resized) {
            put_int(&mut o, 0x20, 5, self.table.max);
        }
        for (k, v) in list.iter().map(|(k, v)| (k.as_ref(), v.as_ref())) {
            let old = || self.table.list.iter().map(|(k, v)| (k.as_str(), v.as_str()));
            let all = || STATIC.iter().copied().chain(old()).enumerate();
            if let Some((i, _)) = all().find(|(_, f)| *f == (k, v)) {
                put_int(&mut o, 0x80, 7, i + 1);
                continue;
            }
            let name = all().find(|(_, f)| f.0 == k).map_or(0, |(i, _)| i + 1);
            let add = !matches!(k, ":path" | "content-length" | "authorization") && k.len() + v.len() < TABLE / 2;
            let (tag, bits) = if add { (0x40, 6) } else { (0, 4) };
            put_int(&mut o, tag, bits, name);
            if name == 0 {
                put_text(&mut o, k);
            }
            put_text(&mut o, v);
            if add {
                self.table.add((k.into(), v.into()));
            }
        }
        o
    }
}

fn put_int(o: &mut Vec<u8>, tag: u8, bits: u32, mut n: usize) {
    let max = (1usize << bits) - 1;
    if n < max {
        return o.push(tag | n as u8);
    }
    o.push(tag | max as u8);
    n -= max;
    while n > 0x7f {
        o.push(n as u8 | 0x80);
        n >>= 7;
    }
    o.push(n as u8);
}

fn put_text(o: &mut Vec<u8>, s: &str) {
    put_int(o, 0, 7, s.len());
    o.extend_from_slice(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
        s.chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap()).collect()
    }
    fn is(got: Option<Vec<Field>>, want: &[(&str, &str)]) {
        let got = got.unwrap();
        assert_eq!(got.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>(), want);
    }

    /// The examples of RFC 7541, C.4 and C.6.
    #[test]
    fn examples() {
        let mut d = Decoder::new();
        let base = [(":method", "GET"), (":scheme", "http"), (":path", "/"), (":authority", "www.example.com")];
        is(d.decode(&hex("8286 8441 8cf1 e3c2 e5f2 3a6b a0ab 90f4 ff")), &base);
        is(d.decode(&hex("8286 84be 5886 a8eb 1064 9cbf")), &[&base[..], &[("cache-control", "no-cache")]].concat());
        is(d.decode(&hex("8287 85bf 4088 25a8 49e9 5ba9 7d7f 8925 a849 e95b b8e8 b4bf")), &[(":method", "GET"), (":scheme", "https"), (":path", "/index.html"), (":authority", "www.example.com"), ("custom-key", "custom-value")]);
        assert_eq!((d.0.size, d.0.list.len()), (164, 3));

        let mut d = Decoder::new();
        d.0.max = 256;
        let date = |t| ("date", t);
        let place = ("location", "https://www.example.com");
        is(d.decode(&hex("4882 6402 5885 aec3 771a 4b61 96d0 7abe 9410 54d4 44a8 2005 9504 0b81 66e0 82a6 2d1b ff6e 919d 29ad 1718 63c7 8f0b 97c8 e9ae 82ae 43d3")), &[(":status", "302"), ("cache-control", "private"), date("Mon, 21 Oct 2013 20:13:21 GMT"), place]);
        is(d.decode(&hex("4883 640e ffc1 c0bf")), &[(":status", "307"), ("cache-control", "private"), date("Mon, 21 Oct 2013 20:13:21 GMT"), place]);
        assert_eq!(d.0.size, 222);
    }

    #[test]
    fn round_trip() {
        let (mut e, mut d) = (Encoder::new(), Decoder::new());
        let long = "x".repeat(3000);
        for i in 0..200 {
            let (n, path) = (format!("v{}", i % 7), format!("/{i}"));
            let list = [(":method", "GET"), (":path", &path), ("cookie", if i % 5 == 0 { &long } else { "a=b; c=\u{e9}" }), ("x-some", &n), ("user-agent", "Graviton")];
            if i == 90 {
                e.set_max(300);
            }
            let b = e.encode(&list);
            is(d.decode(&b), &list);
            assert_eq!((e.table.size, e.table.list.len()), (d.0.size, d.0.list.len()));
            assert!(i % 5 == 0 || i < 9 || i >= 90 || b.len() < 20, "{i}: {}", b.len());
        }
    }

    #[test]
    fn broken_input() {
        for s in ["80", "ff ff ff ff ff ff ff", "3f ff ff 7f", "40 05 61", "00 81 ff 00", "00 84 ff ff ff ff 00"] {
            assert!(Decoder::new().decode(&hex(s)).is_none(), "{s}");
        }
    }
}
