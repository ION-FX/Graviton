//! AES for what `ring` does not offer: CBC, CTR, key wrapping, keys of 192 bits, and GCM with an IV of any
//! length. With the instructions of the processor where there are some, else with 128 bytes at a time as
//! eight numbers of 128 bits, one for each bit of a byte: no table is ever read at a secret place.
use super::num::{any, mask};

type Block = [u8; 16];
/// Bit i of every byte in number i.
type Planes = [u128; 8];

pub struct Aes {
    /// The keys of the rounds, for each direction.
    keys: Vec<Block>,
    back: Vec<Block>,
    planes: Vec<Planes>,
    /// Whether the processor can do it.
    fast: bool,
}

/// Turns eight bytes, a square of bits, on its diagonal.
fn turn(mut x: u64) -> u64 {
    for (s, m) in [(7, 0x00aa00aa00aa00aa), (14, 0x0000cccc0000cccc), (28, 0x00000000f0f0f0f0)] {
        let t = (x ^ x >> s) & m;
        x ^= t ^ t << s;
    }
    x
}
fn to_planes(b: &[Block]) -> Planes {
    let mut p = [0; 8];
    for (i, c) in b.iter().flat_map(|b| b.chunks_exact(8)).enumerate() {
        let t = turn(u64::from_le_bytes(c.try_into().unwrap()));
        p.iter_mut().enumerate().for_each(|(j, p)| *p |= ((t >> (8 * j) & 0xff) as u128) << (8 * i));
    }
    p
}
fn from_planes(p: &Planes, b: &mut [Block]) {
    for (i, c) in b.iter_mut().flat_map(|b| b.chunks_exact_mut(8)).enumerate() {
        let t = p.iter().enumerate().fold(0, |t, (j, p)| t | ((p >> (8 * i)) as u64 & 0xff) << (8 * j));
        c.copy_from_slice(&turn(t).to_le_bytes());
    }
}

/// The S-box as 115 gates, by Boyar and Peralta: "A new combinational logic minimization technique
/// with applications to cryptology" (2009). x0 and s0 are the high bits.
fn sbox(q: &mut Planes) {
    let [x7, x6, x5, x4, x3, x2, x1, x0] = *q;
    let (y14, y13, y9, y8) = (x3 ^ x5, x0 ^ x6, x0 ^ x3, x0 ^ x5);
    let t0 = x1 ^ x2;
    let y1 = t0 ^ x7;
    let (y4, y12, y2, y5) = (y1 ^ x3, y13 ^ y14, y1 ^ x0, y1 ^ x6);
    let (y3, t1) = (y5 ^ y8, x4 ^ y12);
    let (y15, y20) = (t1 ^ x5, t1 ^ x1);
    let (y6, y10, y11) = (y15 ^ x7, y15 ^ t0, y20 ^ y9);
    let (y7, y17, y19, y16) = (x7 ^ y11, y10 ^ y11, y10 ^ y8, t0 ^ y11);
    let (y21, y18) = (y13 ^ y16, x0 ^ y16);

    let (t2, t7, t12) = (y12 & y15, y13 & y16, y9 & y11);
    let (t4, t6) = (y3 & y6 ^ t2, y4 & x7 ^ t2);
    let (t9, t11) = (y5 & y1 ^ t7, y2 & y7 ^ t7);
    let (t14, t16) = (y14 & y17 ^ t12, y8 & y10 ^ t12);
    let (t21, t22, t23, t24) = (t4 ^ t14 ^ y20, t6 ^ t16 ^ y19, t9 ^ t14 ^ y21, t11 ^ t16 ^ y18);
    let (t25, t26) = (t21 ^ t22, t21 & t23);
    let t27 = t24 ^ t26;
    let t29 = t25 & t27 ^ t22;
    let t33 = (t22 ^ t26) & (t23 ^ t24) ^ t24;
    let t36 = t24 & (t27 ^ t33);
    let t37 = t36 ^ t23 ^ t33;
    let t40 = t25 ^ t29 & (t27 ^ t36);
    let (t41, t42, t43, t44) = (t40 ^ t37, t29 ^ t33, t29 ^ t40, t33 ^ t37);
    let t45 = t42 ^ t41;
    let z = [
        t44 & y15, t37 & y6, t33 & x7, t43 & y16, t40 & y1, t29 & y7, t42 & y11, t45 & y17, t41 & y10,
        t44 & y12, t37 & y3, t33 & y4, t43 & y13, t40 & y5, t29 & y2, t42 & y9, t45 & y14, t41 & y8,
    ];

    let (t46, t48, t53, t54) = (z[15] ^ z[16], z[5] ^ z[13], z[0] ^ z[3], z[6] ^ z[7]);
    let (t57, t58, t59) = (z[2] ^ z[12] ^ t53, z[4] ^ t46, z[3] ^ t54);
    let (t60, t61, t62, t63, t64) = (t46 ^ t57, z[14] ^ t57, z[7] ^ z[8] ^ t58, z[9] ^ z[10] ^ t58, z[4] ^ t59);
    let (t65, t66) = (t61 ^ t62, z[1] ^ t63);
    let (s0, s3) = (t59 ^ t63, t53 ^ t66);
    *q = [t48 ^ !t60, z[12] ^ t48 ^ !t62, z[10] ^ z[11] ^ t65, z[2] ^ z[5] ^ t66, s3, z[16] ^ z[17] ^ !(t64 ^ t65), t64 ^ !s3, s0];
}
/// The S-box backwards: its last step undone, which is also its first one, on both sides.
fn unbox(q: &mut Planes) {
    let undo = |q: &mut Planes| {
        let p = [!q[0], !q[1], q[2], q[3], q[4], !q[5], !q[6], q[7]];
        *q = std::array::from_fn(|i| p[(i + 2) % 8] ^ p[(i + 5) % 8] ^ p[(i + 7) % 8]);
    };
    undo(q);
    sbox(q);
    undo(q);
}

