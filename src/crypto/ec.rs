//! Elliptic curves: P-256, P-384 and P-521 with formulas that have no special cases, and X25519.
//! `ring` has these too, but not for keys that come from outside, and not P-521.
use super::num::{add, any, from_be, is_zero, less, mask, pick, to_be, Mod, Num};
use super::random;
use ring::digest::{digest, Algorithm};

/// A coordinate, in Montgomery's form.
type El = [u64; 9];
/// X, Y and Z, one after the other: the point is (X/Z, Y/Z), and with Z = 0 the one at infinity.
type Point = [El; 3];

pub struct Curve {
    pub len: usize,
    n: usize,
    f: Mod,
    /// How many points there are, a prime.
    order: Mod,
    b: El,
    g: Point,
}

const CURVES: [(&str, usize, [&str; 5]); 3] = [
    ("P-256", 32, [
        "ffffffff00000001000000000000000000000000ffffffffffffffffffffffff",
        "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
        "5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604b",
        "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
        "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
    ]),
    ("P-384", 48, [
        "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff",
        "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
        "b3312fa7e23ee7e4988e056be3f82d19181d9c6efe8141120314088f5013875ac656398d8a2ed19d2a85c8edd3ec2aef",
        "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
        "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
    ]),
    ("P-521", 66, [
        "01ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "01fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e91386409",
        "0051953eb9618e1c9a1f929a21a0b68540eea2da725b99b315f3b8b489918ef109e156193951ec7e937b1652c0bd3bb1bf073573df883d2c34f1ef451fd46b503f00",
        "00c6858e06b70404e9cd9e3ecb662395b4429c648139053fb521f828af606b4d3dbaa14b5e77efe75928fe1dc127a2ffa8de3348b3c1856a429bf97e7e31c2e5bd66",
        "011839296a789a3bc0045c8a5fb42c7d1bd998f54449579b446817afbd17273e662c97ee72995ef42640c550b9013fad0761353c7086a272c24088be94769fd16650",
    ]),
];

fn el(n: &[u64]) -> El {
    let mut e = [0; 9];
    e[..n.len()].copy_from_slice(n);
    e
}

