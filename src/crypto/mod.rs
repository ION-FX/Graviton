//! What `crypto.subtle` works with; `page/js/crypto.js` has the rules around it. `ring` does what it
//! can: digests, HMAC, HKDF, AES-GCM with ordinary IVs, Ed25519 and most signatures. The rest is here.
//!
//! Private keys of curves are the number and then the public key, so that nobody has to work that out again.
pub mod aes;
pub mod der;
pub mod ec;
mod num;
pub mod rsa;

use aes::Aes;
use ec::Curve;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM, AES_256_GCM};
use ring::digest::{self, Algorithm};
use ring::{hkdf, hmac};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{self, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, Weak};

pub fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0; n];
    SystemRandom::new().fill(&mut b).expect("the system gives random numbers");
    b
}
pub fn hash(name: &str) -> Option<&'static Algorithm> {
    Some(match name {
        "SHA-1" => &digest::SHA1_FOR_LEGACY_USE_ONLY,
        "SHA-256" => &digest::SHA256,
        "SHA-384" => &digest::SHA384,
        "SHA-512" => &digest::SHA512,
        _ => return None,
    })
}
fn mac(name: &str) -> Option<hmac::Algorithm> {
    Some(match name {
        "SHA-1" => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
        "SHA-256" => hmac::HMAC_SHA256,
        "SHA-384" => hmac::HMAC_SHA384,
        "SHA-512" => hmac::HMAC_SHA512,
        _ => return None,
    })
}

/// Something to do: what, with which algorithm or curve, hash, numbers and data.
pub struct Job {
    pub op: String,
    pub name: String,
    pub hash: String,
    pub n: Vec<f64>,
    pub b: Vec<Vec<u8>>,
}
/// Nothing if it does not work, whatever the reason.
pub type Answer = Option<Vec<Vec<u8>>>;