/// Every group of four bits, a column, or of sixteen, a block, with the same pattern.
const fn all4(m: u128) -> u128 {
    m * 0x11111111_11111111_11111111_11111111
}
const fn all16(m: u128) -> u128 {
    m * 0x00010001_00010001_00010001_00010001
}
/// Row r moves by r columns.
fn rows(q: &mut Planes, back: bool) {
    for p in q {
        let x = *p;
        *p = (0..4).fold(0, |s, r| {
            let by = if back { (4 - r) % 4 } else { r } * 4;
            let (row, low) = (x & all16(0x1111 << r), all16((1 << (16 - by)) - 1));
            s | row >> by & low | if by > 0 { row << (16 - by) & !low } else { 0 }
        });
    }
}
fn down(x: u128, n: u32) -> u128 {
    let low = all4((1 << (4 - n)) - 1);
    x >> n & low | x << (4 - n) & !low
}
/// Twice of every byte, in the field of AES.
fn double(t: &Planes) -> Planes {
    [t[7], t[0] ^ t[7], t[1], t[2] ^ t[7], t[3] ^ t[7], t[4], t[5], t[6]]
}
fn columns(q: &mut Planes) {
    let t = q.map(|x| x ^ down(x, 1));
    let d = double(&t);
    *q = std::array::from_fn(|i| d[i] ^ down(q[i], 1) ^ down(t[i], 2));
}
fn uncolumns(q: &mut Planes) {
    let f = double(&double(&q.map(|x| x ^ down(x, 2))));
    q.iter_mut().zip(f).for_each(|(a, b)| *a ^= b);
    columns(q);
}
fn mix(q: &mut Planes, k: &Planes) {
    q.iter_mut().zip(k).for_each(|(a, b)| *a ^= b);
}

#[cfg(target_arch = "x86_64")]
mod chip {
    use super::Block;
    use std::arch::x86_64::*;

