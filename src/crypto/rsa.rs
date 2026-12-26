//! RSA: making keys, OAEP, and signatures of both kinds. Keys are kept as `RSAPublicKey` and
//! `RSAPrivateKey` (RFC 8017). `ring` signs where it can, which is with the usual sizes.
use super::der::{bare, put, put_int, Reader, SEQ};
use super::num::{add, any, bits, from_be, less, mask, mul, rem, same, sub, to_be, Mod, Num, Small};
use super::random;
use ring::digest::{digest, Algorithm, Context};
use ring::rand::SystemRandom;
use ring::signature::{self, RsaEncoding, RsaKeyPair};

/// The sizes that can be used; making one of more than `MOST_MADE` takes too long.
const SIZES: std::ops::RangeInclusive<usize> = 512..=16384;
pub const MOST_MADE: usize = 8192;

pub struct Public {
    n: Mod,
    e: u64,
    pub bits: usize,
}
impl Public {
    pub fn new(n: &[u8], e: &[u8]) -> Option<Public> {
        let (n, e) = (from_be(bare(n), 1), bare(e));
        let bits = bits(&n);
        if n[0] & 1 == 0 || !SIZES.contains(&bits) || e.len() > 8 {
            return None;
        }
        let e = from_be(e, 1)[0];
        (e > 2 && e & 1 == 1).then(|| Public { n: Mod::new(&n), e, bits })
    }
    pub fn read(der: &[u8]) -> Option<Public> {
        let mut all = Reader(der);
        let mut r = Reader(all.get(SEQ)?);
        all.end()?;
        let k = Public::new(r.int()?, r.int()?)?;
        r.end()?;
        Some(k)
    }
    fn len(&self) -> usize {
        self.bits.div_ceil(8)
    }
    fn number(&self, b: &[u8]) -> Option<Num> {
        let x = from_be(b, self.n.m.len());
        (b.len() == self.len() && less(&x, &self.n.m) == 1).then_some(x)
    }
    fn apply(&self, x: &[u64]) -> Num {
        self.n.leave(&self.n.pow_public(&self.n.enter(x), self.e))
    }

    pub fn seal(&self, h: &'static Algorithm, label: &[u8], text: &[u8]) -> Option<Vec<u8>> {
        let (k, hl) = (self.len(), h.output_len());
        if text.len() + 2 * hl + 2 > k {
            return None;
        }
        let mut m = vec![0; k];
        let (seed, db) = m[1..].split_at_mut(hl);
        seed.copy_from_slice(&random(hl));
        db[..hl].copy_from_slice(digest(h, label).as_ref());
        let at = db.len() - text.len();
        db[at - 1] = 1;
        db[at..].copy_from_slice(text);
        cover(db, seed, h);
        cover(seed, db, h);
        Some(to_be(&self.apply(&self.number(&m)?), k))
    }

    /// PKCS #1 v1.5: there is only one right text for a digest, so making it again leaves nothing to parse.
    pub fn verify(&self, h: &'static Algorithm, data: &[u8], sig: &[u8]) -> Option<()> {
        let x = self.apply(&self.number(sig)?);
        (to_be(&x, self.len()) == plain(self.len(), h, data)?).then_some(())
    }
    pub fn verify_pss(&self, h: &'static Algorithm, salt: usize, data: &[u8], sig: &[u8]) -> Option<()> {
        let (x, hl, len) = (self.apply(&self.number(sig)?), h.output_len(), (self.bits - 1).div_ceil(8));
        if bits(&x) > len * 8 || len < hl.checked_add(salt)?.checked_add(2)? {
            return None;
        }
        let mut m = to_be(&x, len);
        let top = 0xff >> (len * 8 - (self.bits - 1));
        let (db, rest) = m.split_at_mut(len - hl - 1);
        let (hash, end) = rest.split_at(hl);
        if end != [0xbc] || db[0] & !top != 0 {
            return None;
        }
        cover(db, hash, h);
        db[0] &= top;
        let (zeros, s) = db.split_at(db.len() - salt);
        let (one, zeros) = zeros.split_last()?;
        (*one == 1 && zeros.iter().all(|b| *b == 0) && hash == salted(h, data, s)).then_some(())
    }
}

