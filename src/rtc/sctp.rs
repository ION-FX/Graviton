//! SCTP (RFC 9260) inside of DTLS (RFC 8261): messages of any size on many streams, in order or not, that come for sure or
//! only for so long (RFC 3758), with streams that can begin anew (RFC 6525). Neither the network nor the clock is touched.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

/// What one packet holds, and one piece of a message.
const PACKET: usize = 1160;
const PIECE: usize = 1132;
/// How much may be on its way to us or wait for the page.
const WINDOW: usize = 4 << 20;
/// What a piece costs besides its bytes.
const COST: usize = 64;
/// The longest message that is put together.
pub const LONGEST: usize = 262_144;
/// What stands in front of a message on a stream (RFC 8831).
pub const CONTROL: u32 = 50;
pub const TEXT: u32 = 51;
pub const BYTES: u32 = 53;
pub const NO_TEXT: u32 = 56;
pub const NO_BYTES: u32 = 57;
const FIRST_RTO: Duration = Duration::from_millis(500);
const LEAST_RTO: Duration = Duration::from_millis(250);
const MOST_RTO: Duration = Duration::from_secs(3);
/// How long something that has come may wait for more, before the other side is told.
const LATE: Duration = Duration::from_millis(50);

/// Kinds of chunks.
const DATA: u8 = 0;
const INIT: u8 = 1;
const INIT_ACK: u8 = 2;
const SACK: u8 = 3;
const BEAT: u8 = 4;
const BEAT_ACK: u8 = 5;
const ABORT: u8 = 6;
const SHUTDOWN: u8 = 7;
const SHUTDOWN_ACK: u8 = 8;
const COOKIE: u8 = 10;
const COOKIE_ACK: u8 = 11;
const COMPLETE: u8 = 14;
const RECONF: u8 = 130;
const FORWARD: u8 = 192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    None,
    Tries(u32),
    Until(Instant),
}
#[derive(Debug, PartialEq)]
pub enum Ev {
    Up,
    Message { stream: u16, kind: u32, data: Vec<u8> },
    /// The other side has begun a stream anew: it will say nothing more on it.
    Ended(u16),
    /// The same of ours, and they know it.
    Reset(u16),
    /// So many bytes have gone out for the first time.
    Sent { stream: u16, n: usize },
    /// It is over. The text says why, if there is something wrong.
    Closed(Option<&'static str>),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    New,
    Waiting,
    Echoed,
    Up,
    Closed,
}
struct Msg {
    kind: u32,
    data: Vec<u8>,
    at: usize,
    ordered: bool,
    limit: Limit,
    no: u64,
    ssn: u16,
}
impl Msg {
    /// Tells of so many bytes that no longer wait, if they are the page's.
    fn sent(&self, stream: u16, n: usize) -> Option<Ev> {
        (!matches!(self.kind, CONTROL | NO_TEXT | NO_BYTES)).then_some(Ev::Sent { stream, n })
    }
}
#[derive(Default)]
struct Outgoing {
    q: VecDeque<Msg>,
    ssn: u16,
}
/// A piece that has gone out.
struct Piece {
    tsn: u64,
    stream: u16,
    ssn: u16,
    kind: u32,
    flags: u8,
    data: Vec<u8>,
    msg: u64,
    limit: Limit,
    at: Instant,
    tries: u32,
    missing: u8,
    acked: bool,
    given_up: bool,
    /// It has got lost and goes out again.
    again: bool,
}
impl Piece {
    fn flying(&self) -> bool {
        !self.acked && !self.given_up && !self.again
    }
}
struct Got {
    stream: u16,
    ssn: u16,
    kind: u32,
    flags: u8,
    data: Vec<u8>,
}
#[derive(Default)]
struct Incoming {
    next: u16,
    ready: HashMap<u16, (u32, Vec<u8>)>,
}
/// What the other side has said about itself at the beginning.
#[derive(Clone, Default)]
struct Hello {
    tag: u32,
    window: usize,
    out: u16,
    inc: u16,
    tsn: u32,
    forward: bool,
}

pub struct Sctp {
    state: State,
    pub out: VecDeque<Vec<u8>>,
    pub evs: VecDeque<Ev>,
    ports: (u16, u16),
    own_tag: u32,
    far: Hello,
    asked: Hello,
    cookie: [u8; 16],
    /// What is said until there is an answer, at the beginning.
    first: Option<(Vec<u8>, Instant, Duration)>,

    outs: BTreeMap<u16, Outgoing>,
    turn: u16,
    no: u64,
    next: u64,
    start: u64,
    pieces: VecDeque<Piece>,
    acked: u64,
    window: usize,
    room: usize,
    slow: usize,
    partial: usize,
    recover: Option<u64>,
    trip: Option<(Duration, Duration)>,
    rto: Duration,
    timer: Option<Instant>,
    /// Up to where the other side need not wait, and whether it has to be told.
    forward: u64,
    tell_forward: bool,

    /// Everything up to here has come, and these ranges after it.
    cum: u64,
    ranges: Vec<(u64, u64)>,
    twice: Vec<u32>,
    have: BTreeMap<u64, Got>,
    /// Those of them with which a message begins, and those with which one ends.
    marks: [BTreeSet<u64>; 2],
    ins: HashMap<u16, Incoming>,
    held: usize,
    /// What has been handed over but not read yet.
    pub unread: usize,
    late: Option<Instant>,
    news: bool,
    packets: u8,