    pub fn there() -> bool {
        is_x86_feature_detected!("aes") && is_x86_feature_detected!("pclmulqdq")
    }
    #[target_feature(enable = "aes")]
    fn load(b: &Block) -> __m128i {
        // SAFETY: sixteen bytes, at any address.
        unsafe { _mm_loadu_si128(b.as_ptr().cast()) }
    }
    #[target_feature(enable = "aes")]
    fn store(b: &mut Block, x: __m128i) {
        // SAFETY: as above.
        unsafe { _mm_storeu_si128(b.as_mut_ptr().cast(), x) }
    }
    /// Up to eight blocks at once, so that none waits for the one before.
    #[target_feature(enable = "aes")]
    pub fn encrypt(keys: &[Block], b: &mut [Block]) {
        let (first, rest) = keys.split_first().unwrap();
        let (last, rest) = rest.split_last().unwrap();
        for b in b.chunks_mut(8) {
            let mut x = [load(first); 8];
            x.iter_mut().zip(&*b).for_each(|(x, b)| *x = _mm_xor_si128(*x, load(b)));
            for k in rest {
                let k = load(k);
                x.iter_mut().for_each(|x| *x = _mm_aesenc_si128(*x, k));
            }
            b.iter_mut().zip(x).for_each(|(b, x)| store(b, _mm_aesenclast_si128(x, load(last))));
        }
    }
    #[target_feature(enable = "aes")]
    pub fn decrypt(keys: &[Block], b: &mut [Block]) {
        let (first, rest) = keys.split_first().unwrap();
        let (last, rest) = rest.split_last().unwrap();
        for b in b.chunks_mut(8) {
            let mut x = [load(first); 8];
            x.iter_mut().zip(&*b).for_each(|(x, b)| *x = _mm_xor_si128(*x, load(b)));
            for k in rest {
                let k = load(k);
                x.iter_mut().for_each(|x| *x = _mm_aesdec_si128(*x, k));
            }
            b.iter_mut().zip(x).for_each(|(b, x)| store(b, _mm_aesdeclast_si128(x, load(last))));
        }
    }
    /// The keys for decrypting.
    #[target_feature(enable = "aes")]
    pub fn turned(keys: &[Block]) -> Vec<Block> {
        let mut r: Vec<Block> = keys.iter().rev().copied().collect();
        let n = r.len();
        r[1..n - 1].iter_mut().for_each(|k| store(k, _mm_aesimc_si128(load(k))));
        r
    }
    #[target_feature(enable = "pclmulqdq")]
    #[inline]
    pub fn times(a: u64, b: u64) -> u128 {
        let r = _mm_clmulepi64_si128(_mm_set_epi64x(0, a as i64), _mm_set_epi64x(0, b as i64), 0);
        // SAFETY: both are sixteen bytes without a meaning.
        unsafe { std::mem::transmute(r) }
    }
}
#[cfg(not(target_arch = "x86_64"))]
mod chip {
    use super::Block;
    pub fn there() -> bool {
        false
    }
    pub unsafe fn encrypt(_: &[Block], _: &mut [Block]) {}
    pub unsafe fn decrypt(_: &[Block], _: &mut [Block]) {}
    pub unsafe fn turned(_: &[Block]) -> Vec<Block> {
        vec![]
    }
    pub unsafe fn times(_: u64, _: u64) -> u128 {
        0
    }
}

impl Aes {
    /// For a key of 16, 24 or 32 bytes.
    pub fn new(key: &[u8]) -> Option<Aes> {
        Aes::with(key, chip::there())
    }
    fn with(key: &[u8], fast: bool) -> Option<Aes> {
        if ![16, 24, 32].contains(&key.len()) {
            return None;
        }
        let n = key.len() / 4;
        let mut w: Vec<[u8; 4]> = key.chunks_exact(4).map(|c| c.try_into().unwrap()).collect();
        let mut round = 1u8;
        for i in n..4 * (n + 7) {
            let mut t = w[i - 1];
            if i % n == 0 || n == 8 && i % n == 4 {
                let mut b = [0; 16];
                b[..4].copy_from_slice(&t);
                let mut p = to_planes(&[b]);
                sbox(&mut p);
                from_planes(&p, std::slice::from_mut(&mut b));
                t = b[..4].try_into().unwrap();
            }
            if i % n == 0 {
                t.rotate_left(1);
                t[0] ^= round;
                round = round << 1 ^ if round > 127 { 0x1b } else { 0 };
            }
            w.push(std::array::from_fn(|j| w[i - n][j] ^ t[j]));
        }
        let keys: Vec<Block> = w.chunks_exact(4).map(|c| c.concat().try_into().unwrap()).collect();
        // SAFETY: the processor has been asked for them.
        let back = if fast { unsafe { chip::turned(&keys) } } else { vec![] };
        let planes = if fast { vec![] } else { keys.iter().map(|k| to_planes(&[*k; 8])).collect() };
        Some(Aes { keys, back, planes, fast })
    }
    fn encrypt(&self, b: &mut [Block]) {
        if self.fast {
            // SAFETY: the processor has been asked for them.
            return unsafe { chip::encrypt(&self.keys, b) };
        }
        let (last, rest) = self.planes.split_last().unwrap();
        for b in b.chunks_mut(8) {
            let mut q = to_planes(b);
            mix(&mut q, &rest[0]);
            for k in &rest[1..] {
                sbox(&mut q);
                rows(&mut q, false);
                columns(&mut q);
                mix(&mut q, k);
            }
            sbox(&mut q);
            rows(&mut q, false);
            mix(&mut q, last);
            from_planes(&q, b);
        }
    }
    fn decrypt(&self, b: &mut [Block]) {
        if self.fast {
            // SAFETY: the processor has been asked for them.
            return unsafe { chip::decrypt(&self.back, b) };
        }
        let (last, rest) = self.planes.split_last().unwrap();
        for b in b.chunks_mut(8) {
            let mut q = to_planes(b);
            mix(&mut q, last);
            rows(&mut q, true);
            unbox(&mut q);
            for k in rest[1..].iter().rev() {
                mix(&mut q, k);
                uncolumns(&mut q);
                rows(&mut q, true);
                unbox(&mut q);
            }
            mix(&mut q, &rest[0]);
            from_planes(&q, b);
        }
    }

