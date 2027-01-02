//! Sound and pictures over a connection (RFC 3550): puts what comes into order, asks for what is missing, and tells
//! the other side how it goes. Pictures are handed on as they are, for whoever plays them; sound is decoded here.
use super::bits::{self, Down, Kind};
use super::dtls;
use super::srtp::{whole, Srtp};
use crate::media::av::{Decoder, Step};
use crate::media::player::live::{Ear, Feed, Piece, Tap};
use crate::media::{Codec, Packet, Track};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What both sides have agreed on: one of these for each section of the descriptions.
#[derive(Clone, Default)]
pub struct Plan {
    pub parts: Vec<Part>,
    /// The name under which everything is ours.
    pub name: String,
}
#[derive(Clone)]
pub struct Part {
    pub mid: String,
    /// What may come, by the numbers that we have said.
    pub kinds: Vec<(u8, Kind)>,
    /// With this number the packets say to which section they belong.
    pub mid_ext: u8,
    /// And with this one, how their colours are meant.
    pub look_ext: u8,
    /// How loud the sound in a packet is (RFC 6464).
    pub level_ext: u8,
    /// With this one all packets of the connection are counted together, so that we can say when each has come.
    pub all_ext: u8,
    /// Where it goes, if we want to have it.
    pub hear: Option<Arc<Feed>>,
    /// Those who send, if the description has said it.
    pub from: Vec<u32>,
    pub nack: bool,
    pub pli: bool,
    pub say: Option<Say>,
}
#[derive(Clone)]
pub struct Say {
    pub ssrc: u32,
    pub kind: (u8, Kind),
    /// The number for tones of a telephone (RFC 4733), if the other side takes them.
    pub tones: Option<u8>,
    pub tap: Option<Arc<Tap>>,
}

struct Pkt {
    stamp: u32,
    end: bool,
    data: Vec<u8>,
}
/// Somebody who sends.
struct In {
    part: usize,
    kind: Kind,
    first: u64,
    top: u64,
    count: u64,
    bytes: u64,
    /// In steps of the time stamp.
    jitter: f64,
    transit: Option<i64>,
    /// What there was at the last report, and the time of their last one with when that came.
    then: (u64, u64),
    said: Option<(u32, Instant)>,
    /// The next packet that is wanted, and those that are there already.
    next: Option<u64>,
    held: BTreeMap<u64, Pkt>,
    /// Since when something is missing before them.
    since: Option<Instant>,
    /// When to ask for each of the missing ones again.
    asks: BTreeMap<u64, (Instant, u8)>,
    /// Pictures only go on with one that needs none before it.
    torn: bool,
    /// The matrix of high definition, and all values of a byte.
    colours: Option<(bool, bool)>,
    /// How far below the loudest there can be they say it is.
    level: Option<u8>,
    asked: Option<Instant>,
    wants: bool,
    dec: Option<Decoder>,
    track: Option<Arc<Track>>,
    /// The time stamp without running over.
    stamp: Option<u64>,
    last: [f32; 2],
    step: usize,
    frames: u64,
    keys: u64,
    nacks: u64,
    plis: u64,
}
/// A tone that is being sent instead of sound: what it is, how long it takes, its time stamp and how much of it has gone out.
struct Tone {
    code: u8,
    len: u32,
    stamp: u32,
    done: u32,
}
/// Something that we send.
struct Out {
    part: usize,
    ear: Option<Arc<Ear>>,
    down: Option<Down>,
    q: VecDeque<f32>,
    tone: Option<Tone>,
    pt: u8,
    kind: Kind,
    seq: u16,
    stamp: u32,
    due: Option<Instant>,
    at: Instant,
    count: u64,
    bytes: u64,
    /// How they say it goes: there and back, lost ones, jitter.
    trip: Option<f64>,
    lost: (f64, i64),
    jitter: f64,
}

pub struct Rtp {
    keys: Srtp,
    plan: Plan,
    poke: Arc<dyn Fn() + Send + Sync>,
    ins: HashMap<u32, In>,
    outs: HashMap<u32, Out>,
    me: u32,
    report: Option<Instant>,
    /// Where those have stopped that do not send any more: the next number and time stamp.
    gone: HashMap<u32, (u16, u32)>,
    /// Datagrams for the other side.
    pub out: Vec<Vec<u8>>,
    /// Sections from which something has come for the first time, with who sends it and its time stamp.
    pub heard: Vec<(String, u32)>,
    told: Vec<String>,
    came: Came,
}
/// When each packet has come, for the other side to find out how much gets through
/// (draft-holmer-rmcat-transport-wide-cc-extensions-01).
#[derive(Default)]
struct Came {
    last: Option<u64>,
    /// By number, in quarters of a millisecond.
    l: BTreeMap<u64, i64>,
    /// Up to here they have been told of.
    from: u64,
    due: Option<Instant>,
    no: u8,
    ssrc: u32,
}
const REPORT: Duration = Duration::from_secs(1);
/// Missing sound is waited for so long, missing pictures so long, and asked for so often.
const LATE_SOUND: Duration = Duration::from_millis(60);
const LATE_FILM: Duration = Duration::from_millis(400);
const ASK: Duration = Duration::from_millis(60);
/// A picture that needs none before it is asked for at most this often.
const KEY: Duration = Duration::from_millis(400);
const MOST_HELD: usize = 4000;
const MOST_BYTES: usize = 24 << 20;
const MOST_ASKS: u64 = 400;
/// 20 milliseconds of sound.
const PIECE: usize = 160;

/// So often the times are told, and so many packets at once.
const TIMES: Duration = Duration::from_millis(100);
const MOST_TIMES: u64 = 2000;

