//! A key exchange that also holds against computers that nobody has built yet: X25519 together with
//! ML-KEM-768 (FIPS 203), as draft-ietf-tls-ecdhe-mlkem puts them together. Whoever keeps what goes over
//! the wire today would have to break both of them to read it later. ring has only the first.
//!
//! Nothing here branches on a secret or uses one as an index, and each key is used once.

use rustls::crypto::ring::kx_group::{SECP256R1, SECP384R1, X25519};
use rustls::crypto::{ActiveKeyExchange, CompletedKeyExchange, SharedSecret, SupportedKxGroup};
use rustls::{Error, NamedGroup, PeerMisbehaved, ProtocolVersion};

/// All that ring offers, and before it the two together. A client sends its keys for the first of the new and
/// the first of the old ways, and a server that wants another one has to ask for it, which takes one more way
/// there and back. ring's own list begins with P-384, which hardly any server wants, so the order is given here.
#[allow(deprecated)]
pub fn provider() -> rustls::crypto::CryptoProvider {
    let mut p = rustls::crypto::ring::default_provider();
    p.kx_groups = vec![&Both, X25519, SECP256R1, SECP384R1];
    p
}

#[derive(Debug)]
struct Both;

struct Started {
    kem: Key,
    curve: Box<dyn ActiveKeyExchange>,
    /// What the server gets: the key for ML-KEM, then the one for X25519.
    share: Vec<u8>,
}

fn wrong() -> Error {
    PeerMisbehaved::InvalidKeyShare.into()
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut b = [0; N];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).map_err(|_| Error::FailedToGetRandomBytes)?;
    Ok(b)
}

impl SupportedKxGroup for Both {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let (kem, curve) = (Key::new(&random()?, random()?), X25519.start()?);
        let share = [&kem.open[..], curve.pub_key()].concat();
        Ok(Box::new(Started { kem, curve, share }))
    }

    /// The server's side.
    fn start_and_complete(&self, peer: &[u8]) -> Result<CompletedKeyExchange, Error> {
        let (open, theirs) = peer.split_first_chunk::<OPEN>().ok_or_else(wrong)?;
        let (sealed, secret) = seal(open, &random()?).ok_or_else(wrong)?;
        let c = X25519.start_and_complete(theirs)?;
        Ok(CompletedKeyExchange { group: self.name(), pub_key: [&sealed[..], &c.pub_key].concat(), secret: together(&secret, &c.secret) })
    }

    fn ffdhe_group(&self) -> Option<rustls::ffdhe_groups::FfdheGroup<'static>> {
        None
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }

    fn usable_for_version(&self, v: ProtocolVersion) -> bool {
        v == ProtocolVersion::TLSv1_3
    }
}

fn together(kem: &[u8; 32], curve: &SharedSecret) -> SharedSecret {
    [&kem[..], curve.secret_bytes()].concat().into()
}

impl ActiveKeyExchange for Started {
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let (sealed, theirs) = peer.split_first_chunk::<SEALED>().ok_or_else(wrong)?;
        let c = self.curve.complete(theirs)?;
        Ok(together(&self.kem.unseal(sealed), &c))
    }

    /// Servers that know only X25519 take that half, so nothing has to be asked twice.
    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((self.curve.group(), self.curve.pub_key()))
    }

    fn complete_hybrid_component(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        self.curve.complete(peer)
    }

    fn pub_key(&self) -> &[u8] {
        &self.share
    }

    fn ffdhe_group(&self) -> Option<rustls::ffdhe_groups::FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

// ----- SHA-3 -----