    /// Counter mode in place, there and back. The lowest `len` bits of the counter count.
    pub fn ctr(&self, counter: &Block, len: u32, data: &mut [u8]) {
        let low = if len == 128 { !0 } else { (1u128 << len) - 1 };
        let start = u128::from_be_bytes(*counter);
        let mut pad = [[0; 16]; 64];
        for (i, c) in data.chunks_mut(16 * 64).enumerate() {
            for (j, p) in pad.iter_mut().enumerate() {
                let n = start.wrapping_add((i * 64 + j) as u128);
                *p = (start & !low | n & low).to_be_bytes();
            }
            self.encrypt(&mut pad[..c.len().div_ceil(16)]);
            c.iter_mut().zip(pad.as_flattened()).for_each(|(a, b)| *a ^= b);
        }
    }

    pub fn cbc_encrypt(&self, iv: &Block, mut data: Vec<u8>) -> Vec<u8> {
        let pad = 16 - data.len() % 16;
        data.resize(data.len() + pad, pad as u8);
        let mut last = [*iv];
        for c in data.as_chunks_mut::<16>().0 {
            last[0].iter_mut().zip(&*c).for_each(|(a, b)| *a ^= b);
            self.encrypt(&mut last);
            *c = last[0];
        }
        data
    }
    pub fn cbc_decrypt(&self, iv: &Block, mut data: Vec<u8>) -> Option<Vec<u8>> {
        if data.is_empty() || data.len() % 16 != 0 {
            return None;
        }
        let mut last = *iv;
        for c in data.as_chunks_mut::<16>().0.chunks_mut(64) {
            let mut old = [[0; 16]; 64];
            old[..c.len()].copy_from_slice(c);
            self.decrypt(c);
            for (c, o) in c.iter_mut().zip(old) {
                c.iter_mut().zip(last).for_each(|(a, b)| *a ^= b);
                last = o;
            }
        }
        // How the padding is wrong stays a secret.
        let pad = *data.last().unwrap() as u64;
        let mut bad = any(pad >> 5) | any(pad & 16 & mask(any(pad & 15))) | 1 ^ any(pad);
        for (i, &b) in data.iter().rev().take(16).enumerate() {
            // Ones for the bytes that belong to it: i < pad.
            let of = mask((i as u64).wrapping_sub(pad) >> 63);
            bad |= any((b as u64 ^ pad) & of);
        }
        if bad != 0 {
            return None;
        }
        data.truncate(data.len() - pad as usize);
        Some(data)
    }