/// MGF1: the mask that `seed` gives, onto `b`.
fn cover(b: &mut [u8], seed: &[u8], h: &'static Algorithm) {
    for (i, c) in b.chunks_mut(h.output_len()).enumerate() {
        let m = digest(h, &[seed, &(i as u32).to_be_bytes()].concat());
        c.iter_mut().zip(m.as_ref()).for_each(|(a, b)| *a ^= b);
    }
}
fn salted(h: &'static Algorithm, data: &[u8], salt: &[u8]) -> Vec<u8> {
    let mut c = Context::new(h);
    c.update(&[0; 8]);
    c.update(digest(h, data).as_ref());
    c.update(salt);
    c.finish().as_ref().to_vec()
}
fn plain(len: usize, h: &'static Algorithm, data: &[u8]) -> Option<Vec<u8>> {
    let info: &[u8] = match h.output_len() {
        20 => b"\x30\x21\x30\x09\x06\x05\x2b\x0e\x03\x02\x1a\x05\x00\x04\x14",
        32 => b"\x30\x31\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x01\x05\x00\x04\x20",
        48 => b"\x30\x41\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x02\x05\x00\x04\x30",
        _ => b"\x30\x51\x30\x0d\x06\x09\x60\x86\x48\x01\x65\x03\x04\x02\x03\x05\x00\x04\x40",
    };
    let fill = len.checked_sub(info.len() + h.output_len() + 3).filter(|n| *n >= 8)?;
    Some([&[0, 1], &vec![0xff; fill][..], &[0], info, digest(h, data).as_ref()].concat())
}

pub struct Private {
    pub public: Public,
    p: Mod,
    q: Mod,
    dp: Num,
    dq: Num,
    /// `1 / q` modulo `p`.
    qi: Num,
}
impl Private {
    pub fn read(der: &[u8]) -> Option<Private> {
        let [n, e, .., p, q, dp, dq, qi] = parts(der)?;
        let public = Public::new(n, e)?;
        let len = p.len().max(q.len()).div_ceil(8);
        if len > public.n.m.len() {
            return None;
        }
        // The time for reading a broken key may tell what is wrong with it.
        let [p, q, dp, dq, qi] = [p, q, dp, dq, qi].map(|b| from_be(b, len));
        let odd = |a: &Num| a.len() == len && a[0] & 1 == 1 && bits(a) > 1;
        let k = Private { p: Mod::new(Some(&p).filter(|p| odd(p))?), q: Mod::new(Some(&q).filter(|q| odd(q))?), public, dp, dq, qi };
        let both = mul(&p, &q);
        let n = &k.public.n.m;
        if both.len() < n.len() || both[..n.len()] != n[..] || both[n.len()..].iter().any(|d| *d != 0) {
            return None;
        }
        if [&k.dp, &k.dq, &k.qi].iter().any(|n| n.len() != len) || less(&k.dp, &p) & less(&k.dq, &q) & less(&k.qi, &p) == 0 {
            return None;
        }
        Some(k)
    }
    /// The same, with a look at whether all parts belong together.
    pub fn read_new(der: &[u8]) -> Option<Private> {
        let k = Private::read(der)?;
        let d = from_be(parts(der)?[2], 1);
        for (m, part) in [(&k.p, &k.dp), (&k.q, &k.dq)] {
            let mut m = m.m.clone();
            m[0] -= 1;
            if same(&rem(&d, &m), part) == 0 {
                return None;
            }
        }
        // Not a small number, which would be the same for both primes.
        let mut x = k.public.n.m.clone();
        sub(&mut x, &[2]);
        (k.apply(&k.public.apply(&x))? == x).then_some(k)
    }
    /// `c^d`, once for each prime and then put together, which is four times faster.
    fn apply(&self, c: &[u64]) -> Option<Num> {
        let (p, q, len) = (&self.p, &self.q, self.p.m.len());
        let mut wide = c.to_vec();
        wide.resize(len * 2, 0);
        let part = |m: &Mod, d: &Num| m.leave(&m.pow(&m.enter(&m.reduce(&wide)), d));
        let (mut a, b) = (part(p, &self.dp), part(q, &self.dq));
        p.sub_to(&mut a, &p.reduce(&b));
        let mut m = mul(&p.mul(&p.enter(&a), &self.qi), &q.m);
        add(&mut m, &b);
        m.resize(c.len(), 0);
        // A mistake here would give away the primes.
        (same(&self.public.apply(&m), c) == 1).then_some(m)
    }

