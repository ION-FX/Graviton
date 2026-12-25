//! RSA-OAEP for `crypto.subtle`: making keys, encrypting, decrypting. Pages use it for keys that
//! live as long as the page, such as the one behind a QR code for signing in.
//!
//! Numbers are little-endian lists of 64-bit digits with a fixed length. A private key is its two
//! primes; the public exponent is always 65537.

use ring::digest::{digest, Algorithm};
use ring::rand::{SecureRandom, SystemRandom};

type Num = Vec<u64>;
const E: u64 = 65537;

fn from_be(b: &[u8], len: usize) -> Num {
    let mut n = vec![0; len];
    for (i, &v) in b.iter().rev().enumerate().take(len * 8) {
        n[i / 8] |= (v as u64) << (i % 8 * 8);
    }
    n
}
fn to_be(n: &[u64]) -> Vec<u8> {
    n.iter().rev().flat_map(|d| d.to_be_bytes()).collect()
}
fn less(a: &[u64], b: &[u64]) -> bool {
    a.iter().rev().cmp(b.iter().rev()).is_lt()
}
/// `a -= b`; returns the borrow.
fn sub(a: &mut [u64], b: &[u64]) -> u64 {
    let mut c = 0;
    for (i, x) in a.iter_mut().enumerate() {
        let (d, p) = x.overflowing_sub(b.get(i).copied().unwrap_or(0));
        let (d, q) = d.overflowing_sub(c);
        (*x, c) = (d, (p | q) as u64);
    }
    c
}
/// `a += b`; returns the carry.
fn add(a: &mut [u64], b: &[u64]) -> u64 {
    let mut c = 0;
    for (i, x) in a.iter_mut().enumerate() {
        let s = *x as u128 + b.get(i).copied().unwrap_or(0) as u128 + c as u128;
        (*x, c) = (s as u64, (s >> 64) as u64);
    }
    c
}
fn mul(a: &[u64], b: &[u64]) -> Num {
    let mut r = vec![0; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut c = 0;
        for (j, &y) in b.iter().enumerate() {
            let s = x as u128 * y as u128 + r[i + j] as u128 + c as u128;
            (r[i + j], c) = (s as u64, (s >> 64) as u64);
        }
        r[i + b.len()] = c;
    }
    r
}
fn rem_small(a: &[u64], m: u64) -> u64 {
    a.iter().rev().fold(0, |r, &d| (((r as u128) << 64 | d as u128) % m as u128) as u64)
}

/// Arithmetic modulo an odd number, in Montgomery's form.
struct Mod {
    m: Num,
    /// `-1 / m` modulo 2^64.
    k: u64,
    /// R and R² modulo `m`, with R = 2^(64·len).
    one: Num,
    rr: Num,
}
impl Mod {
    fn new(m: &[u64]) -> Mod {
        let mut inv = 1u64;
        for _ in 0..6 {
            inv = inv.wrapping_mul(2u64.wrapping_sub(m[0].wrapping_mul(inv)));
        }
        let bits = m.len() * 64;
        let mut x = vec![0; m.len()];
        x[0] = 1;
        let mut one = vec![];
        for i in 0..bits * 2 {
            if i == bits {
                one = x.clone();
            }
            let y = x.clone();
            if add(&mut x, &y) != 0 || !less(&x, m) {
                sub(&mut x, m);
            }
        }
        Mod { m: m.to_vec(), k: inv.wrapping_neg(), one, rr: x }
    }
    /// `a · b / R`; one of them has to be smaller than the modulus.
    fn mul(&self, a: &[u64], b: &[u64]) -> Num {
        let n = self.m.len();
        let mut t = vec![0u64; n + 2];
        for &x in a {
            let mut c = 0u64;
            for j in 0..n {
                let s = x as u128 * b[j] as u128 + t[j] as u128 + c as u128;
                (t[j], c) = (s as u64, (s >> 64) as u64);
            }
            let s = t[n] as u128 + c as u128;
            (t[n], t[n + 1]) = (s as u64, (s >> 64) as u64);
            let q = t[0].wrapping_mul(self.k);
            let mut c = ((q as u128 * self.m[0] as u128 + t[0] as u128) >> 64) as u64;
            for j in 1..n {
                let s = q as u128 * self.m[j] as u128 + t[j] as u128 + c as u128;
                (t[j - 1], c) = (s as u64, (s >> 64) as u64);
            }
            let s = t[n] as u128 + c as u128;
            (t[n - 1], t[n]) = (s as u64, t[n + 1] + (s >> 64) as u64);
        }
        let over = t[n] != 0;
        t.truncate(n);
        if over || !less(&t, &self.m) {
            sub(&mut t, &self.m);
        }
        t
    }
    fn enter(&self, a: &[u64]) -> Num {
        self.mul(a, &self.rr)
    }
    fn leave(&self, a: &[u64]) -> Num {
        let mut one = vec![0; self.m.len()];
        one[0] = 1;
        self.mul(a, &one)
    }
    /// `a^e` for `a` in Montgomery's form. Takes the same steps for every exponent of a length.
    fn pow(&self, a: &[u64], e: &[u64]) -> Num {
        let mut t = vec![self.one.clone(), a.to_vec()];
        for i in 2..16 {
            t.push(self.mul(&t[i - 1], a));
        }
        let mut r = self.one.clone();
        for d in e.iter().rev() {
            for s in (0..16).rev() {
                for _ in 0..4 {
                    r = self.mul(&r, &r);
                }
                r = self.mul(&r, &t[(d >> (s * 4) & 15) as usize]);
            }
        }
        r
    }
    /// A number of up to twice the length, modulo this one.
    fn reduce(&self, a: &[u64]) -> Num {
        let n = self.m.len();
        let (lo, hi) = a.split_at(n);
        let mut r = self.leave(&self.enter(lo));
        // `enter` multiplies by R, which is what the upper half counts for.
        if add(&mut r, &self.enter(hi)) != 0 || !less(&r, &self.m) {
            sub(&mut r, &self.m);
        }
        r
    }
}