    /// Wrapping of keys (RFC 3394).
    pub fn wrap(&self, key: &[u8]) -> Option<Vec<u8>> {
        if key.len() < 16 || key.len() % 8 != 0 {
            return None;
        }
        let mut r = [&[0xa6; 8], key].concat();
        let n = key.len() / 8;
        for t in 0..6 * n {
            let at = (t % n + 1) * 8;
            let mut b: [Block; 1] = [[&r[..8], &r[at..at + 8]].concat().try_into().unwrap()];
            self.encrypt(&mut b);
            r[at..at + 8].copy_from_slice(&b[0][8..]);
            let a = u64::from_be_bytes(b[0][..8].try_into().unwrap()) ^ (t as u64 + 1);
            r[..8].copy_from_slice(&a.to_be_bytes());
        }
        Some(r)
    }
    pub fn unwrap(&self, data: &[u8]) -> Option<Vec<u8>> {
        if data.len() < 24 || data.len() % 8 != 0 {
            return None;
        }
        let mut r = data.to_vec();
        let n = data.len() / 8 - 1;
        for t in (0..6 * n).rev() {
            let at = (t % n + 1) * 8;
            let a = u64::from_be_bytes(r[..8].try_into().unwrap()) ^ (t as u64 + 1);
            let mut b: [Block; 1] = [[&a.to_be_bytes(), &r[at..at + 8]].concat().try_into().unwrap()];
            self.decrypt(&mut b);
            r[..8].copy_from_slice(&b[0][..8]);
            r[at..at + 8].copy_from_slice(&b[0][8..]);
        }
        let key = r.split_off(8);
        same_bytes(&r, &[0xa6; 8]).then_some(key)
    }

    fn gcm(&self, iv: &[u8]) -> (Ghash, Block) {
        let mut h = [[0; 16]];
        self.encrypt(&mut h);
        let mut g = Ghash { h: u128::from_be_bytes(h[0]), y: 0, fast: self.fast };
        let first = if let Ok(iv) = <[u8; 12]>::try_from(iv) {
            u128::from_be_bytes([&iv[..], &[0, 0, 0, 1]].concat().try_into().unwrap())
        } else {
            g.feed(iv);
            g.block(iv.len() as u128 * 8);
            std::mem::take(&mut g.y)
        };
        (g, first.to_be_bytes())
    }
    fn tag(&self, (mut g, first): (Ghash, Block), aad: &[u8], data: &[u8]) -> Block {
        g.feed(aad);
        g.feed(data);
        g.block((aad.len() as u128 * 8) << 64 | data.len() as u128 * 8);
        let mut t = g.y.to_be_bytes();
        self.ctr(&first, 32, &mut t);
        t
    }
    fn after(first: Block) -> Block {
        let n = u128::from_be_bytes(first);
        (n & !0xffff_ffff | (n as u32).wrapping_add(1) as u128).to_be_bytes()
    }
    /// Encrypts in place and returns the tag.
    pub fn seal(&self, iv: &[u8], aad: &[u8], data: &mut [u8]) -> Block {
        let g = self.gcm(iv);
        self.ctr(&Aes::after(g.1), 32, data);
        self.tag(g, aad, data)
    }
    /// Decrypts in place, if the tag, which may be a short one, is right.
    pub fn open(&self, iv: &[u8], aad: &[u8], data: &mut [u8], tag: &[u8]) -> bool {
        let g = self.gcm(iv);
        let first = g.1;
        let ok = same_bytes(&self.tag(g, aad, data)[..tag.len().min(16)], tag);
        if ok {
            self.ctr(&Aes::after(first), 32, data);
        }
        ok
    }
}

/// Compares without telling where the difference is.
pub fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && any(a.iter().zip(b).fold(0, |s, (a, b)| s | (a ^ b) as u64)) == 0
}

