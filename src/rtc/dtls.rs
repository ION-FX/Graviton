//! DTLS 1.2 (RFC 6347): TLS over datagrams that may get lost or come in the wrong order, with the few ciphers and
//! extensions that WebRTC needs (RFC 8827). Neither the network nor the clock is touched here.
use super::cert::{self, Cert, Public};
use crate::crypto::{aes::same_bytes, ec, ec::Curve, random};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::digest::{digest, SHA256};
use ring::hmac;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

const V12: [u8; 2] = [0xfe, 0xfd];
/// ECDHE with AES-128-GCM and SHA-256, signed by ECDSA or RSA.
const EC_SUITE: u16 = 0xc02b;
const RSA_SUITE: u16 = 0xc02f;
const X25519: u16 = 29;
const P256: u16 = 23;
/// The most that goes into one datagram.
const MTU: usize = 1200;
/// Kinds of records.
const SWITCH: u8 = 20;
const ALERT: u8 = 21;
const HAND: u8 = 22;
const DATA: u8 = 23;
/// Kinds of messages.
const C_HELLO: u8 = 1;
const S_HELLO: u8 = 2;
const VERIFY_HELLO: u8 = 3;
const CERT: u8 = 11;
const S_KEY: u8 = 12;
const REQUEST: u8 = 13;
const DONE: u8 = 14;
const C_VERIFY: u8 = 15;
const C_KEY: u8 = 16;
const FINISHED: u8 = 20;
/// Extensions.
const GROUPS: u16 = 10;
const POINTS: u16 = 11;
const SIGNS: u16 = 13;
const SRTP: u16 = 14;
const MASTER: u16 = 23;
const RENEW: u16 = 0xff01;

/// How the sound and pictures are kept secret: AES-128-GCM, or counter mode with an HMAC of SHA-1.
pub const GCM: u16 = 7;
pub const CM: u16 = 1;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Connecting,
    Connected,
    Closed,
    Failed(&'static str),
}

/// Reads what others have sent.
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn n(&mut self, bytes: usize) -> Option<usize> {
        Some(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | *b as usize))
    }
    fn u16(&mut self) -> Option<u16> {
        Some(self.n(2)? as u16)
    }
    /// Something with its length, of so many bytes, in front.
    fn long(&mut self, bytes: usize) -> Option<&'a [u8]> {
        let n = self.n(bytes)?;
        self.take(n)
    }
    fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}
fn long(bytes: usize, v: &[u8]) -> Vec<u8> {
    [&v.len().to_be_bytes()[8 - bytes..], v].concat()
}
fn list(l: &[u16]) -> Vec<u8> {
    l.iter().flat_map(|n| n.to_be_bytes()).collect()
}
fn numbers(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect()
}
fn extensions(b: &[u8]) -> Option<Vec<(u16, &[u8])>> {
    let mut l = vec![];
    if b.is_empty() {
        return Some(l);
    }
    let mut all = In(b);
    let mut r = In(all.long(2)?);
    all.end()?;
    while !r.0.is_empty() {
        l.push((r.u16()?, r.long(2)?));
    }
    Some(l)
}

/// The function that TLS makes keys with.
fn prf(secret: &[u8], label: &str, seed: &[u8], len: usize) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let seed = [label.as_bytes(), seed].concat();
    let mut a = hmac::sign(&k, &seed);
    let mut o = vec![];
    while o.len() < len {
        o.extend(hmac::sign(&k, &[a.as_ref(), &seed].concat()).as_ref());
        a = hmac::sign(&k, a.as_ref());
    }
    o.truncate(len);
    o
}

