//! The encryption of sound and pictures between pages (RFC 3711, and RFC 7714 for GCM), with keys that both sides have
//! from the greeting (`dtls`).
use super::dtls::{self, GCM};
use crate::crypto::aes::{same_bytes, Aes};
use ring::hmac;
use std::collections::HashMap;

/// The keys of one direction, for either sound and pictures or what is said about them.
struct Keys {
    aes: Aes,
    salt: [u8; 14],
    /// GCM does without.
    mac: Option<hmac::Key>,
}
impl Keys {
    fn new(key: &[u8], salt: &[u8], control: bool, gcm: bool) -> Option<Keys> {
        let master = Aes::new(key)?;
        let part = |label: u8, n: usize| {
            let mut iv = [0; 16];
            iv[..salt.len()].copy_from_slice(salt);
            iv[7] ^= label + if control { 3 } else { 0 };
            let mut k = vec![0; n];
            master.ctr(&iv, 16, &mut k);
            k
        };
        let mut s = [0; 14];
        s[..if gcm { 12 } else { 14 }].copy_from_slice(&part(2, if gcm { 12 } else { 14 }));
        let mac = (!gcm).then(|| hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &part(1, 20)));
        Some(Keys { aes: Aes::new(&part(0, 16))?, salt: s, mac })
    }
    /// For counter mode: who has sent it, and its number.
    fn counter(&self, ssrc: u32, no: u64) -> [u8; 16] {
        let mut iv = [0; 16];
        iv[..14].copy_from_slice(&self.salt);
        let who = ssrc.to_be_bytes();
        (0..4).for_each(|i| iv[4 + i] ^= who[i]);
        let no = no.to_be_bytes();
        (0..6).for_each(|i| iv[8 + i] ^= no[2 + i]);
        iv
    }
    fn nonce(&self, ssrc: u32, no: u64) -> [u8; 12] {
        let mut iv: [u8; 12] = self.salt[..12].try_into().unwrap();
        let who = ssrc.to_be_bytes();
        (0..4).for_each(|i| iv[2 + i] ^= who[i]);
        let no = no.to_be_bytes();
        (0..6).for_each(|i| iv[6 + i] ^= no[2 + i]);
        iv
    }
}

/// Which numbers have been there.
#[derive(Default)]
struct Seen {
    last: Option<u64>,
    /// The ones before that, a bit each.
    past: u128,
}
impl Seen {
    fn new(&self, no: u64) -> bool {
        match self.last {
            Some(l) if no <= l => l - no < 128 && self.past >> (l - no) & 1 == 0,
            _ => true,
        }
    }
    fn note(&mut self, no: u64) {
        match self.last {
            Some(l) if no <= l => self.past |= 1 << (l - no),
            Some(l) => {
                self.past = if no - l < 128 { self.past << (no - l) | 1 } else { 1 };
                self.last = Some(no);
            }
            None => (self.last, self.past) = (Some(no), 1),
        }
    }
}

pub struct Srtp {
    own: [Keys; 2],
    far: [Keys; 2],
    /// Numbers with their upper parts, which are not sent.
    out: HashMap<u32, u64>,
    said: u32,
    came: HashMap<u32, Seen>,
    told: HashMap<u32, Seen>,
}
const MAC: usize = 10;
const TAG: usize = 16;
/// So many different senders at the most: the other side can make up any.
const MOST: usize = 200;

/// Where what is encrypted begins in a packet.
fn head(b: &[u8]) -> Option<usize> {
    if b.len() < 12 || b[0] >> 6 != 2 {
        return None;
    }
    let mut n = 12 + 4 * (b[0] & 15) as usize;
    if b[0] & 16 != 0 {
        n += 4 + 4 * u16::from_be_bytes([*b.get(n + 2)?, *b.get(n + 3)?]) as usize;
    }
    (n <= b.len()).then_some(n)
}
fn who(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}
/// The whole number of a packet of which only the lower half is there, close to the last one.
pub fn whole(last: Option<u64>, seq: u16) -> u64 {
    let Some(l) = last else { return 1 << 16 | seq as u64 };
    let off = seq.wrapping_sub(l as u16) as i16 as i64;
    l.checked_add_signed(off).unwrap_or(seq as u64)
}