fn keccak(s: &mut [u64; 25]) {
    const ROUND: [u64; 24] = [
        0x1, 0x8082, 0x8000_0000_0000_808a, 0x8000_0000_8000_8000, 0x808b, 0x8000_0001, 0x8000_0000_8000_8081, 0x8000_0000_0000_8009,
        0x8a, 0x88, 0x8000_8009, 0x8000_000a, 0x8000_808b, 0x8000_0000_0000_008b, 0x8000_0000_0000_8089, 0x8000_0000_0000_8003,
        0x8000_0000_0000_8002, 0x8000_0000_0000_0080, 0x800a, 0x8000_0000_8000_000a, 0x8000_0000_8000_8081, 0x8000_0000_0000_8080, 0x8000_0001, 0x8000_0000_8000_8008,
    ];
    const TO: [usize; 24] = [10, 7, 11, 17, 18, 3, 5, 16, 8, 21, 24, 4, 15, 23, 19, 13, 12, 2, 20, 14, 22, 9, 6, 1];
    const BY: [u32; 24] = [1, 3, 6, 10, 15, 21, 28, 36, 45, 55, 2, 14, 27, 41, 56, 8, 25, 43, 62, 18, 39, 61, 20, 44];
    for r in ROUND {
        let c: [u64; 5] = std::array::from_fn(|x| s[x] ^ s[x + 5] ^ s[x + 10] ^ s[x + 15] ^ s[x + 20]);
        for (i, v) in s.iter_mut().enumerate() {
            *v ^= c[(i + 4) % 5] ^ c[(i + 1) % 5].rotate_left(1);
        }
        let mut last = s[1];
        for (to, by) in TO.into_iter().zip(BY) {
            last = std::mem::replace(&mut s[to], last.rotate_left(by));
        }
        for row in s.chunks_exact_mut(5) {
            let o: [u64; 5] = std::array::from_fn(|x| row[x]);
            for x in 0..5 {
                row[x] = o[x] ^ (!o[(x + 1) % 5] & o[(x + 2) % 5]);
            }
        }
        s[0] ^= r;
    }
}

/// Takes in all of `parts`, and then gives as many bytes as anybody wants.
struct Sponge {
    s: [u64; 25],
    rate: usize,
    at: usize,
}

impl Sponge {
    fn new(rate: usize, end: u8, parts: &[&[u8]]) -> Sponge {
        let mut h = Sponge { s: [0; 25], rate, at: 0 };
        for b in parts.iter().copied().flatten() {
            h.add(h.at, *b);
            h.at += 1;
            if h.at == rate {
                keccak(&mut h.s);
                h.at = 0;
            }
        }
        h.add(h.at, end);
        h.add(rate - 1, 0x80);
        h.at = rate;
        h
    }

    fn add(&mut self, at: usize, b: u8) {
        self.s[at / 8] ^= (b as u64) << (at % 8 * 8);
    }

    fn read<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| {
            if self.at == self.rate {
                keccak(&mut self.s);
                self.at = 0;
            }
            self.at += 1;
            (self.s[(self.at - 1) / 8] >> ((self.at - 1) % 8 * 8)) as u8
        })
    }
}

fn sha3_256(parts: &[&[u8]]) -> [u8; 32] {
    Sponge::new(136, 6, parts).read()
}

/// SHA3-512, as two halves.
fn sha3_512(parts: &[&[u8]]) -> ([u8; 32], [u8; 32]) {
    let mut h = Sponge::new(72, 6, parts);
    (h.read(), h.read())
}

fn shake256<const N: usize>(parts: &[&[u8]]) -> [u8; N] {
    Sponge::new(136, 0x1f, parts).read()
}

// ----- ML-KEM-768 -----

const Q: u32 = 3329;
/// How long the open key is, and what comes back for it.
const OPEN: usize = 3 * 384 + 32;
const SEALED: usize = 3 * 320 + 128;

/// 256 numbers below Q.
type Poly = [u16; 256];
type Three = [Poly; 3];

/// `n / Q` for all that is below 2^28, without a division, which takes longer for some numbers.
const fn over(n: u32) -> u32 {
    ((n as u64 * ((1 << 40) / Q as u64 + 1)) >> 40) as u32
}

const fn fit(n: u32) -> u16 {
    (n - over(n) * Q) as u16
}

const fn times(a: u16, b: u16) -> u16 {
    fit(a as u32 * b as u32)
}

/// 17 to the power of each number whose seven bits are turned round.
const ZETA: [u16; 128] = {
    let (mut z, mut i) = ([1; 128], 0);
    while i < 128 {
        let (mut n, to) = (0, (i as u8).reverse_bits() >> 1);
        while n < to {
            z[i] = times(z[i], 17);
            n += 1;
        }
        i += 1;
    }
    z
};

fn add(a: &Poly, b: &Poly) -> Poly {
    std::array::from_fn(|i| fit(a[i] as u32 + b[i] as u32))
}