/// `1 / 65537` modulo `m`, if there is one.
fn inverse_of_e(m: &[u64]) -> Option<Num> {
    let r = rem_small(m, E);
    if r == 0 {
        return None;
    }
    // k·m + 1 has to be divisible by E. E is a prime, so 1/r = r^(E-2).
    let (mut k, mut b, mut e) = (1, r, E - 2);
    while e > 0 {
        if e & 1 == 1 {
            k = k * b % E;
        }
        (b, e) = (b * b % E, e >> 1);
    }
    let mut n = mul(m, &[E - k]);
    add(&mut n, &[1]);
    let mut c = 0u128;
    for d in n.iter_mut().rev() {
        let v = c << 64 | *d as u128;
        (*d, c) = ((v / E as u128) as u64, v % E as u128);
    }
    n.truncate(m.len());
    Some(n)
}

fn random(len: usize) -> Num {
    let mut b = vec![0; len * 8];
    SystemRandom::new().fill(&mut b).expect("the system gives random numbers");
    from_be(&b, len)
}

fn is_prime(n: &[u64]) -> bool {
    let m = Mod::new(n);
    let mut minus = n.to_vec();
    sub(&mut minus, &m.one);
    let mut d = n.to_vec();
    d[0] -= 1;
    let s = d.iter().enumerate().find(|d| *d.1 != 0).map_or(0, |(i, d)| i * 64 + d.trailing_zeros() as usize);
    let e: Num = (0..d.len()).map(|i| {
        let at = |i: usize| d.get(i).copied().unwrap_or(0);
        let (w, b) = (i + s / 64, s % 64);
        if b == 0 { at(w) } else { at(w) >> b | at(w + 1) << (64 - b) }
    }).collect();
    // Miller and Rabin's test; for random numbers of this size far more rounds than are needed.
    (0..12).all(|_| {
        let mut a = random(n.len());
        *a.last_mut().unwrap() >>= 2;
        let mut x = m.pow(&m.enter(&a), &e);
        if x == m.one || x == minus {
            return true;
        }
        (1..s).any(|_| {
            x = m.mul(&x, &x);
            x == minus
        })
    })
}

fn prime(len: usize) -> Num {
    let small: Vec<u64> = (3..4000u64).step_by(2).filter(|n| (3..).step_by(2).take_while(|d| d * d <= *n).all(|d| n % d != 0)).collect();
    loop {
        let mut n = random(len);
        n[0] |= 1;
        // With two bits set at the top, the product of two has its full length.
        *n.last_mut().unwrap() |= 3 << 62;
        let left: Vec<u64> = small.iter().map(|&p| rem_small(&n, p)).collect();
        for step in (0..8000u64).step_by(2) {
            if small.iter().zip(&left).any(|(p, r)| (r + step) % p == 0) {
                continue;
            }
            let mut c = n.clone();
            if add(&mut c, &[step]) == 0 && rem_small(&c, E) != 1 && is_prime(&c) {
                return c;
            }
        }
    }
}

/// Makes a key; the result is its two primes. `bits` is a multiple of 128.
pub fn make(bits: usize) -> Vec<u8> {
    let len = bits / 128;
    let (p, q) = std::thread::scope(|s| {
        let p = s.spawn(|| prime(len));
        (prime(len), p.join().unwrap())
    });
    [to_be(&p), to_be(&q)].concat()
}

/// The modulus, which is the public key.
pub fn public(key: &[u8]) -> Vec<u8> {
    let (p, q) = key.split_at(key.len() / 2);
    to_be(&mul(&from_be(p, p.len() / 8), &from_be(q, q.len() / 8)))
}

fn der(tag: u8, b: &[u8]) -> Vec<u8> {
    let len = b.len().to_be_bytes();
    let len = &len[len.iter().take_while(|&&b| b == 0).count().min(7)..];
    let mut o = vec![tag];
    if b.len() > 127 {
        o.push(0x80 | len.len() as u8);
    }
    o.extend_from_slice(len);
    o.extend_from_slice(b);
    o
}
/// The public key as `SubjectPublicKeyInfo`.
pub fn spki(n: &[u8]) -> Vec<u8> {
    let int = |b: &[u8]| der(2, &[&[0u8][..usize::from(b[0] > 127)], b].concat());
    let key = der(0x30, &[int(n), int(&[1, 0, 1])].concat());
    let alg = der(0x30, &[&der(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1])[..], &[5, 0]].concat());
    der(0x30, &[alg, der(3, &[&[0], &key[..]].concat())].concat())
}