impl Srtp {
    pub fn new(m: &dtls::Media) -> Option<Srtp> {
        let gcm = m.profile == GCM;
        let k = |k: &(Vec<u8>, Vec<u8>)| Some([Keys::new(&k.0, &k.1, false, gcm)?, Keys::new(&k.0, &k.1, true, gcm)?]);
        Some(Srtp { own: k(&m.own)?, far: k(&m.far)?, out: HashMap::new(), said: 0, came: HashMap::new(), told: HashMap::new() })
    }
    /// Encrypts a packet.
    pub fn wrap(&mut self, mut b: Vec<u8>) -> Option<Vec<u8>> {
        let (n, ssrc) = (head(&b)?, who(&b, 8));
        let last = self.out.get(&ssrc).copied();
        // The first one begins at nothing, as both sides have to begin at the same.
        let no = last.map_or(u16::from_be_bytes([b[2], b[3]]) as u64, |l| whole(Some(l), u16::from_be_bytes([b[2], b[3]])));
        // Whoever has two packets that were encrypted with the same number can read both.
        if last.is_some_and(|l| no <= l) {
            return None;
        }
        self.out.insert(ssrc, no);
        let k = &self.own[0];
        let (h, body) = b.split_at_mut(n);
        match &k.mac {
            None => {
                let t = k.aes.seal(&k.nonce(ssrc, no), h, body);
                b.extend(t);
            }
            Some(m) => {
                k.aes.ctr(&k.counter(ssrc, no), 16, body);
                let t = tag(m, &[&b, &((no >> 16) as u32).to_be_bytes()]);
                b.extend(t);
            }
        }
        Some(b)
    }
    /// Decrypts one: its whole number, where its content begins, and itself.
    pub fn open(&mut self, b: &[u8]) -> Option<(u64, usize, Vec<u8>)> {
        let (n, ssrc, seq) = (head(b)?, who(b, 8), u16::from_be_bytes([b[2], b[3]]));
        let seen = self.came.get(&ssrc);
        if seen.is_none() && self.came.len() >= MOST {
            return None;
        }
        let no = seen.and_then(|s| s.last).map_or(seq as u64, |l| whole(Some(l), seq));
        if seen.is_some_and(|s| !s.new(no)) {
            return None;
        }
        let k = &self.far[0];
        let mut o;
        match &k.mac {
            None => {
                let end = b.len().checked_sub(TAG).filter(|e| *e >= n)?;
                o = b[..end].to_vec();
                let (h, body) = o.split_at_mut(n);
                if !k.aes.open(&k.nonce(ssrc, no), h, body, &b[end..]) {
                    return None;
                }
            }
            Some(m) => {
                let end = b.len().checked_sub(MAC).filter(|e| *e >= n)?;
                if !same_bytes(&tag(m, &[&b[..end], &((no >> 16) as u32).to_be_bytes()]), &b[end..]) {
                    return None;
                }
                o = b[..end].to_vec();
                k.aes.ctr(&k.counter(ssrc, no), 16, &mut o[n..]);
            }
        }
        self.came.entry(ssrc).or_default().note(no);
        Some((no, n, o))
    }
    /// The same for what is said about sound and pictures.
    pub fn wrap_control(&mut self, mut b: Vec<u8>) -> Option<Vec<u8>> {
        if b.len() < 8 {
            return None;
        }
        let ssrc = who(&b, 4);
        self.said = (self.said + 1) & 0x7fff_ffff;
        let no = self.said;
        let word = (no | 1 << 31).to_be_bytes();
        let k = &self.own[1];
        let (h, body) = b.split_at_mut(8);
        match &k.mac {
            None => {
                let t = k.aes.seal(&k.nonce(ssrc, no as u64), &[&*h, &word].concat(), body);
                b.extend(t);
                b.extend(word);
            }
            Some(m) => {
                k.aes.ctr(&k.counter(ssrc, no as u64), 16, body);
                b.extend(word);
                let t = tag(m, &[&b]);
                b.extend(t);
            }
        }
        Some(b)
    }
    pub fn open_control(&mut self, b: &[u8]) -> Option<Vec<u8>> {
        let k = &self.far[1];
        let end = b.len().checked_sub(4 + if k.mac.is_some() { MAC } else { TAG }).filter(|e| *e >= 8)?;
        let ssrc = who(b, 4);
        let word = who(b, if k.mac.is_some() { end } else { b.len() - 4 });
        let no = (word & 0x7fff_ffff) as u64;
        let seen = self.told.get(&ssrc);
        if seen.map_or(self.told.len() >= MOST, |s| !s.new(no)) {
            return None;
        }
        let mut o = b[..end].to_vec();
        let on = word >> 31 == 1;
        match &k.mac {
            None => {
                let (h, body) = o.split_at_mut(8);
                let iv = k.nonce(ssrc, no);
                if on {
                    if !k.aes.open(&iv, &[&*h, &word.to_be_bytes()].concat(), body, &b[end..end + TAG]) {
                        return None;
                    }
                } else if !k.aes.open(&iv, &[&b[..end], &word.to_be_bytes()].concat(), &mut [], &b[end..end + TAG]) {
                    return None;
                }
            }
            Some(m) => {
                if !same_bytes(&tag(m, &[&b[..end + 4]]), &b[end + 4..]) {
                    return None;
                }
                if on {
                    k.aes.ctr(&k.counter(ssrc, no), 16, &mut o[8..]);
                }
            }
        }
        self.told.entry(ssrc).or_default().note(no);
        Some(o)
    }
}
fn tag(k: &hmac::Key, l: &[&[u8]]) -> [u8; MAC] {
    let mut c = hmac::Context::with_key(k);
    l.iter().for_each(|b| c.update(b));
    c.sign().as_ref()[..MAC].try_into().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }
    /// The examples of RFC 3711 (B.3) and RFC 7714 (16.1.1).
    #[test]
    fn examples() {
        let k = Keys::new(&hex("E1F97A0D3E018BE0D64FA32C06DE4139"), &hex("0EC675AD498AFEEBB6960B3AABE6"), false, false).unwrap();
        assert_eq!(k.salt.to_vec(), hex("30CBBC08863D8C85D49DB34A9AE1"));
        let mac = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &hex("CEBE321F6FF7716B6FD4AB49AF256A156D38BAA4"));
        assert_eq!(tag(k.mac.as_ref().unwrap(), &[b"x"]), tag(&mac, &[b"x"]));
        let (mut a, mut b) = (vec![0; 40], vec![0; 40]);
        k.aes.ctr(&[7; 16], 16, &mut a);
        Aes::new(&hex("C61E7A93744F39EE10734AFE3FF7A087")).unwrap().ctr(&[7; 16], 16, &mut b);
        assert_eq!(a, b);

        let mut salt = [0; 14];
        salt[..12].copy_from_slice(b"Quid pro quo");
        let k = Keys { aes: Aes::new(&hex("000102030405060708090a0b0c0d0e0f")).unwrap(), salt, mac: None };
        let (h, mut t) = (hex("8040f17b 8041f8d3 5501a0b2"), b"Gallia est omnis divisa in partes tres".to_vec());
        let tag = k.aes.seal(&k.nonce(0x5501a0b2, 0xf17b), &h, &mut t);
        t.extend(tag);
        assert_eq!(t, hex("f24de3a3fb34de6cacba861c9d7e4bcabe633bd50d294e6f42a5f47a51c7d19b36de3adf8833899d7f27beb16a9152cf765ee4390cce"));
    }
    #[test]
    fn there_and_back() {
        for (profile, salt) in [(GCM, 12), (1, 14)] {
            let k = |c: u8| (vec![c; 16], vec![c + 1; salt]);
            let mut a = Srtp::new(&dtls::Media { profile, own: k(1), far: k(5) }).unwrap();
            let mut b = Srtp::new(&dtls::Media { profile, own: k(5), far: k(1) }).unwrap();
            let one = |seq: u16| [&[0x80, 111][..], &seq.to_be_bytes(), &[0, 0, 0, 9, 1, 2, 3, 4], b"sound"].concat();
            // The number runs over, and one comes late.
            let l: Vec<Vec<u8>> = [65533, 65534, 65535, 0, 1, 2].map(|s| a.wrap(one(s)).unwrap()).to_vec();
            for i in [0, 1, 3, 2, 5, 4] {
                assert_ne!(l[i][12..17], b"sound"[..]);
                let (no, n, p) = b.open(&l[i]).unwrap();
                assert_eq!((no, &p[n..]), (65533 + i as u64, &b"sound"[..]));
                // Nobody can send it once more, or changed.
                assert!(b.open(&l[i]).is_none());
            }
            // Nothing is ever encrypted with a number that has been used.
            assert!(a.wrap(one(2)).is_none() && a.wrap(one(65535)).is_none());
            let mut c = a.wrap(one(3)).unwrap();
            c[13] ^= 1;
            assert!(b.open(&c).is_none());
            assert!(b.open(&c[..20]).is_none() && b.open(&[0x90; 13]).is_none() && b.open(&[]).is_none());

            let r = [&[0x80, 201, 0, 1, 1, 2, 3, 4][..], b"numbers!"].concat();
            let w = a.wrap_control(r.clone()).unwrap();
            assert_ne!(w[8..16], b"numbers!"[..]);
            let mut bad = w.clone();
            bad[9] ^= 1;
            assert!(b.open_control(&bad).is_none() && b.open_control(&w[..12]).is_none());
            assert_eq!(b.open_control(&w).unwrap(), r);
            assert!(b.open_control(&w).is_none());
        }
    }
}