impl Curve {
    pub fn new(name: &str) -> Option<Curve> {
        let (_, len, c) = CURVES.iter().find(|c| c.0 == name)?;
        let n = len.div_ceil(8);
        let c = c.map(|t| from_be(&(0..*len).map(|i| u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<_>>(), n));
        let f = Mod::new(&c[0]);
        let at = |i: usize| el(&f.enter(&c[i]));
        let (b, g) = (at(2), [at(3), at(4), el(&f.one)]);
        Some(Curve { len: *len, n, order: Mod::new(&c[1]), f, b, g })
    }
    #[inline(always)]
    fn mul(&self, a: &El, b: &El) -> El {
        let mut r = [0; 9];
        self.f.mul_to(&mut r[..self.n], &a[..self.n], &b[..self.n]);
        r
    }
    #[inline(always)]
    fn plus(&self, a: &El, b: &El) -> El {
        let mut r = *a;
        self.f.add_to(&mut r[..self.n], &b[..self.n]);
        r
    }
    #[inline(always)]
    fn less(&self, a: &El, b: &El) -> El {
        let mut r = *a;
        self.f.sub_to(&mut r[..self.n], &b[..self.n]);
        r
    }
    /// The sum of any two points, also of one with itself: "Complete addition formulas for prime order elliptic
    /// curves" by Renes, Costello and Batina (2015), algorithm 4.
    fn add(&self, [x1, y1, z1]: &Point, [x2, y2, z2]: &Point) -> Point {
        let (mul, plus, less) = (|a: &El, b: &El| self.mul(a, b), |a: &El, b: &El| self.plus(a, b), |a: &El, b: &El| self.less(a, b));
        let triple = |a: &El| plus(&plus(a, a), a);
        let (xx, yy, zz) = (mul(x1, x2), mul(y1, y2), mul(z1, z2));
        let xy = less(&mul(&plus(x1, y1), &plus(x2, y2)), &plus(&xx, &yy));
        let yz = less(&mul(&plus(y1, z1), &plus(y2, z2)), &plus(&yy, &zz));
        let xz = less(&mul(&plus(x1, z1), &plus(x2, z2)), &plus(&xx, &zz));
        let t = triple(&less(&xz, &mul(&self.b, &zz)));
        let (lo, hi) = (less(&yy, &t), plus(&yy, &t));
        let z3 = triple(&zz);
        let u = triple(&less(&less(&mul(&self.b, &xz), &z3), &xx));
        let v = less(&triple(&xx), &z3);
        [
            less(&mul(&xy, &hi), &mul(&yz, &u)),
            plus(&mul(&hi, &lo), &mul(&v, &u)),
            plus(&mul(&yz, &lo), &mul(&xy, &v)),
        ]
    }
    /// `k · p` for a secret `k`.
    fn times(&self, k: &[u64], p: &Point) -> Point {
        let zero = [[0; 9], el(&self.f.one), [0; 9]];
        let mut t = vec![zero, *p];
        for i in 2..16 {
            t.push(self.add(&t[i - 1], p));
        }
        let t: Vec<u64> = t.iter().flatten().flatten().copied().collect();
        let mut r = zero;
        for d in k.iter().rev() {
            for w in (0..16).rev() {
                for _ in 0..4 {
                    r = self.add(&r, &r);
                }
                let mut q = [0; 27];
                pick(&mut q, &t, d >> (w * 4) & 15);
                r = self.add(&r, &[0, 9, 18].map(|i| q[i..i + 9].try_into().unwrap()));
            }
        }
        r
    }
    /// x and y as numbers; nothing for infinity.
    fn affine(&self, p: &Point) -> Option<(Num, Num)> {
        let z = self.f.invert(&p[2][..self.n]);
        let get = |a: &El| self.f.leave(&self.f.mul(&a[..self.n], &z));
        (is_zero(&p[2]) == 0).then(|| (get(&p[0]), get(&p[1])))
    }
    fn write(&self, p: &Point) -> Option<Vec<u8>> {
        let (x, y) = self.affine(p)?;
        Some([&[4], &to_be(&x, self.len)[..], &to_be(&y, self.len)].concat())
    }
    /// A public key: a point that is really on the curve, perhaps with only a sign for y. Everything here is public.
    fn read(&self, b: &[u8]) -> Option<Point> {
        let (f, n) = (&self.f, self.n);
        let num = |b: &[u8]| Some(from_be(b, n)).filter(|x| less(x, &f.m) == 1).map(|x| el(&f.enter(&x)));
        let (&kind, xy) = b.split_first()?;
        let short = kind == 2 || kind == 3;
        if !(kind == 4 || short) || xy.len() != if short { self.len } else { 2 * self.len } {
            return None;
        }
        let x = num(&xy[..self.len])?;
        // y² = x³ - 3x + b
        let one = el(&f.one);
        let three = self.plus(&self.plus(&one, &one), &one);
        let right = self.plus(&self.mul(&self.less(&self.mul(&x, &x), &three), &x), &self.b);
        let y = if short {
            // These primes are one less than a multiple of four, so the root is a power: (p + 1) / 4.
            let mut e = f.m.clone();
            add(&mut e, &[1]);
            let e: Num = (0..n).map(|i| e[i] >> 2 | e.get(i + 1).unwrap_or(&0) << 62).collect();
            let y = f.pow(&right[..n], &e);
            let odd = f.leave(&y)[0] & 1 == 1;
            let mut y = el(&y);
            if odd != (kind == 3) {
                y = self.less(&[0; 9], &y);
            }
            y
        } else {
            num(&xy[self.len..])?
        };
        (self.mul(&y, &y) == right).then_some([x, y, one])
    }
    /// The same, with y.
    pub fn valid(&self, public: &[u8]) -> Option<Vec<u8>> {
        self.write(&self.read(public)?)
    }
    /// A private key: a number from 1 up to the order.
    fn scalar(&self, b: &[u8]) -> Option<Num> {
        let d = from_be(b, self.n);
        (b.len() == self.len && is_zero(&d) == 0 && less(&d, &self.order.m) == 1).then_some(d)
    }
    fn new_scalar(&self) -> Num {
        let top = 0xff >> (self.len * 8 - super::num::bits(&self.order.m));
        loop {
            let mut b = random(self.len);
            b[0] &= top;
            if let Some(d) = self.scalar(&b) {
                return d;
            }
        }
    }

    pub fn make(&self) -> Vec<u8> {
        to_be(&self.new_scalar(), self.len)
    }
    pub fn public(&self, private: &[u8]) -> Option<Vec<u8>> {
        self.write(&self.times(&self.scalar(private)?, &self.g))
    }
    /// ECDH: x of the product.
    pub fn agree(&self, private: &[u8], public: &[u8]) -> Option<Vec<u8>> {
        let (x, _) = self.affine(&self.times(&self.scalar(private)?, &self.read(public)?))?;
        Some(to_be(&x, self.len))
    }

    /// The leftmost bits of a digest, as a number below the order, in Montgomery's form.
    fn hashed(&self, h: &'static Algorithm, data: &[u8]) -> Num {
        let d = digest(h, data);
        // The order of P-521 is longer than any digest, those of the others are whole bytes.
        let d = d.as_ref();
        self.order.enter(&from_be(&d[..d.len().min(self.len)], self.n))
    }
    /// ECDSA; r and s, one after the other.
    pub fn sign(&self, private: &[u8], h: &'static Algorithm, data: &[u8]) -> Option<Vec<u8>> {
        let (o, d, z) = (&self.order, self.scalar(private)?, self.hashed(h, data));
        loop {
            let k = self.new_scalar();
            let r = o.enter(&self.affine(&self.times(&k, &self.g))?.0);
            // (z + r·d) / k
            let mut s = o.mul(&r, &o.enter(&d));
            o.add_to(&mut s, &z);
            let s = o.leave(&o.mul(&s, &o.invert(&o.enter(&k))));
            if is_zero(&r) | is_zero(&s) == 0 {
                return Some([to_be(&o.leave(&r), self.len), to_be(&s, self.len)].concat());
            }
        }
    }
    pub fn verify(&self, public: &[u8], h: &'static Algorithm, data: &[u8], sig: &[u8]) -> Option<()> {
        let (o, p) = (&self.order, self.read(public)?);
        if sig.len() != 2 * self.len {
            return None;
        }
        let (r, s) = (self.scalar(&sig[..self.len])?, self.scalar(&sig[self.len..])?);
        let w = o.invert(&o.enter(&s));
        let (a, b) = (o.leave(&o.mul(&self.hashed(h, data), &w)), o.leave(&o.mul(&o.enter(&r), &w)));
        let (x, _) = self.affine(&self.add(&self.times(&a, &self.g), &self.times(&b, &p)))?;
        (o.reduce(&x) == r).then_some(())
    }
}

// ---------------------------------------------------------------- X25519 (RFC 7748)

/// `k · u` on Curve25519; the numbers are little-endian here.
fn ladder(k: &[u8; 32], u: &[u8; 32]) -> [u8; 32] {
    let num = |b: &[u8; 32]| b.iter().rev().copied().collect::<Vec<u8>>();
    let f = Mod::new(&[!0 - 18, !0, !0, !0 >> 1]);
    let mut u = from_be(&num(u), 4);
    u[3] &= !0 >> 1;
    let x1 = f.enter(&u);
    let a24 = f.enter(&[121665, 0, 0, 0]);
    let mut k = from_be(&num(k), 4);
    (k[0], k[3]) = (k[0] & !7, k[3] & !0 >> 1 | 1 << 62);
    let (mut x2, mut z2, mut x3, mut z3) = (f.one.clone(), vec![0; 4], x1.clone(), f.one.clone());
    let plus = |a: &Num, b: &Num| { let mut r = a.clone(); f.add_to(&mut r, b); r };
    let minus = |a: &Num, b: &Num| { let mut r = a.clone(); f.sub_to(&mut r, b); r };
    let sq = |a: Num| f.mul(&a, &a);
    let swap = |m: u64, a: &mut Num, b: &mut Num| a.iter_mut().zip(b).for_each(|(a, b)| { let t = (*a ^ *b) & m; *a ^= t; *b ^= t; });
    let mut last = 0;
    for i in (0..255).rev() {
        let bit = k[i / 64] >> (i % 64) & 1;
        let m = mask(last ^ bit);
        swap(m, &mut x2, &mut x3);
        swap(m, &mut z2, &mut z3);
        last = bit;
        let (a, b) = (plus(&x2, &z2), minus(&x2, &z2));
        let (da, cb) = (f.mul(&minus(&x3, &z3), &a), f.mul(&plus(&x3, &z3), &b));
        let (aa, bb) = (sq(a), sq(b));
        let e = minus(&aa, &bb);
        x3 = sq(plus(&da, &cb));
        z3 = f.mul(&x1, &sq(minus(&da, &cb)));
        x2 = f.mul(&aa, &bb);
        z2 = f.mul(&e, &plus(&aa, &f.mul(&a24, &e)));
    }
    let m = mask(last);
    swap(m, &mut x2, &mut x3);
    swap(m, &mut z2, &mut z3);
    let mut r: [u8; 32] = to_be(&f.leave(&f.mul(&x2, &f.invert(&z2))), 32).try_into().unwrap();
    r.reverse();
    r
}
pub fn x25519_public(k: &[u8]) -> Option<Vec<u8>> {
    let mut nine = [0; 32];
    nine[0] = 9;
    Some(ladder(k.try_into().ok()?, &nine).to_vec())
}
/// Nothing for the few public keys that give everybody the same secret.
pub fn x25519(k: &[u8], u: &[u8]) -> Option<Vec<u8>> {
    let r = ladder(k.try_into().ok()?, u.try_into().ok()?);
    (any(r.iter().fold(0, |s, b| s | *b as u64)) == 1).then(|| r.to_vec())
}

#[cfg(test)]
mod tests {
    use super::super::{hash, tests::hex};
    use super::*;
    use ring::agreement;
    use ring::rand::SystemRandom;
    use ring::signature::{self, KeyPair};