impl Job {
    /// Whether this may take more than a few milliseconds.
    fn long(&self) -> bool {
        let size: usize = self.b.iter().map(|b| b.len()).sum();
        match self.op.as_str() {
            "make" => self.name.starts_with("RSA"),
            // What needs a private key, and those of 3072 bits and more have over 1700 bytes.
            "sign" | "decrypt" | "in" | "join" if self.name.starts_with("RSA") => size > 1700,
            "pbkdf2" => self.n.iter().product::<f64>() > 50_000.,
            _ => size > 1 << 20,
        }
    }
    fn run(mut self, gone: &(dyn Fn() -> bool + Sync)) -> Answer {
        let n: Vec<usize> = self.n.iter().map(|n| *n as usize).collect();
        let num = |i: usize| n.get(i).copied();
        let (name, h) = (self.name.as_str(), hash(&self.hash));
        self.b.resize(self.b.len().max(8), vec![]);
        let [a, b, c, d] = &mut self.b[..4] else { return None };
        let take = std::mem::take::<Vec<u8>>;
        let iv = |b: &[u8]| <[u8; 16]>::try_from(b).ok();
        let one = match (self.op.as_str(), name) {
            ("digest", _) => digest::digest(h?, a).as_ref().to_vec(),
            ("hmac", _) => hmac::sign(&hmac::Key::new(mac(&self.hash)?, a), b).as_ref().to_vec(),
            ("hmac?", _) => hmac::verify(&hmac::Key::new(mac(&self.hash)?, a), b, c).map(|_| vec![]).ok()?,
            ("hkdf", _) => derive(&self.hash, a, b, c, num(0)?)?,
            ("pbkdf2", _) => pbkdf2(mac(&self.hash)?, a, b, *self.n.first()?, num(1)?, gone)?,

            // Key, IV, what is only signed, data.
            ("encrypt", "AES-GCM") => seal(a, b, c, take(d), num(0)?)?,
            ("decrypt", "AES-GCM") => open(a, b, c, take(d), num(0)?)?,
            ("encrypt", "AES-CBC") => Aes::new(a)?.cbc_encrypt(&iv(b)?, take(c)),
            ("decrypt", "AES-CBC") => Aes::new(a)?.cbc_decrypt(&iv(b)?, take(c))?,
            ("encrypt" | "decrypt", "AES-CTR") => {
                let len = num(0).filter(|n| (1..=128).contains(n))? as u32;
                // The same number twice would give everything away.
                if len < 64 && c.len().div_ceil(16) > 1 << len {
                    return None;
                }
                Aes::new(a)?.ctr(&iv(b)?, len, c);
                take(c)
            }
            ("encrypt", "AES-KW") => Aes::new(a)?.wrap(b)?,
            ("decrypt", "AES-KW") => Aes::new(a)?.unwrap(b)?,
            ("encrypt", "RSA-OAEP") => rsa::Public::read(a)?.seal(h?, b, c)?,
            ("decrypt", "RSA-OAEP") => rsa::Private::read(a)?.open(h?, b, c)?,

            // Key, data, signature.
            ("sign", "RSASSA-PKCS1-v1_5") => rsa::sign(a, h?, None, b)?,
            ("sign", "RSA-PSS") => rsa::sign(a, h?, Some(num(0)?), b)?,
            ("sign", "Ed25519") => Ed25519KeyPair::from_seed_and_public_key(a.get(..32)?, a.get(32..)?).ok()?.sign(b).as_ref().to_vec(),
            ("sign", _) => sign(name, a, &self.hash, b)?,
            ("verify", "RSASSA-PKCS1-v1_5") => rsa::Public::read(a)?.verify(h?, b, c).map(|_| vec![])?,
            ("verify", "RSA-PSS") => rsa::Public::read(a)?.verify_pss(h?, num(0)?, b, c).map(|_| vec![])?,
            ("verify", _) => verify(name, a, &self.hash, b, c).map(|_| vec![])?,

            // A private and a public key.
            ("agree", "X25519") => ec::x25519(a.get(..32)?, b)?,
            ("agree", _) => {
                let k = Curve::new(name)?;
                k.agree(a.get(..k.len)?, b)?
            }

            ("make", "X25519" | "Ed25519") => whole(name, &random(32))?,
            ("make", "RSA") => rsa::make(num(0).filter(|n| (512..=rsa::MOST_MADE).contains(n) && n % 8 == 0)?, if num(1)? == 1 { 3 } else { 65537 }, gone)?,
            ("make", _) => whole(name, &Curve::new(name)?.make())?,
            ("public", "RSA") => rsa::join(&rsa::parts(a)?[..2].iter().map(|p| p.to_vec()).collect::<Vec<_>>()),
            ("public", _) => a.get(private_len(name)?..)?.to_vec(),

            // Keys from outside, in the format that the hash stands for.
            ("in", _) => return read(name, &self.hash, a),
            ("out", _) => write(name, &self.hash, a)?,
            // The parts of a JSON Web Key, first the public ones.
            ("join", "RSA") => {
                let k = rsa::join(&self.b[..num(0).filter(|n| [2, 8].contains(n))?]);
                return read(name, if n[0] == 8 { "private" } else { "raw" }, &k);
            }
            ("parts", "RSA") => {
                let two;
                let l = if num(0)? == 8 { rsa::parts(a)?.to_vec() } else { two = der::Reader(a).get(der::SEQ)?; let mut r = der::Reader(two); vec![r.int()?, r.int()?] };
                return Some(l.into_iter().map(|p| p.to_vec()).collect());
            }
            _ => return None,
        };
        Some(vec![one])
    }
}