fn ntt(mut f: Poly) -> Poly {
    let (mut k, mut len) = (1, 128);
    while len >= 2 {
        for part in f.chunks_exact_mut(2 * len) {
            let (a, b) = part.split_at_mut(len);
            for (a, b) in a.iter_mut().zip(b) {
                let t = times(ZETA[k], *b);
                (*a, *b) = (fit((*a + t) as u32), fit(*a as u32 + Q - t as u32));
            }
            k += 1;
        }
        len /= 2;
    }
    f
}

fn back(mut f: Poly) -> Poly {
    let (mut k, mut len) = (127, 2);
    while len <= 128 {
        for part in f.chunks_exact_mut(2 * len) {
            let (a, b) = part.split_at_mut(len);
            for (a, b) in a.iter_mut().zip(b) {
                (*a, *b) = (fit((*a + *b) as u32), times(ZETA[k], fit(*b as u32 + Q - *a as u32)));
            }
            k -= 1;
        }
        len *= 2;
    }
    // 1 / 128
    f.map(|v| times(v, 3303))
}

/// The sum of the products of each pair, all of them after `ntt`.
fn dot(a: [&Poly; 3], b: &Three) -> Poly {
    let mut out = [0; 256];
    for (a, b) in a.into_iter().zip(b) {
        for i in 0..128 {
            // 17 ^ (2 * turned round + 1)
            let g = times(times(ZETA[i], ZETA[i]), 17);
            let (x, y) = (2 * i, 2 * i + 1);
            let first = a[x] as u32 * b[x] as u32 + times(a[y], b[y]) as u32 * g as u32;
            let second = a[x] as u32 * b[y] as u32 + a[y] as u32 * b[x] as u32;
            (out[x], out[y]) = (fit(out[x] as u32 + first), fit(out[y] as u32 + second));
        }
    }
    out
}

/// The numbers at row `i` and column `j` of the matrix that `seed` stands for. They are known to everybody.
fn matrix(seed: &[u8; 32], i: usize, j: usize) -> Poly {
    let (mut h, mut out, mut n) = (Sponge::new(168, 0x1f, &[seed, &[j as u8, i as u8]]), [0; 256], 0);
    while n < 256 {
        let [a, b, c] = h.read::<3>().map(u16::from);
        for v in [a | (b & 15) << 8, b >> 4 | c << 4] {
            if (v as u32) < Q && n < 256 {
                out[n] = v;
                n += 1;
            }
        }
    }
    out
}

/// Small numbers, from -2 to 2.
fn noise(seed: &[u8; 32], n: u8) -> Poly {
    let b: [u8; 128] = shake256(&[seed, &[n]]);
    std::array::from_fn(|i| {
        let v = b[i / 2] as u32 >> (i % 2 * 4);
        fit((v & 1) + (v >> 1 & 1) + Q - (v >> 2 & 1) - (v >> 3 & 1))
    })
}

/// Writes the lowest `d` bits of each number one after the other.
fn pack(p: &Poly, d: usize, out: &mut [u8]) {
    out.fill(0);
    for (i, v) in p.iter().enumerate() {
        for k in 0..d {
            out[(i * d + k) / 8] |= ((v >> k & 1) as u8) << ((i * d + k) % 8);
        }
    }
}

fn unpack(b: &[u8], d: usize) -> Poly {
    std::array::from_fn(|i| (0..d).map(|k| ((b[(i * d + k) / 8] >> ((i * d + k) % 8) & 1) as u16) << k).sum())
}

fn squeeze(p: &Poly, d: usize) -> Poly {
    p.map(|v| (over(((v as u32) << d) + Q / 2) & ((1 << d) - 1)) as u16)
}

fn widen(p: &Poly, d: usize) -> Poly {
    p.map(|v| ((v as u32 * Q + (1 << (d - 1))) >> d) as u16)
}