/// One direction: the key and what makes each record's number differ.
struct Seal {
    key: LessSafeKey,
    salt: [u8; 4],
}
impl Seal {
    fn new(key: &[u8], salt: &[u8]) -> Seal {
        Seal { key: LessSafeKey::new(UnboundKey::new(&AES_128_GCM, key).unwrap()), salt: salt.try_into().unwrap() }
    }
    fn with(&self, no: &[u8], kind: u8, at: [u8; 8], len: usize) -> Option<(Nonce, Aad<Vec<u8>>)> {
        let n = Nonce::try_assume_unique_for_key(&[&self.salt[..], no].concat()).ok()?;
        Some((n, Aad::from([&at[..], &[kind], &V12, &(len as u16).to_be_bytes()].concat())))
    }
    fn close(&self, kind: u8, at: [u8; 8], data: &[u8]) -> Vec<u8> {
        let (n, aad) = self.with(&at, kind, at, data.len()).unwrap();
        let mut b = data.to_vec();
        self.key.seal_in_place_append_tag(n, aad, &mut b).unwrap();
        [&at[..], &b].concat()
    }
    fn open(&self, kind: u8, at: [u8; 8], data: &[u8]) -> Option<Vec<u8>> {
        let (no, rest) = data.split_at_checked(8)?;
        let (n, aad) = self.with(no, kind, at, rest.len().checked_sub(16)?)?;
        let mut b = rest.to_vec();
        let n = self.key.open_in_place(n, aad, &mut b).ok()?.len();
        b.truncate(n);
        Some(b)
    }
}
/// A message of which not everything may have come yet.
struct Partial {
    kind: u8,
    data: Vec<u8>,
    have: Vec<bool>,
    left: usize,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Hello,
    Cert,
    Key,
    Request,
    Verify,
    Finish,
    Ready,
}
/// The keys for sound and pictures.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub profile: u16,
    /// Ours and theirs, each with its salt.
    pub own: (Vec<u8>, Vec<u8>),
    pub far: (Vec<u8>, Vec<u8>),
}

pub struct Dtls {
    client: bool,
    cert: Arc<Cert>,
    /// What the other side has said about its certificate, by which hash.
    prints: Vec<(String, String)>,
    /// Ways to protect sound and pictures.
    profiles: Vec<u16>,
    pub state: State,
    step: Step,
    /// Datagrams that are to go out, and what the other side has said.
    pub out: VecDeque<Vec<u8>>,
    pub data: VecDeque<Vec<u8>>,

    // The handshake
    said: Vec<u8>,
    cookie: Vec<u8>,
    c_random: Vec<u8>,
    s_random: Vec<u8>,
    group: u16,
    private: Vec<u8>,
    far_key: Option<Public>,
    pub far_cert: Vec<u8>,
    far_signs: Vec<u16>,
    suite: u16,
    /// The secret stands for the whole of what was said (RFC 7627).
    whole: bool,
    master: Vec<u8>,
    profile: Option<u16>,
    /// The numbers of the next message, ours and theirs.
    own_no: u16,
    far_no: u16,
    parts: BTreeMap<u16, Partial>,

    // Records
    epoch: u16,
    no: [u64; 2],
    own: Option<Seal>,
    far: Option<Seal>,
    /// The highest number that has come, and which of the 64 before it have.
    top: u64,
    seen: u64,
    /// Those that came before their key.
    early: Vec<Vec<u8>>,

    /// What was said last, and when it is said again.
    flight: Vec<(u16, u8, Vec<u8>)>,
    again: Option<Instant>,
    wait: Duration,
    /// When it was last repeated because they had not heard it.
    repeated: Option<Instant>,
}

impl Dtls {
    pub fn new(client: bool, cert: Arc<Cert>, prints: Vec<(String, String)>, now: Instant) -> Dtls {
        let mut me = Dtls {
            client, cert, prints, profiles: vec![GCM, CM], state: State::Connecting, step: Step::Hello, out: VecDeque::new(), data: VecDeque::new(), said: vec![], cookie: vec![], c_random: vec![], s_random: vec![], group: 0, private: vec![],
            far_key: None, far_cert: vec![], far_signs: vec![], suite: 0, whole: false, master: vec![], profile: None, own_no: 0, far_no: 0, parts: BTreeMap::new(), epoch: 0, no: [0; 2], own: None, far: None, top: 0, seen: 0, early: vec![],
            flight: vec![], again: None, wait: Duration::from_millis(250), repeated: None,
        };
        if client {
            me.c_random = random(32);
            me.hello(now);
        }
        me
    }
    fn hello(&mut self, now: Instant) {
        let ext = [
            [&GROUPS.to_be_bytes()[..], &long(2, &long(2, &list(&[X25519, P256])))].concat(),
            [&POINTS.to_be_bytes()[..], &long(2, &[1, 0])].concat(),
            [&SIGNS.to_be_bytes()[..], &long(2, &long(2, &list(&cert::SIGNS)))].concat(),
            [&SRTP.to_be_bytes()[..], &long(2, &[long(2, &list(&self.profiles)), vec![0]].concat())].concat(),
            [&MASTER.to_be_bytes()[..], &long(2, &[])].concat(),
            [&RENEW.to_be_bytes()[..], &long(2, &[0])].concat(),
        ];
        let b = [&V12[..], &self.c_random, &[0], &long(1, &self.cookie), &long(2, &list(&[EC_SUITE, RSA_SUITE])), &[1, 0], &long(2, &ext.concat())].concat();
        self.flight.clear();
        self.said.clear();
        self.say(C_HELLO, &b);
        self.go(now);
    }