    #[test]
    fn curves() {
        for (name, _, [_, order, ..]) in CURVES {
            let c = Curve::new(name).unwrap();
            let g = c.write(&c.g).unwrap();
            assert_eq!(c.valid(&g), Some(g.clone()));
            let sign = 2 + (g[2 * c.len] & 1);
            assert_eq!(c.valid(&[&[sign], &g[1..=c.len]].concat()), Some(g.clone()));
            assert_eq!(c.valid(&[&[sign ^ 1], &g[1..=c.len]].concat()), c.public(&{ let mut n = hex(order); *n.last_mut().unwrap() -= 1; n }));
            // Half of all numbers are not the x of anything.
            assert!((1..60).filter(|x| { let mut b = vec![0; 1 + c.len]; (b[0], b[c.len]) = (2, *x); c.valid(&b).is_none() }).count().abs_diff(30) < 20);
            let n = hex(order);
            let edge = |by: u8| { let mut n = n.clone(); *n.last_mut().unwrap() -= by; n };
            // One less than the order gives the same point upside down.
            let last = c.public(&edge(1)).unwrap();
            assert_eq!((&last[..=c.len], last == g), (&g[..=c.len], false));
            assert_eq!(c.public(&n), None);
            assert_eq!(c.public(&vec![0; c.len]), None);
            assert!(c.affine(&c.times(&from_be(&n, c.n), &c.g)).is_none());
            // Adding the ends up: (n - 2)·G + G = -G, and 2·G + G = G + 2·G.
            let two = c.add(&c.g, &c.g);
            assert_eq!(c.write(&c.add(&two, &c.g)), c.write(&c.add(&c.g, &two)));
            assert_eq!(c.write(&c.add(&c.times(&from_be(&edge(2), c.n), &c.g), &c.g)).unwrap(), last);
            // Points that are not on the curve, too long numbers, wrong lengths.
            let mut bad = g.clone();
            bad[c.len + 9] ^= 1;
            assert!([&bad[..], &g[..g.len() - 1], &[], &[0], &g[1..]].iter().all(|b| c.valid(b).is_none()));
            let mut far = vec![4; 1 + 2 * c.len];
            far[1..].fill(0xff);
            assert!(c.valid(&far).is_none());
            let (a, b) = (c.make(), c.make());
            assert_eq!(c.agree(&a, &c.public(&b).unwrap()).unwrap(), c.agree(&b, &c.public(&a).unwrap()).unwrap());
            for h in ["SHA-1", "SHA-256", "SHA-384", "SHA-512"].map(|h| hash(h).unwrap()) {
                let (p, s) = (c.public(&a).unwrap(), c.sign(&a, h, b"text").unwrap());
                assert!(c.verify(&p, h, b"text", &s).is_some());
                assert!(c.verify(&p, h, b"Text", &s).is_none());
                assert!(c.verify(&c.public(&b).unwrap(), h, b"text", &s).is_none());
                assert!(c.verify(&p, h, b"text", &vec![0; s.len()]).is_none());
                assert!(c.verify(&p, h, b"text", &[&s[..c.len], &n].concat()).is_none());
            }
        }
    }