    resets: Vec<u16>,
    req: u32,
    asking: Option<(Vec<u16>, Vec<u8>, Instant)>,
    /// The number of their next request, the last answer, and one that has to wait for its data.
    far_req: u32,
    said: Option<(u32, u32)>,
    waits: Option<(u32, u64, Vec<u16>)>,
}

/// The sum over a packet (CRC-32C).
fn sum(b: &[u8]) -> u32 {
    static TABLE: [[u32; 256]; 4] = {
        let mut t = [[0; 256]; 4];
        let mut i = 0;
        while i < 256 {
            let (mut c, mut k) = (i as u32, 0);
            while k < 8 {
                c = c >> 1 ^ if c & 1 == 1 { 0x82f6_3b78 } else { 0 };
                k += 1;
            }
            t[0][i] = c;
            i += 1;
        }
        let mut i = 0;
        while i < 256 {
            let mut k = 1;
            while k < 4 {
                t[k][i] = t[k - 1][i] >> 8 ^ t[0][(t[k - 1][i] & 255) as usize];
                k += 1;
            }
            i += 1;
        }
        t
    };
    let mut c = !0u32;
    let mut four = b.chunks_exact(4);
    for w in &mut four {
        c ^= u32::from_le_bytes(w.try_into().unwrap());
        c = TABLE[3][(c & 255) as usize] ^ TABLE[2][(c >> 8 & 255) as usize] ^ TABLE[1][(c >> 16 & 255) as usize] ^ TABLE[0][(c >> 24) as usize];
    }
    for x in four.remainder() {
        c = c >> 8 ^ TABLE[0][((c ^ *x as u32) & 255) as usize];
    }
    !c
}
fn n16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().unwrap()))
}
fn n32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().unwrap()))
}
fn chunk(kind: u8, flags: u8, b: &[u8]) -> Vec<u8> {
    let mut o = [&[kind, flags][..], &(b.len() as u16 + 4).to_be_bytes(), b].concat();
    o.resize(o.len().next_multiple_of(4), 0);
    o
}
fn param(kind: u16, b: &[u8]) -> Vec<u8> {
    let mut o = [&kind.to_be_bytes()[..], &(b.len() as u16 + 4).to_be_bytes(), b].concat();
    o.resize(o.len().next_multiple_of(4), 0);
    o
}
/// Chunks and parameters are built alike: something of four bytes, whose last two are the length.
fn split(mut b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut l = vec![];
    while b.len() >= 4 {
        let n = u16::from_be_bytes([b[2], b[3]]) as usize;
        if n < 4 || n > b.len() {
            break;
        }
        l.push((&b[..4], &b[4..n]));
        b = &b[n.next_multiple_of(4).min(b.len())..];
    }
    l
}
/// A number that begins anew after 32 bits, near one that does not.
fn near(n: u32, to: u64) -> u64 {
    let d = n.wrapping_sub(to as u32) as i32;
    to.wrapping_add(d as i64 as u64)
}

impl Sctp {
    pub fn new(own_port: u16, far_port: u16) -> Sctp {
        let four = || u32::from_be_bytes(super::stun::random());
        // Far from nought, so that nothing gets below it.
        let start = 1 << 40 | four() as u64;
        Sctp {
            state: State::New, out: VecDeque::new(), evs: VecDeque::new(), ports: (own_port, far_port), own_tag: four().max(1), far: Hello::default(), asked: Hello::default(), cookie: super::stun::random(), first: None,
            outs: BTreeMap::new(), turn: 0, no: 0, next: start, start, pieces: VecDeque::new(), acked: start - 1, window: 0, room: 10 * PACKET, slow: usize::MAX, partial: 0, recover: None, trip: None, rto: FIRST_RTO, timer: None,
            forward: start - 1, tell_forward: false, cum: 0, ranges: vec![], twice: vec![], have: BTreeMap::new(), marks: Default::default(), ins: HashMap::new(), held: 0, unread: 0, late: None, news: false, packets: 0,
            resets: vec![], req: start as u32, asking: None, far_req: 0, said: None, waits: None,
        }
    }

    fn packet(&self, tag: u32, chunks: &[u8]) -> Vec<u8> {
        let mut b = [&self.ports.0.to_be_bytes()[..], &self.ports.1.to_be_bytes(), &tag.to_be_bytes(), &[0; 4], chunks].concat();
        let s = sum(&b);
        b[8..12].copy_from_slice(&s.to_le_bytes());
        b
    }
    fn say(&mut self, chunk: &[u8]) {
        let p = self.packet(self.far.tag, chunk);
        self.out.push_back(p);
    }
    fn hello(&self) -> Vec<u8> {
        let head = [&self.own_tag.to_be_bytes()[..], &(WINDOW as u32).to_be_bytes(), &[255; 4], &(self.start as u32).to_be_bytes()].concat();
        // It can say that it has given something up, and begin streams anew.
        [head, param(0xc000, &[]), param(0x8008, &[RECONF, FORWARD])].concat()
    }
    /// Both sides begin, when the way is there.
    pub fn begin(&mut self, now: Instant) {
        if self.state == State::New {
            self.state = State::Waiting;
            let p = self.packet(0, &chunk(INIT, 0, &self.hello()));
            self.insist(p, now);
        }
    }
    fn insist(&mut self, p: Vec<u8>, now: Instant) {
        self.out.push_back(p.clone());
        self.first = Some((p, now + FIRST_RTO, FIRST_RTO));
    }
    pub fn up(&self) -> bool {
        self.state == State::Up
    }
    /// How many streams both sides can have.
    pub fn streams(&self) -> u16 {
        self.far.inc.min(self.far.out)
    }

    // ---------------------------------------------------------------- what the page does

    /// Something to say. False if there is no such stream.
    pub fn send(&mut self, stream: u16, kind: u32, data: Vec<u8>, ordered: bool, limit: Limit, now: Instant) -> bool {
        if self.state == State::Closed || self.state == State::Up && stream >= self.far.inc {
            return false;
        }
        self.no += 1;
        self.outs.entry(stream).or_default().q.push_back(Msg { kind, data, at: 0, ordered, limit, no: self.no, ssn: 0 });
        self.pump(now);
        true
    }
    /// Begins a stream anew, once all that has been said on it is on its way.
    pub fn reset(&mut self, stream: u16, now: Instant) {
        if !self.resets.contains(&stream) {
            self.resets.push(stream);
        }
        self.pump(now);
    }
    /// Ends all of it.
    pub fn close(&mut self) {
        if matches!(self.state, State::Up | State::Echoed) {
            // "User-initiated abort".
            self.say(&chunk(ABORT, 0, &param(12, b"")));
        }
        self.over(None);
    }
    fn over(&mut self, why: Option<&'static str>) {
        if self.state != State::Closed {
            self.state = State::Closed;
            (self.first, self.timer, self.late, self.asking) = (None, None, None, None);
            self.pieces.clear();
            self.outs.clear();
            self.have.clear();
            self.marks = Default::default();
            self.ins.clear();
            self.evs.push_back(Ev::Closed(why));
        }
    }
    fn fail(&mut self, why: &'static str) {
        // "Protocol violation".
        self.say(&chunk(ABORT, 0, &param(13, b"")));
        self.over(Some(why));
    }

    // ---------------------------------------------------------------- what comes in