    // ---------------------------------------------------------------- going out

    /// A message that belongs to what is said next.
    fn say(&mut self, kind: u8, b: &[u8]) {
        let len = &b.len().to_be_bytes()[5..];
        let m = [&[kind], len, &self.own_no.to_be_bytes(), &[0; 3], len, b].concat();
        self.own_no += 1;
        self.said.extend(&m);
        self.flight.push((self.epoch, HAND, m));
    }
    /// Says it, now and until there is an answer.
    fn go(&mut self, now: Instant) {
        self.again = Some(now + self.wait);
        self.fly();
    }
    fn fly(&mut self) {
        let mut one: Vec<u8> = vec![];
        for (epoch, kind, m) in std::mem::take(&mut self.flight) {
            let parts: Vec<Vec<u8>> = match kind {
                HAND => {
                    let (head, body) = m.split_at(12);
                    // Each part says which one it is.
                    let part = |(i, c): (usize, &[u8])| [&head[..6], &(i * 1000).to_be_bytes()[5..], &c.len().to_be_bytes()[5..], c].concat();
                    if body.is_empty() { vec![m.clone()] } else { body.chunks(1000).enumerate().map(part).collect() }
                }
                _ => vec![m.clone()],
            };
            for p in parts {
                let r = self.record(epoch, kind, &p);
                if one.len() + r.len() > MTU && !one.is_empty() {
                    self.out.push_back(std::mem::take(&mut one));
                }
                one.extend(r);
            }
            self.flight.push((epoch, kind, m));
        }
        if !one.is_empty() {
            self.out.push_back(one);
        }
    }
    fn record(&mut self, epoch: u16, kind: u8, b: &[u8]) -> Vec<u8> {
        let no = &mut self.no[epoch as usize];
        let at = ((epoch as u64) << 48 | *no).to_be_bytes();
        *no += 1;
        let body = match (&self.own, epoch) {
            (Some(s), 1) => s.close(kind, at, b),
            _ => b.to_vec(),
        };
        [&[kind][..], &V12, &at, &long(2, &body)].concat()
    }
    /// Sends something of the page. It has to fit into one datagram.
    pub fn send(&mut self, b: &[u8]) -> bool {
        let ok = self.state == State::Connected;
        if ok {
            let r = self.record(1, DATA, b);
            self.out.push_back(r);
        }
        ok
    }
    pub fn close(&mut self) {
        if matches!(self.state, State::Connected | State::Connecting) {
            let r = self.record(self.epoch, ALERT, &[1, 0]);
            self.out.push_back(r);
            self.state = State::Closed;
            self.again = None;
        }
    }
    fn fail(&mut self, code: u8, why: &'static str) {
        let r = self.record(self.epoch, ALERT, &[2, code]);
        self.out.push_back(r);
        self.state = State::Failed(why);
        self.again = None;
    }
    pub fn tick(&mut self, now: Instant) {
        if self.again.is_some_and(|t| t <= now) {
            self.wait = (self.wait * 2).min(Duration::from_secs(3));
            self.go(now);
        }
    }
    pub fn next(&self) -> Option<Instant> {
        self.again
    }

    // ---------------------------------------------------------------- coming in