fn n16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn n32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
/// The time as reports have it: seconds since 1900 and their 2^32nd parts.
fn clock() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (t.as_secs() + 2_208_988_800) << 32 | ((t.subsec_nanos() as u64) << 32) / 1_000_000_000
}
/// One of the short extra parts of a packet.
fn extra(b: &[u8], id: u8) -> Option<&[u8]> {
    if id == 0 || b.first()? & 16 == 0 {
        return None;
    }
    let at = 12 + 4 * (b[0] & 15) as usize;
    let (kind, n) = (n16(b, at)?, n16(b, at + 2)? as usize * 4);
    let mut l = b.get(at + 4..at + 4 + n)?;
    while let Some((&a, rest)) = l.split_first() {
        if a == 0 {
            l = rest;
            continue;
        }
        let (i, n, rest) = match kind {
            0xbede if a >> 4 == 15 => return None,
            0xbede => (a >> 4, (a & 15) as usize + 1, rest),
            k if k >> 4 == 0x100 => (a, *rest.first()? as usize, &rest[1..]),
            _ => return None,
        };
        let v = rest.get(..n)?;
        if i == id {
            return Some(v);
        }
        l = &rest[n..];
    }
    None
}
fn chunk(kind: u8, count: usize, body: &[u8]) -> Vec<u8> {
    let mut b = vec![0x80 | count as u8, kind];
    b.extend((body.len() as u16 / 4).to_be_bytes());
    b.extend(body);
    b
}

impl Came {
    fn note(&mut self, seq: u16, ssrc: u32, start: Instant, now: Instant) {
        let n = whole(self.last, seq);
        self.last = Some(self.last.map_or(n, |l| l.max(n)));
        self.ssrc = ssrc;
        if self.l.is_empty() && self.due.is_none() && self.no == 0 {
            self.from = n;
        }
        if n >= self.from {
            self.l.insert(n, (now - start).as_micros() as i64 / 250);
            self.due.get_or_insert(now + TIMES);
        }
    }
    /// What there is to say, or the first part of it.
    fn tell(&mut self, me: u32) -> Option<Vec<u8>> {
        let (&first, &at) = self.l.first_key_value()?;
        // Too much is missing to say it of each.
        if first - self.from >= MOST_TIMES {
            self.from = first;
        }
        let base = self.from;
        let mut last = at.div_euclid(256) * 256;
        let head = last / 256;
        let (mut marks, mut times) = (vec![], vec![]);
        while let Some((&n, &t)) = self.l.first_key_value() {
            let d = t - last;
            if n - base >= MOST_TIMES || i16::try_from(d).is_err() {
                break;
            }
            marks.resize((n - base) as usize, 0u16);
            marks.push(if (0..256).contains(&d) { 1 } else { 2 });
            if (0..256).contains(&d) { times.push(d as u8) } else { times.extend((d as i16).to_be_bytes()) }
            last = t;
            self.l.pop_first();
        }
        self.from = base + marks.len() as u64;
        if marks.is_empty() {
            return None;
        }
        let mut b = [me.to_be_bytes(), self.ssrc.to_be_bytes()].concat();
        b.extend((base as u16).to_be_bytes());
        b.extend((marks.len() as u16).to_be_bytes());
        b.extend(&(head as i32).to_be_bytes()[1..]);
        b.push(self.no);
        self.no = self.no.wrapping_add(1);
        let mut l = &marks[..];
        while let Some(&m) = l.first() {
            let same = l.iter().take_while(|x| **x == m).count();
            let n = if same >= 7 {
                b.extend((m << 13 | same as u16).to_be_bytes());
                same
            } else {
                let v = (0..7).fold(3, |a, i| a << 2 | l.get(i).copied().unwrap_or(0));
                b.extend((v as u16).to_be_bytes());
                l.len().min(7)
            };
            l = &l[n..];
        }
        b.extend(times);
        b.resize(b.len().next_multiple_of(4), 0);
        Some(chunk(205, 15, &b))
    }
}

impl In {
    fn new(part: usize, kind: Kind, no: u64) -> In {
        In { part, kind, first: no, top: no, count: 0, bytes: 0, jitter: 0., transit: None, then: (0, 0), said: None, next: None, held: BTreeMap::new(), since: None, asks: BTreeMap::new(), torn: true, colours: None, level: None, asked: None, wants: false, dec: None, track: None, stamp: None, last: [0.; 2], step: 0, frames: 0, keys: 0, nacks: 0, plis: 0 }
    }
    fn lost(&self) -> i64 {
        (self.top - self.first + 1) as i64 - self.count as i64
    }
    fn count(&mut self, no: u64, stamp: u32, n: usize, start: Instant, now: Instant) {
        self.count += 1;
        self.bytes += n as u64;
        self.top = self.top.max(no);
        self.first = self.first.min(no);
        let at = (now - start).as_micros() as i64 * self.kind.clock() as i64 / 1_000_000;
        let transit = (at as u32).wrapping_sub(stamp) as i32 as i64;
        if let Some(t) = self.transit.replace(transit) {
            let d = ((transit - t) as i32).unsigned_abs() as f64;
            self.jitter += (d.min(self.kind.clock() as f64) - self.jitter) / 16.;
        }
    }
    /// What a report says about it.
    fn block(&mut self, ssrc: u32, now: Instant) -> Vec<u8> {
        let all = self.top - self.first + 1;
        let (want, got) = (all.saturating_sub(self.then.0), self.count.saturating_sub(self.then.1));
        self.then = (all, self.count);
        let part = if want > got { ((want - got) * 256 / want).min(255) as u32 } else { 0 };
        let lost = self.lost().clamp(-0x80_0000, 0x7f_ffff) as u32 & 0xff_ffff;
        let (last, since) = self.said.map_or((0, 0), |s| (s.0, ((now - s.1).as_secs_f64() * 65536.) as u32));
        [ssrc, part << 24 | lost, self.top as u32, self.jitter as u32, last, since].iter().flat_map(|n| n.to_be_bytes()).collect()
    }
    /// The time stamp with its upper parts.
    fn time(&mut self, stamp: u32) -> u64 {
        let t = match self.stamp {
            None => 1 << 32 | stamp as u64,
            Some(l) => l.saturating_add_signed(stamp.wrapping_sub(l as u32) as i32 as i64),
        };
        self.stamp = Some(t);
        t
    }