    pub fn hear(&mut self, p: &[u8], now: Instant) {
        if p.len() < 16 || self.state == State::Closed {
            return;
        }
        let mut b = p.to_vec();
        b[8..12].fill(0);
        let (tag, chunks) = (n32(p, 4).unwrap(), split(&p[12..]));
        if sum(&b).to_le_bytes() != p[8..12] || (n16(p, 2), n16(p, 0)) != (Some(self.ports.0), Some(self.ports.1)) {
            return;
        }
        // Only the very first one does not know what we are called. An end may be told with their own name.
        let first = chunks.first().is_some_and(|c| c.0[0] == INIT);
        let own_name = |c: &(&[u8], &[u8])| matches!(c.0[0], ABORT | COMPLETE) && c.0[1] & 1 == 1 && tag == self.far.tag;
        if first != (tag == 0) || !first && tag != self.own_tag && !chunks.first().is_some_and(own_name) {
            return;
        }
        let mut data = false;
        for (head, b) in chunks {
            data |= head[0] == DATA;
            if self.chunk(head[0], head[1], b, now).is_none() || self.state == State::Closed {
                break;
            }
        }
        if data {
            self.packets += 1;
            self.news |= self.packets >= 2 || !self.ranges.is_empty() || !self.twice.is_empty();
            self.late.get_or_insert(now + LATE);
        }
        self.pump(now);
    }
    /// Nothing if the rest of the packet is not to be looked at.
    fn chunk(&mut self, kind: u8, flags: u8, b: &[u8], now: Instant) -> Option<()> {
        match kind {
            INIT | INIT_ACK => {
                let mut h = Hello { tag: n32(b, 0)?, window: n32(b, 4)? as usize, out: n16(b, 8)?, inc: n16(b, 10)?, tsn: n32(b, 12)?, forward: false };
                if h.tag == 0 || h.out == 0 || h.inc == 0 {
                    return None;
                }
                let mut cookie = None;
                for (head, v) in split(&b[16..]) {
                    match n16(head, 0)? {
                        7 => cookie = Some(v),
                        0xc000 => h.forward = true,
                        _ => {}
                    }
                }
                if kind == INIT {
                    // They may not have got the answer to the same question; somebody new cannot come over this way.
                    if self.state == State::Up && h.tag != self.far.tag {
                        return None;
                    }
                    let answer = [self.hello(), param(7, &self.cookie)].concat();
                    let p = self.packet(h.tag, &chunk(INIT_ACK, 0, &answer));
                    self.asked = h;
                    self.out.push_back(p);
                } else if self.state == State::Waiting {
                    let echo = chunk(COOKIE, 0, cookie?);
                    self.know(h);
                    self.state = State::Echoed;
                    let p = self.packet(self.far.tag, &echo);
                    self.insist(p, now);
                }
            }
            COOKIE => {
                if b != self.cookie || self.asked.tag == 0 {
                    return None;
                }
                if self.state != State::Up {
                    let h = self.asked.clone();
                    // In the meantime they may have answered as well, and then have said the same.
                    if self.state != State::Echoed || self.far.tag != h.tag {
                        self.know(h);
                    }
                    self.is_up();
                }
                self.say(&chunk(COOKIE_ACK, 0, &[]));
            }
            COOKIE_ACK if self.state == State::Echoed => self.is_up(),
            ABORT => self.over(match split(b).first().and_then(|c| n16(c.0, 0)) {
                Some(12) => Some("User-Initiated Abort"),
                _ => Some("the other side has given up"),
            }),
            SHUTDOWN => {
                self.say(&chunk(SHUTDOWN_ACK, 0, &[]));
                self.over(None);
            }
            SHUTDOWN_ACK | COMPLETE => self.over(None),
            BEAT => self.say(&chunk(BEAT_ACK, 0, b)),
            DATA if matches!(self.state, State::Up | State::Echoed) => {
                let (tsn, stream, ssn, kind) = (n32(b, 0)?, n16(b, 4)?, n16(b, 6)?, n32(b, 8)?);
                if b.len() == 12 {
                    self.fail("a piece without anything in it");
                    return None;
                }
                self.piece(near(tsn, self.cum), Got { stream, ssn, kind, flags, data: b[12..].to_vec() });
            }
            SACK if self.state == State::Up => self.sack(b, now)?,
            FORWARD if self.state == State::Up => {
                let to = near(n32(b, 0)?, self.cum);
                if to > self.cum && to < self.cum + (1 << 20) {
                    self.skip(to, &b[4..]);
                }
                self.news = true;
            }
            RECONF if self.state == State::Up => {
                for (head, v) in split(b) {
                    self.request(n16(head, 0)?, v)?;
                }
            }
            // The two highest bits say what becomes of a chunk that is not known.
            0..64 if !matches!(kind, BEAT_ACK | 9 | COOKIE_ACK | DATA | SACK) => return None,
            _ => {}
        }
        Some(())
    }
    fn know(&mut self, h: Hello) {
        self.cum = (1 << 40 | h.tsn as u64) - 1;
        self.far_req = h.tsn;
        self.window = h.window;
        self.far = h;
    }
    fn is_up(&mut self) {
        self.state = State::Up;
        self.first = None;
        self.evs.push_back(Ev::Up);
    }