    pub fn open(&self, h: &'static Algorithm, label: &[u8], b: &[u8]) -> Option<Vec<u8>> {
        let (k, hl) = (self.public.len(), h.output_len());
        if k < 2 * hl + 2 {
            return None;
        }
        let mut m = to_be(&self.apply(&self.public.number(b)?)?, k);
        let mut bad = m[0] as u64;
        let (seed, db) = m[1..].split_at_mut(hl);
        cover(seed, db, h);
        cover(db, seed, h);
        db[..hl].iter().zip(digest(h, label).as_ref()).for_each(|(a, b)| bad |= (a ^ b) as u64);
        // One answer, after the same time, for everything that can be wrong. The text begins after the first 1.
        let (mut found, mut at) = (0, 0);
        for (i, &b) in db[hl..].iter().enumerate() {
            let one = 1 ^ any(b as u64 ^ 1);
            at |= i as u64 & mask(one & (found ^ 1));
            bad |= any(b as u64) & (one ^ 1) & (found ^ 1);
            found |= one;
        }
        (any(bad) | found ^ 1 == 0).then(|| db[hl + at as usize + 1..].to_vec())
    }
    fn sign_encoded(&self, m: &[u8]) -> Option<Vec<u8>> {
        let len = self.public.len();
        Some(to_be(&self.apply(&from_be(m, self.public.n.m.len()))?, len))
    }
    fn sign(&self, h: &'static Algorithm, data: &[u8]) -> Option<Vec<u8>> {
        self.sign_encoded(&plain(self.public.len(), h, data)?)
    }
    fn sign_pss(&self, h: &'static Algorithm, salt: usize, data: &[u8]) -> Option<Vec<u8>> {
        let (hl, bits) = (h.output_len(), self.public.bits - 1);
        let len = bits.div_ceil(8);
        let zeros = len.checked_sub(hl.checked_add(salt)?.checked_add(2)?)?;
        let salt = random(salt);
        let hash = salted(h, data, &salt);
        let mut db = [&vec![0; zeros][..], &[1], &salt].concat();
        cover(&mut db, &hash, h);
        db[0] &= 0xff >> (len * 8 - bits);
        self.sign_encoded(&[&db[..], &hash, &[0xbc]].concat())
    }
}

/// n, e, d, p, q, d mod (p - 1), d mod (q - 1), 1/q mod p.
pub fn parts(der: &[u8]) -> Option<[&[u8]; 8]> {
    let mut all = Reader(der);
    let mut r = Reader(all.get(SEQ)?);
    all.end()?;
    r.int()?.is_empty().then_some(())?;
    let mut o = [&[][..]; 8];
    for p in &mut o {
        *p = r.int()?;
    }
    r.end()?;
    Some(o)
}
/// The other way, for two parts or all eight.
pub fn join(l: &[Vec<u8>]) -> Vec<u8> {
    let version = if l.len() > 2 { &[2, 1, 0][..] } else { &[] };
    put(SEQ, &[version, &l.iter().map(|n| put_int(n)).collect::<Vec<_>>().concat()])
}