    /// Both ways against `ring`, for what it can do.
    #[test]
    fn like_ring() {
        let rng = SystemRandom::new();
        for (name, sign, verify, dh, h) in [
            ("P-256", &signature::ECDSA_P256_SHA256_FIXED_SIGNING, &signature::ECDSA_P256_SHA256_FIXED, &agreement::ECDH_P256, "SHA-256"),
            ("P-384", &signature::ECDSA_P384_SHA384_FIXED_SIGNING, &signature::ECDSA_P384_SHA384_FIXED, &agreement::ECDH_P384, "SHA-384"),
        ] {
            let c = Curve::new(name).unwrap();
            for _ in 0..4 {
                let d = c.make();
                let p = c.public(&d).unwrap();
                let k = signature::EcdsaKeyPair::from_private_key_and_public_key(sign, &d, &p, &rng).unwrap();
                assert_eq!(k.public_key().as_ref(), p);
                let s = k.sign(&rng, b"abc").unwrap();
                assert!(c.verify(&p, hash(h).unwrap(), b"abc", s.as_ref()).is_some());
                let s = c.sign(&d, hash(h).unwrap(), b"abc").unwrap();
                signature::UnparsedPublicKey::new(verify, &p).verify(b"abc", &s).unwrap();
                let e = agreement::EphemeralPrivateKey::generate(dh, &rng).unwrap();
                let ours = c.agree(&d, e.compute_public_key().unwrap().as_ref()).unwrap();
                agreement::agree_ephemeral(e, &agreement::UnparsedPublicKey::new(dh, &p), |s| assert_eq!(s, ours)).unwrap();
            }
        }
        for _ in 0..4 {
            let d = random(32);
            let e = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &rng).unwrap();
            let ours = x25519(&d, e.compute_public_key().unwrap().as_ref()).unwrap();
            agreement::agree_ephemeral(e, &agreement::UnparsedPublicKey::new(&agreement::X25519, x25519_public(&d).unwrap()), |s| assert_eq!(s, ours)).unwrap();
        }
    }

    #[test]
    fn known_answers() {
        // RFC 7748, 5.2 and 6.1.
        let x = |k: &str, u: &str| x25519(&hex(k), &hex(u));
        assert_eq!(x("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4", "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c"), Some(hex("c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552")));
        assert_eq!(x("4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d", "e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493"), Some(hex("95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957")));
        let (a, b) = (hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"), hex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb"));
        let (pa, pb) = (x25519_public(&a).unwrap(), x25519_public(&b).unwrap());
        assert_eq!(pa, hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"));
        assert_eq!(pb, hex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"));
        assert_eq!(x25519(&a, &pb), Some(hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742")));
        assert_eq!(x25519(&b, &pa), x25519(&a, &pb));
        // Points of a small order, and numbers above the prime.
        let mut p = [0xff; 32];
        (p[0], p[31]) = (0xed, 0x7f);
        assert_eq!(x25519(&[7; 32], &[0; 32]), None);
        assert_eq!(x25519(&[7; 32], &p), None);
        p[0] += 1;
        assert_eq!(x25519(&[7; 32], &p), None);
        p[0] += 8;
        assert_eq!(x25519(&[7; 32], &p), x25519_public(&[7; 32]));
    }
}