fn private_len(name: &str) -> Option<usize> {
    if name.ends_with("25519") { Some(32) } else { Some(Curve::new(name)?.len) }
}
/// A private key and its public one.
fn whole(name: &str, d: &[u8]) -> Option<Vec<u8>> {
    let public = match name {
        "X25519" => ec::x25519_public(d)?,
        "Ed25519" => Ed25519KeyPair::from_seed_unchecked(d).ok()?.public_key().as_ref().to_vec(),
        _ => Curve::new(name)?.public(d)?,
    };
    Some([d, &public].concat())
}
/// Formats: `spki`, `pkcs8`, `raw` for a public key, `private` for the parts of a private one.
/// For RSA the answer has the size and the public exponent too.
fn read(name: &str, format: &str, b: &[u8]) -> Answer {
    let small = name.ends_with("25519");
    if name == "RSA" {
        let (key, size) = match format {
            "pkcs8" | "private" => {
                let k = if format == "pkcs8" { der::from_pkcs8(name, b)? } else { b };
                (k, rsa::Private::read_new(k)?.public.bits)
            }
            _ => {
                let k = if format == "spki" { der::from_spki(name, b)? } else { b };
                (k, rsa::Public::read(k)?.bits)
            }
        };
        let mut r = der::Reader(der::Reader(key).get(der::SEQ)?);
        if format == "pkcs8" || format == "private" {
            r.int()?;
        }
        r.int()?;
        return Some(vec![key.to_vec(), size.to_string().into_bytes(), r.int()?.to_vec()]);
    }
    let (d, public) = match format {
        "raw" | "spki" => {
            let k = if format == "spki" { der::from_spki(name, b)? } else { b };
            return Some(vec![if small { Some(k).filter(|k| k.len() == 32)?.to_vec() } else { Curve::new(name)?.valid(k)? }]);
        }
        "pkcs8" if small => {
            let mut r = der::Reader(der::from_pkcs8(name, b)?);
            let d = r.get(der::BYTES).filter(|d| d.len() == 32)?;
            r.end()?;
            (d, None)
        }
        "pkcs8" => der::from_ec_private(name, der::from_pkcs8(name, b)?)?,
        _ => {
            let (d, p) = b.split_at_checked(private_len(name)?)?;
            (d, Some(p))
        }
    };
    let k = whole(name, d)?;
    // It would sign with one key and tell people about another.
    public.is_none_or(|p| k[d.len()..] == *p).then(|| vec![k])
}
fn write(name: &str, format: &str, k: &[u8]) -> Option<Vec<u8>> {
    if format != "pkcs8" {
        return Some(der::spki(name, k));
    }
    Some(match name {
        "RSA" => der::pkcs8(name, k),
        "X25519" | "Ed25519" => der::pkcs8(name, &der::put(der::BYTES, &[k.get(..32)?])),
        _ => {
            let (d, p) = k.split_at_checked(private_len(name)?)?;
            der::pkcs8(name, &der::ec_private(d, p))
        }
    })
}

fn sign(curve: &str, k: &[u8], h: &str, data: &[u8]) -> Option<Vec<u8>> {
    let how = match (curve, h) {
        ("P-256", "SHA-256") => &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        ("P-384", "SHA-384") => &signature::ECDSA_P384_SHA384_FIXED_SIGNING,
        _ => {
            let c = Curve::new(curve)?;
            return c.sign(k.get(..c.len)?, hash(h)?, data);
        }
    };
    let (d, p) = k.split_at_checked(private_len(curve)?)?;
    let rng = SystemRandom::new();
    let k = signature::EcdsaKeyPair::from_private_key_and_public_key(how, d, p, &rng).ok()?;
    Some(k.sign(&rng, data).ok()?.as_ref().to_vec())
}
fn verify(name: &str, k: &[u8], h: &str, data: &[u8], sig: &[u8]) -> Option<()> {
    let how: &'static dyn signature::VerificationAlgorithm = match (name, h) {
        ("Ed25519", _) => &signature::ED25519,
        ("P-256", "SHA-256") => &signature::ECDSA_P256_SHA256_FIXED,
        ("P-384", "SHA-384") => &signature::ECDSA_P384_SHA384_FIXED,
        _ => return Curve::new(name)?.verify(k, hash(h)?, data, sig),
    };
    UnparsedPublicKey::new(how, k).verify(data, sig).ok()
}