    // ---- sound
    fn sound(&mut self, feed: &Feed, now: Instant) {
        loop {
            let Some((&no, _)) = self.held.first_key_value() else { return self.since = None };
            let next = *self.next.get_or_insert(no);
            if no < next {
                self.held.pop_first();
                continue;
            }
            if no > next {
                let since = *self.since.get_or_insert(now);
                if now < since + LATE_SOUND && self.held.len() < 8 {
                    return;
                }
                // It fades instead of ending with a click.
                let n = ((no - next).min(5) as usize * self.step).min(self.hz() as usize / 5);
                if n > 0 {
                    let last = std::mem::take(&mut self.last);
                    let k = 200. / self.hz() as f32;
                    feed.push(Piece::Sound(self.hz(), Arc::new((0..n).map(|i| last.map(|v| v * (1. - i as f32 * k).max(0.))).collect())));
                }
                self.next = Some(no);
            }
            self.since = None;
            let p = self.held.pop_first().unwrap().1;
            self.next = Some(no + 1);
            self.time(p.stamp);
            let l = self.decode(&p.data);
            if let Some(l) = l.last() {
                self.last = *l;
            }
            if !l.is_empty() {
                (self.step, self.frames) = (l.len(), self.frames + 1);
                feed.push(Piece::Sound(self.hz(), Arc::new(l)));
            }
        }
    }
    fn hz(&self) -> u32 {
        self.kind.clock()
    }
    fn decode(&mut self, d: &[u8]) -> Vec<[f32; 2]> {
        match self.kind {
            Kind::Ulaw => return d.iter().map(|b| [bits::from_ulaw(*b); 2]).collect(),
            Kind::Alaw => return d.iter().map(|b| [bits::from_alaw(*b); 2]).collect(),
            _ => {}
        }
        let mut l = vec![];
        if d.is_empty() {
            return l;
        }
        let track = self.track.get_or_insert_with(|| {
            let extra = [&b"OpusHead\x01\x02\0\0"[..], &48_000u32.to_le_bytes(), &[0, 0, 0]].concat();
            Arc::new(Track { id: 0, codec: Codec::Opus, extra, size: (0, 0), pixel: (1, 1), turn: 0, rate: 48_000, channels: 2 })
        }).clone();
        if self.dec.is_none() {
            self.dec = Decoder::new(&track, 1).ok();
        }
        let Some(dec) = &mut self.dec else { return l };
        let mut good = dec.send(Some(&Packet { track, pts: 0, dts: 0, dur: 0, key: true, data: d.into(), veil: None }));
        loop {
            match dec.take() {
                Step::Frame(raw) => good &= dec.samples(&raw, &mut l) == Some(48_000),
                Step::Failed => {
                    good = false;
                    break;
                }
                _ => break,
            }
        }
        if !good || !l.iter().flatten().all(|v| v.abs() <= 4.) {
            self.dec = None;
            l.clear();
        }
        l
    }

    // ---- pictures
    fn film(&mut self, feed: &Feed, now: Instant) {
        loop {
            let Some((&no, p)) = self.held.first_key_value() else { return self.since = None };
            let next = match self.next {
                Some(n) => n,
                // The first of all may have been overtaken by others.
                None if bits::begins(self.kind, &p.data).0 || self.held.len() > 20 => *self.next.insert(no),
                None => return,
            };
            if no < next {
                self.held.pop_first();
                continue;
            }
            // As much of the picture as is there without a gap.
            let stamp = p.stamp;
            let mut l: Vec<&[u8]> = vec![];
            let mut end = None;
            for (i, (&n, p)) in self.held.iter().enumerate() {
                if n != next + i as u64 {
                    break;
                }
                if p.stamp != stamp {
                    end = Some(n);
                    break;
                }
                if !p.data.is_empty() {
                    l.push(&p.data);
                }
                if p.end {
                    end = Some(n + 1);
                    break;
                }
            }
            if let Some(end) = end {
                let done = bits::whole(self.kind, &l).filter(|w| !self.torn || w.0);
                let empty = l.is_empty();
                self.held = self.held.split_off(&end);
                (self.next, self.since) = (Some(end), None);
                self.asks = self.asks.split_off(&end);
                match done {
                    Some((key, data)) => {
                        self.torn = false;
                        self.frames += 1;
                        self.keys += key as u64;
                        let pts = (self.time(stamp) as i64 - (1 << 32)) * 100 / 9;
                        let codec = [Codec::Vp8, Codec::Vp9, Codec::Av1][self.kind as usize - Kind::Vp8 as usize];
                        let size = Some(key).filter(|k| *k).and_then(|_| bits::size(self.kind, &data)).or(self.track.as_ref().map(|t| t.size)).unwrap_or_default();
                        if self.track.as_ref().is_none_or(|t| t.codec != codec || t.size != size) {
                            self.track = Some(Arc::new(Track { id: 0, codec, extra: vec![], size, pixel: (1, 1), turn: 0, rate: 0, channels: 0 }));
                        }
                        feed.push(Piece::Film(Arc::new(Packet { track: self.track.clone().unwrap(), pts, dts: pts, dur: 0, key, data: data.into(), veil: None }), self.colours));
                    }
                    None if empty => {}
                    None => (self.torn, self.wants) = (true, true),
                }
                continue;
            }
            if self.since.is_none_or(|s| now < s + LATE_FILM) && self.held.len() < MOST_HELD {
                self.since.get_or_insert(now);
                return;
            }
            // It does not come any more. Perhaps there is one further on that needs none of this.
            let at = self.held.iter().find(|(n, p)| **n > next && bits::begins(self.kind, &p.data).1).map(|p| *p.0).unwrap_or(self.top + 1);
            self.held = self.held.split_off(&at);
            self.asks = self.asks.split_off(&at);
            (self.next, self.since, self.torn, self.wants) = (Some(at), None, true, true);
        }
    }
    /// Notes which packets are missing.
    fn miss(&mut self, now: Instant) {
        let Some(next) = self.next else { return };
        let from = next.max(self.top.saturating_sub(MOST_ASKS));
        let was = std::mem::take(&mut self.asks);
        // A little later, as some only come in another order.
        self.asks = (from..self.top).filter(|n| !self.held.contains_key(n)).map(|n| (n, was.get(&n).copied().unwrap_or((now + Duration::from_millis(8), 0)))).collect();
    }
    fn due(&self) -> Option<Instant> {
        let wait = if self.kind.video() { LATE_FILM } else { LATE_SOUND };
        [self.since.map(|s| s + wait), self.asks.values().map(|a| a.0).min(), if self.wants { Some(self.asked.map_or(Instant::now(), |a| a + KEY)) } else { None }].into_iter().flatten().min()
    }
}

