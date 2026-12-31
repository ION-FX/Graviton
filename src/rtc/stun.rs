//! STUN (RFC 8489): the messages with which two computers find out whether and how they reach each other, and the ones for
//! relays between them (TURN, RFC 8656).
use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};
use ring::hmac;
use std::net::{IpAddr, SocketAddr};

const COOKIE: u32 = 0x2112_a442;
pub type Id = [u8; 12];

/// Kinds of messages. An answer has `OK` or `ERROR` as well.
pub const BINDING: u16 = 1;
pub const ALLOCATE: u16 = 3;
pub const REFRESH: u16 = 4;
pub const PERMIT: u16 = 8;
pub const CHANNEL: u16 = 9;
pub const OK: u16 = 0x100;
pub const ERROR: u16 = 0x110;
/// Those that nobody answers: a datagram for the relay to pass on, and one that it has got.
pub const SEND: u16 = 0x16;
pub const DATA_FROM: u16 = 0x17;

pub const MAPPED: u16 = 1;
pub const USERNAME: u16 = 6;
const INTEGRITY: u16 = 8;
pub const CODE: u16 = 9;
pub const NUMBER: u16 = 0xc;
pub const LIFETIME: u16 = 0xd;
pub const PEER: u16 = 0x12;
pub const DATA: u16 = 0x13;
pub const REALM: u16 = 0x14;
pub const NONCE: u16 = 0x15;
pub const RELAYED: u16 = 0x16;
pub const TRANSPORT: u16 = 0x19;
pub const XOR_MAPPED: u16 = 0x20;
pub const PRIORITY: u16 = 0x24;
pub const USE: u16 = 0x25;
const PRINT: u16 = 0x8028;
pub const CONTROLLED: u16 = 0x8029;
pub const CONTROLLING: u16 = 0x802a;

/// A message that has come in.
pub struct Msg<'a> {
    pub kind: u16,
    pub id: Id,
    raw: &'a [u8],
    /// Kind, where it begins, and what it is. Nothing counts that comes after the signature.
    parts: Vec<(u16, usize, &'a [u8])>,
}
fn n16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
/// Whether a datagram looks like one. Others go to the page's connection.
pub fn is(b: &[u8]) -> bool {
    b.len() >= 20 && b[0] < 4 && b[4..8] == COOKIE.to_be_bytes()
}
impl<'a> Msg<'a> {
    pub fn read(raw: &'a [u8]) -> Option<Msg<'a>> {
        if !is(raw) || raw.len() % 4 != 0 || n16(&raw[2..]) as usize != raw.len() - 20 {
            return None;
        }
        let (mut parts, mut at, mut signed) = (vec![], 20, false);
        while at < raw.len() {
            let (kind, len) = (n16(&raw[at..]), n16(&raw[at + 2..]) as usize);
            let v = raw.get(at + 4..at + 4 + len)?;
            if kind == PRINT {
                let sum = crate::gfx::image::crc(&raw[..at]) ^ 0x5354_554e;
                if v != sum.to_be_bytes() || at + 8 != raw.len() {
                    return None;
                }
            } else if !signed {
                parts.push((kind, at, v));
            }
            signed |= kind == INTEGRITY;
            at += 4 + len.next_multiple_of(4);
        }
        Some(Msg { kind: n16(raw), id: raw[8..20].try_into().unwrap(), raw, parts })
    }
    pub fn get(&self, kind: u16) -> Option<&'a [u8]> {
        self.parts.iter().find(|p| p.0 == kind).map(|p| p.2)
    }
    pub fn text(&self, kind: u16) -> Option<&'a str> {
        std::str::from_utf8(self.get(kind)?).ok()
    }
    pub fn u32(&self, kind: u16) -> Option<u32> {
        Some(u32::from_be_bytes(self.get(kind)?.try_into().ok()?))
    }
    pub fn u64(&self, kind: u16) -> Option<u64> {
        Some(u64::from_be_bytes(self.get(kind)?.try_into().ok()?))
    }
    /// Whether somebody has signed it who knows the key.
    pub fn signed(&self, key: &[u8]) -> bool {
        let Some((_, at, sum)) = self.parts.iter().find(|p| p.0 == INTEGRITY) else { return false };
        // The length is what it was when it was signed.
        let mut b = self.raw[..*at].to_vec();
        b[2..4].copy_from_slice(&((at + 24 - 20) as u16).to_be_bytes());
        hmac::verify(&hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key), &b, sum).is_ok()
    }
    /// The code of an error.
    pub fn code(&self) -> u16 {
        self.get(CODE).filter(|v| v.len() >= 4).map_or(0, |v| (v[2] & 7) as u16 * 100 + v[3] as u16)
    }
    /// An address. All but `MAPPED` are mixed with the cookie, so that no router finds and changes them.
    pub fn addr(&self, kind: u16) -> Option<SocketAddr> {
        let v = self.get(kind)?;
        let mut pad = [0; 16];
        if kind != MAPPED {
            pad[..4].copy_from_slice(&COOKIE.to_be_bytes());
            pad[4..].copy_from_slice(&self.id);
        }
        let port = n16(v.get(2..4)?) ^ n16(&pad);
        let ip = v[4..].iter().zip(pad).map(|(a, b)| a ^ b).collect::<Vec<u8>>();
        let ip: IpAddr = match (v[1], v.len()) {
            (1, 8) => <[u8; 4]>::try_from(ip).ok()?.into(),
            (2, 20) => <[u8; 16]>::try_from(ip).ok()?.into(),
            _ => return None,
        };
        Some(SocketAddr::new(ip, port))
    }
}