/// The sum that GCM makes of everything: a polynomial over GF(2^128) with the value `h`.
struct Ghash {
    h: u128,
    y: u128,
    fast: bool,
}
impl Ghash {
    fn feed(&mut self, data: &[u8]) {
        if self.fast {
            // SAFETY: the processor has been asked for them.
            return unsafe { self.feed_fast(data) };
        }
        self.all(data, times)
    }
    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "pclmulqdq"))]
    unsafe fn feed_fast(&mut self, data: &[u8]) {
        self.all(data, |a, b| chip::times(a, b))
    }
    #[inline(always)]
    fn all(&mut self, data: &[u8], times: impl Fn(u64, u64) -> u128) {
        for c in data.chunks(16) {
            let mut b = [0; 16];
            b[..c.len()].copy_from_slice(c);
            self.y = product(self.y ^ u128::from_be_bytes(b), self.h, &times);
        }
    }
    fn block(&mut self, b: u128) {
        self.feed(&b.to_be_bytes())
    }
}
/// The bits of these numbers stand for powers of x from the top down.
#[inline(always)]
fn product(a: u128, b: u128, times: impl Fn(u64, u64) -> u128) -> u128 {
    let ((a1, a0), (b1, b0)) = (((a >> 64) as u64, a as u64), ((b >> 64) as u64, b as u64));
    let (lo, hi) = (times(a0, b0), times(a1, b1));
    let mid = times(a0 ^ a1, b0 ^ b1) ^ lo ^ hi;
    // A product of numbers that are written backwards is one place short.
    let (lo, hi) = (lo ^ mid << 64, hi ^ mid >> 64);
    let (hi, lo) = (hi << 1 | lo >> 127, lo << 1);
    // x^128 = x^7 + x^2 + x + 1, and once more for the few bits that this shifts out at the end.
    let l = lo ^ lo << 127 ^ lo << 126 ^ lo << 121;
    hi ^ l ^ l >> 1 ^ l >> 2 ^ l >> 7
}
/// A product without carries. With three empty bits between any two, what multiplying carries over
/// does not reach the next one that counts.
fn times(a: u64, b: u64) -> u128 {
    let half = |a: u64, b: u64| {
        let part = |x: u64, i: u32| x & 0x1111111111111111 << i;
        (0..4).fold(0, |s, i| s ^ part((0..4).fold(0, |s, j| s ^ part(a, j).wrapping_mul(part(b, (4 + i - j) % 4))), i))
    };
    half(a, b) as u128 | (half(a.reverse_bits(), b.reverse_bits()).reverse_bits() as u128) << 64 >> 1
}

#[cfg(test)]
mod tests {
    use super::super::random;
    use super::super::tests::hex;
    use super::*;

    fn both(key: &[u8]) -> [Aes; 2] {
        [Aes::new(key).unwrap(), Aes::with(key, false).unwrap()]
    }

    /// The S-box from its definition, for all bytes.
    #[test]
    fn gates() {
        let mul = |a: u8, b: u8| (0..8).fold(0u8, |s, i| s ^ if b >> i & 1 == 1 { (0..i).fold(a, |a, _| a << 1 ^ if a > 127 { 0x1b } else { 0 }) } else { 0 });
        let all: Vec<Block> = (0..16u8).map(|i| std::array::from_fn(|j| i * 16 + j as u8)).collect();
        for b in all.chunks(8) {
            let mut p = to_planes(b);
            let mut o = [[0; 16]; 8];
            from_planes(&p, &mut o);
            assert_eq!(o, b);
            sbox(&mut p);
            from_planes(&p, &mut o);
            for (&x, &y) in b.as_flattened().iter().zip(o.as_flattened()) {
                let inv = (0..253).fold(x, |v, _| mul(v, x));
                assert_eq!(y, (1..5).fold(inv, |s, n| s ^ inv.rotate_left(n)) ^ 0x63);
            }
            unbox(&mut p);
            from_planes(&p, &mut o);
            assert_eq!(o, b);
        }
    }

    #[test]
    fn known_answers() {
        // FIPS 197, appendix C.
        let text: Block = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
        for (n, out) in [(16, "69c4e0d86a7b0430d8cdb78070b4c55a"), (24, "dda97ca4864cdfe06eaf70a0ec0d7191"), (32, "8ea2b7ca516745bfeafc49904b496089")] {
            for a in both(&(0..n).collect::<Vec<u8>>()) {
                let mut b = [text; 11];
                a.encrypt(&mut b);
                assert_eq!(b.as_flattened(), hex(out).repeat(11));
                a.decrypt(&mut b);
                assert_eq!(b, [text; 11]);
            }
        }
        // SP 800-38A, F.2 and F.5: CBC and CTR.
        let text = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710");
        let iv: Block = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let ctr: Block = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff").try_into().unwrap();
        for (key, cbc, count) in [
            ("2b7e151628aed2a6abf7158809cf4f3c", "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b273bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7", "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff5ae4df3edbd5d35e5b4f09020db03eab1e031dda2fbe03d1792170a0f3009cee"),
            ("8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b", "4f021db243bc633d7178183a9fa071e8b4d9ada9ad7dedf4e5e738763f69145a571b242012fb7ae07fa9baac3df102e008b0e27988598881d920a9e64f5615cd", "1abc932417521ca24f2b0459fe7e6e0b090339ec0aa6faefd5ccc2c6f4ce8e941e36b26bd1ebc670d1bd1d665620abf74f78a7f6d29809585a97daec58c6b050"),
            ("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4", "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d39f23369a9d9bacfa530e26304231461b2eb05e2c39be9fcda6c19078c6a9d1b", "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c52b0930daa23de94ce87017ba2d84988ddfc9c58db67aada613c2dd08457941a6"),
        ] {
            for a in both(&hex(key)) {
                let c = a.cbc_encrypt(&iv, text.clone());
                assert_eq!((c.len(), &c[..64]), (80, &hex(cbc)[..]));
                assert_eq!(a.cbc_decrypt(&iv, c.clone()).unwrap(), text);
                assert_eq!(a.cbc_decrypt(&iv, c[..64].to_vec()), None);
                let mut d = text.clone();
                a.ctr(&ctr, 128, &mut d);
                assert_eq!(d, hex(count));
            }
        }
    }

