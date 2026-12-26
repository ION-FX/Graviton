//! Arithmetic modulo odd numbers in Montgomery's form, for RSA and for elliptic curves. Numbers are
//! little-endian lists of 64-bit digits. How long something takes, and which memory it touches,
//! depends on the lengths only and never on a value, unless a comment says that the value is public.
use std::hint::black_box;

pub type Num = Vec<u64>;

/// Ones everywhere for 1, nothing for 0. The compiler must not find out that there are only two cases.
#[inline(always)]
pub fn mask(bit: u64) -> u64 {
    black_box(bit).wrapping_neg()
}
/// 1 if any bit is set.
#[inline(always)]
pub fn any(x: u64) -> u64 {
    (x | x.wrapping_neg()) >> 63
}
/// 1 if two numbers are the same.
pub fn same(a: &[u64], b: &[u64]) -> u64 {
    1 ^ any(a.iter().zip(b).fold(0, |s, (a, b)| s | (a ^ b)))
}
pub fn is_zero(a: &[u64]) -> u64 {
    1 ^ any(a.iter().fold(0, |s, a| s | a))
}

pub fn from_be(b: &[u8], len: usize) -> Num {
    let mut n = vec![0; len.max(b.len().div_ceil(8))];
    for (i, &v) in b.iter().rev().enumerate() {
        n[i / 8] |= (v as u64) << (i % 8 * 8);
    }
    n
}
/// The last `len` bytes.
pub fn to_be(n: &[u64], len: usize) -> Vec<u8> {
    (0..len).rev().map(|i| n.get(i / 8).map_or(0, |d| (d >> (i % 8 * 8)) as u8)).collect()
}
/// The length in bits, of a public number or of one whose length is.
pub fn bits(n: &[u64]) -> usize {
    n.iter().rposition(|&d| d != 0).map_or(0, |i| i * 64 + 64 - n[i].leading_zeros() as usize)
}

#[inline(always)]
fn sbb(a: u64, b: u64, c: u64) -> (u64, u64) {
    let d = (a as u128).wrapping_sub(b as u128 + c as u128);
    (d as u64, (d >> 64) as u64 & 1)
}
#[inline(always)]
fn mac(a: u64, b: u64, add: u64, c: u64) -> (u64, u64) {
    let s = a as u128 * b as u128 + add as u128 + c as u128;
    (s as u64, (s >> 64) as u64)
}
/// `a -= b & m`; returns the borrow.
fn sub_if(a: &mut [u64], b: &[u64], m: u64) -> u64 {
    a.iter_mut().zip(b).fold(0, |c, (x, y)| {
        let (d, c) = sbb(*x, y & m, c);
        *x = d;
        c
    })
}
/// `a += b & m`; returns the carry.
fn add_if(a: &mut [u64], b: &[u64], m: u64) -> u64 {
    a.iter_mut().zip(b).fold(0, |c, (x, y)| {
        let s = *x as u128 + (y & m) as u128 + c as u128;
        *x = s as u64;
        (s >> 64) as u64
    })
}
/// `a -= b` for a shorter or equally long `b`; returns the borrow.
pub fn sub(a: &mut [u64], b: &[u64]) -> u64 {
    let (lo, hi) = a.split_at_mut(b.len());
    let c = sub_if(lo, b, !0);
    hi.iter_mut().fold(c, |c, x| {
        let (d, o) = x.overflowing_sub(c);
        *x = d;
        o as u64
    })
}
/// `a += b` for a shorter or equally long `b`; returns the carry.
pub fn add(a: &mut [u64], b: &[u64]) -> u64 {
    let (lo, hi) = a.split_at_mut(b.len());
    let c = add_if(lo, b, !0);
    hi.iter_mut().fold(c, |c, x| {
        let (s, o) = x.overflowing_add(c);
        *x = s;
        o as u64
    })
}
/// 1 if `a < b`.
pub fn less(a: &[u64], b: &[u64]) -> u64 {
    a.iter().zip(b).fold(0, |c, (x, y)| sbb(*x, *y, c).1)
}
pub fn mul(a: &[u64], b: &[u64]) -> Num {
    let mut r = vec![0; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut c = 0;
        for (t, &y) in r[i..].iter_mut().zip(b) {
            (*t, c) = mac(x, y, *t, c);
        }
        r[i + b.len()] = c;
    }
    r
}