    pub fn hear(&mut self, datagram: &[u8], now: Instant) {
        let mut r = In(datagram);
        while matches!(self.state, State::Connecting | State::Connected) && !r.0.is_empty() {
            let all = r.0;
            let Some((kind, v, at, b)) = (|| Some((r.n(1)? as u8, r.take(2)?, r.take(8)?, r.long(2)?)))() else { return };
            // A hello may still have the version before.
            if v != V12 && (v != [0xfe, 0xff] || at[..2] != [0; 2]) {
                return;
            }
            self.heard(kind, at.try_into().unwrap(), b, &all[..13 + b.len()], now);
        }
    }
    fn heard(&mut self, kind: u8, at: [u8; 8], b: &[u8], all: &[u8], now: Instant) {
        let n = u64::from_be_bytes(at);
        let (epoch, no) = (n >> 48, n & !0 >> 16);
        let plain;
        let b = match (epoch, &self.far) {
            (0, _) => b,
            (1, None) => {
                // Its key is on the way.
                if self.early.len() < 16 {
                    self.early.push(all.to_vec());
                }
                return;
            }
            (1, Some(far)) => {
                // Not a second time, and nothing that is much too old.
                let old = self.top.saturating_sub(no);
                if no <= self.top && (old > 63 || self.seen >> old & 1 == 1) {
                    return;
                }
                let Some(p) = far.open(kind, at, b) else { return };
                if no > self.top {
                    self.seen = self.seen.checked_shl((no - self.top) as u32).unwrap_or(0) | 1;
                    self.top = no;
                } else {
                    self.seen |= 1 << old;
                }
                plain = p;
                &plain[..]
            }
            _ => return,
        };
        match (kind, epoch) {
            (HAND, _) => self.pieces(b, now),
            // Anybody could have written one without a key, but then there is nothing to lose yet.
            (ALERT, _) if b.len() == 2 && (epoch == 1 || self.step != Step::Ready) => match b {
                [_, 0] if epoch == 1 => self.end(State::Closed),
                [2, _] => self.end(State::Failed("the other side has given up")),
                _ => {}
            },
            (DATA, 1) if self.step == Step::Ready => self.data.push_back(b.to_vec()),
            _ => {}
        }
    }
    fn end(&mut self, s: State) {
        self.state = s;
        self.again = None;
    }
    fn pieces(&mut self, b: &[u8], now: Instant) {
        let mut r = In(b);
        while !r.0.is_empty() {
            let Some((kind, len, no, at, part)) = (|| Some((r.n(1)? as u8, r.n(3)?, r.u16()?, r.n(3)?, r.long(3)?)))() else { return };
            if no < self.far_no {
                // They have not heard what we said last.
                if self.repeated.is_none_or(|t| now.duration_since(t) > Duration::from_millis(100)) && !self.flight.is_empty() {
                    self.repeated = Some(now);
                    self.fly();
                }
                continue;
            }
            if no > self.far_no + 8 || len > 1 << 16 || at + part.len() > len {
                continue;
            }
            let p = self.parts.entry(no).or_insert_with(|| Partial { kind, data: vec![0; len], have: vec![false; len], left: len });
            if p.kind != kind || p.data.len() != len {
                continue;
            }
            p.data[at..at + part.len()].copy_from_slice(part);
            p.left -= p.have[at..at + part.len()].iter_mut().map(|h| !std::mem::replace(h, true) as usize).sum::<usize>();
        }
        while self.parts.get(&self.far_no).is_some_and(|p| p.left == 0) && self.state == State::Connecting {
            let p = self.parts.remove(&self.far_no).unwrap();
            let len = &p.data.len().to_be_bytes()[5..];
            let m = [&[p.kind], len, &self.far_no.to_be_bytes(), &[0; 3], len, &p.data].concat();
            self.far_no += 1;
            if self.message(p.kind, &p.data, m, now).is_none() && self.state == State::Connecting {
                self.fail(47, "the other side has said something wrong");
            }
        }
    }