    /// One piece of a message.
    fn piece(&mut self, tsn: u64, g: Got) {
        let at = self.ranges.partition_point(|r| r.1 < tsn);
        if tsn <= self.cum || self.ranges.get(at).is_some_and(|r| r.0 <= tsn) {
            if self.twice.len() < 16 {
                self.twice.push(tsn as u32);
            }
            return;
        }
        // More than was allowed. What everything waits for is taken all the same, unless the page has something to read.
        if self.held + self.unread + g.data.len() + COST > WINDOW && (tsn != self.cum + 1 || self.unread > 0) || tsn > self.cum + (1 << 20) {
            return;
        }
        let joins = [at > 0 && self.ranges[at - 1].1 + 1 == tsn, self.ranges.get(at).is_some_and(|r| r.0 == tsn + 1)];
        match joins {
            [true, true] => {
                self.ranges[at - 1].1 = self.ranges[at].1;
                self.ranges.remove(at);
            }
            [true, false] => self.ranges[at - 1].1 = tsn,
            [false, true] => self.ranges[at].0 = tsn,
            _ => self.ranges.insert(at, (tsn, tsn)),
        }
        self.held += g.data.len() + COST;
        for (l, bit) in self.marks.iter_mut().zip([2, 1]) {
            if g.flags & bit != 0 {
                l.insert(tsn);
            }
        }
        self.have.insert(tsn, g);
        self.catch_up();
        self.join(tsn);
        self.requested();
    }
    fn catch_up(&mut self) {
        if self.ranges.first().is_some_and(|r| r.0 <= self.cum + 1) {
            self.cum = self.cum.max(self.ranges.remove(0).1);
        }
    }
    /// Puts the message together that this piece belongs to, if all of it is there.
    fn join(&mut self, tsn: u64) {
        let [begins, ends] = &self.marks;
        let (Some(&a), Some(&b)) = (begins.range(..=tsn).next_back(), ends.range(tsn..).next()) else { return };
        if begins.range(..=b).next_back() != Some(&a) || ends.range(a..).next() != Some(&b) {
            return;
        }
        // Everything in between has to have come, and to belong to it. That does not look at each piece every time, as
        // somebody could send very many small ones.
        let (from, to) = self.ranges.iter().find(|r| (r.0..=r.1).contains(&tsn)).copied().unwrap_or((0, self.cum));
        if a < from || b > to || self.have.range(a..=b).count() as u64 != b - a + 1 {
            return;
        }
        let mut l: Vec<Got> = (a..=b).map(|t| self.have.remove(&t).unwrap()).collect();
        self.marks[0].remove(&a);
        self.marks[1].remove(&b);
        self.held -= l.iter().map(|g| g.data.len() + COST).sum::<usize>();
        let (stream, ssn, kind, loose) = (l[0].stream, l[0].ssn, l[0].kind, l[0].flags & 4 != 0);
        let data = if l.len() == 1 { l.remove(0).data } else { l.into_iter().flat_map(|g| g.data).collect() };
        if data.len() > LONGEST {
            return self.fail("a message that is too long");
        }
        if loose {
            return self.hand(stream, kind, data);
        }
        self.held += data.len() + COST;
        self.ins.entry(stream).or_default().ready.insert(ssn, (kind, data));
        self.ordered(stream);
    }
    fn hand(&mut self, stream: u16, kind: u32, data: Vec<u8>) {
        self.unread += data.len() + COST;
        self.evs.push_back(Ev::Message { stream, kind, data });
    }
    fn ordered(&mut self, stream: u16) {
        while let Some((kind, data)) = self.ins.get_mut(&stream).and_then(|i| i.ready.remove(&i.next).inspect(|_| i.next = i.next.wrapping_add(1))) {
            self.held -= data.len() + COST;
            self.hand(stream, kind, data);
        }
    }
    /// The page has read a message of so many bytes.
    pub fn read(&mut self, n: usize, now: Instant) {
        let full = self.held + self.unread > WINDOW / 2;
        self.unread = self.unread.saturating_sub(n + COST);
        if full && self.held + self.unread <= WINDOW / 2 {
            self.news = true;
            self.pump(now);
        }
    }
    /// The other side has given up what we wait for.
    fn skip(&mut self, to: u64, streams: &[u8]) {
        self.cum = to;
        self.ranges.retain_mut(|r| {
            r.0 = r.0.max(to + 1);
            r.0 <= r.1
        });
        self.catch_up();
        let rest = self.have.split_off(&(to + 1));
        self.held -= std::mem::replace(&mut self.have, rest).values().map(|g| g.data.len() + COST).sum::<usize>();
        self.marks.iter_mut().for_each(|l| *l = l.split_off(&(to + 1)));
        let mut done = HashSet::new();
        for s in streams.chunks_exact(4) {
            let (stream, ssn) = (n16(s, 0).unwrap(), n16(s, 2).unwrap());
            if !done.insert(stream) {
                continue;
            }
            let i = self.ins.entry(stream).or_default();
            if (ssn.wrapping_sub(i.next) as i16) < 0 {
                continue;
            }
            // Those in between that are whole are still handed over.
            let mut l: Vec<u16> = i.ready.keys().map(|k| k.wrapping_sub(i.next)).filter(|n| *n <= ssn.wrapping_sub(i.next)).collect();
            l.sort_unstable();
            let l: Vec<_> = l.into_iter().filter_map(|n| i.ready.remove(&i.next.wrapping_add(n))).collect();
            i.next = ssn.wrapping_add(1);
            for (kind, data) in l {
                self.held -= data.len() + COST;
                self.hand(stream, kind, data);
            }
            self.ordered(stream);
        }
        self.requested();
    }