/// Signs, with a salt of that length or none (PKCS #1 v1.5).
pub fn sign(der: &[u8], h: &'static Algorithm, salt: Option<usize>, data: &[u8]) -> Option<Vec<u8>> {
    let how: Option<&'static dyn RsaEncoding> = match (h.output_len(), salt) {
        (32, None) => Some(&signature::RSA_PKCS1_SHA256),
        (48, None) => Some(&signature::RSA_PKCS1_SHA384),
        (64, None) => Some(&signature::RSA_PKCS1_SHA512),
        (32, Some(32)) => Some(&signature::RSA_PSS_SHA256),
        (48, Some(48)) => Some(&signature::RSA_PSS_SHA384),
        (64, Some(64)) => Some(&signature::RSA_PSS_SHA512),
        _ => None,
    };
    if let Some((k, how)) = how.and_then(|how| Some((RsaKeyPair::from_der(der).ok()?, how))) {
        let mut s = vec![0; k.public().modulus_len()];
        if k.sign(how, &SystemRandom::new(), data, &mut s).is_ok() {
            return Some(s);
        }
    }
    let k = Private::read(der)?;
    salt.map_or_else(|| k.sign(h, data), |n| k.sign_pss(h, n, data))
}

// ---------------------------------------------------------------- making keys

/// `1 / p` modulo `m`, if there is one, for a small prime.
fn inverse_of(p: u64, m: &[u64]) -> Option<Num> {
    let e = Small::new(p);
    let r = e.rem(m);
    if r == 0 {
        return None;
    }
    // k·m + 1 has to be divisible by p, and 1/r = r^(p-2).
    let times = |a: u64, b: u64| e.div(a * b).1;
    let k = (0..17).rev().fold(1, |k, i| {
        let k = times(k, k);
        if (p - 2) >> i & 1 == 1 { times(k, r) } else { k }
    });
    let mut n = mul(m, &[p - k]);
    add(&mut n, &[1]);
    e.divide(&mut n);
    n.truncate(m.len());
    Some(n)
}

/// Miller and Rabin's test; for random numbers of this size far more rounds than are needed.
fn is_prime(n: &[u64]) -> bool {
    let m = Mod::new(n);
    let mut minus = n.to_vec();
    sub(&mut minus, &m.one);
    let mut d = n.to_vec();
    d[0] -= 1;
    // How often two goes into n - 1: once for half of all primes.
    let s = d.iter().enumerate().find(|d| *d.1 != 0).map_or(0, |(i, d)| i * 64 + d.trailing_zeros() as usize);
    let at = |i: usize| d.get(i).copied().unwrap_or(0) as u128;
    let e: Num = (s / 64..s / 64 + d.len()).map(|i| ((at(i + 1) << 64 | at(i)) >> (s % 64)) as u64).collect();
    (0..12).all(|_| {
        let mut a = from_be(&random(n.len() * 8), n.len());
        *a.last_mut().unwrap() = 0;
        let mut x = m.pow(&m.enter(&a), &e);
        if same(&x, &m.one) | same(&x, &minus) == 1 {
            return true;
        }
        (1..s).any(|_| {
            x = m.mul(&x, &x);
            same(&x, &minus) == 1
        })
    })
}

/// Nothing if nobody waits for it any more. The exponent `e` must not divide what comes before the prime.
fn prime(size: usize, e: u64, gone: &(dyn Fn() -> bool + Sync)) -> Option<Num> {
    let small: Vec<u64> = (3..4000u64).step_by(2).filter(|n| (3..).step_by(2).take_while(|d| d * d <= *n).all(|d| n % d != 0)).collect();
    let small: Vec<Small> = small.into_iter().map(Small::new).collect();
    let set = |n: &mut Num, i: usize| n[i / 64] |= 1 << (i % 64);
    loop {
        let mut n = from_be(&random(size.div_ceil(8)), size.div_ceil(64));
        n[(size - 1) / 64] &= !0 >> (63 - (size - 1) % 64);
        // With two bits set at the top, the product of two has its full length.
        [0, size - 1, size - 2].iter().for_each(|i| set(&mut n, *i));
        let left: Vec<u64> = small.iter().map(|p| p.rem(&n)).collect();
        for step in (0..8000u64).step_by(2) {
            if small.iter().zip(&left).any(|(p, r)| p.div(r + step).1 == 0) {
                continue;
            }
            if gone() {
                return None;
            }
            let mut c = n.clone();
            if add(&mut c, &[step]) == 0 && bits(&c) == size && Small::new(e).rem(&c) != 1 && is_prime(&c) {
                return Some(c);
            }
        }
    }
}