    /// One message, whole. Nothing if there is something wrong with it.
    fn message(&mut self, kind: u8, b: &[u8], all: Vec<u8>, now: Instant) -> Option<()> {
        let mut r = In(b);
        let before = self.said.len();
        // The first hello and the question for a cookie do not count.
        if kind != VERIFY_HELLO {
            self.said.extend(all);
        }
        match (self.client, self.step, kind) {
            (true, Step::Hello, VERIFY_HELLO) if self.cookie.is_empty() => {
                r.take(2)?;
                self.cookie = r.long(1)?.to_vec();
                self.hello(now);
            }
            (true, Step::Hello, S_HELLO) => {
                (r.take(2)? == V12).then_some(())?;
                self.s_random = r.take(32)?.to_vec();
                r.long(1)?;
                self.suite = r.u16()?;
                ([EC_SUITE, RSA_SUITE].contains(&self.suite) && r.n(1)? == 0).then_some(())?;
                for (kind, v) in extensions(r.0)? {
                    match kind {
                        MASTER => self.whole = true,
                        SRTP => {
                            let mut v = In(v);
                            let l = numbers(v.long(2)?);
                            self.profile = l.first().copied().filter(|p| l.len() == 1 && self.profiles.contains(p));
                            self.profile?;
                        }
                        // Nothing that was not asked for.
                        GROUPS | POINTS | RENEW => {}
                        _ => return None,
                    }
                }
                self.step = Step::Cert;
            }
            (true, Step::Cert, CERT) => {
                self.certificate(b)?;
                (self.far_key.as_ref()?.is_rsa() == (self.suite == RSA_SUITE)).then_some(())?;
                self.step = Step::Key;
            }
            (true, Step::Key, S_KEY) => {
                (r.n(1)? == 3).then_some(())?;
                self.group = r.u16()?;
                let public = r.long(1)?.to_vec();
                let what = [&self.c_random, &self.s_random, &b[..b.len() - r.0.len()]].concat();
                let (kind, sig) = (r.u16()?, r.long(2)?);
                r.end()?;
                self.far_key.as_ref()?.verify(kind, &what, sig)?;
                self.agree(&public)?;
                self.step = Step::Request;
            }
            // Once, and not without saying what they can read.
            (true, Step::Request, REQUEST) if self.far_signs.is_empty() => {
                r.long(1)?;
                self.far_signs = numbers(r.long(2)?);
                (!self.far_signs.is_empty()).then_some(())?;
            }
            (true, Step::Request, DONE) => {
                r.end()?;
                // Without one they would not know who we are.
                if self.far_signs.is_empty() {
                    self.fail(40, "the other side does not want to know who this is");
                    return None;
                }
                self.flight.clear();
                self.say_cert();
                let public = self.public()?;
                self.say(C_KEY, &long(1, &public));
                self.secret();
                self.keys();
                let sig = self.signature(&self.said.clone())?;
                self.say(C_VERIFY, &sig);
                self.finish();
                self.wait = Duration::from_millis(250);
                self.go(now);
                self.step = Step::Finish;
                self.catch_up(now);
            }
            (false, Step::Hello, C_HELLO) => {
                r.take(2)?;
                self.c_random = r.take(32)?.to_vec();
                r.long(1)?;
                r.long(1)?;
                let suites = numbers(r.long(2)?);
                r.long(1)?.contains(&0).then_some(())?;
                self.suite = if self.cert.is_rsa() { RSA_SUITE } else { EC_SUITE };
                let (mut points, mut renew) = (false, suites.contains(&0xff));
                let mut groups = vec![P256];
                for (kind, v) in extensions(r.0)? {
                    let mut v = In(v);
                    match kind {
                        GROUPS => groups = numbers(v.long(2)?),
                        POINTS => points = true,
                        SIGNS => self.far_signs = numbers(v.long(2)?),
                        SRTP => {
                            let l = numbers(v.long(2)?);
                            self.profile = self.profiles.iter().find(|p| l.contains(p)).copied();
                        }
                        MASTER => self.whole = true,
                        RENEW => renew = true,
                        _ => {}
                    }
                }
                let group = [X25519, P256].into_iter().find(|g| groups.contains(g));
                let (Some(group), true) = (group, suites.contains(&self.suite)) else {
                    self.fail(40, "both sides have nothing in common");
                    return None;
                };
                self.group = group;
                self.s_random = random(32);
                let mut ext = vec![];
                for (there, kind, v) in [(renew, RENEW, vec![0]), (self.whole, MASTER, vec![]), (points, POINTS, vec![1, 0]), (self.profile.is_some(), SRTP, [long(2, &list(&[self.profile.unwrap_or(0)])), vec![0]].concat())] {
                    if there {
                        ext.extend([&kind.to_be_bytes()[..], &long(2, &v)].concat());
                    }
                }
                self.say(S_HELLO, &[&V12[..], &self.s_random, &[0], &self.suite.to_be_bytes(), &[0], &long(2, &ext)].concat());
                self.say_cert();
                let public = self.public()?;
                let what = [&[3][..], &group.to_be_bytes(), &long(1, &public)].concat();
                let sig = self.signature(&[&self.c_random, &self.s_random, &what[..]].concat())?;
                self.say(S_KEY, &[what, sig].concat());
                self.say(REQUEST, &[long(1, &[64, 1]), long(2, &list(&cert::SIGNS)), vec![0, 0]].concat());
                self.say(DONE, &[]);
                self.go(now);
                self.step = Step::Cert;
            }
            (false, Step::Cert, CERT) => {
                self.certificate(b)?;
                self.step = Step::Key;
            }
            (false, Step::Key, C_KEY) => {
                let public = r.long(1)?.to_vec();
                r.end()?;
                self.agree(&public)?;
                self.secret();
                self.keys();
                self.step = Step::Verify;
            }
            (false, Step::Verify, C_VERIFY) => {
                let (kind, sig) = (r.u16()?, r.long(2)?);
                r.end()?;
                self.far_key.as_ref()?.verify(kind, &self.said[..before], sig)?;
                self.step = Step::Finish;
                self.catch_up(now);
            }
            (_, Step::Finish, FINISHED) => {
                let who = if self.client { "server finished" } else { "client finished" };
                let want = prf(&self.master, who, digest(&SHA256, &self.said[..before]).as_ref(), 12);
                // Only with the new key.
                if !same_bytes(&want, b) || self.seen == 0 {
                    self.fail(51, "the other side has heard something else");
                    return None;
                }
                if !self.client {
                    self.flight.clear();
                    self.finish();
                    self.fly();
                }
                self.again = None;
                (self.step, self.state) = (Step::Ready, State::Connected);
                self.said = vec![];
            }
            _ => {
                self.fail(10, "the other side has said something out of turn");
                return None;
            }
        }
        Some(())
    }
    /// Reads records that came too early.
    fn catch_up(&mut self, now: Instant) {
        for e in std::mem::take(&mut self.early) {
            self.hear(&e, now);
        }
    }
    fn say_cert(&mut self) {
        let c = self.cert.der.clone();
        self.say(CERT, &long(3, &long(3, &c)));
    }
    /// The certificate of the other side has to be the one that was told of.
    fn certificate(&mut self, b: &[u8]) -> Option<()> {
        let mut all = In(b);
        let mut r = In(all.long(3)?);
        all.end()?;
        let c = r.long(3)?;
        let known = self.prints.iter().any(|(h, want)| cert::print(h, c).is_some_and(|p| p == *want));
        if !known {
            self.fail(42, "the certificate is not the one that was told of");
            return None;
        }
        self.far_key = Some(cert::public(c)?);
        self.far_cert = c.to_vec();
        Some(())
    }
    fn signature(&self, what: &[u8]) -> Option<Vec<u8>> {
        // Who does not say has only the oldest, which is not good enough.
        let kind = *self.cert.kinds().iter().find(|k| self.far_signs.contains(k))?;
        Some([&kind.to_be_bytes()[..], &long(2, &self.cert.sign(kind, what)?)].concat())
    }
    /// The public part of a new key.
    fn public(&mut self) -> Option<Vec<u8>> {
        if self.private.is_empty() {
            self.private = if self.group == X25519 { random(32) } else { Curve::new("P-256")?.make() };
        }
        if self.group == X25519 { ec::x25519_public(&self.private) } else { Curve::new("P-256")?.public(&self.private) }
    }
    fn agree(&mut self, far: &[u8]) -> Option<()> {
        self.public()?;
        self.master = match self.group {
            X25519 => ec::x25519(&self.private, far)?,
            P256 => Curve::new("P-256")?.agree(&self.private, far)?,
            _ => return None,
        };
        Some(())
    }
    /// Makes the secret of all the others, once both have said their part of the key.
    fn secret(&mut self) {
        self.master = if self.whole { prf(&self.master, "extended master secret", digest(&SHA256, &self.said).as_ref(), 48) } else { prf(&self.master, "master secret", &[&self.c_random[..], &self.s_random].concat(), 48) };
        self.private.clear();
    }
    fn keys(&mut self) {
        let k = prf(&self.master, "key expansion", &[&self.s_random[..], &self.c_random].concat(), 40);
        let [c, s] = [Seal::new(&k[..16], &k[32..36]), Seal::new(&k[16..32], &k[36..])];
        let (own, far) = if self.client { (c, s) } else { (s, c) };
        (self.own, self.far) = (Some(own), Some(far));
    }
    /// Changes over to the new key, and says what has been heard.
    fn finish(&mut self) {
        self.flight.push((0, SWITCH, vec![1]));
        self.epoch = 1;
        let who = if self.client { "client finished" } else { "server finished" };
        let b = prf(&self.master, who, digest(&SHA256, &self.said).as_ref(), 12);
        self.say(FINISHED, &b);
    }
    /// The keys for sound and pictures (RFC 5764), if both want any.
    pub fn media(&self) -> Option<Media> {
        let profile = self.profile.filter(|_| self.step == Step::Ready)?;
        let salt = if profile == GCM { 12 } else { 14 };
        let k = prf(&self.master, "EXTRACTOR-dtls_srtp", &[&self.c_random[..], &self.s_random].concat(), 2 * (16 + salt));
        let [c, s] = [0, 1].map(|i| (k[16 * i..16 * (i + 1)].to_vec(), k[32 + salt * i..32 + salt * (i + 1)].to_vec()));
        let (own, far) = if self.client { (c, s) } else { (s, c) };
        Some(Media { profile, own, far })
    }
    /// The same for sound and pictures, or nothing if there are none.
    pub fn media_cipher(&self) -> &'static str {
        match self.profile {
            Some(GCM) => "SRTP_AEAD_AES_128_GCM",
            Some(CM) => "SRTP_AES128_CM_HMAC_SHA1_80",
            _ => "",
        }
    }
    pub fn cipher(&self) -> &'static str {
        if self.suite == RSA_SUITE { "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256" } else { "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prints(c: &Cert) -> Vec<(String, String)> {
        vec![("sha-256".into(), c.print())]
    }
    struct Two {
        now: Instant,
        s: [Dtls; 2],
    }
    impl Two {
        fn new(a: Cert, b: Cert) -> Two {
            let now = Instant::now();
            let (pa, pb) = (prints(&a), prints(&b));
            Two { now, s: [Dtls::new(true, Arc::new(a), pb, now), Dtls::new(false, Arc::new(b), pa, now)] }
        }
        /// Carries datagrams there and back; `f` says what becomes of each.
        fn run(&mut self, mut f: impl FnMut(usize, Vec<u8>) -> Vec<Vec<u8>>) {
            for _ in 0..200 {
                let l: Vec<(usize, Vec<u8>)> = (0..2).flat_map(|i| std::mem::take(&mut self.s[i].out).into_iter().map(move |d| (i, d)).collect::<Vec<_>>()).collect();
                if l.is_empty() {
                    match self.s.iter().filter_map(|s| s.next()).min() {
                        Some(t) if t > self.now + Duration::from_secs(20) => return,
                        Some(t) => self.now = t,
                        None => return,
                    }
                    self.s.iter_mut().for_each(|s| s.tick(self.now));
                }
                for (i, d) in l {
                    assert!(d.len() <= MTU);
                    for d in f(i, d) {
                        self.s[1 - i].hear(&d, self.now);
                    }
                }
            }
        }
        fn good(&mut self) {
            assert_eq!([&self.s[0].state, &self.s[1].state], [&State::Connected; 2]);
            for (i, t) in [(0, &b"from one"[..]), (1, b"from the other")] {
                assert!(self.s[i].send(t));
                let d = self.s[i].out.pop_back().unwrap();
                assert!(!d.windows(t.len()).any(|w| w == t));
                // Whatever is changed or comes twice is not there.
                for k in 0..d.len() {
                    let mut bad = d.clone();
                    bad[k] ^= 1;
                    self.s[1 - i].hear(&bad, self.now);
                    self.s[1 - i].hear(&d[..k], self.now);
                }
                assert!(self.s[1 - i].data.is_empty());
                self.s[1 - i].hear(&d, self.now);
                self.s[1 - i].hear(&d, self.now);
                assert_eq!(self.s[1 - i].data.drain(..).collect::<Vec<_>>(), [t]);
            }
            let (a, b) = (self.s[0].media().unwrap(), self.s[1].media().unwrap());
            assert!((&a.own, &a.far) == (&b.far, &b.own) && a.own != a.far && a.profile == GCM);
        }
    }
    fn ec() -> Cert {
        Cert::new(cert::now() + 1e9)
    }

    #[test]
    fn handshake() {
        for (a, b) in [(ec(), ec()), (cert::tests::an_rsa(), ec()), (ec(), cert::tests::an_rsa())] {
            let suite = if b.is_rsa() { RSA_SUITE } else { EC_SUITE };
            let mut t = Two::new(a, b);
            t.run(|_, d| vec![d]);
            t.good();
            assert!(t.s[0].suite == suite && t.s[0].whole && t.s[0].far_cert == t.s[1].cert.der);
            t.s[0].close();
            t.run(|_, d| vec![d]);
            assert_eq!(t.s[1].state, State::Closed);
        }
    }
    #[test]
    fn datagrams_get_lost() {
        // Every one of the first ones is lost once, one after the other; twice, backwards and in bits as well.
        for lost in 0..12 {
            let mut t = Two::new(ec(), ec());
            let mut n = 0;
            t.run(|_, d| {
                n += 1;
                if n - 1 == lost { vec![] } else { vec![d.clone(), d] }
            });
            t.good();
        }
        let mut t = Two::new(ec(), ec());
        t.run(|_, d| {
            let (mut l, mut r) = (vec![], &d[..]);
            while !r.is_empty() {
                let (a, b) = r.split_at(13 + u16::from_be_bytes([r[11], r[12]]) as usize);
                l.insert(0, a.to_vec());
                r = b;
            }
            l
        });
        t.good();
    }
    /// A hello so large that it comes in parts, as browsers send it.
    #[test]
    fn in_parts() {
        let mut t = Two::new(ec(), ec());
        t.run(|i, d| {
            if i == 1 || d[0] != HAND || d[13] != C_HELLO {
                return vec![d];
            }
            let m = &d[13..];
            let part = |a: usize, b: usize, no: u8| {
                let b = [&m[..6], &a.to_be_bytes()[5..], &(b - a).to_be_bytes()[5..], &m[12 + a..12 + b]].concat();
                [&[HAND, 0xfe, 0xff, 0, 0, 0, 0, 0, 0, 1, no][..], &long(2, &b)].concat()
            };
            let len = m.len() - 12;
            vec![part(90, len, 0), part(0, 50, 1), part(40, 100, 2)]
        });
        t.good();
    }
    /// A server that first wants to see that somebody is there.
    #[test]
    fn with_a_cookie() {
        let mut t = Two::new(ec(), ec());
        let q = [&[VERIFY_HELLO, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 7, 0xfe, 0xff, 4][..], b"cook"].concat();
        let d = [&[HAND, 0xfe, 0xff, 0, 0, 0, 0, 0, 0, 0, 0][..], &long(2, &q)].concat();
        let now = t.now;
        t.s[0].out.clear();
        t.s[0].hear(&d, now);
        // Its next hello is number one, so the other side has to have heard number nought.
        t.s[1].far_no = 1;
        t.s[1].own_no = 1;
        assert!(t.s[0].out[0].windows(4).any(|w| w == b"cook"));
        t.run(|_, d| vec![d]);
        t.good();
    }
    #[test]
    fn somebody_else() {
        // A certificate that nobody has told of, on either side.
        for wrong in 0..2 {
            let mut t = Two::new(ec(), ec());
            t.s[wrong].prints = prints(&ec());
            t.run(|_, d| vec![d]);
            assert_eq!(t.s[wrong].state, State::Failed("the certificate is not the one that was told of"));
            assert!(matches!(t.s[1 - wrong].state, State::Failed(_)));
        }
        // The right certificate, but without its key.
        for wrong in 0..2 {
            let (a, b) = (ec(), ec());
            let mut fake = [&a, &b][wrong].clone();
            let mut bytes = fake.save();
            bytes[13..45].copy_from_slice(&ec().save()[13..45]);
            assert!(Cert::load(&bytes).is_none());
            fake = Cert::fake(&bytes);
            let mut t = Two::new(a, b);
            t.s[wrong].cert = Arc::new(fake);
            t.run(|_, d| vec![d]);
            assert!(t.s.iter().all(|s| matches!(s.state, State::Failed(_))), "{:?}", [&t.s[0].state, &t.s[1].state]);
        }
        // Somebody in the middle who changes any byte of what is said.
        let mut n = 0;
        for at in (13..700).step_by(23) {
            let mut t = Two::new(ec(), ec());
            t.run(|_, mut d| {
                if let Some(b) = d.get_mut(at) {
                    *b ^= 4;
                    n += 1;
                }
                vec![d]
            });
            // Never do both believe that all is well, unless nothing was changed that they have heard.
            let ok = t.s.iter().all(|s| s.state == State::Connected);
            assert!(!ok || t.s[0].media() == t.s[1].media().map(|m| Media { own: m.far, far: m.own, ..m }));
        }
        assert!(n > 100);
    }
    #[test]
    fn nonsense() {
        let mut seed = 7u32;
        let mut t = Two::new(ec(), ec());
        t.run(|_, d| {
            let mut l = vec![];
            for _ in 0..20 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let mut b = d.clone();
                let i = seed as usize % b.len();
                b.truncate(i.max(1));
                l.push(b);
            }
            l.push(d);
            l
        });
        t.good();
    }
    /// The function's example on the list of the working group.
    #[test]
    fn keys_of_the_standard() {
        let h = crate::crypto::tests::hex;
        let o = prf(&h("9bbe436ba940f017b17652849a71db35"), "test label", &h("a0ba9f936cda311827a6f796ffd5198c"), 100);
        assert_eq!(o, h("e3f229ba727be17b8d122620557cd453c2aab21d07c3d495329b52d4e61edb5a6b301791e90d35c9c9a46b4e14baf9af0fa022f7077def17abfd3797c0564bab4fbc91666e9def9b97fce34f796789baa48082d122ee42c5a72e5a5110fff70187347b66"));
    }
}