/// A message on its way out.
pub struct Write(Vec<u8>);
impl Write {
    pub fn new(kind: u16, id: &Id) -> Write {
        let mut b = kind.to_be_bytes().to_vec();
        b.extend([0; 2]);
        b.extend(COOKIE.to_be_bytes());
        b.extend(id);
        Write(b)
    }
    pub fn put(mut self, kind: u16, v: &[u8]) -> Write {
        self.0.extend(kind.to_be_bytes());
        self.0.extend((v.len() as u16).to_be_bytes());
        self.0.extend(v);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        self.long(0)
    }
    pub fn addr(self, kind: u16, a: SocketAddr) -> Write {
        let mut v = vec![0, if a.is_ipv4() { 1 } else { 2 }];
        v.extend((a.port() ^ (COOKIE >> 16) as u16).to_be_bytes());
        let ip = match a.ip() {
            IpAddr::V4(i) => i.octets().to_vec(),
            IpAddr::V6(i) => i.octets().to_vec(),
        };
        let pad = [&COOKIE.to_be_bytes()[..], &self.0[8..20]].concat();
        v.extend(ip.iter().zip(pad).map(|(a, b)| a ^ b));
        self.put(kind, &v)
    }
    /// Says how long it is, with so many bytes that are still to come.
    fn long(mut self, more: usize) -> Write {
        let n = (self.0.len() - 20 + more) as u16;
        self.0[2..4].copy_from_slice(&n.to_be_bytes());
        self
    }
    pub fn sign(self, key: &[u8]) -> Write {
        let me = self.long(24);
        let sum = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key), &me.0);
        me.put(INTEGRITY, sum.as_ref())
    }
    pub fn end(self) -> Vec<u8> {
        let me = self.long(8);
        let sum = crate::gfx::image::crc(&me.0) ^ 0x5354_554e;
        me.put(PRINT, &sum.to_be_bytes()).0
    }
    /// Without the sum at the end, which relays do not need.
    pub fn bare(self) -> Vec<u8> {
        self.0
    }
}

pub fn random<const N: usize>() -> [u8; N] {
    crate::crypto::random(N).try_into().unwrap()
}
/// Something that is the same whenever `parts` are.
pub fn foundation(parts: &str) -> u32 {
    let d = digest(&SHA1_FOR_LEGACY_USE_ONLY, parts.as_bytes());
    u32::from_be_bytes(d.as_ref()[..4].try_into().unwrap())
}