/// Makes a key; the size is a multiple of 8, and the public exponent 3 or 65537.
pub fn make(size: usize, e: u64, gone: &(dyn Fn() -> bool + Sync)) -> Option<Vec<u8>> {
    let (p, q) = std::thread::scope(|s| {
        let p = s.spawn(|| prime(size / 2, e, gone));
        let q = prime(size / 2, e, gone);
        Some((p.join().ok()??, q?))
    })?;
    // `ring` and others want the greater one first.
    let (p, q) = if less(&p, &q) == 1 { (q, p) } else { (p, q) };
    let minus = |n: &Num| { let mut n = n.clone(); n[0] -= 1; n };
    let (a, b) = (minus(&p), minus(&q));
    let m = Mod::new(&p);
    let qi = m.leave(&m.invert(&m.enter(&q)));
    let l = [mul(&p, &q), vec![e], inverse_of(e, &mul(&a, &b))?, inverse_of(e, &a)?, inverse_of(e, &b)?, qi];
    let [n, e, d, dp, dq, qi] = l.map(|n| to_be(&n, n.len() * 8));
    let key = join(&[n, e, d, to_be(&p, p.len() * 8), to_be(&q, q.len() * 8), dp, dq, qi]);
    Private::read_new(&key).map(|_| key)
}

#[cfg(test)]
mod tests {
    use super::super::hash;
    use super::*;

    fn new_key(size: usize) -> (Vec<u8>, Private, Public) {
        let der = make(size, if size == 1032 { 3 } else { 65537 }, &|| false).unwrap();
        let p = parts(&der).unwrap();
        let public = Public::read(&join(&[p[0].to_vec(), p[1].to_vec()])).unwrap();
        (der.clone(), Private::read_new(&der).unwrap(), public)
    }

    #[test]
    fn there_and_back() {
        let sha = |n| hash(n).unwrap();
        for size in [1024, 1032, 2048] {
            let (der, k, p) = new_key(size);
            assert_eq!((p.bits, p.len()), (size, size / 8));
            for t in [&b""[..], b"x", &[7; 60]] {
                let c = p.seal(sha("SHA-256"), b"", t).unwrap();
                assert_eq!(k.open(sha("SHA-256"), b"", &c).as_deref(), Some(t));
                assert_eq!(k.open(sha("SHA-256"), b"other", &c), None);
                assert_eq!(k.open(sha("SHA-1"), b"", &c), None);
                assert_eq!(k.open(sha("SHA-256"), b"", &c[1..]), None);
                let mut d = c.clone();
                d[9] ^= 1;
                assert_eq!(k.open(sha("SHA-256"), b"", &d), None);
            }
            assert_eq!(p.seal(sha("SHA-256"), b"", &vec![0; size / 8 - 65]), None);
            for (h, salts) in [("SHA-1", [0, 20, 7]), ("SHA-256", [0, 32, 9]), ("SHA-384", [0, 48, 1]), ("SHA-512", [0, 62, 60])] {
                let h = sha(h);
                // The public function for signing takes `ring`, so ours has to be asked by itself.
                for s in [k.sign(h, b"text").unwrap(), sign(&der, h, None, b"text").unwrap()] {
                    assert!(p.verify(h, b"text", &s).is_some() && p.verify(h, b"Text", &s).is_none());
                    assert!(p.verify_pss(h, 20, b"text", &s).is_none());
                }
                for salt in salts {
                    for s in [k.sign_pss(h, salt, b"text").unwrap(), sign(&der, h, Some(salt), b"text").unwrap()] {
                        assert!(p.verify_pss(h, salt, b"text", &s).is_some() && p.verify_pss(h, salt, b"Text", &s).is_none());
                        assert!(p.verify_pss(h, salt + 1, b"text", &s).is_none() && p.verify(h, b"text", &s).is_none());
                    }
                }
                assert!(sign(&der, h, Some(size), b"").is_none() && sign(&der, h, Some(usize::MAX), b"").is_none());
            }
        }
    }