/// Division by a small public number, up to 65537, without a division: how long the processor takes for one of those depends on the numbers.
#[derive(Clone, Copy)]
pub struct Small {
    m: u64,
    inv: u64,
}
impl Small {
    pub fn new(m: u64) -> Small {
        Small { m, inv: u64::MAX / m + 1 }
    }
    /// Quotient and rest, for `x` below 2^40.
    pub fn div(self, x: u64) -> (u64, u64) {
        let q = (x as u128 * self.inv as u128 >> 64) as u64;
        (q, x - q * self.m)
    }
    pub fn rem(self, a: &[u64]) -> u64 {
        a.iter().rev().fold(0, |r, d| (0..4).rev().fold(r, |r, i| self.div(r << 16 | d >> (16 * i) & 0xffff).1))
    }
    /// Divides in place and drops the rest.
    pub fn divide(self, a: &mut [u64]) {
        let mut r = 0;
        for d in a.iter_mut().rev() {
            let mut o = 0;
            for i in (0..4).rev() {
                let q;
                (q, r) = self.div(r << 16 | *d >> (16 * i) & 0xffff);
                o = o << 16 | q;
            }
            *d = o;
        }
    }
}

/// `a` modulo any number, which may be even, bit by bit.
pub fn rem(a: &[u64], m: &[u64]) -> Num {
    let mut r = vec![0; m.len()];
    for i in (0..a.len() * 64).rev() {
        let mut top = a[i / 64] >> (i % 64) & 1;
        for d in r.iter_mut() {
            (*d, top) = (*d << 1 | top, *d >> 63);
        }
        let below = less(&r, m) & (top ^ 1);
        sub_if(&mut r, m, mask(below ^ 1));
    }
    r
}

pub struct Mod {
    pub m: Num,
    /// `-1 / m` modulo 2^64.
    k: u64,
    /// R and R² modulo `m`, with R = 2^(64·len). R is what stands for 1.
    pub one: Num,
    rr: Num,
}
impl Mod {
    /// For an odd number above 2.
    pub fn new(m: &[u64]) -> Mod {
        let mut inv = 1u64;
        for _ in 0..6 {
            inv = inv.wrapping_mul(2u64.wrapping_sub(m[0].wrapping_mul(inv)));
        }
        let (n, len) = (m.len(), bits(m) - 1);
        let mut x = vec![0; n];
        x[len / 64] = 1 << (len % 64);
        let mut r = Mod { m: m.to_vec(), k: inv.wrapping_neg(), one: vec![], rr: vec![] };
        for _ in len..n * 64 {
            r.twice(&mut x);
        }
        r.one = x.clone();
        r.twice(&mut x);
        // 2 to the power of 64·len, already in Montgomery's form.
        r.rr = r.pow_public(&x, n as u64 * 64);
        r
    }
    fn twice(&self, x: &mut [u64]) {
        let mut top = 0;
        for d in x.iter_mut() {
            (*d, top) = (*d << 1 | top, *d >> 63);
        }
        self.once(x, top);
    }
    /// Subtracts the modulus if the number, with `top` as its next digit, is not smaller.
    #[inline(always)]
    fn once(&self, r: &mut [u64], top: u64) {
        let below = less(r, &self.m) & (top ^ 1);
        sub_if(r, &self.m, mask(below ^ 1));
    }
    /// `r = a · b / R`. One of the two has to be smaller than the modulus.
    #[inline(always)]
    pub fn mul_to(&self, r: &mut [u64], a: &[u64], b: &[u64]) {
        let n = self.m.len();
        let (r, b, m) = (&mut r[..n], &b[..n], &self.m[..n]);
        r.fill(0);
        let mut top = 0u64;
        for &x in a {
            let mut c = 0;
            for (t, &y) in r.iter_mut().zip(b) {
                (*t, c) = mac(x, y, *t, c);
            }
            let (t, over) = top.overflowing_add(c);
            let q = r[0].wrapping_mul(self.k);
            let mut c = mac(q, m[0], r[0], 0).1;
            for j in 1..n {
                (r[j - 1], c) = mac(q, m[j], r[j], c);
            }
            let s = t as u128 + c as u128;
            (r[n - 1], top) = (s as u64, over as u64 + (s >> 64) as u64);
        }
        self.once(r, top);
    }
    pub fn mul(&self, a: &[u64], b: &[u64]) -> Num {
        let mut r = vec![0; self.m.len()];
        self.mul_to(&mut r, a, b);
        r
    }
    #[inline(always)]
    pub fn add_to(&self, a: &mut [u64], b: &[u64]) {
        let c = add_if(a, b, !0);
        self.once(a, c);
    }
    #[inline(always)]
    pub fn sub_to(&self, a: &mut [u64], b: &[u64]) {
        let c = sub_if(a, b, !0);
        add_if(a, &self.m, mask(c));
    }
    /// Into Montgomery's form; `a` may be any number of this length.
    pub fn enter(&self, a: &[u64]) -> Num {
        self.mul(a, &self.rr)
    }
    pub fn leave(&self, a: &[u64]) -> Num {
        let mut one = vec![0; self.m.len()];
        one[0] = 1;
        self.mul(a, &one)
    }
    /// A number of up to twice the length, modulo this one. Not in Montgomery's form, before and after.
    pub fn reduce(&self, a: &[u64]) -> Num {
        let (lo, hi) = a.split_at(self.m.len().min(a.len()));
        let pad = |a: &[u64]| [a, &vec![0; self.m.len() - a.len()]].concat();
        let mut r = self.mul(&pad(lo), &self.one);
        self.add_to(&mut r, &self.enter(&pad(hi)));
        r
    }
    /// `a^e`, both secret, `a` in Montgomery's form.
    pub fn pow(&self, a: &[u64], e: &[u64]) -> Num {
        let n = self.m.len();
        let mut t = self.one.clone();
        for i in 1..16 {
            let x = self.mul(&t[(i - 1) * n..], a);
            t.extend_from_slice(&x);
        }
        let (mut r, mut s, mut x) = (self.one.clone(), vec![0; n], vec![0; n]);
        for d in e.iter().rev() {
            for w in (0..16).rev() {
                for _ in 0..2 {
                    self.mul_to(&mut s, &r, &r);
                    self.mul_to(&mut r, &s, &s);
                }
                pick(&mut x, &t, d >> (w * 4) & 15);
                self.mul_to(&mut s, &r, &x);
                std::mem::swap(&mut r, &mut s);
            }
        }
        r
    }
    /// The same with a public exponent.
    pub fn pow_public(&self, a: &[u64], e: u64) -> Num {
        let mut r = self.one.clone();
        for i in (0..64 - e.leading_zeros()).rev() {
            r = self.mul(&r, &r);
            if e >> i & 1 == 1 {
                r = self.mul(&r, a);
            }
        }
        r
    }
    /// `1 / a` in Montgomery's form, for a prime modulus.
    pub fn invert(&self, a: &[u64]) -> Num {
        let mut e = self.m.clone();
        sub(&mut e, &[2]);
        self.pow(a, &e)
    }
}