/// The key for a relay: MD5 of the name, the realm and the password.
pub fn relay_key(user: &str, realm: &str, pass: &str) -> [u8; 16] {
    md5(format!("{user}:{realm}:{pass}").as_bytes())
}
/// Long broken as a hash, but it is what relays want (RFC 1321).
fn md5(b: &[u8]) -> [u8; 16] {
    const TURN: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut m = b.to_vec();
    m.push(0x80);
    m.resize((m.len() + 8).next_multiple_of(64) - 8, 0);
    m.extend((b.len() as u64 * 8).to_le_bytes());
    let mut s = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for c in m.chunks_exact(64) {
        let w: Vec<u32> = c.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        let [mut a, mut b, mut c, mut d] = s;
        for i in 0..64 {
            let (f, k) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), 7 * i % 16),
            };
            let sine = (((i + 1) as f64).sin().abs() * 4294967296.) as u32;
            let x = a.wrapping_add(f).wrapping_add(sine).wrapping_add(w[k]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(x.rotate_left(TURN[i / 16][i % 4])));
        }
        s = [s[0].wrapping_add(a), s[1].wrapping_add(b), s[2].wrapping_add(c), s[3].wrapping_add(d)];
    }
    let mut o = [0; 16];
    o.chunks_exact_mut(4).zip(s).for_each(|(o, n)| o.copy_from_slice(&n.to_le_bytes()));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }
    #[test]
    fn sums() {
        for (t, want) in [("", "d41d8cd98f00b204e9800998ecf8427e"), ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"), ("12345678901234567890123456789012345678901234567890123456789012345678901234567890", "57edf4a22be3c955ac49da2e2107b67a")] {
            assert_eq!(hex(&md5(t.as_bytes())), want);
        }
    }
    /// The request and the answers of RFC 5769.
    #[test]
    fn messages_of_the_standard() {
        let b = |t: &str| crate::crypto::tests::hex(&t.replace([' ', '\n'], ""));
        let ask = b("000100582112a442b7e7a701bc34d686fa87dfae802200105354554e207465737420636c69656e74002400046e0001ff80290008932ff9b151263b36000600096576746a3a68367659202020000800149aeaa70cbfd8cb56781ef2b5b2d3f249c1b571a280280004e57a3bcf");
        let m = Msg::read(&ask).unwrap();
        assert_eq!((m.kind, m.text(USERNAME), m.u32(PRIORITY), m.u64(CONTROLLED)), (BINDING, Some("evtj:h6vY"), Some(0x6e0001ff), Some(0x932ff9b151263b36)));
        assert!(m.signed(b"VOkJxbRl1RmTxUk/WvJxBt") && !m.signed(b"VOkJxbRl1RmTxUk/WvJxBu"));
        let ok = b("0101003c2112a442b7e7a701bc34d686fa87dfae8022000b7465737420766563746f7220002000080001a147e112a643000800142b91f599fd9e90c38c7489f92af9ba53f06be7d780280004c07d4c96");
        let m = Msg::read(&ok).unwrap();
        assert_eq!((m.kind, m.addr(XOR_MAPPED)), (BINDING | OK, "192.0.2.1:32853".parse().ok()));
        assert!(m.signed(b"VOkJxbRl1RmTxUk/WvJxBt"));
        let ok = b("010100482112a442b7e7a701bc34d686fa87dfae8022000b7465737420766563746f7220002000140002a1470113a9faa5d3f179bc25f4b5bed2b9d900080014a382954e4be67bf11784c97c8292c275bfe3ed4180280004c8fb0b4c");
        let m = Msg::read(&ok).unwrap();
        assert_eq!(m.addr(XOR_MAPPED), "[2001:db8:1234:5678:11:2233:4455:6677]:32853".parse().ok());
        // Whatever is changed in it shows, and nothing in it makes anything else happen.
        // What comes after the signature is for nobody.
        for i in 0..ask.len() - 8 {
            for bit in [1, 0x80] {
                let mut bad = ask.clone();
                bad[i] ^= bit;
                assert!(!Msg::read(&bad).is_some_and(|m| m.signed(b"VOkJxbRl1RmTxUk/WvJxBt")), "{i}");
            }
            assert!(Msg::read(&ask[..i]).is_none());
        }
    }
    #[test]
    fn there_and_back() {
        let id = random();
        for a in ["1.2.3.4:5", "[2001:db8::1]:65535"] {
            let a: SocketAddr = a.parse().unwrap();
            let b = Write::new(BINDING | ERROR, &id).put(REALM, b"abc").addr(XOR_MAPPED, a).addr(PEER, a).put(CODE, &[0, 0, 4, 87]).sign(b"key").end();
            let m = Msg::read(&b).unwrap();
            assert_eq!((m.id, m.code(), m.text(REALM), m.addr(XOR_MAPPED), m.addr(PEER)), (id, 487, Some("abc"), Some(a), Some(a)));
            assert!(m.signed(b"key") && !m.signed(b"other"));
            // What somebody has put behind the signature.
            let late = Write(b[..b.len() - 8].to_vec()).put(USE, &[]).end();
            assert!(Msg::read(&late).unwrap().get(USE).is_none());
        }
    }
}