    #[test]
    fn padding() {
        for a in both(&[9; 24]) {
            let iv = [3; 16];
            for n in 0..40 {
                let t = random(n);
                assert_eq!(a.cbc_decrypt(&iv, a.cbc_encrypt(&iv, t.clone())), Some(t));
            }
            // Every last block that there can be, almost: only right padding counts.
            let bare = |b: Block| { let mut c = [std::array::from_fn(|i| b[i] ^ iv[i])]; a.encrypt(&mut c); a.cbc_decrypt(&iv, c[0].to_vec()) };
            for p in 0..=255 {
                assert_eq!(bare([p; 16]), (1..17).contains(&p).then(|| vec![p; 16 - p as usize]), "{p}");
                let mut b = [p; 16];
                if (2..17).contains(&p) {
                    b[16 - p as usize] ^= 0x80;
                    assert_eq!(bare(b), None);
                }
            }
            assert_eq!(a.cbc_decrypt(&iv, vec![]), None);
            assert_eq!(a.cbc_decrypt(&iv, vec![0; 17]), None);
        }
    }

    #[test]
    fn counters() {
        for a in both(&[7; 32]) {
            // The block at which the lowest five bits start over, and the bits above stay.
            let mut c = [0xff; 16];
            let (mut x, mut y) = (vec![0; 48], vec![0; 16]);
            a.ctr(&c, 5, &mut x);
            c[15] = 0xe0;
            a.ctr(&c, 128, &mut y);
            assert_eq!(x[16..32], y);
            let (mut all, mut part) = (vec![0; 5000], vec![0; 3000]);
            a.ctr(&[0; 16], 64, &mut all);
            a.ctr(&125u128.to_be_bytes(), 64, &mut part);
            assert_eq!(all[2000..], part);
        }
    }