fn mask(b: &mut [u8], seed: &[u8], h: &'static Algorithm) {
    for (i, c) in b.chunks_mut(h.output_len()).enumerate() {
        let m = digest(h, &[seed, &(i as u32).to_be_bytes()].concat());
        c.iter_mut().zip(m.as_ref()).for_each(|(a, b)| *a ^= b);
    }
}

pub fn encrypt(n: &[u8], h: &'static Algorithm, label: &[u8], text: &[u8]) -> Option<Vec<u8>> {
    let (k, hl) = (n.len(), h.output_len());
    if k % 8 != 0 || text.len() + 2 * hl + 2 > k {
        return None;
    }
    let mut m = vec![0; k];
    let (seed, db) = m[1..].split_at_mut(hl);
    SystemRandom::new().fill(seed).ok()?;
    db[..hl].copy_from_slice(digest(h, label).as_ref());
    let at = db.len() - text.len();
    db[at - 1] = 1;
    db[at..].copy_from_slice(text);
    mask(db, seed, h);
    mask(seed, db, h);
    let md = Mod::new(&from_be(n, k / 8));
    Some(to_be(&md.leave(&md.pow(&md.enter(&from_be(&m, k / 8)), &[E]))))
}

pub fn decrypt(key: &[u8], h: &'static Algorithm, label: &[u8], b: &[u8]) -> Option<Vec<u8>> {
    let (len, hl) = (key.len() / 16, h.output_len());
    if b.len() != key.len() || b.len() < 2 * hl + 2 {
        return None;
    }
    let (p, q) = (from_be(&key[..len * 8], len), from_be(&key[len * 8..], len));
    let (n, c) = (Mod::new(&mul(&p, &q)), from_be(b, len * 2));
    if !less(&c, &n.m) {
        return None;
    }
    // Once for each prime, which is four times faster, and then put together.
    let (mp, mq) = (Mod::new(&p), Mod::new(&q));
    let part = |m: &Mod| {
        let mut e = m.m.clone();
        e[0] -= 1;
        Some(m.leave(&m.pow(&m.enter(&m.reduce(&c)), &inverse_of_e(&e)?)))
    };
    let (mut a, b) = (part(&mp)?, part(&mq)?);
    let mut wide = b.clone();
    wide.resize(len * 2, 0);
    let less_b = mp.reduce(&wide);
    if sub(&mut a, &less_b) != 0 {
        add(&mut a, &p);
    }
    let mut e = p.clone();
    sub(&mut e, &[2]);
    wide = q.clone();
    wide.resize(len * 2, 0);
    let inv = mp.pow(&mp.enter(&mp.reduce(&wide)), &e);
    let mut m = mul(&mp.mul(&a, &inv), &q);
    add(&mut m, &b);
    // A mistake here would give away the primes.
    if n.leave(&n.pow(&n.enter(&m), &[E])) != c {
        return None;
    }
    let mut m = to_be(&m);
    let first = m[0];
    let (seed, db) = m[1..].split_at_mut(hl);
    mask(seed, db, h);
    mask(db, seed, h);
    let mut bad = first;
    db[..hl].iter().zip(digest(h, label).as_ref()).for_each(|(a, b)| bad |= a ^ b);
    // One answer for everything that can be wrong.
    let at = db[hl..].iter().position(|&b| b != 0).filter(|&i| db[hl + i] == 1);
    at.filter(|_| bad == 0).map(|i| db[hl + i + 1..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, SHA256};

    #[test]
    fn there_and_back() {
        for bits in [1024, 2048] {
            let k = make(bits);
            let n = public(&k);
            assert_eq!((k.len(), n.len(), n[0] >> 7), (bits / 8, bits / 8, 1));
            for t in [&b""[..], b"x", &[7; 60]] {
                let c = encrypt(&n, &SHA256, b"", t).unwrap();
                assert_eq!(decrypt(&k, &SHA256, b"", &c).as_deref(), Some(t));
                assert_eq!(decrypt(&k, &SHA256, b"other", &c), None);
                assert_eq!(decrypt(&k, &SHA1_FOR_LEGACY_USE_ONLY, b"", &c), None);
                let mut d = c.clone();
                d[9] ^= 1;
                assert_eq!(decrypt(&k, &SHA256, b"", &d), None);
            }
            assert_eq!(encrypt(&n, &SHA256, b"", &vec![0; bits / 8 - 65]), None);
        }
    }

    #[test]
    fn primes() {
        let p = |n: u128| is_prime(&[n as u64, (n >> 64) as u64]);
        assert!(p((1 << 127) - 1) && p(u128::MAX - 158) && p(u128::MAX - 172));
        assert!(!p((1 << 127) - 3) && !p(((1 << 61) - 1) * ((1 << 64) - 59)) && !p(u128::MAX));
    }
}