fn encrypt(open: &[u8; OPEN], m: &[u8; 32], seed: &[u8; 32]) -> [u8; SEALED] {
    let (t, rho) = open.split_at(OPEN - 32);
    let rho = rho.try_into().unwrap();
    let t: Three = std::array::from_fn(|i| unpack(&t[384 * i..], 12));
    let y: Three = std::array::from_fn(|i| ntt(noise(seed, i as u8)));
    let mut out = [0; SEALED];
    let (u, v) = out.split_at_mut(3 * 320);
    for (i, to) in u.chunks_exact_mut(320).enumerate() {
        let a: Three = std::array::from_fn(|j| matrix(rho, j, i));
        pack(&squeeze(&add(&back(dot(a.each_ref(), &y)), &noise(seed, 3 + i as u8)), 10), 10, to);
    }
    let rest = add(&noise(seed, 6), &widen(&unpack(m, 1), 1));
    pack(&squeeze(&add(&back(dot(t.each_ref(), &y)), &rest), 4), 4, v);
    out
}

/// A secret for whoever has the key to `open`, and what to send there. Nothing if that is no key.
fn seal(open: &[u8; OPEN], m: &[u8; 32]) -> Option<([u8; SEALED], [u8; 32])> {
    if open[..OPEN - 32].chunks_exact(384).any(|b| unpack(b, 12).iter().any(|v| *v as u32 >= Q)) {
        return None;
    }
    let (secret, seed) = sha3_512(&[m, &sha3_256(&[open])]);
    Some((encrypt(open, m, &seed), secret))
}

struct Key {
    open: [u8; OPEN],
    s: Three,
    /// What comes out for something that was not made for this key.
    z: [u8; 32],
}

impl Key {
    fn new(d: &[u8; 32], z: [u8; 32]) -> Key {
        let (rho, sigma) = sha3_512(&[d, &[3]]);
        let s: Three = std::array::from_fn(|i| ntt(noise(&sigma, i as u8)));
        let mut open = [0; OPEN];
        for (i, to) in open.chunks_exact_mut(384).enumerate() {
            let a: Three = std::array::from_fn(|j| matrix(&rho, i, j));
            pack(&add(&dot(a.each_ref(), &s), &ntt(noise(&sigma, 3 + i as u8))), 12, to);
        }
        open[OPEN - 32..].copy_from_slice(&rho);
        Key { open, s, z }
    }