    #[test]
    fn wrapping() {
        // RFC 3394, 4.1 to 4.6.
        let all = hex("00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
        for (n, len, out) in [
            (16, 16, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"),
            (24, 16, "96778b25ae6ca435f92b5b97c050aed2468ab8a17ad84e5d"),
            (32, 16, "64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7"),
            (24, 24, "031d33264e15d33268f24ec260743edce1c6c7ddee725a936ba814915c6762d2"),
            (32, 24, "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1"),
            (32, 32, "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21"),
        ] {
            for a in both(&(0..n).collect::<Vec<u8>>()) {
                let w = a.wrap(&all[..len]).unwrap();
                assert_eq!(w, hex(out));
                assert_eq!(a.unwrap(&w).unwrap(), all[..len]);
                for i in [0, 8, w.len() - 1] {
                    let mut bad = w.clone();
                    bad[i] ^= 1;
                    assert_eq!(a.unwrap(&bad), None);
                }
            }
        }
        let a = Aes::new(&[0; 16]).unwrap();
        assert!(a.wrap(&[0; 8]).is_none() && a.wrap(&[0; 17]).is_none() && a.unwrap(&[0; 16]).is_none() && a.unwrap(&[]).is_none());
    }

    #[test]
    fn gcm() {
        // From the paper of McGrew and Viega: cases 1, 2, 4, 5, 6 (128 bits), 10, 12 (192), 16, 18 (256).
        let key = "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308";
        let text = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39";
        let aad = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
        let long = "9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b";
        let short = "cafebabefacedbad";
        for (key, iv, aad, text, out, tag) in [
            (&"00000000000000000000000000000000"[..], "000000000000000000000000", "", "", "", "58e2fccefa7e3061367f1d57a4e7455a"),
            ("00000000000000000000000000000000", "000000000000000000000000", "", "00000000000000000000000000000000", "0388dace60b6a392f328c2b971b2fe78", "ab6e47d42cec13bdf53a67b21257bddf"),
            (&key[..32], "cafebabefacedbaddecaf888", aad, text, "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091", "5bc94fbc3221a5db94fae95ae7121a47"),
            (&key[..32], short, aad, text, "61353b4c2806934a777ff51fa22a4755699b2a714fcdc6f83766e5f97b6c742373806900e49f24b22b097544d4896b424989b5e1ebac0f07c23f4598", "3612d2e79e3b0785561be14aaca2fccb"),
            (&key[..32], long, aad, text, "8ce24998625615b603a033aca13fb894be9112a5c3a211a8ba262a3cca7e2ca701e4a9a4fba43c90ccdcb281d48c7c6fd62875d2aca417034c34aee5", "619cc5aefffe0bfa462af43c1699d050"),
            (&key[..48], "cafebabefacedbaddecaf888", aad, text, "3980ca0b3c00e841eb06fac4872a2757859e1ceaa6efd984628593b40ca1e19c7d773d00c144c525ac619d18c84a3f4718e2448b2fe324d9ccda2710", "2519498e80f1478f37ba55bd6d27618c"),
            (&key[..48], long, aad, text, "d27e88681ce3243c4830165a8fdcf9ff1de9a1d8e6b447ef6ef7b79828666e4581e79012af34ddd9e2f037589b292db3e67c036745fa22e7e9b7373b", "dcf566ff291c25bbb8568fc3d376a6d9"),
            (key, "cafebabefacedbaddecaf888", aad, text, "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662", "76fc6ece0f4e1768cddf8853bb2d551b"),
            (key, long, aad, text, "5a8def2f0c9e53f1f75d7853659e2a20eeb2b22aafde6419a058ab4f6f746bf40fc0c3b780f244452da3ebf1c5d82cdea2418997200ef82e44ae7e3f", "a44a8266ee1c8eb0c8b5d4cf5ae9f19a"),
        ] {
            for a in both(&hex(key)) {
                let mut d = hex(text);
                let t = a.seal(&hex(iv), &hex(aad), &mut d);
                assert_eq!((&d, &t[..]), (&hex(out), &hex(tag)[..]));
                assert!(a.open(&hex(iv), &hex(aad), &mut d, &t[..12]) && d == hex(text));
                assert!(text.is_empty() || !a.open(&hex(iv), &hex(aad), &mut d, &t) && d == hex(text));
            }
        }
    }

    /// The two ways, and `ring`, for texts of all lengths.
    #[test]
    fn same_as_ring() {
        use ring::aead::*;
        for n in (0..130).chain([1000, 1024, 1025, 5001]) {
            let (key, iv, aad, text) = (random(32), random(12), random(n % 37), random(n));
            let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &key).unwrap());
            let mut r = text.clone();
            let t = k.seal_in_place_separate_tag(Nonce::try_assume_unique_for_key(&iv).unwrap(), Aad::from(&aad), &mut r).unwrap();
            for a in both(&key) {
                let mut d = text.clone();
                assert_eq!(a.seal(&iv, &aad, &mut d), t.as_ref());
                assert_eq!(d, r);
            }
        }
    }

    #[test]
    #[ignore = "measures"]
    fn speed() {
        for (a, name) in both(&[1; 32]).iter().zip(["chip", "gates"]) {
            let mut d = vec![0; 10 << 20];
            let mut time = |what: &str, f: &mut dyn FnMut(&mut Vec<u8>)| { let t = std::time::Instant::now(); f(&mut d); eprintln!("{name} {what} 10 MB: {:?}", t.elapsed()); };
            time("ctr", &mut |d| a.ctr(&[0; 16], 64, d));
            time("gcm", &mut |d| { a.seal(&[0; 16], b"", d); });
            time("cbc", &mut |d| *d = a.cbc_encrypt(&[0; 16], std::mem::take(d)));
            time("cbc back", &mut |d| *d = a.cbc_decrypt(&[0; 16], std::mem::take(d)).unwrap());
        }
    }
}