/// Takes entry `i` of a table by reading all of it.
#[inline(always)]
pub fn pick(r: &mut [u64], table: &[u64], i: u64) {
    r.fill(0);
    for (j, t) in table.chunks_exact(r.len()).enumerate() {
        let m = mask(1 ^ any(j as u64 ^ i));
        r.iter_mut().zip(t).for_each(|(a, b)| *a |= b & m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_numbers() {
        for m in [3, 5, 7, 17, 257, 3989, 65537] {
            let s = Small::new(m);
            for x in (0..70000).chain((1 << 33) - 70000..1 << 33) {
                assert_eq!(s.div(x), (x / m, x % m));
            }
            let mut a = [0x0123456789abcdef, 0xfedcba9876543210];
            let v = (a[1] as u128) << 64 | a[0] as u128;
            assert_eq!(s.rem(&a), (v % m as u128) as u64);
            s.divide(&mut a);
            assert_eq!((a[1] as u128) << 64 | a[0] as u128, v / m as u128);
        }
    }

    #[test]
    fn modular() {
        // Numbers that need every carry, against arithmetic with 128 bits.
        for m in [3u64, 5, 0xffff_ffff_ffff_ffc5, 0x8000_0000_0000_001d, 0x1_0000_000f, u64::MAX] {
            let f = Mod::new(&[m]);
            for a in [0, 1, 2, m - 1, m / 2, 0xdead_beef % m] {
                for b in [0, 1, m - 1, m / 2 + 1, 0x1234_5678_9abc % m] {
                    let (x, y) = (f.enter(&[a]), f.enter(&[b]));
                    let real = |v: u128| vec![(v % m as u128) as u64];
                    assert_eq!(f.leave(&f.mul(&x, &y)), real(a as u128 * b as u128));
                    let mut s = x.clone();
                    f.add_to(&mut s, &y);
                    assert_eq!(f.leave(&s), real(a as u128 + b as u128));
                    f.sub_to(&mut s, &y);
                    assert_eq!(s, x);
                    f.sub_to(&mut s, &y);
                    assert_eq!(f.leave(&s), real(a as u128 + m as u128 - b as u128));
                    assert_eq!(f.reduce(&[a, b]), real((b as u128) << 64 | a as u128));
                    assert_eq!(rem(&[a, b], &[m - 1])[0] as u128, ((b as u128) << 64 | a as u128) % (m - 1) as u128);
                }
                assert_eq!(f.pow(&f.enter(&[a]), &[77]), f.pow_public(&f.enter(&[a]), 77));
            }
        }
    }
}