    fn unseal(&self, sealed: &[u8; SEALED]) -> [u8; 32] {
        let (u, v) = sealed.split_at(3 * 320);
        let u: Three = std::array::from_fn(|i| ntt(widen(&unpack(&u[320 * i..], 10), 10)));
        let (v, w) = (widen(&unpack(v, 4), 4), back(dot(self.s.each_ref(), &u)));
        let mut m = [0; 32];
        pack(&squeeze(&std::array::from_fn(|i| fit(v[i] as u32 + Q - w[i] as u32)), 1), 1, &mut m);
        let (secret, seed) = sha3_512(&[&m, &sha3_256(&[&self.open])]);
        let other: [u8; 32] = shake256(&[&self.z, sealed]);
        // Whether it was made for this key is told to nobody.
        let off = encrypt(&self.open, &m, &seed).iter().zip(sealed).fold(0, |o, (a, b)| o | (a ^ b));
        let mask = std::hint::black_box(((off as u16).wrapping_sub(1) >> 8) as u8);
        std::array::from_fn(|i| secret[i] & mask | other[i] & !mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn bytes(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn hashes() {
        assert_eq!(hex(&sha3_256(&[b"abc"])), "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532");
        assert_eq!(hex(&sha3_256(&[])), "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a");
        let (a, b) = sha3_512(&[b"a", b"bc"]);
        assert_eq!(hex(&a) + &hex(&b), "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0");
        assert_eq!(hex(&shake256::<32>(&[])), "46b9dd2b0ba88d13233b3feb743eeb243fcd52ea62b81b82b50c27646ed5762f");
    }

    #[test]
    fn numbers() {
        assert!((0..2 * Q * Q + Q).step_by(7).chain([Q * Q, 2 * Q * Q, 3328 * 1024 + 1664]).all(|n| over(n) == n / Q && fit(n) as u32 == n % Q));
        let p: Poly = std::array::from_fn(|i| (i * 13) as u16);
        assert_eq!(back(ntt(p)), p);
        assert!((1..12).all(|d| { let mut b = vec![0; 32 * d]; let p = squeeze(&p, d); pack(&p, d, &mut b); unpack(&b, d) == p }));
    }

    /// What OpenSSL made of the same key, see `tests/kem.txt`.
    #[test]
    fn as_others_do_it() {
        let mut n = 0;
        for l in include_str!("../../tests/kem.txt").lines().filter(|l| !l.starts_with('#')) {
            let [seed, open, sealed, secret] = l.split(' ').map(bytes).collect::<Vec<_>>().try_into().unwrap();
            let k = Key::new(seed[..32].try_into().unwrap(), seed[32..].try_into().unwrap());
            assert_eq!(hex(&sha3_256(&[&k.open])), hex(&open));
            assert_eq!(hex(&k.unseal(sealed[..].try_into().unwrap())), hex(&secret));
            n += 1;
        }
        assert_eq!(n, 12);
    }

    #[test]
    fn there_and_back() {
        for i in 0..20 {
            let k = Key::new(&[i; 32], [7; 32]);
            let (mut sealed, secret) = seal(&k.open, &[i ^ 90; 32]).unwrap();
            assert_eq!(k.unseal(&sealed), secret);
            sealed[i as usize * 50] ^= 1;
            assert_ne!(k.unseal(&sealed), secret);
        }
        assert!(seal(&[255; OPEN], &[0; 32]).is_none());
    }

    /// Both ends of a connection, with servers that know the new way, only the old ones, or only another one, which
    /// is the only one that has to ask again.
    #[test]
    #[allow(deprecated)]
    fn connections() {
        let knows = |l: &[&'static dyn SupportedKxGroup]| rustls::crypto::CryptoProvider { kx_groups: l.to_vec(), ..rustls::crypto::ring::default_provider() };
        for (server, want, versions, again) in [
            (provider(), NamedGroup::X25519MLKEM768, rustls::ALL_VERSIONS, false),
            (knows(&[X25519, SECP256R1]), NamedGroup::X25519, rustls::ALL_VERSIONS, false),
            (knows(&[SECP256R1]), NamedGroup::secp256r1, rustls::ALL_VERSIONS, true),
            (knows(&[&Both, X25519]), NamedGroup::X25519, &[&rustls::version::TLS12][..], false),
        ] {
            let (cert, key) = (include_bytes!("../../tests/tls.crt").to_vec(), include_bytes!("../../tests/tls.key").to_vec());
            let s = rustls::ServerConfig::builder_with_provider(Arc::new(server)).with_protocol_versions(versions).unwrap();
            let s = s.with_no_client_auth().with_single_cert(vec![cert.clone().into()], rustls::pki_types::PrivateKeyDer::Pkcs8(key.into())).unwrap();
            let mut roots = rustls::RootCertStore::empty();
            roots.add(cert.into()).unwrap();
            let c = rustls::ClientConfig::builder_with_provider(Arc::new(provider())).with_safe_default_protocol_versions().unwrap().with_root_certificates(roots).with_no_client_auth();
            let mut s = rustls::ServerConnection::new(Arc::new(s)).unwrap();
            let mut c = rustls::ClientConnection::new(Arc::new(c), "localhost".try_into().unwrap()).unwrap();
            while c.is_handshaking() || s.is_handshaking() {
                let mut b = vec![];
                while c.wants_write() { c.write_tls(&mut b).unwrap(); }
                let mut r = &b[..];
                while !r.is_empty() { s.read_tls(&mut r).unwrap(); s.process_new_packets().unwrap(); }
                let mut b = vec![];
                while s.wants_write() { s.write_tls(&mut b).unwrap(); }
                let mut r = &b[..];
                while !r.is_empty() { c.read_tls(&mut r).unwrap(); c.process_new_packets().unwrap(); }
            }
            let kind = c.handshake_kind();
            let (c, s) = (c.negotiated_key_exchange_group().unwrap().name(), s.negotiated_key_exchange_group().unwrap().name());
            assert_eq!((c, s, kind == Some(rustls::HandshakeKind::FullWithHelloRetryRequest)), (want, want, again));
        }
    }

    #[test]
    fn nonsense_is_refused() {
        for n in [0, 31, 32, 1087, 1088, 1119, 1121, 1216] {
            assert!(Both.start().unwrap().complete(&vec![9; n]).is_err(), "{n}");
        }
        assert!(Both.start_and_complete(&[9; 1215]).is_err() && Both.start_and_complete(&[255; 1216]).is_err());
        // A point that gives nothing.
        assert!(Both.start().unwrap().complete(&[0; 1120]).is_err());
    }
}