    /// Something about streams that begin anew.
    fn request(&mut self, kind: u16, v: &[u8]) -> Option<()> {
        let no = n32(v, 0)?;
        match kind {
            // Theirs do.
            13 => {
                if self.said.is_some_and(|s| s.0 == no) {
                    return Some(self.answer());
                }
                if no != self.far_req || self.waits.is_some() {
                    return Some(());
                }
                let last = near(n32(v, 8)?, self.cum);
                self.waits = Some((no, last, v[12..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect()));
                self.requested();
            }
            // An answer to ours.
            16 => {
                if self.asking.as_ref().is_some_and(|_| no == self.req) {
                    // "In progress": it is asked again later.
                    if n32(v, 4)? == 6 {
                        return Some(());
                    }
                    self.req = self.req.wrapping_add(1);
                    for s in self.asking.take()?.0 {
                        if let Some(o) = self.outs.get_mut(&s) {
                            o.ssn = 0;
                        }
                        self.evs.push_back(Ev::Reset(s));
                    }
                }
            }
            // They want more streams, of which there are enough; or something else, which there is not.
            14 | 15 | 17 | 18 => {
                if no == self.far_req {
                    self.far_req = no.wrapping_add(1);
                    self.said = Some((no, if kind == 17 { 1 } else { 2 }));
                }
                if self.said.is_some_and(|s| s.0 == no) {
                    self.answer();
                }
            }
            _ => {}
        }
        Some(())
    }
    fn answer(&mut self) {
        if let Some((no, result)) = self.said {
            self.say(&chunk(RECONF, 0, &param(16, &[no.to_be_bytes(), result.to_be_bytes()].concat())));
        }
    }
    /// Begins their streams anew, if all that was said on them before has come.
    fn requested(&mut self) {
        if !self.waits.as_ref().is_some_and(|w| w.1 <= self.cum) {
            return;
        }
        let (no, _, mut l) = self.waits.take().unwrap();
        if l.is_empty() {
            l = self.ins.keys().copied().collect();
        }
        for s in l {
            if let Some(i) = self.ins.remove(&s) {
                self.held -= i.ready.values().map(|m| m.1.len() + COST).sum::<usize>();
            }
            self.evs.push_back(Ev::Ended(s));
        }
        self.far_req = no.wrapping_add(1);
        self.said = Some((no, 1));
        self.answer();
    }

    /// The other side says what it has got.
    fn sack(&mut self, b: &[u8], now: Instant) -> Option<()> {
        let (cum, window, gaps) = (near(n32(b, 0)?, self.acked), n32(b, 4)? as usize, n16(b, 8)? as usize);
        if cum < self.acked || cum >= self.next {
            return Some(());
        }
        let before = self.flight();
        let (mut got, mut trip, mut top) = (0, None, 0);
        while self.pieces.front().is_some_and(|p| p.tsn <= cum) {
            let p = self.pieces.pop_front().unwrap();
            if !p.acked && !p.given_up {
                got += p.data.len();
                top = p.tsn;
                if p.tries == 1 {
                    trip = Some(now.duration_since(p.at));
                }
            }
        }
        let forward = cum > self.acked;
        self.acked = cum;
        for g in b.get(12..12 + 4 * gaps)?.chunks_exact(4) {
            let (a, z) = (cum + n16(g, 0)? as u64, cum + n16(g, 2)? as u64);
            let from = self.pieces.partition_point(|p| p.tsn < a);
            for p in self.pieces.iter_mut().skip(from).take_while(|p| p.tsn <= z).filter(|p| !p.acked) {
                p.acked = true;
                p.again = false;
                got += p.data.len();
                top = p.tsn;
                if p.tries == 1 {
                    trip = Some(now.duration_since(p.at));
                }
            }
        }
        if let Some(t) = trip {
            let (s, v) = match self.trip {
                None => (t, t / 2),
                Some((s, v)) => ((s * 7 + t) / 8, (v * 3 + s.abs_diff(t)) / 4),
            };
            self.trip = Some((s, v));
            self.rto = (s + v * 4).clamp(LEAST_RTO, MOST_RTO);
        }
        if self.recover.is_some_and(|r| cum >= r) {
            self.recover = None;
        }
        // What is older than something that has just come may be lost.
        let mut lost = false;
        for p in self.pieces.iter_mut().take_while(|p| p.tsn < top).filter(|p| p.flying()) {
            p.missing += 1;
            if p.missing >= 3 {
                (p.again, p.missing, lost) = (true, 0, true);
            }
        }
        if lost && self.recover.is_none() {
            self.slow = (self.room / 2).max(4 * PACKET);
            (self.room, self.partial, self.recover) = (self.slow, 0, Some(self.next - 1));
        } else if forward && self.recover.is_none() && before + PACKET >= self.room {
            if self.room <= self.slow {
                self.room += got.min(2 * PACKET);
            } else {
                self.partial += got;
                if self.partial >= self.room {
                    self.partial -= self.room;
                    self.room += PACKET;
                }
            }
        }
        // They could take nothing, and so have thrown away what has only been said to see whether they can again.
        if self.window < PIECE && window >= 2 * PIECE && got == 0 {
            self.pieces.iter_mut().filter(|p| p.flying()).for_each(|p| p.again = true);
            self.rto = self.trip.map_or(FIRST_RTO, |(s, v)| (s + v * 4).clamp(LEAST_RTO, MOST_RTO));
            self.timer = None;
        }
        self.window = window.saturating_sub(self.flight());
        if self.pieces.is_empty() {
            self.timer = None;
        } else if forward || self.timer.is_none() {
            self.timer = Some(now + self.rto);
        }
        self.give_up(now);
        // Until they know it.
        self.tell_forward |= self.forward > self.acked;
        Some(())
    }
    fn flight(&self) -> usize {
        self.pieces.iter().filter(|p| p.flying()).map(|p| p.data.len()).sum()
    }
    /// Messages that need not come any more.
    fn give_up(&mut self, now: Instant) {
        if !self.far.forward {
            return;
        }
        let done = |p: &Piece| match p.limit {
            Limit::None => false,
            Limit::Tries(n) => p.again && p.tries > n,
            Limit::Until(t) => t <= now && !p.acked,
        };
        let l: Vec<u64> = self.pieces.iter().filter(|p| !p.given_up && done(p)).map(|p| p.msg).collect();
        if !l.is_empty() {
            for p in self.pieces.iter_mut().filter(|p| l.contains(&p.msg)) {
                (p.given_up, p.again) = (true, false);
            }
            // Nor does what is left of them.
            for (s, o) in &mut self.outs {
                if let Some(m) = o.q.pop_front_if(|m| m.at > 0 && l.contains(&m.no)) {
                    self.evs.extend(m.sent(*s, m.data.len() - m.at));
                }
            }
        }
        let mut to = self.forward.max(self.acked);
        for p in &self.pieces {
            if p.tsn > to + 1 || !p.given_up && !p.acked {
                break;
            }
            // It is only worth telling of those that have been given up.
            to = to.max(p.tsn);
        }
        if self.pieces.iter().any(|p| p.given_up && p.tsn <= to) && to > self.forward {
            self.forward = to;
            self.tell_forward = true;
        }
    }

    // ---------------------------------------------------------------- what goes out

    /// Puts whatever there is into packets, as far as there is room for it on the way.
    fn pump(&mut self, now: Instant) {
        if self.state != State::Up {
            return;
        }
        self.give_up(now);
        let mut b: Vec<u8> = vec![];
        if self.news || self.late.is_some_and(|t| t <= now) {
            b = self.report();
        }
        if std::mem::take(&mut self.tell_forward) && self.forward > self.acked {
            let mut l = (self.forward as u32).to_be_bytes().to_vec();
            let mut streams = BTreeMap::new();
            for p in self.pieces.iter().filter(|p| p.given_up && p.tsn <= self.forward && p.flags & 4 == 0) {
                streams.insert(p.stream, p.ssn);
            }
            for (s, n) in streams.into_iter().take(200) {
                l.extend([s.to_be_bytes(), n.to_be_bytes()].concat());
            }
            b.extend(chunk(FORWARD, 0, &l));
            self.timer.get_or_insert(now + self.rto);
        }
        let mut flight = self.flight();
        let mut i = 0;
        loop {
            // What has got lost goes first.
            while i < self.pieces.len() && !self.pieces[i].again {
                i += 1;
            }
            let c = if i < self.pieces.len() {
                let p = &mut self.pieces[i];
                if flight > 0 && flight + p.data.len() > self.room {
                    break;
                }
                (p.again, p.at, p.tries) = (false, now, p.tries + 1);
                self.window = self.window.saturating_sub(p.data.len());
                flight += p.data.len();
                i
            } else {
                if flight >= self.room || flight > 0 && self.window < PIECE {
                    break;
                }
                let Some(n) = self.cut(now) else { break };
                flight += n;
                self.window = self.window.saturating_sub(n);
                i = self.pieces.len();
                i - 1
            };
            let p = &self.pieces[c];
            let head = [&(p.tsn as u32).to_be_bytes()[..], &p.stream.to_be_bytes(), &p.ssn.to_be_bytes(), &p.kind.to_be_bytes(), &p.data].concat();
            let c = chunk(DATA, p.flags, &head);
            if 12 + b.len() + c.len() > PACKET && !b.is_empty() {
                self.say(&std::mem::take(&mut b));
            }
            b.extend(c);
            self.timer.get_or_insert(now + self.rto);
        }
        // Streams whose last word is on its way.
        if self.asking.is_none() {
            let done = |s: &u16| self.outs.get(s).is_none_or(|o| o.q.is_empty());
            let (l, rest): (Vec<u16>, Vec<u16>) = self.resets.iter().partition(|s| done(s));
            self.resets = rest;
            if !l.is_empty() {
                let v = [&self.req.to_be_bytes()[..], &self.far_req.wrapping_sub(1).to_be_bytes(), &((self.next - 1) as u32).to_be_bytes(), &l.iter().flat_map(|s| s.to_be_bytes()).collect::<Vec<u8>>()].concat();
                let c = chunk(RECONF, 0, &param(13, &v));
                self.say(&c);
                self.asking = Some((l, c, now + self.rto));
            }
        }
        if !b.is_empty() {
            self.say(&b);
        }
    }
    /// What has come so far.
    fn report(&mut self) -> Vec<u8> {
        (self.news, self.late, self.packets) = (false, None, 0);
        let room = WINDOW.saturating_sub(self.held + self.unread) as u32;
        let gaps: Vec<u8> = self.ranges.iter().take(200).filter(|r| r.1 - self.cum < 65536).flat_map(|r| [((r.0 - self.cum) as u16).to_be_bytes(), ((r.1 - self.cum) as u16).to_be_bytes()].concat()).collect();
        let twice = std::mem::take(&mut self.twice);
        let v = [&(self.cum as u32).to_be_bytes()[..], &room.to_be_bytes(), &((gaps.len() / 4) as u16).to_be_bytes(), &(twice.len() as u16).to_be_bytes(), &gaps, &twice.iter().flat_map(|t| t.to_be_bytes()).collect::<Vec<u8>>()].concat();
        chunk(SACK, 0, &v)
    }
    /// Takes the next piece from the streams, one after the other.
    fn cut(&mut self, now: Instant) -> Option<usize> {
        if self.far.forward {
            // What has waited too long does not even begin.
            for (s, o) in &mut self.outs {
                // Those behind it have waited for a shorter time.
                while let Some(m) = o.q.pop_front_if(|m| m.at == 0 && matches!(m.limit, Limit::Until(t) if t <= now)) {
                    self.evs.extend(m.sent(*s, m.data.len()));
                }
            }
        }
        let busy = |s: &(&u16, &Outgoing)| !s.1.q.is_empty();
        // A message that has begun is said to its end: pieces of others may not come in between.
        let s = self.outs.iter().find(|s| s.1.q.front().is_some_and(|m| m.at > 0)).or_else(|| self.outs.range(self.turn..).find(busy)).or_else(|| self.outs.iter().find(busy)).map(|s| *s.0)?;
        self.turn = s.wrapping_add(1);
        let o = self.outs.get_mut(&s)?;
        let m = o.q.front_mut()?;
        if m.at == 0 && m.ordered {
            m.ssn = o.ssn;
            o.ssn = o.ssn.wrapping_add(1);
        }
        let end = (m.at + PIECE).min(m.data.len());
        let flags = (m.at == 0) as u8 * 2 | (end == m.data.len()) as u8 | !m.ordered as u8 * 4;
        let data = m.data[m.at..end].to_vec();
        let n = data.len();
        m.at = end;
        self.evs.extend(m.sent(s, n));
        self.pieces.push_back(Piece { tsn: self.next, stream: s, ssn: m.ssn, kind: m.kind, flags, data, msg: m.no, limit: m.limit, at: now, tries: 1, missing: 0, acked: false, given_up: false, again: false });
        self.next += 1;
        if flags & 1 == 1 {
            o.q.pop_front();
        }
        Some(n)
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some((p, _, wait)) = self.first.take_if(|f| f.1 <= now) {
            self.out.push_back(p.clone());
            let wait = (wait * 2).min(Duration::from_secs(3));
            self.first = Some((p, now + wait, wait));
        }
        if self.timer.is_some_and(|t| t <= now) {
            // Nothing has come back for long: all of it is lost.
            self.slow = (self.room / 2).max(4 * PACKET);
            (self.room, self.partial, self.recover) = (PACKET, 0, None);
            self.rto = (self.rto * 2).min(MOST_RTO);
            for p in self.pieces.iter_mut().filter(|p| p.flying()) {
                p.again = true;
            }
            self.timer = None;
            self.tell_forward = true;
            self.give_up(now);
            self.tell_forward = self.forward > self.acked;
            if !self.pieces.is_empty() {
                self.timer = Some(now + self.rto);
            }
        }
        if let Some((_, c, t)) = &mut self.asking {
            if *t <= now {
                *t = now + self.rto;
                let c = c.clone();
                self.say(&c);
            }
        }
        self.pump(now);
    }
    pub fn next(&self) -> Option<Instant> {
        let life = self.pieces.iter().filter(|p| !p.given_up && !p.acked && self.far.forward).filter_map(|p| if let Limit::Until(t) = p.limit { Some(t) } else { None }).min();
        [self.first.as_ref().map(|f| f.1), self.timer, self.late, self.asking.as_ref().map(|a| a.2), life].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Two {
        now: Instant,
        s: [Sctp; 2],
        fly: VecDeque<(Instant, usize, Vec<u8>)>,
        n: usize,
        got: [Vec<(u16, u32, Vec<u8>)>; 2],
        evs: [Vec<Ev>; 2],
    }
    impl Two {
        fn new() -> Two {
            Two { now: Instant::now(), s: [Sctp::new(5000, 5001), Sctp::new(5001, 5000)], fly: VecDeque::new(), n: 0, got: Default::default(), evs: Default::default() }
        }
        /// Lets time go by; `f` says whether a packet arrives, and how much later than others.
        fn run(&mut self, ms: u64, mut f: impl FnMut(usize) -> Option<u64>) {
            for _ in 0..ms {
                self.now += Duration::from_millis(1);
                for i in 0..2 {
                    if self.s[i].next().is_some_and(|t| t <= self.now) {
                        self.s[i].tick(self.now);
                    }
                    while let Some(p) = self.s[i].out.pop_front() {
                        assert!(p.len() <= PACKET, "{}", p.len());
                        self.n += 1;
                        if let Some(late) = f(self.n) {
                            self.fly.push_back((self.now + Duration::from_millis(5 + late), 1 - i, p));
                        }
                    }
                    while let Some(e) = self.s[i].evs.pop_front() {
                        match e {
                            Ev::Message { stream, kind, data } => {
                                let (n, now) = (data.len(), self.now);
                                self.s[i].read(n, now);
                                self.got[i].push((stream, kind, data));
                            }
                            Ev::Sent { .. } => {}
                            e => self.evs[i].push(e),
                        }
                    }
                }
                let now = self.now;
                let due: Vec<_> = self.fly.iter().filter(|p| p.0 <= now).cloned().collect();
                self.fly.retain(|p| p.0 > now);
                due.into_iter().for_each(|(_, i, p)| self.s[i].hear(&p, now));
            }
        }
        fn up(lose: impl FnMut(usize) -> Option<u64>) -> Two {
            let mut t = Two::new();
            let now = t.now;
            t.s.iter_mut().for_each(|s| s.begin(now));
            t.run(5000, lose);
            assert_eq!(t.evs, [[Ev::Up], [Ev::Up]]);
            t
        }
        fn say(&mut self, i: usize, stream: u16, data: Vec<u8>, ordered: bool, limit: Limit) {
            let now = self.now;
            assert!(self.s[i].send(stream, 53, data, ordered, limit, now));
        }
    }
    fn all(_: usize) -> Option<u64> {
        Some(0)
    }
    fn long(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    #[test]
    fn the_sum() {
        assert_eq!(sum(b"123456789"), 0xe306_9283);
        assert_eq!(sum(&[0; 32]), 0x8a91_36aa);
    }
    #[test]
    fn beginning() {
        Two::up(all);
        // Each of the first packets is lost once; or only one of them begins.
        for lost in 1..8 {
            Two::up(|n| (n != lost).then_some(0));
        }
        let mut t = Two::new();
        let now = t.now;
        t.s[0].begin(now);
        t.say(0, 0, b"early".to_vec(), true, Limit::None);
        t.run(300, all);
        assert_eq!((&t.evs[0][..], &t.evs[1][..], &t.got[1][..]), (&[Ev::Up][..], &[Ev::Up][..], &[(0, 53, b"early".to_vec())][..]));
    }
    #[test]
    fn messages() {
        // Nothing is lost; much is; and some come much later than others.
        let ways: [fn(usize) -> Option<u64>; 3] = [all, |n| (n % 7 != 3).then_some(0), |n| (n % 31 != 0).then_some(n as u64 * 13 % 23)];
        for way in ways {
            let mut t = Two::up(all);
            let sizes = [1, 2, PIECE - 1, PIECE, PIECE + 1, 5000, 100_000, LONGEST, 3];
            for (i, n) in sizes.into_iter().enumerate() {
                t.say(0, 1, long(n), true, Limit::None);
                t.say(1, i as u16, long(n), false, Limit::None);
            }
            t.run(30_000, way);
            assert_eq!(t.got[1].iter().map(|m| m.2.len()).collect::<Vec<_>>(), sizes);
            assert_eq!(t.got[0].len(), sizes.len());
            assert!(t.got.iter().flatten().all(|m| m.2 == long(m.2.len()) && m.1 == 53));
            assert!(t.s.iter().all(|s| s.pieces.is_empty() && s.held == 0 && s.unread == 0 && s.ranges.is_empty() && s.next().is_none()));
        }
    }
    #[test]
    fn much_at_once() {
        // More than either side takes at one time, to somebody who reads slowly.
        let mut t = Two::up(all);
        for _ in 0..60 {
            t.say(0, 3, long(200_000), true, Limit::None);
        }
        t.run(8000, all);
        assert!(t.got[1].len() == 60 && t.got[1].iter().all(|m| m.2 == long(200_000)), "{}", t.got[1].len());
        let now = t.now;
        for _ in 0..60 {
            t.say(0, 3, long(200_000), true, Limit::None);
        }
        let mut held = vec![];
        for _ in 0..20_000 {
            t.now += Duration::from_millis(1);
            for i in 0..2 {
                t.s[i].tick(t.now);
                while let Some(p) = t.s[i].out.pop_front() {
                    t.s[1 - i].hear(&p, t.now);
                }
            }
            while let Some(e) = t.s[1].evs.pop_front() {
                if let Ev::Message { data, .. } = e {
                    held.push(data.len());
                }
            }
            assert!(t.s[1].held + t.s[1].unread <= WINDOW + 2 * PACKET);
        }
        assert!(held.len() < 30 && t.now > now);
        for _ in 0..1000 {
            t.now += Duration::from_millis(1);
            for n in std::mem::take(&mut held) {
                t.s[1].read(n, t.now);
            }
            t.run(1, all);
        }
        assert_eq!(t.got[1].len(), 60 + 60 - 20, "{}", t.got[1].len());
    }
    #[test]
    fn only_for_so_long() {
        let mut t = Two::up(all);
        // Half of them get lost, and nobody says them again.
        for i in 0..40u8 {
            t.say(0, 2, vec![i; 1500], true, Limit::Tries(0));
            t.say(0, 4, vec![i; 10], false, Limit::Tries(0));
            t.run(20, |n| (n % 4 != 1).then_some(0));
        }
        t.run(3000, all);
        let on = |s: u16| t.got[1].iter().filter(|m| m.0 == s).map(|m| m.2[0]).collect::<Vec<_>>();
        let (a, b) = (on(2), on(4));
        assert!((3..40).contains(&a.len()) && a.is_sorted() && (3..40).contains(&b.len()), "{a:?} {b:?}");
        assert!(t.s[0].pieces.is_empty() && t.s[1].ranges.is_empty() && t.s[1].held == 0);
        // After that the streams go on as if nothing had been.
        t.say(0, 2, long(3000), true, Limit::None);
        t.run(1000, all);
        assert_eq!(t.got[1].last().unwrap().2, long(3000));
        // What cannot get out in time never does.
        let n = t.got[1].len();
        for _ in 0..20 {
            t.say(0, 2, long(50_000), true, Limit::Until(t.now + Duration::from_millis(40)));
        }
        t.run(200, |_| None);
        t.run(3000, all);
        assert!(t.got[1].len() < n + 3 && t.s[0].pieces.is_empty() && t.s[0].outs[&2].q.is_empty());
        t.say(0, 2, long(3000), true, Limit::None);
        t.run(1000, all);
        assert_eq!(t.got[1].last().unwrap().2, long(3000));
    }
    #[test]
    fn beginning_anew() {
        for way in [all as fn(usize) -> Option<u64>, |n| ((n * 40503 >> 5) % 3 != 1).then_some(0)] {
            let mut t = Two::up(all);
            t.evs = Default::default();
            for round in 0..4 {
                t.say(0, 6, long(9000), true, Limit::None);
                t.say(0, 6, vec![round; 5], true, Limit::None);
                let now = t.now;
                t.s[0].reset(6, now);
                t.s[1].reset(6, now);
                t.run(20_000, way);
                assert_eq!(t.got[1].iter().map(|m| m.2.len()).collect::<Vec<_>>(), [9000, 5]);
                assert!(t.evs.iter().all(|e| e.len() == 2 && e.contains(&Ev::Ended(6)) && e.contains(&Ev::Reset(6))), "{:?}", t.evs);
                (t.got, t.evs) = Default::default();
            }
        }
    }
    #[test]
    fn the_end() {
        let mut t = Two::up(all);
        t.s[0].close();
        t.run(50, all);
        assert_eq!([t.evs[0].last(), t.evs[1].last()], [Some(&Ev::Closed(None)), Some(&Ev::Closed(Some("User-Initiated Abort")))]);
        let now = t.now;
        assert!(!t.s[1].send(0, 51, vec![1], true, Limit::None, now));
        let mut t = Two::up(all);
        // The next number, with nothing in it.
        let p = t.s[0].packet(t.s[0].far.tag, &chunk(DATA, 3, &[&(t.s[0].next as u32).to_be_bytes()[..], &[0; 8]].concat()));
        let now = t.now;
        t.s[1].hear(&p, now);
        t.run(50, all);
        assert!(matches!(t.evs[1].last(), Some(Ev::Closed(Some(_)))) && matches!(t.evs[0].last(), Some(Ev::Closed(Some(_)))));
    }
    /// Somebody who sends as many small pieces as there may be, with holes, or gives up the same streams again and again.
    #[test]
    fn much_work_for_little() {
        let mut t = Two::up(all);
        let (tag, base, now) = (t.s[1].own_tag, t.s[1].cum as u32, t.now);
        let begun = Instant::now();
        let piece = |n: u32, flags: u8| chunk(DATA, flags, &[&(base + n).to_be_bytes()[..], &[0, 1, 0, 0, 0, 0, 0, 53, 9]].concat());
        // Every second one, and then what is in between, but neither the first nor the last.
        for n in (2..30_000).step_by(2).chain((3..30_000).step_by(2)) {
            let p = t.s[0].packet(tag, &piece(n, 0));
            t.s[1].hear(&p, now);
            t.s[1].out.clear();
        }
        assert!(t.s[1].evs.is_empty() && t.s[1].have.len() > 20_000, "{}", t.s[1].have.len());
        for (n, flags) in [(1, 2), (30_000, 1)] {
            let p = t.s[0].packet(tag, &piece(n, flags));
            t.s[1].hear(&p, now);
        }
        let whole = t.s[1].evs.iter().any(|e| matches!(e, Ev::Message { data, .. } if data.len() == 30_000));
        assert!(whole && t.s[1].have.is_empty() && t.s[1].marks.iter().all(|m| m.is_empty()));
        for i in 0..200u32 {
            let l: Vec<u8> = (0..280u32).flat_map(|k| [0, 1, ((k * 32767) >> 8) as u8, (k * 32767) as u8]).collect();
            let p = t.s[0].packet(tag, &chunk(FORWARD, 0, &[&(base + 30_001 + i).to_be_bytes()[..], &l].concat()));
            t.s[1].hear(&p, now);
        }
        assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", begun.elapsed());
    }
    #[test]
    fn nonsense() {
        let mut t = Two::up(all);
        let mut seed = 11u32;
        let mut r = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize
        };
        for i in 0..20_000 {
            let kind = [DATA, SACK, FORWARD, RECONF, BEAT, INIT, COOKIE, DATA, 77, 200][r() % 10];
            let mut b: Vec<u8> = (0..r() % 60).map(|_| r() as u8).collect();
            // Numbers near those that they are about, or else hardly anything would happen.
            let n = if kind == SACK { t.s[1].acked as usize + r() % 5 } else { t.s[1].cum as usize + r() % 40 };
            if b.len() >= 4 {
                b[..4].copy_from_slice(&(n as u32).to_be_bytes());
            }
            if kind == RECONF && b.len() > 16 {
                b[1] = [13, 14, 16, 17][r() % 4];
                (b[0], b[2], b[3]) = (0, 0, b.len() as u8);
                let q = t.s[1].far_req;
                b[4..8].copy_from_slice(&q.to_be_bytes());
            }
            let p = t.s[0].packet(t.s[1].own_tag, &chunk(kind, r() as u8, &b));
            t.now += Duration::from_millis(3);
            let now = t.now;
            t.s[1].hear(&p, now);
            t.s[1].tick(now);
            if i % 10 == 0 {
                t.s[1].send(r() as u16 % 5, 51, vec![1; 1 + r() % 3000], true, Limit::None, now);
            }
            t.s[1].out.clear();
            t.s[1].evs.clear();
            if t.s[1].state == State::Closed {
                t = Two::up(all);
            }
        }
    }
}