impl Out {
    /// There is something to send again. After a break, its time is that of the clock.
    fn wake(&mut self, now: Instant) {
        if self.due.is_some() {
            return;
        }
        if self.count > 0 {
            let piece = PIECE as u32;
            self.stamp = self.stamp.wrapping_add(((now - self.at).as_millis() as u32 * 8).saturating_sub(piece) / piece * piece);
        }
        self.due = Some(now);
    }
    fn packet(&mut self, part: &Part, ssrc: u32, pt: u8, first: bool, stamp: u32, level: Option<u8>, body: &[u8]) -> Vec<u8> {
        let mid = part.mid.as_bytes();
        let mut e = vec![];
        if (1..15).contains(&part.mid_ext) && (1..=16).contains(&mid.len()) {
            e.push(part.mid_ext << 4 | (mid.len() as u8 - 1));
            e.extend(mid);
        }
        if let Some(l) = level.filter(|_| (1..15).contains(&part.level_ext)) {
            e.extend([part.level_ext << 4, l]);
        }
        let mut b = vec![0x80 | (!e.is_empty() as u8) << 4, pt | (first as u8) << 7];
        b.extend(self.seq.to_be_bytes());
        b.extend(stamp.to_be_bytes());
        b.extend(ssrc.to_be_bytes());
        if !e.is_empty() {
            e.resize(e.len().next_multiple_of(4), 0);
            b.extend([0xbe, 0xde, 0, e.len() as u8 / 4]);
            b.extend(e);
        }
        b.extend(body);
        self.seq = self.seq.wrapping_add(1);
        (self.count, self.bytes) = (self.count + 1, self.bytes + body.len() as u64);
        b
    }
}
/// How far sound is below the loudest there can be, in decibels, with a mark if somebody could be speaking.
fn level(l: &[f32]) -> u8 {
    let power = l.iter().map(|v| v * v).sum::<f32>() / l.len().max(1) as f32;
    let d = (-10. * power.max(1e-13).log10()).round().clamp(0., 127.) as u8;
    d | ((d < 50) as u8) << 7
}

impl Rtp {
    /// `poke` is called on other threads when there is something to send (`pull`).
    pub fn new(m: &dtls::Media, poke: Arc<dyn Fn() + Send + Sync>) -> Option<Rtp> {
        let me = u32::from_be_bytes(crate::crypto::random(4).try_into().ok()?) | 1;
        Some(Rtp { keys: Srtp::new(m)?, plan: Plan::default(), poke, ins: HashMap::new(), outs: HashMap::new(), me, report: None, gone: HashMap::new(), out: vec![], heard: vec![], told: vec![], came: Came::default() })
    }
    /// Takes over what has been agreed on.
    pub fn plan(&mut self, p: Plan, now: Instant) {
        let was = std::mem::replace(&mut self.plan, p);
        let place = |i: usize| self.plan.parts.iter().position(|p| p.mid == was.parts[i].mid);
        self.ins.retain(|_, s| {
            let to = place(s.part).filter(|i| self.plan.parts[*i].hear.is_some());
            s.part = to.unwrap_or(0);
            to.is_some()
        });
        self.told.retain(|m| self.plan.parts.iter().any(|p| p.mid == *m && p.hear.is_some()));
        let mut old = std::mem::take(&mut self.outs);
        let mut bye = vec![];
        for (i, p) in self.plan.parts.iter().enumerate() {
            let Some(say) = p.say.as_ref().filter(|s| matches!(s.kind.1, Kind::Ulaw | Kind::Alaw)) else { continue };
            let (pt, kind) = say.kind;
            let mut o = old.remove(&say.ssrc).unwrap_or_else(|| {
                let r = crate::crypto::random(6);
                // Far from running over, so that both sides count from the same. One that was there before goes on where it
                // was: with the same key, no number may ever come again.
                let (seq, stamp) = self.gone.get(&say.ssrc).copied().unwrap_or((u16::from_be_bytes([r[0], r[1]]) & 0x7fff, n32(&r, 2).unwrap()));
                Out { part: i, ear: None, down: None, q: VecDeque::new(), tone: None, pt, kind, seq, stamp, due: None, at: now, count: 0, bytes: 0, trip: None, lost: (0., 0), jitter: 0. }
            });
            (o.part, o.pt, o.kind) = (i, pt, kind);
            let same = match (&o.ear, &say.tap) {
                (Some(e), Some(t)) => Arc::ptr_eq(&e.tap, t),
                (None, None) => true,
                _ => false,
            };
            if !same {
                let poke = self.poke.clone();
                o.ear = say.tap.as_ref().map(|t| Ear::new(t, move || poke()));
                (o.down, o.due) = (None, None);
                o.q.clear();
            }
            self.outs.insert(say.ssrc, o);
        }
        self.gone.extend(old.iter().map(|(s, o)| (*s, (o.seq, o.stamp))));
        bye.extend(old.keys().flat_map(|s| s.to_be_bytes()));
        if !bye.is_empty() {
            self.control(vec![chunk(201, 0, &self.me.to_be_bytes()), self.names(), chunk(203, bye.len() / 4, &bye)].concat());
        }
        self.report.get_or_insert(now + REPORT);
    }
    /// Sends a tone of so many milliseconds.
    pub fn tone(&mut self, mid: &str, code: u8, ms: u32, now: Instant) {
        for o in self.outs.values_mut() {
            let part = &self.plan.parts[o.part];
            if part.mid != mid || part.say.as_ref().is_none_or(|s| s.tones.is_none()) {
                continue;
            }
            o.wake(now);
            o.tone = Some(Tone { code, len: (ms * 8).clamp(PIECE as u32, 0xffff), stamp: o.stamp, done: 0 });
        }
        self.send(now);
    }
    /// Somebody wants a picture that needs none before it.
    pub fn fresh(&mut self, mid: &str) {
        for s in self.ins.values_mut().filter(|s| self.plan.parts[s.part].mid == mid) {
            s.wants = true;
        }
    }
    fn control(&mut self, b: Vec<u8>) {
        self.out.extend(self.keys.wrap_control(b));
    }
    fn names(&self) -> Vec<u8> {
        let ssrc = self.outs.keys().min().copied().unwrap_or(self.me);
        let name = &self.plan.name.as_bytes()[..self.plan.name.len().min(255)];
        let mut b = [&ssrc.to_be_bytes()[..], &[1, name.len() as u8], name, &[0]].concat();
        b.resize(b.len().next_multiple_of(4), 0);
        chunk(202, 1, &b)
    }