fn usual(key: &[u8], iv: &[u8]) -> Option<(LessSafeKey, Nonce)> {
    let how = match key.len() {
        16 => &AES_128_GCM,
        32 => &AES_256_GCM,
        _ => return None,
    };
    Some((LessSafeKey::new(UnboundKey::new(how, key).ok()?), Nonce::try_assume_unique_for_key(iv).ok()?))
}
fn seal(key: &[u8], iv: &[u8], aad: &[u8], mut d: Vec<u8>, tag: usize) -> Option<Vec<u8>> {
    d.reserve_exact(16);
    if let Some((k, iv)) = usual(key, iv) {
        let t = k.seal_in_place_separate_tag(iv, Aad::from(aad), &mut d).ok()?;
        d.extend_from_slice(t.as_ref().get(..tag)?);
    } else {
        let t = Aes::new(key)?.seal(iv, aad, &mut d);
        d.extend_from_slice(t.get(..tag)?);
    }
    Some(d)
}
fn open(key: &[u8], iv: &[u8], aad: &[u8], mut d: Vec<u8>, tag: usize) -> Option<Vec<u8>> {
    let at = d.len().checked_sub(tag)?;
    if let Some((k, iv)) = usual(key, iv).filter(|_| tag == 16) {
        k.open_in_place(iv, Aad::from(aad), &mut d).ok()?;
        d.truncate(at);
        return Some(d);
    }
    let t = d.split_off(at);
    Aes::new(key)?.open(iv, aad, &mut d, &t).then_some(d)
}

struct Len(usize);
impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}
fn derive(name: &str, secret: &[u8], salt: &[u8], info: &[u8], len: usize) -> Option<Vec<u8>> {
    let how = match name {
        "SHA-1" => hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY,
        "SHA-256" => hkdf::HKDF_SHA256,
        "SHA-384" => hkdf::HKDF_SHA384,
        "SHA-512" => hkdf::HKDF_SHA512,
        _ => return None,
    };
    let k = hkdf::Salt::new(how, salt).extract(secret);
    let info = [info];
    // An error if that is too much for one key.
    let all = k.expand(&info, Len(len)).ok()?;
    let mut o = vec![0; len];
    all.fill(&mut o).ok()?;
    Some(o)
}
/// Like the one of `ring`, but it can be stopped: pages may ask for billions of rounds.
fn pbkdf2(a: hmac::Algorithm, secret: &[u8], salt: &[u8], rounds: f64, len: usize, gone: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    let k = hmac::Key::new(a, secret);
    let mut o = vec![];
    for i in 1u32.. {
        if o.len() >= len {
            break;
        }
        if gone() {
            return None;
        }
        let mut u = hmac::sign(&k, &[salt, &i.to_be_bytes()].concat());
        let mut t = u.as_ref().to_vec();
        for r in 1..rounds as u64 {
            if r % 4096 == 0 && gone() {
                return None;
            }
            u = hmac::sign(&k, u.as_ref());
            t.iter_mut().zip(u.as_ref()).for_each(|(a, b)| *a ^= b);
        }
        o.extend_from_slice(&t);
    }
    o.truncate(len);
    Some(o)
}

// ---------------------------------------------------------------- away from the page

type Work = Box<dyn FnOnce() + Send>;
struct Queue {
    jobs: VecDeque<(usize, Work)>,
    /// Bytes that wait here.
    held: usize,
    threads: usize,
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue { jobs: VecDeque::new(), held: 0, threads: 0 });
const MOST_HELD: usize = 512 << 20;

