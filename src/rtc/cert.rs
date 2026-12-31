//! What a side of a connection shows who it is with: a key with a certificate that it has signed itself. Nobody else vouches
//! for it; the pages tell each other its fingerprint.
use crate::crypto::der::{self, put, put_int, Reader, BITS, SEQ};
use crate::crypto::{ec::Curve, hash, random, rsa};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ECDSA_SHA256: &[u8] = b"\x06\x08\x2a\x86\x48\xce\x3d\x04\x03\x02";
const RSA_SHA256: &[u8] = b"\x06\x09\x2a\x86\x48\x86\xf7\x0d\x01\x01\x0b\x05\x00";
/// Kinds of signatures, as TLS writes them.
pub const EC_256: u16 = 0x0403;
pub const RSA_256: u16 = 0x0401;
pub const PSS_256: u16 = 0x0804;
/// Those that are taken from others.
pub const SIGNS: [u16; 7] = [EC_256, PSS_256, RSA_256, 0x0503, 0x0805, 0x0501, 0x0601];

#[derive(Clone, PartialEq)]
enum Key {
    Ec(Vec<u8>),
    Rsa(Vec<u8>),
}
#[derive(Clone, PartialEq)]
pub struct Cert {
    key: Key,
    pub der: Vec<u8>,
    /// Milliseconds since 1970.
    pub until: f64,
}

fn time(ms: f64) -> Vec<u8> {
    let s = (ms / 1000.).max(0.) as u64;
    let (days, s) = (s as i64 / 86400, s % 86400);
    // Years that begin in March, so that the odd day is the last one.
    let z = days + 719468;
    let (era, day) = (z / 146097, z % 146097);
    let y = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let d = day - (365 * y + y / 4 - y / 100);
    let m = (5 * d + 2) / 153;
    let (d, m) = (d - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 });
    let y = y + era * 400 + (m < 3) as i64;
    let rest = format!("{m:02}{d:02}{:02}{:02}{:02}Z", s / 3600, s / 60 % 60, s % 60);
    if y < 2050 { put(0x17, &[format!("{:02}{rest}", y % 100).as_bytes()]) } else { put(0x18, &[format!("{y}{rest}").as_bytes()]) }
}
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO).as_millis() as f64
}
/// r and s one after the other, as everybody else writes them.
fn pair(sig: &[u8]) -> Vec<u8> {
    let (r, s) = sig.split_at(sig.len() / 2);
    put(SEQ, &[&put_int(r), &put_int(s)])
}
fn unpair(sig: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut all = Reader(sig);
    let mut r = Reader(all.get(SEQ)?);
    all.end()?;
    let l = [r.int()?, r.int()?];
    r.end()?;
    let mut o = vec![];
    for n in l {
        o.resize(o.len() + len.checked_sub(n.len())?, 0);
        o.extend(n);
    }
    Some(o)
}

impl Cert {
    /// With a key on the curve P-256.
    pub fn new(until: f64) -> Cert {
        let c = Curve::new("P-256").unwrap();
        let d = c.make();
        let public = c.public(&d).unwrap();
        Cert::signed(Key::Ec(d), &der::spki("P-256", &public), until).unwrap()
    }
    /// With a key of RSA, which has been made elsewhere, since that takes long.
    pub fn rsa(key: Vec<u8>, until: f64) -> Option<Cert> {
        let public = rsa::join(&rsa::parts(&key)?[..2].iter().map(|p| p.to_vec()).collect::<Vec<_>>());
        Cert::signed(Key::Rsa(key), &der::spki("RSA", &public), until)
    }
    fn signed(key: Key, spki: &[u8], until: f64) -> Option<Cert> {
        let mut me = Cert { key, der: vec![], until };
        let mut serial = random(8);
        serial[0] = serial[0] & 0x7f | 1;
        let alg = put(SEQ, &[if let Key::Ec(_) = me.key { ECDSA_SHA256 } else { RSA_SHA256 }]);
        // A name that tells nothing.
        let name = put(SEQ, &[&put(0x31, &[&put(SEQ, &[b"\x06\x03\x55\x04\x03", &put(0xc, &[b"WebRTC"])])])]);
        let times = put(SEQ, &[&time(now() - 86_400_000.), &time(until)]);
        let what = put(SEQ, &[&put(0xa0, &[&put_int(&[2])]), &put_int(&serial), &alg, &name, &times, &name, spki]);
        let sig = me.sign(me.kinds()[0], &what)?;
        me.der = put(SEQ, &[&what, &alg, &put(BITS, &[&[0], &sig])]);
        Some(me)
    }
    pub fn is_rsa(&self) -> bool {
        matches!(self.key, Key::Rsa(_))
    }
    /// The ways in which it can sign.
    pub fn kinds(&self) -> &'static [u16] {
        if self.is_rsa() { &[RSA_256, PSS_256] } else { &[EC_256] }
    }
    pub fn sign(&self, kind: u16, data: &[u8]) -> Option<Vec<u8>> {
        let h = hash("SHA-256")?;
        match &self.key {
            Key::Ec(d) => Some(pair(&Curve::new("P-256")?.sign(d, h, data)?)),
            Key::Rsa(k) => rsa::sign(k, h, (kind == PSS_256).then_some(32), data),
        }
    }
    #[cfg(test)]
    pub fn expired(&self) -> bool {
        self.until <= now()
    }
    pub fn print(&self) -> String {
        print("sha-256", &self.der).unwrap()
    }
    /// What can be written down and read again.
    #[cfg(test)]
    pub fn save(&self) -> Vec<u8> {
        let (kind, k) = match &self.key {
            Key::Ec(k) => (0, k),
            Key::Rsa(k) => (1, k),
        };
        [&[kind][..], &self.until.to_le_bytes(), &(k.len() as u32).to_le_bytes(), k, &self.der].concat()
    }
    #[cfg(test)]
    pub fn load(b: &[u8]) -> Option<Cert> {
        let me = Cert::read(b)?;
        // The two belong together.
        public(&me.der)?.verify(me.kinds()[0], b"x", &me.sign(me.kinds()[0], b"x")?)?;
        Some(me)
    }
    #[cfg(test)]
    fn read(b: &[u8]) -> Option<Cert> {
        let n = u32::from_le_bytes(b.get(9..13)?.try_into().ok()?) as usize;
        let (k, der) = (b.get(13..13usize.checked_add(n)?)?.to_vec(), b[13 + n..].to_vec());
        Some(Cert { key: if b[0] == 0 { Key::Ec(k) } else { Key::Rsa(k) }, der, until: f64::from_le_bytes(b[1..9].try_into().unwrap()) })
    }
}