    /// Takes a datagram.
    pub fn hear(&mut self, b: &[u8], start: Instant, now: Instant) {
        if b.len() < 8 {
            return;
        }
        if (192..=223).contains(&b[1]) {
            if let Some(b) = self.keys.open_control(b) {
                self.told_by(&b, now);
            }
            return;
        }
        let Some((no, n, mut b)) = self.keys.open(b) else { return };
        if b[0] & 32 != 0 {
            let pad = *b.last().unwrap() as usize;
            if pad == 0 || pad > b.len() - n {
                return;
            }
            b.truncate(b.len() - pad);
        }
        let (pt, end, stamp, ssrc) = (b[1] & 127, b[1] & 128 != 0, n32(&b, 4).unwrap(), n32(&b, 8).unwrap());
        if !self.ins.contains_key(&ssrc) {
            let l = &self.plan.parts;
            let named = |p: &&Part| extra(&b, p.mid_ext).is_some_and(|m| m == p.mid.as_bytes());
            let of = |p: &&Part| p.kinds.iter().any(|k| k.0 == pt);
            let mut only = l.iter().filter(|p| p.hear.is_some() && of(p));
            let part = l.iter().find(named).or_else(|| l.iter().find(|p| p.from.contains(&ssrc))).or_else(|| only.next().filter(|_| only.next().is_none()));
            let Some(part) = part.filter(|p| p.hear.is_some()) else { return };
            let Some(kind) = part.kinds.iter().find(|k| k.0 == pt).map(|k| k.1) else { return };
            let at = l.iter().position(|p| std::ptr::eq(p, part)).unwrap();
            self.ins.insert(ssrc, In::new(at, kind, no));
        }
        let s = self.ins.get_mut(&ssrc).unwrap();
        let part = &self.plan.parts[s.part];
        let Some(kind) = part.kinds.iter().find(|k| k.0 == pt).map(|k| k.1) else { return };
        if kind != s.kind {
            // From here on it is something else.
            s.held.clear();
            s.asks.clear();
            (s.kind, s.dec, s.track, s.next, s.torn, s.transit, s.since) = (kind, None, None, None, true, None, None);
        }
        s.count(no, stamp, b.len() - n, start, now);
        if let Some(&[x, y]) = extra(&b, part.all_ext) {
            self.came.note(u16::from_be_bytes([x, y]), ssrc, start, now);
        }
        if let Some(&[_, _, matrix, range, ..]) = extra(&b, part.look_ext) {
            s.colours = Some((matches!(matrix, 1 | 9), range >> 4 & 3 == 2));
        }
        if let Some(&[l, ..]) = extra(&b, part.level_ext) {
            s.level = Some(l & 127);
        }
        if !self.told.contains(&part.mid) {
            self.told.push(part.mid.clone());
            self.heard.push((part.mid.clone(), ssrc));
        }
        let feed = part.hear.as_ref().unwrap();
        if s.held.values().map(|p| p.data.len()).sum::<usize>() > MOST_BYTES {
            s.held.clear();
            (s.next, s.torn, s.wants) = (None, true, true);
        }
        let (video, nack) = (kind.video(), part.nack);
        if s.next.is_none_or(|n| no >= n) {
            s.held.insert(no, Pkt { stamp, end, data: b.split_off(n) });
        }
        if video {
            // The first thing to be seen is a whole picture.
            s.wants |= s.torn && s.frames == 0 && s.asked.is_none() && s.count > 30;
            s.film(feed, now);
            if nack {
                s.miss(now);
            }
        } else {
            s.sound(feed, now);
        }
        self.ask(ssrc, now);
    }
    /// Asks for what is missing.
    fn ask(&mut self, ssrc: u32, now: Instant) {
        let Some(s) = self.ins.get_mut(&ssrc) else { return };
        let part = &self.plan.parts[s.part];
        let mut l: Vec<u16> = vec![];
        s.asks.retain(|_, a| a.1 < 6);
        for (n, a) in s.asks.iter_mut().filter(|a| a.1 .0 <= now) {
            *a = (now + ASK, a.1 + 1);
            l.push(*n as u16);
        }
        let mut out = vec![];
        if !l.is_empty() {
            s.nacks += 1;
            let mut b = [self.me.to_be_bytes(), ssrc.to_be_bytes()].concat();
            let mut i = 0;
            while i < l.len() {
                let (first, mut more) = (l[i], 0u16);
                i += 1;
                while i < l.len() && (1..=16).contains(&l[i].wrapping_sub(first)) {
                    more |= 1 << (l[i].wrapping_sub(first) - 1);
                    i += 1;
                }
                b.extend([first.to_be_bytes(), more.to_be_bytes()].concat());
            }
            out.push(chunk(205, 1, &b));
        }
        if s.wants && s.asked.is_none_or(|a| now >= a + KEY) {
            s.wants = false;
            if s.kind.video() && part.pli {
                (s.asked, s.plis) = (Some(now), s.plis + 1);
                out.push(chunk(206, 1, &[self.me.to_be_bytes(), ssrc.to_be_bytes()].concat()));
            }
        }
        if !out.is_empty() {
            let head = [chunk(201, 0, &self.me.to_be_bytes()), self.names()].concat();
            self.control([head, out.concat()].concat());
        }
    }
    /// What the other side says about all this.
    fn told_by(&mut self, mut b: &[u8], now: Instant) {
        while let Some(n) = n16(b, 2).map(|n| 4 * n as usize + 4).filter(|n| *n <= b.len() && b[0] >> 6 == 2) {
            let (one, rest) = b.split_at(n);
            b = rest;
            let count = (one[0] & 31) as usize;
            let blocks = match one[1] {
                200 => {
                    if let (Some(ssrc), Some(a), Some(z)) = (n32(one, 4), n32(one, 8), n32(one, 12)) {
                        if let Some(s) = self.ins.get_mut(&ssrc) {
                            s.said = Some((a << 16 | z >> 16, now));
                        }
                    }
                    28
                }
                201 => 8,
                203 => {
                    for i in 0..count {
                        if let Some(ssrc) = n32(one, 4 + 4 * i) {
                            self.ins.remove(&ssrc);
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            for i in 0..count {
                let Some(l) = one.get(blocks + 24 * i..blocks + 24 * (i + 1)) else { break };
                let w = |k: usize| n32(l, 4 * k).unwrap();
                let Some(o) = self.outs.get_mut(&w(0)) else { continue };
                o.lost = ((w(1) >> 24) as f64 / 256., ((w(1) << 8) as i32 >> 8) as i64);
                o.jitter = w(3) as f64 / 8000.;
                if w(4) != 0 {
                    let trip = ((clock() >> 16) as u32).wrapping_sub(w(4)).wrapping_sub(w(5)) as i32;
                    o.trip = Some(trip.max(0) as f64 / 65536.);
                }
            }
        }
    }

    /// Fetches what there is to send.
    pub fn pull(&mut self, now: Instant) {
        for o in self.outs.values_mut() {
            while let Some(Piece::Sound(hz, l)) = o.ear.as_ref().and_then(|e| e.take()) {
                if o.down.as_ref().is_none_or(|d| !d.of(hz)) {
                    o.down = Some(Down::new(hz));
                }
                o.down.as_mut().unwrap().run(&l, &mut o.q);
            }
            // Half a second is enough to wait.
            let over = o.q.len().saturating_sub(4000);
            o.q.drain(..over);
            if o.q.len() >= PIECE {
                o.wake(now);
            }
        }
        self.send(now);
    }
    fn send(&mut self, now: Instant) {
        for (ssrc, o) in &mut self.outs {
            while let Some(due) = o.due.filter(|d| *d <= now) {
                let part = &self.plan.parts[o.part];
                let tones = part.say.as_ref().and_then(|s| s.tones);
                if tones.is_none() {
                    o.tone = None;
                }
                if o.q.len() < PIECE && o.tone.is_none() {
                    o.due = None;
                    break;
                }
                let (n, stamp) = (o.q.len().min(PIECE), o.stamp);
                if let Some(t) = &mut o.tone {
                    // What would have been heard meanwhile is not.
                    o.q.drain(..n);
                    let (first, stamp) = (t.done == 0, t.stamp);
                    t.done = (t.done + PIECE as u32).min(t.len);
                    let (end, long) = (t.done == t.len, (t.done as u16).to_be_bytes());
                    let body = [t.code, (end as u8) << 7 | 10, long[0], long[1]];
                    // The last one is what counts, so there are three of it.
                    for i in 0..if end { 3 } else { 1 } {
                        let b = o.packet(part, *ssrc, tones.unwrap(), first && i == 0, stamp, None, &body);
                        self.out.extend(self.keys.wrap(b));
                    }
                    if end {
                        o.tone = None;
                    }
                } else {
                    let l: Vec<f32> = o.q.drain(..PIECE).collect();
                    let to = if o.kind == Kind::Ulaw { bits::to_ulaw } else { bits::to_alaw };
                    let body: Vec<u8> = l.iter().map(|v| to(*v)).collect();
                    let b = o.packet(part, *ssrc, o.pt, o.count == 0, stamp, Some(level(&l)), &body);
                    self.out.extend(self.keys.wrap(b));
                }
                (o.stamp, o.at) = (o.stamp.wrapping_add(PIECE as u32), now);
                // What waits for long is sent a bit faster.
                let step = if o.q.len() > 2400 { 15 } else { 20 };
                o.due = Some((due + Duration::from_millis(step)).max(now - Duration::from_millis(60)));
            }
        }
    }
    pub fn next(&self) -> Option<Instant> {
        self.ins.values().filter_map(|s| s.due()).chain(self.outs.values().filter_map(|o| o.due)).chain(self.came.due).chain(self.report.filter(|_| !self.ins.is_empty() || !self.outs.is_empty())).min()
    }
    pub fn tick(&mut self, now: Instant) {
        self.send(now);
        let l: Vec<u32> = self.ins.iter().filter(|s| s.1.due().is_some_and(|t| t <= now)).map(|s| *s.0).collect();
        for ssrc in l {
            let s = self.ins.get_mut(&ssrc).unwrap();
            let feed = self.plan.parts[s.part].hear.as_ref().unwrap();
            if s.kind.video() { s.film(feed, now) } else { s.sound(feed, now) }
            self.ask(ssrc, now);
        }
        if self.came.due.is_some_and(|t| t <= now) {
            self.came.due = None;
            while let Some(b) = self.came.tell(self.me) {
                self.control([chunk(201, 0, &self.me.to_be_bytes()), self.names(), b].concat());
            }
        }
        if self.report.is_none_or(|t| t > now) {
            return;
        }
        self.report = Some(now + REPORT);
        let mut blocks: Vec<Vec<u8>> = self.ins.iter_mut().take(31).map(|(ssrc, s)| s.block(*ssrc, now)).collect();
        let mut b = vec![];
        for (ssrc, o) in self.outs.iter().filter(|o| o.1.count > 0) {
            let l = std::mem::take(&mut blocks);
            let t = clock();
            let stamp = o.stamp.wrapping_sub(PIECE as u32).wrapping_add((now - o.at).as_millis() as u32 * 8);
            let head: Vec<u8> = [*ssrc, (t >> 32) as u32, t as u32, stamp, o.count as u32, o.bytes as u32].iter().flat_map(|n| n.to_be_bytes()).collect();
            b.extend(chunk(200, l.len(), &[head, l.concat()].concat()));
        }
        if b.is_empty() || !blocks.is_empty() {
            b.extend(chunk(201, blocks.len(), &[self.me.to_be_bytes().to_vec(), blocks.concat()].concat()));
        }
        b.extend(self.names());
        self.control(b);
    }
    /// How it goes, for `getStats`, as JSON.
    pub fn numbers(&self) -> String {
        let part = |i: usize| self.plan.parts[i].mid.replace(['"', '\\'], "");
        let mut l: Vec<String> = self.ins.iter().map(|(ssrc, s)| {
            format!(r#"{{"in":1,"mid":"{}","ssrc":{ssrc},"pt":{},"got":{},"bytes":{},"lost":{},"jitter":{},"frames":{},"keys":{},"nacks":{},"plis":{},"stamp":{},"level":{}}}"#, part(s.part), self.plan.parts[s.part].kinds.iter().find(|k| k.1 == s.kind).map_or(0, |k| k.0), s.count, s.bytes, s.lost(), s.jitter / s.kind.clock() as f64, s.frames, s.keys, s.nacks, s.plis, s.stamp.unwrap_or(0) as u32, s.level.map_or(-1, |l| l as i32))
        }).collect();
        l.extend(self.outs.iter().map(|(ssrc, o)| format!(r#"{{"in":0,"mid":"{}","ssrc":{ssrc},"pt":{},"sent":{},"bytes":{},"lost":{},"part":{},"jitter":{},"trip":{}}}"#, part(o.part), o.pt, o.count, o.bytes, o.lost.1, o.lost.0, o.jitter, o.trip.unwrap_or(-1.))));
        format!("[{}]", l.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn keys(turned: bool) -> dtls::Media {
        let k = |c: u8| (vec![c; 16], vec![c; 12]);
        let (own, far) = if turned { (k(1), k(2)) } else { (k(2), k(1)) };
        dtls::Media { profile: dtls::GCM, own, far }
    }
    fn part(mid: &str, kinds: Vec<(u8, Kind)>, hear: Option<Arc<Feed>>, say: Option<Say>) -> Part {
        Part { mid: mid.into(), kinds, mid_ext: 4, all_ext: 3, look_ext: 5, level_ext: 1, hear, from: vec![], nack: true, pli: true, say }
    }
    fn take(e: &Ear) -> Vec<Piece> {
        std::iter::from_fn(|| e.take()).collect()
    }

    /// Sound goes through, also if some of it is lost, and both know how it went.
    #[test]
    fn sound() {
        let start = Instant::now();
        let (from, to) = (Feed::new(false), Feed::new(false));
        let mut a = Rtp::new(&keys(true), Arc::new(|| {})).unwrap();
        let mut b = Rtp::new(&keys(false), Arc::new(|| {})).unwrap();
        let kinds = vec![(111, Kind::Opus), (0, Kind::Ulaw), (8, Kind::Alaw)];
        a.plan(Plan { parts: vec![part("x", kinds.clone(), None, None), part("s", kinds.clone(), None, Some(Say { ssrc: 77, kind: (0, Kind::Ulaw), tones: Some(126), tap: Some(Tap::new(from.clone())) }))], name: "me".into() }, start);
        b.plan(Plan { parts: vec![part("x", kinds.clone(), Some(Feed::new(false)), None), part("s", kinds, Some(to.clone()), None)], name: "you".into() }, start);
        let ear = Ear::new(&Tap::new(to), || {});
        let (mut got, mut n) = (vec![], 0);
        for i in 0..150u64 {
            let now = start + Duration::from_millis(20 * i);
            from.push(Piece::Sound(48_000, Arc::new((0..960).map(|k| [0.5 * ((i * 960 + k) as f32 * 0.05).sin(); 2]).collect())));
            a.pull(now);
            a.tick(now);
            for d in std::mem::take(&mut a.out) {
                n += 1;
                if n % 10 != 5 {
                    b.hear(&d, start, now);
                }
            }
            b.tick(now);
            for d in std::mem::take(&mut b.out) {
                a.hear(&d, start, now);
            }
            for p in take(&ear) {
                if let Piece::Sound(8000, l) = p {
                    got.extend(l.iter().map(|s| s[0]));
                }
            }
        }
        assert_eq!(b.heard, [("s".to_string(), 77)]);
        assert!((21_000..=24_000).contains(&got.len()), "{}", got.len());
        assert!((0.3..0.4).contains(&(got.iter().map(|v| v * v).sum::<f32>() / got.len() as f32).sqrt()));
        let (i, o) = (&b.ins[&77], &a.outs[&77]);
        assert!(i.lost() >= 12 && o.lost.1 >= 8 && o.lost.0 > 0. && o.trip.is_some(), "{} {:?}", i.lost(), o.lost);
        assert!(crate::json::parse(&a.numbers()).is_some() && crate::json::parse(&b.numbers()).is_some());
        assert_eq!(i.level, Some(9));
        // A tone goes instead of the sound, and ends with three packets that say the same.
        let now = start + Duration::from_secs(4);
        a.tone("s", 5, 60, now);
        for i in 1..5 {
            a.tick(now + Duration::from_millis(20 * i));
        }
        let mut open = Srtp::new(&keys(false)).unwrap();
        let l: Vec<Vec<u8>> = a.out.drain(..).filter(|b| b[1] & 127 == 126).filter_map(|b| open.open(&b).map(|x| x.2)).collect();
        assert_eq!(l.iter().map(|b| b[b.len() - 4..].to_vec()).collect::<Vec<_>>(), [[5, 10, 0, 160], [5, 10, 1, 64], [5, 138, 1, 224], [5, 138, 1, 224], [5, 138, 1, 224]]);
        assert!(l.iter().all(|b| b[4..8] == l[0][4..8]) && l.iter().map(|b| b[1] >> 7).eq([1, 0, 0, 0, 0]));
        // Whoever does not want it any more hears nothing.
        b.plan(Plan::default(), start);
        assert!(b.ins.is_empty());
    }

    /// What is said about when packets have come.
    #[test]
    fn times() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut c = Came::default();
        for (n, ms) in [(65_534, 100), (65_535, 101), (1, 103), (2, 303)] {
            c.note(n, 9, start, at(ms));
        }
        // From 65534 on, five of them; 64 milliseconds, the first of all; one row of marks; then the times.
        let head = [0x8f, 205, 0, 6, 0, 0, 0, 7, 0, 0, 0, 9, 0xff, 0xfe, 0, 5, 0, 0, 1, 0];
        let rest = [0b1101_0100, 0b0110_0000, 144, 4, 8, 3, 32, 0];
        assert_eq!(c.tell(7).unwrap(), [&head[..], &rest].concat());
        assert!(c.tell(7).is_none());
        // Many in a row; one that has overtaken others; one that comes after it was told of.
        for n in 3..100 {
            c.note(n, 9, start, at(400));
        }
        c.note(101, 9, start, at(402));
        c.note(100, 9, start, at(403));
        c.note(1, 9, start, at(403));
        let b = c.tell(7).unwrap();
        assert_eq!((&b[12..16], b[19]), (&[0, 3, 0, 99][..], 1));
        assert_eq!(b[20..24], [0x20, 98, 0b1110_0000, 0]);
        assert_eq!(b[24..28], [64, 0, 0, 0]);
        assert_eq!(b[24 + 97..], [12, 0xff, 0xfc]);
        // Whatever number of them is missing, it comes to an end.
        for gap in [1998, 1999, 2000, 2001, 2002, 30_000] {
            let mut c = Came::default();
            c.note(10, 9, start, at(0));
            assert!(c.tell(7).is_some());
            c.note(11 + gap, 9, start, at(200));
            let n = (0..5).take_while(|_| c.tell(7).is_some()).count();
            assert!((1..3).contains(&n) && c.l.is_empty(), "{gap} {n}");
        }
    }

    /// With one key, no number comes a second time, also not from somebody who has been away.
    #[test]
    fn away_and_back() {
        let start = Instant::now();
        let from = Feed::new(false);
        let mut a = Rtp::new(&keys(true), Arc::new(|| {})).unwrap();
        let mut b = Srtp::new(&keys(false)).unwrap();
        let plan = |on: bool| Plan { parts: vec![part("s", vec![(0, Kind::Ulaw)], None, on.then(|| Say { ssrc: 77, kind: (0, Kind::Ulaw), tones: None, tap: Some(Tap::new(from.clone())) }))], name: "me".into() };
        let mut l = vec![];
        for i in 0..200u64 {
            let now = start + Duration::from_millis(20 * i);
            if i % 10 == 0 {
                a.plan(plan(i % 20 == 0), now);
            }
            from.push(Piece::Sound(48_000, Arc::new(vec![[0.1; 2]; 960])));
            a.pull(now);
            a.tick(now);
            // What is said about it has numbers of its own.
            l.extend(std::mem::take(&mut a.out).into_iter().filter(|d| !(192..224).contains(&d[1])).map(|d| b.open(&d).expect("a new number").0));
        }
        assert!(l.len() > 50 && l.windows(2).all(|w| w[1] == w[0] + 1), "{l:?}");
    }

    /// Sends a picture in three packets.
    fn film(k: &mut Srtp, seq: &mut u16, i: u32, key: bool) -> Vec<Vec<u8>> {
        (0..3u8).map(|p| {
            let mut b = vec![0x80, 96 | (p == 2) as u8 * 128];
            b.extend(seq.to_be_bytes());
            b.extend((i * 3000).to_be_bytes());
            b.extend(5u32.to_be_bytes());
            b.extend([if p == 0 { 0x10 } else { 0 }, if p == 0 { !key as u8 } else { p }, i as u8]);
            *seq = seq.wrapping_add(1);
            k.wrap(b).unwrap()
        }).collect()
    }
    /// Pictures come whole and in order; what is missing is asked for, and if it does not come, a new beginning.
    #[test]
    fn pictures() {
        let start = Instant::now();
        let feed = Feed::new(true);
        let mut far = Srtp::new(&keys(true)).unwrap();
        let mut b = Rtp::new(&keys(false), Arc::new(|| {})).unwrap();
        b.plan(Plan { parts: vec![part("v", vec![(96, Kind::Vp8)], Some(feed.clone()), None)], name: "you".into() }, start);
        let poked = Arc::new(Mutex::new(0));
        let ear = Ear::new(&Tap::new(feed), || {});
        let mut seq = 65_530;
        let mut asked = |b: &mut Rtp, kind: u8| {
            let l: Vec<Vec<u8>> = std::mem::take(&mut b.out).into_iter().map(|d| far.open_control(&d).unwrap()).collect();
            *poked.lock().unwrap() += 1;
            l.iter().any(|d| {
                let mut d = &d[..];
                let mut any = false;
                while let Some(n) = n16(d, 2) {
                    any |= d[1] == kind;
                    d = &d[4 * n as usize + 4..];
                }
                any
            })
        };
        let mut from = Srtp::new(&keys(true)).unwrap();
        let datas = |e: &Ear| -> Vec<(bool, Vec<u8>)> { take(e).into_iter().filter_map(|p| if let Piece::Film(p, _) = p { Some((p.key, p.data.to_vec())) } else { None }).collect() };
        // In another order.
        let l = film(&mut from, &mut seq, 0, true);
        for i in [0, 2, 1] {
            b.hear(&l[i], start, start);
        }
        assert_eq!(datas(&ear), [(true, vec![0, 0, 1, 0, 2, 0])]);
        // One is missing at first. The numbers run over here.
        let (l, m) = (film(&mut from, &mut seq, 1, false), film(&mut from, &mut seq, 2, false));
        [&l[0], &l[2], &m[0], &m[1], &m[2]].iter().for_each(|d| b.hear(d, start, start));
        assert!(datas(&ear).is_empty() && !asked(&mut b, 205));
        let t = b.next().unwrap();
        b.tick(t);
        assert!(asked(&mut b, 205));
        b.hear(&l[1], start, t);
        assert_eq!(datas(&ear).len(), 2);
        // One never comes.
        let (l, m) = (film(&mut from, &mut seq, 3, false), film(&mut from, &mut seq, 4, false));
        [&l[0], &l[2], &m[0], &m[1], &m[2]].iter().for_each(|d| b.hear(d, start, t));
        let (mut now, mut key) = (t, false);
        while now < t + Duration::from_secs(1) {
            now = b.next().unwrap().max(now + Duration::from_millis(1));
            b.tick(now);
            key |= asked(&mut b, 206);
        }
        assert!(key && datas(&ear).is_empty());
        film(&mut from, &mut seq, 5, false).iter().for_each(|d| b.hear(d, start, now));
        assert!(datas(&ear).is_empty());
        film(&mut from, &mut seq, 6, true).iter().for_each(|d| b.hear(d, start, now));
        assert_eq!(datas(&ear), [(true, vec![0, 6, 1, 6, 2, 6])]);
    }
}