    /// Our signatures and keys, checked by `ring`, and the other way round.
    #[test]
    fn like_ring() {
        let (der, k, p) = new_key(2048);
        let r = RsaKeyPair::from_der(&der).unwrap();
        let (h, n) = (hash("SHA-512").unwrap(), parts(&der).unwrap());
        let theirs = signature::RsaPublicKeyComponents { n: n[0], e: n[1] };
        theirs.verify(&signature::RSA_PKCS1_2048_8192_SHA512, b"abc", &k.sign(h, b"abc").unwrap()).unwrap();
        theirs.verify(&signature::RSA_PSS_2048_8192_SHA512, b"abc", &k.sign_pss(h, 64, b"abc").unwrap()).unwrap();
        let mut s = vec![0; 256];
        r.sign(&signature::RSA_PSS_SHA512, &SystemRandom::new(), b"abc", &mut s).unwrap();
        assert!(p.verify_pss(h, 64, b"abc", &s).is_some());
    }

    #[test]
    fn broken_keys() {
        let (der, ..) = new_key(1024);
        let l = parts(&der).unwrap().map(|p| p.to_vec());
        assert_eq!(join(&l), der);
        for i in 0..8 {
            for by in [2, 0x80] {
                let mut l = l.clone();
                *l[i].last_mut().unwrap() ^= by;
                assert!(Private::read_new(&join(&l)).is_none(), "{i} {by}");
            }
            let mut l = l.clone();
            l[i] = vec![];
            assert!(Private::read_new(&join(&l)).is_none());
            l[i] = vec![0xff; 200];
            assert!(Private::read_new(&join(&l)).is_none());
        }
        for i in 0..der.len().min(40) {
            assert!(Private::read(&der[..der.len() - 1 - i]).is_none());
        }
        assert!(Public::new(&[0xff; 128], &[1]).is_none() && Public::new(&[0xff; 128], &[]).is_none() && Public::new(&[0xff; 128], &[4]).is_none());
        assert!(Public::new(&[0xfe; 128], &[3]).is_none() && Public::new(&[], &[3]).is_none() && Public::new(&[0xff; 9000], &[3]).is_none());
    }

    #[test]
    fn primes() {
        let p = |n: u128| is_prime(&[n as u64, (n >> 64) as u64]);
        assert!(p((1 << 127) - 1) && p(u128::MAX - 158) && p(u128::MAX - 172));
        assert!(!p((1 << 127) - 3) && !p(((1 << 61) - 1) * ((1 << 64) - 59)) && !p(u128::MAX));
        assert_eq!(prime(1024, 3, &|| true), None);
    }

    #[test]
    #[ignore = "measures"]
    fn speed() {
        for size in [2048, 3072, 4096] {
            let t = std::time::Instant::now();
            let (der, k, p) = new_key(size);
            let made = t.elapsed();
            let h = hash("SHA-256").unwrap();
            let t = std::time::Instant::now();
            let s = k.sign(h, b"").unwrap();
            let ours = t.elapsed();
            let t = std::time::Instant::now();
            sign(&der, h, None, b"").unwrap();
            let ring = t.elapsed();
            let t = std::time::Instant::now();
            p.verify(h, b"", &s).unwrap();
            eprintln!("{size}: made {made:?}, sign {ours:?}, ring {ring:?}, verify {:?}", t.elapsed());
        }
    }
}