/// A fingerprint as it stands in descriptions, by a hash that is good enough.
pub fn print(hash_name: &str, der: &[u8]) -> Option<String> {
    let h = hash(match hash_name {
        "sha-256" => "SHA-256",
        "sha-384" => "SHA-384",
        "sha-512" => "SHA-512",
        _ => return None,
    })?;
    Some(ring::digest::digest(h, der).as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"))
}

/// The key of somebody else.
pub enum Public {
    Ec(&'static str, Vec<u8>),
    Rsa(rsa::Public),
}
/// The one that a certificate is for.
pub fn public(cert: &[u8]) -> Option<Public> {
    let mut all = Reader(cert);
    let mut r = Reader(all.get(SEQ)?);
    all.end()?;
    let mut t = Reader(r.get(SEQ)?);
    if t.0.first() == Some(&0xa0) {
        t.get(0xa0)?;
    }
    // Its number, the kind of signature, by whom, from when to when and for whom.
    t.get(der::INT)?;
    for _ in 0..4 {
        t.get(SEQ)?;
    }
    let spki = put(SEQ, &[t.get(SEQ)?]);
    for c in ["P-256", "P-384"] {
        if let Some(k) = der::from_spki(c, &spki) {
            return Some(Public::Ec(c, Curve::new(c)?.valid(k)?));
        }
    }
    Some(Public::Rsa(rsa::Public::read(der::from_spki("RSA", &spki)?)?))
}
impl Public {
    pub fn verify(&self, kind: u16, data: &[u8], sig: &[u8]) -> Option<()> {
        if !SIGNS.contains(&kind) {
            return None;
        }
        let [a, b] = kind.to_be_bytes();
        let n = if a == 8 { b } else { a };
        let h = hash(["SHA-256", "SHA-384", "SHA-512"][n as usize - 4])?;
        match self {
            Public::Ec(c, k) if b == 3 => {
                let c = Curve::new(c)?;
                c.verify(k, h, data, &unpair(sig, c.len)?)
            }
            Public::Rsa(k) if a == 8 => k.verify_pss(h, h.output_len(), data, sig),
            Public::Rsa(k) if b == 1 => k.verify(h, data, sig),
            _ => None,
        }
    }
    pub fn is_rsa(&self) -> bool {
        matches!(self, Public::Rsa(_))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Cert {
        pub fn fake(b: &[u8]) -> Cert {
            Cert::read(b).unwrap()
        }
    }
    pub fn an_rsa() -> Cert {
        Cert::rsa(rsa::make(1024, 65537, &|| false).unwrap(), now() + 1e9).unwrap()
    }
    #[test]
    fn times() {
        for (ms, want) in [(0., "700101000000Z"), (951_827_696_000., "000229123456Z"), (1_798_675_200_000., "261231000000Z"), (2_524_608_000_000., "20500101000000Z")] {
            assert_eq!(String::from_utf8(time(ms)[2..].to_vec()).unwrap(), want);
        }
    }
    #[test]
    fn signed_by_itself() {
        for c in [Cert::new(now() + 1e9), an_rsa()] {
            let mut r = Reader(&c.der);
            let mut r = Reader(r.get(SEQ).unwrap());
            let what = put(SEQ, &[r.get(SEQ).unwrap()]);
            r.get(SEQ).unwrap();
            let sig = &r.get(BITS).unwrap()[1..];
            let p = public(&c.der).unwrap();
            let kind = c.kinds()[0];
            assert!(p.verify(kind, &what, sig).is_some() && p.verify(kind, b"else", sig).is_none());
            for k in c.kinds() {
                assert!(p.verify(*k, b"abc", &c.sign(*k, b"abc").unwrap()).is_some());
            }
            assert!(p.verify(0x0201, &what, sig).is_none());
            assert!(Cert::load(&c.save()).unwrap() == c);
            assert!((0..c.save().len()).step_by(7).all(|i| Cert::load(&c.save()[..i]).is_none_or(|l| l != c)));
            for i in 0..c.der.len() {
                public(&c.der[..i]);
            }
            assert!(c.print().len() == 95 && print("sha-1", &c.der).is_none() && !c.expired());
        }
        assert!(Cert::new(now() - 1.).expired());
    }
}