pub enum Start {
    Done(Answer),
    /// `then` will be called on another thread.
    Later,
}
/// Does it now if it is short, else on a thread that ends when there is nothing left to do. `page` is gone when the page is.
pub fn start(j: Job, page: Weak<()>, then: impl FnOnce(Answer) + Send + 'static) -> Start {
    let run = |j: Job, gone: &(dyn Fn() -> bool + Sync)| catch_unwind(AssertUnwindSafe(|| j.run(gone))).unwrap_or(None);
    if !j.long() {
        return Start::Done(run(j, &|| false));
    }
    let size = j.b.iter().map(|b| b.len()).sum::<usize>();
    let mut q = QUEUE.lock().unwrap();
    if q.held + size > MOST_HELD {
        return Start::Done(None);
    }
    q.held += size;
    q.jobs.push_back((size, Box::new(move || {
        let gone = || page.strong_count() == 0;
        if !gone() {
            then(run(j, &gone));
        }
    })));
    let most = std::thread::available_parallelism().map_or(1, |n| n.get() - 1).clamp(1, 4);
    if q.threads < most {
        q.threads += 1;
        if std::thread::Builder::new().name("crypto".into()).spawn(work).is_err() {
            q.threads -= 1;
            if q.threads == 0 {
                // Nobody will ever come for them.
                (q.held, q.jobs) = (0, VecDeque::new());
                return Start::Done(None);
            }
        }
    }
    Start::Later
}
fn work() {
    loop {
        let mut q = QUEUE.lock().unwrap();
        let Some((size, j)) = q.jobs.pop_front() else {
            q.threads -= 1;
            return;
        };
        drop(q);
        j();
        QUEUE.lock().unwrap().held -= size;
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn hex(t: &str) -> Vec<u8> {
        (0..t.len() / 2).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap()).collect()
    }
    fn job(op: &str, name: &str, hash: &str, n: &[f64], b: &[&[u8]]) -> Answer {
        Job { op: op.into(), name: name.into(), hash: hash.into(), n: n.to_vec(), b: b.iter().map(|b| b.to_vec()).collect() }.run(&|| false)
    }
    fn one(op: &str, name: &str, hash: &str, n: &[f64], b: &[&[u8]]) -> Vec<u8> {
        job(op, name, hash, n, b).unwrap().remove(0)
    }

    #[test]
    fn known_answers() {
        // RFC 5869, cases 1 and 3; RFC 6070; RFC 7914, 11.
        let k = [0x0b; 22];
        assert_eq!(one("hkdf", "", "SHA-256", &[42.], &[&k, &hex("000102030405060708090a0b0c"), &hex("f0f1f2f3f4f5f6f7f8f9")]), hex("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865"));
        assert_eq!(one("hkdf", "", "SHA-256", &[42.], &[&k, b"", b""]), hex("8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8"));
        assert_eq!(one("hkdf", "", "SHA-256", &[0.], &[&k, b"", b""]), b"");
        assert!(job("hkdf", "", "SHA-256", &[255. * 32.], &[&k]).is_some() && job("hkdf", "", "SHA-256", &[255. * 32. + 1.], &[&k]).is_none());
        for (h, pw, salt, rounds, len, out) in [
            ("SHA-1", &b"password"[..], &b"salt"[..], 1., 20., "0c60c80f961f0e71f3a9b524af6012062fe037a6"),
            ("SHA-1", b"password", b"salt", 4096., 20., "4b007901b765489abead49d926f721d065a429c1"),
            ("SHA-1", b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096., 25., "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038"),
            ("SHA-256", b"passwd", b"salt", 1., 64., "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"),
        ] {
            assert_eq!(one("pbkdf2", "", h, &[rounds, len], &[pw, salt]), hex(out));
        }
        // RFC 8032, 7.1, test 2.
        let k = one("in", "Ed25519", "private", &[], &[&hex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c")]);
        let s = one("sign", "Ed25519", "", &[], &[&k, &[0x72]]);
        assert_eq!(s, hex("92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"));
        assert!(job("verify", "Ed25519", "", &[], &[&k[32..], &[0x72], &s]).is_some() && job("verify", "Ed25519", "", &[], &[&k[32..], &[0x73], &s]).is_none());
        // RFC 6979, A.2.5: the signature of "sample" with P-256, and our own.
        let k = one("in", "P-256", "private", &[], &[&hex("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f67210460fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299")]);
        for (h, sig) in [
            ("SHA-256", "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"),
            ("SHA-1", "61340c88c3aaebeb4f6d667f672ca9759a6ccaa9fa8811313039ee4a35471d326d7f147dac089441bb2e2fe8f7a3fa264b9c475098fdcf6e00d7c996e1b8b7eb"),
            ("SHA-512", "8496a60b5e9b47c825488827e0495b0e3fa109ec4568fd3f8d1097678eb97f002362ab1adbe2b8adf9cb9edab740ea6049c028114f2460f96554f61fae3302fe"),
        ] {
            for s in [hex(sig), one("sign", "P-256", h, &[], &[&k, b"sample"])] {
                assert!(job("verify", "P-256", h, &[], &[&k[32..], b"sample", &s]).is_some(), "{h}");
                assert!(job("verify", "P-256", h, &[], &[&k[32..], b"Sample", &s]).is_none());
            }
        }
    }

    #[test]
    fn formats() {
        for name in ["P-256", "P-384", "P-521", "X25519", "Ed25519"] {
            let k = one("make", name, "", &[], &[]);
            let p = one("public", name, "", &[], &[&k]);
            for (f, k) in [("spki", &p), ("pkcs8", &k)] {
                let b = one("out", name, f, &[], &[k]);
                assert_eq!(one("in", name, f, &[], &[&b]), *k);
                // Every way of being too short or too long, and the wrong kind of key.
                assert!((0..b.len()).all(|i| job("in", name, f, &[], &[&b[..i]]).is_none()));
                assert!(job("in", name, f, &[], &[&[&b[..], &[0]].concat()]).is_none());
                assert!(job("in", if name == "P-256" { "P-384" } else { "P-256" }, f, &[], &[&b]).is_none());
                assert!(job("in", "RSA", f, &[], &[&b]).is_none());
            }
            let mut wrong = k.clone();
            wrong[5] ^= 1;
            assert!(job("in", name, "private", &[], &[&wrong]).is_none());
        }
        let k = one("make", "RSA", "", &[1024., 3.], &[]);
        let p = one("public", "RSA", "", &[], &[&k]);
        for (f, k, n) in [("spki", &p, 2.), ("pkcs8", &k, 8.)] {
            let b = one("out", "RSA", f, &[], &[k]);
            assert_eq!(job("in", "RSA", f, &[], &[&b]).unwrap(), [k.clone(), b"1024".to_vec(), vec![1, 0, 1]]);
            assert!((0..b.len()).all(|i| job("in", "RSA", f, &[], &[&b[..i]]).is_none()));
            let l = job("parts", "RSA", "", &[n], &[k]).unwrap();
            assert_eq!(job("join", "RSA", "", &[n], &l.iter().map(|b| &b[..]).collect::<Vec<_>>()).unwrap()[0], *k);
        }
    }

    #[test]
    fn gcm() {
        // Lengths that `ring` does not take, and ways of being wrong.
        for (key, iv, tag) in [(16, 12, 16), (32, 12, 16), (24, 12, 16), (16, 16, 16), (32, 1, 4), (32, 12, 12), (16, 60, 15)] {
            let (key, iv, text) = (random(key), random(iv), random(77));
            let c = one("encrypt", "AES-GCM", "", &[tag as f64], &[&key, &iv, b"more", &text]);
            assert_eq!(c.len(), 77 + tag);
            assert_eq!(one("decrypt", "AES-GCM", "", &[tag as f64], &[&key, &iv, b"more", &c]), text);
            assert!(job("decrypt", "AES-GCM", "", &[tag as f64], &[&key, &iv, b"mare", &c]).is_none());
            assert!(job("decrypt", "AES-GCM", "", &[tag as f64], &[&key, &iv, b"more", &c[1..]]).is_none());
            assert!(job("decrypt", "AES-GCM", "", &[tag as f64], &[&key, &iv, b"more", &c[..tag - 1]]).is_none());
        }
    }

    #[test]
    fn threads() {
        let (tx, rx) = std::sync::mpsc::channel();
        let page = std::sync::Arc::new(());
        let ask = |rounds: f64, tx: std::sync::mpsc::Sender<usize>| {
            let j = Job { op: "pbkdf2".into(), name: String::new(), hash: "SHA-256".into(), n: vec![rounds, 32.], b: vec![vec![1], vec![2]] };
            matches!(start(j, std::sync::Arc::downgrade(&page), move |a| { let _ = tx.send(a.map_or(0, |a| a[0].len())); }), Start::Later)
        };
        assert!((0..9).all(|_| ask(3000., tx.clone())));
        assert!((0..9).all(|_| rx.recv() == Ok(32)));
        // Nobody waits for minutes for a page that is gone.
        assert!((0..9).all(|_| ask(4e9, tx.clone())));
        std::thread::sleep(std::time::Duration::from_millis(20));
        drop((page, tx));
        while rx.recv().is_ok() {}
        std::thread::sleep(std::time::Duration::from_millis(50));
        let q = QUEUE.lock().unwrap();
        assert_eq!((q.threads, q.held, q.jobs.len()), (0, 0, 0));
    }
}
