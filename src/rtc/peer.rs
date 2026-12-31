//! The tab's end of a connection between pages. The browser finds the way and carries datagrams (`ways`); what is in them,
//! and the keys for it, only this process knows. A thread of its own keeps both sides talking while the page does something else.
use super::cert::Cert;
use super::dtls::{self, Dtls};
use super::ice::State as Ice;
use super::rtp::{Plan, Rtp};
use super::sctp::{self, Limit, Sctp, BYTES, CONTROL, NO_BYTES, NO_TEXT, TEXT};
use super::ways::{self, Do, Way};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What a channel promises: that everything comes, or how often or for how many milliseconds it is tried.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub label: String,
    pub protocol: String,
    pub ordered: bool,
    pub tries: Option<u16>,
    pub life: Option<u16>,
}
pub enum Ev {
    /// What becomes of the way.
    Way(Way),
    /// The encryption: its state, and why it has failed or the certificate of the other side.
    Secure(&'static str, String, Vec<u8>),
    /// Channels work from now on, so many of them.
    Up(u16),
    /// A channel of ours is open, on this stream.
    Open(u32, u16),
    /// The other side has made one.
    Came(u32, u16, About),
    Message { chan: u32, text: bool, data: Vec<u8> },
    /// So many bytes are on their way.
    Drained(u32, usize),
    Closing(u32),
    /// The text says why, if something went wrong.
    Closed(u32, Option<String>),
    /// No channel works any more.
    Down,
    /// Something has come for this section, from this source.
    Heard(String, u32),
    /// How sound and pictures go, as JSON.
    Numbers(String),
}
enum In {
    Ice(Ice),
    Data(Vec<u8>),
    Secure { client: bool, cert: Arc<Cert>, prints: Vec<(String, String)> },
    Sctp { own: u16, far: u16 },
    Open { chan: u32, stream: Option<u16>, about: About, told: bool },
    Send { chan: u32, text: bool, data: Vec<u8> },
    Shut(u32),
    Read(usize),
    Plan(Plan),
    /// A whole picture is wanted for a section, there is something to be sent, numbers are asked for.
    Fresh(String),
    /// A tone of a telephone in a section, and for how long.
    Tone(String, u8, u32),
    Pull,
    Count,
    Gone,
}

/// The browser's part of it, wherever that is.
pub enum Ways {
    Here(ways::Here),
    There(crate::apart::inside::Way),
}
impl Ways {
    fn tell(&self, d: Do) {
        match self {
            Ways::Here(w) => w.tell(d),
            Ways::There(w) => w.tell(d),
        }
    }
    fn send(&self, b: Vec<u8>) {
        match self {
            Ways::Here(w) => w.send(b),
            Ways::There(w) => w.send(b),
        }
    }
}

/// Where tabs have no processes of their own, all of them are as one.
static TAB: std::sync::LazyLock<Arc<ways::Tab>> = std::sync::LazyLock::new(Default::default);

/// The page's handle. Dropping it ends the connection.
pub struct Peer {
    tx: Sender<In>,
    ways: Arc<Ways>,
}
/// Bytes that may wait for the thread. What comes when there are more gets lost, as on the way here.
const WAITS: usize = 4 << 20;
impl Peer {
    pub fn open(say: Arc<dyn Fn(Ev) + Send + Sync>) -> io::Result<Peer> {
        let (tx, rx) = channel();
        let (t, s) = (tx.clone(), say.clone());
        let size = Arc::new(AtomicUsize::new(0));
        let waits = size.clone();
        let told = move |w: Way, data: Vec<u8>| match w {
            Way::Data => {
                if waits.fetch_add(data.len(), Relaxed) > WAITS {
                    waits.fetch_sub(data.len(), Relaxed);
                } else {
                    _ = t.send(In::Data(data));
                }
            }
            w => {
                if let Way::State(n) = w {
                    _ = t.send(In::Ice(state(n)));
                }
                s(Ev::Way(w));
            }
        };
        let ways = Arc::new(match crate::apart::inside::me() {
            Some(me) => Ways::There(me.way(Box::new(told))),
            None => Ways::Here(ways::Here::open(TAB.clone(), Arc::new(told))?),
        });
        let w = ways.clone();
        let t = tx.clone();
        std::thread::Builder::new().name("rtc".into()).stack_size(1 << 20).spawn(move || Thread::new(rx, t, w, say, size).run())?;
        Ok(Peer { tx, ways })
    }
    pub fn tell(&self, d: Do) {
        self.ways.tell(d);
    }
    fn put(&self, i: In) {
        _ = self.tx.send(i);
    }
    /// Who begins, with what certificate, and the fingerprints that the other side has told of.
    pub fn secure(&self, client: bool, cert: Arc<Cert>, prints: Vec<(String, String)>) {
        self.put(In::Secure { client, cert, prints });
    }
    pub fn sctp(&self, own: u16, far: u16) {
        self.put(In::Sctp { own, far });
    }
    /// Makes a channel. With `told`, the other side makes the same one by itself.
    pub fn channel(&self, chan: u32, stream: Option<u16>, about: About, told: bool) {
        self.put(In::Open { chan, stream, about, told });
    }
    pub fn send(&self, chan: u32, text: bool, data: Vec<u8>) {
        self.put(In::Send { chan, text, data });
    }
    pub fn shut(&self, chan: u32) {
        self.put(In::Shut(chan));
    }
    /// What to do with sound and pictures from now on.
    pub fn plan(&self, p: Plan) {
        self.put(In::Plan(p));
    }
    pub fn tone(&self, mid: String, code: u8, ms: u32) {
        self.put(In::Tone(mid, code, ms));
    }
    /// Asks for how it goes. What sound and pictures have to say comes first.
    pub fn count(&self) {
        self.put(In::Count);
    }
    /// The page has got a message of so many bytes.
    pub fn read(&self, n: usize) {
        self.put(In::Read(n));
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.put(In::Gone);
    }
}
fn state(n: u8) -> Ice {
    [Ice::New, Ice::Checking, Ice::Connected, Ice::Completed, Ice::Disconnected, Ice::Failed][(n as usize).min(5)]
}

struct Chan {
    no: u32,
    about: About,
    /// The other side knows it, so that messages may overtake each other.
    known: bool,
    drained: usize,
    /// It is to end, theirs has ended, ours has.
    closing: bool,
    ended: bool,
    reset: bool,
}
struct Thread {
    rx: Receiver<In>,
    tx: Sender<In>,
    start: Instant,
    plan: Option<Plan>,
    rtp: Option<Rtp>,
    ways: Arc<Ways>,
    say: Arc<dyn Fn(Ev) + Send + Sync>,
    /// How much waits, see `WAITS`.
    size: Arc<AtomicUsize>,
    ice: Ice,
    wants: Option<(bool, Arc<Cert>, Vec<(String, String)>)>,
    client: bool,
    dtls: Option<Dtls>,
    told: dtls::State,
    ports: Option<(u16, u16)>,
    sctp: Option<Sctp>,
    chans: HashMap<u16, Chan>,
    /// Those that wait for a stream.
    waiting: VecDeque<(u32, Option<u16>, About, bool)>,
    /// Streams that are in use up to the end of the closing.
    next: u32,
    over: bool,
}

impl Thread {
    fn new(rx: Receiver<In>, tx: Sender<In>, ways: Arc<Ways>, say: Arc<dyn Fn(Ev) + Send + Sync>, size: Arc<AtomicUsize>) -> Thread {
        Thread { rx, tx, start: Instant::now(), plan: None, rtp: None, ways, say, size, ice: Ice::New, wants: None, client: false, dtls: None, told: dtls::State::Connecting, ports: None, sctp: None, chans: HashMap::new(), waiting: VecDeque::new(), next: 1 << 30, over: false }
    }
    fn run(mut self) {
        loop {
            let now = Instant::now();
            let next = [self.dtls.as_ref().and_then(|d| d.next()), self.sctp.as_ref().and_then(|s| s.next()), self.rtp.as_ref().and_then(|r| r.next())].into_iter().flatten().min();
            let first = match next {
                Some(t) => self.rx.recv_timeout(t.saturating_duration_since(now)),
                None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let now = Instant::now();
            match first {
                Ok(i) => {
                    let mut i = Some(i);
                    // What there is besides goes out together.
                    for _ in 0..64 {
                        let Some(one) = i else { break };
                        if let In::Gone = one {
                            return self.end(now);
                        }
                        self.take(one, now);
                        i = self.rx.try_recv().ok();
                    }
                    if let Some(i) = i {
                        if let In::Gone = i {
                            return self.end(now);
                        }
                        self.take(i, now);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return self.end(now),
            }
            self.dtls.iter_mut().for_each(|d| d.tick(now));
            if self.sctp.as_ref().is_some_and(|s| s.next().is_some_and(|t| t <= now)) {
                self.sctp.iter_mut().for_each(|s| s.tick(now));
            }
            if let Some(r) = self.rtp.as_mut().filter(|r| r.next().is_some_and(|t| t <= now)) {
                r.tick(now);
            }
            self.flush(now);
        }
    }
    /// Says goodbye.
    fn end(mut self, now: Instant) {
        self.sctp.iter_mut().for_each(|s| s.close());
        self.over = true;
        self.rtp.iter_mut().for_each(|r| r.plan(Plan::default(), now));
        self.flush(now);
        if let Some(d) = &mut self.dtls {
            d.close();
            d.out.drain(..).for_each(|b| self.ways.send(b));
        }
    }
    fn take(&mut self, i: In, now: Instant) {
        if let In::Data(b) = &i {
            self.size.fetch_sub(b.len(), Relaxed);
        }
        match i {
            In::Gone => {}
            In::Ice(s) => {
                self.ice = s;
                self.start(now);
            }
            In::Secure { client, cert, prints } => {
                self.client = client;
                self.wants = Some((client, cert, prints));
                self.start(now);
            }
            In::Data(b) => match (b.first(), &mut self.dtls, &mut self.rtp) {
                (Some(20..=63), Some(d), _) => {
                    d.hear(&b, now);
                    self.heard(now);
                }
                (Some(128..=191), _, Some(r)) => {
                    r.hear(&b, self.start, now);
                    r.heard.drain(..).for_each(|(mid, ssrc)| (self.say)(Ev::Heard(mid, ssrc)));
                }
                _ => {}
            },
            In::Plan(p) => {
                for p in &p.parts {
                    if let Some(f) = &p.hear {
                        let (tx, mid) = (self.tx.clone(), p.mid.clone());
                        f.on_key(Some(Box::new(move || _ = tx.send(In::Fresh(mid.clone())))));
                    }
                }
                self.rtp.iter_mut().for_each(|r| r.plan(p.clone(), now));
                self.plan = Some(p);
            }
            In::Fresh(mid) => self.rtp.iter_mut().for_each(|r| r.fresh(&mid)),
            In::Tone(mid, code, ms) => self.rtp.iter_mut().for_each(|r| r.tone(&mid, code, ms, now)),
            In::Pull => self.rtp.iter_mut().for_each(|r| r.pull(now)),
            In::Count => {
                (self.say)(Ev::Numbers(self.rtp.as_ref().map_or_else(|| "[]".into(), |r| r.numbers())));
                self.ways.tell(Do::Count);
            }
            In::Sctp { own, far } => {
                self.ports = Some((own, far));
                self.start_sctp(now);
            }
            In::Open { chan, stream, about, told } => {
                self.waiting.push_back((chan, stream, about, told));
                self.settle(now);
            }
            In::Send { chan, text, data } => {
                let Some((stream, c)) = self.chans.iter().find(|c| c.1.no == chan && !c.1.closing) else { return };
                // Nothing cannot be sent, so that there is something that means it.
                let (kind, data) = match (text, data.is_empty()) {
                    (true, false) => (TEXT, data),
                    (false, false) => (BYTES, data),
                    (true, true) => (NO_TEXT, vec![0]),
                    (false, true) => (NO_BYTES, vec![0]),
                };
                let limit = match (c.about.tries, c.about.life) {
                    (Some(n), _) => Limit::Tries(n as u32),
                    (_, Some(ms)) => Limit::Until(now + Duration::from_millis(ms as u64)),
                    _ => Limit::None,
                };
                let ordered = c.about.ordered || !c.known;
                let stream = *stream;
                if let Some(s) = &mut self.sctp {
                    s.send(stream, kind, data, ordered, limit, now);
                }
            }
            In::Shut(chan) => {
                if let Some(i) = self.waiting.iter().position(|w| w.0 == chan) {
                    self.waiting.remove(i);
                    (self.say)(Ev::Closed(chan, None));
                } else if let Some((stream, c)) = self.chans.iter_mut().find(|c| c.1.no == chan) {
                    let stream = *stream;
                    if !std::mem::replace(&mut c.closing, true) {
                        self.sctp.iter_mut().for_each(|s| s.reset(stream, now));
                    }
                }
            }
            In::Read(n) => self.sctp.iter_mut().for_each(|s| s.read(n, now)),
        }
    }
    /// The encryption begins once there is a way and it is known with whom. Who only answers has to be ready before.
    fn start(&mut self, now: Instant) {
        let there = matches!(self.ice, Ice::Connected | Ice::Completed);
        if self.wants.as_ref().is_some_and(|w| there || !w.0) {
            let (client, cert, prints) = self.wants.take().unwrap();
            self.dtls = Some(Dtls::new(client, cert, prints, now));
            (self.told, self.rtp) = (dtls::State::Connecting, None);
            (self.say)(Ev::Secure("connecting", String::new(), vec![]));
            // Somebody else is there now.
            if let Some(mut s) = self.sctp.take() {
                s.close();
                self.news(&mut s, now);
            }
        }
    }
    fn heard(&mut self, now: Instant) {
        let Some(d) = &mut self.dtls else { return };
        if d.state != self.told {
            self.told = d.state.clone();
            let cert = d.far_cert.clone();
            let (name, why) = match self.told {
                dtls::State::Connecting => ("connecting", String::new()),
                dtls::State::Connected => ("connected", [d.cipher(), " ", d.media_cipher()].concat()),
                dtls::State::Closed => ("closed", String::new()),
                dtls::State::Failed(why) => ("failed", why.into()),
            };
            if name == "closed" || name == "failed" {
                // What came before is still told of first.
                self.channels(now);
                if let Some(mut s) = self.sctp.take() {
                    self.news(&mut s, now);
                    self.sctp = Some(s);
                }
            }
            (self.say)(Ev::Secure(name, why, cert));
            match self.told {
                dtls::State::Connected => {
                    self.start_rtp(now);
                    self.start_sctp(now);
                }
                dtls::State::Closed | dtls::State::Failed(_) => {
                    self.rtp = None;
                    if let Some(mut s) = self.sctp.take() {
                        s.close();
                        self.news(&mut s, now);
                        self.over = true;
                    }
                }
                _ => {}
            }
        }
        self.channels(now);
    }
    /// Hands over what was in the encryption.
    fn channels(&mut self, now: Instant) {
        while let Some(b) = self.dtls.as_mut().and_then(|d| d.data.pop_front()) {
            if let Some(mut s) = self.sctp.take() {
                s.hear(&b, now);
                self.sctp = Some(s);
            }
        }
    }
    fn start_rtp(&mut self, now: Instant) {
        let tx = std::sync::Mutex::new(self.tx.clone());
        let poke = move || _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(In::Pull);
        self.rtp = self.dtls.as_ref().and_then(|d| d.media()).and_then(|m| Rtp::new(&m, Arc::new(poke)));
        if let (Some(r), Some(p)) = (&mut self.rtp, &self.plan) {
            r.plan(p.clone(), now);
        }
    }
    fn start_sctp(&mut self, now: Instant) {
        if let (Some((own, far)), None, dtls::State::Connected, false) = (self.ports, &self.sctp, &self.told, self.over) {
            let mut s = Sctp::new(own, far);
            s.begin(now);
            self.sctp = Some(s);
        }
    }
    /// Carries on what has come out of each part, and out into the world.
    fn flush(&mut self, now: Instant) {
        if let Some(mut s) = self.sctp.take() {
            self.news(&mut s, now);
            if let Some(d) = &mut self.dtls {
                s.out.drain(..).for_each(|b| _ = d.send(&b));
            }
            if self.sctp.is_none() {
                self.sctp = Some(s);
            }
        }
        if let Some(d) = &mut self.dtls {
            d.out.drain(..).for_each(|b| self.ways.send(b));
        }
        self.rtp.iter_mut().for_each(|r| r.out.drain(..).for_each(|b| self.ways.send(b)));
    }
    /// What has happened to streams.
    fn news(&mut self, s: &mut Sctp, now: Instant) {
        while let Some(e) = s.evs.pop_front() {
            match e {
                sctp::Ev::Up => {
                    (self.say)(Ev::Up(s.streams()));
                    self.settle_in(s, now);
                }
                sctp::Ev::Message { stream, kind: CONTROL, data } => {
                    s.read(data.len(), now);
                    self.control(s, stream, &data, now);
                }
                sctp::Ev::Message { stream, kind, data } => match (kind, self.chans.get_mut(&stream)) {
                    (TEXT | BYTES | NO_TEXT | NO_BYTES, Some(c)) => {
                        // Whoever sends something has heard of it.
                        c.known = true;
                        let empty = matches!(kind, NO_TEXT | NO_BYTES);
                        if empty {
                            s.read(data.len(), now);
                            s.unread += 64;
                        }
                        (self.say)(Ev::Message { chan: c.no, text: matches!(kind, TEXT | NO_TEXT), data: if empty { vec![] } else { data } });
                    }
                    _ => s.read(data.len(), now),
                },
                sctp::Ev::Sent { stream, n } => self.chans.get_mut(&stream).into_iter().for_each(|c| c.drained += n),
                sctp::Ev::Ended(stream) => {
                    if let Some(c) = self.chans.get_mut(&stream) {
                        c.ended = true;
                        if !std::mem::replace(&mut c.closing, true) {
                            (self.say)(Ev::Closing(c.no));
                            s.reset(stream, now);
                        }
                    }
                    self.gone(stream);
                }
                sctp::Ev::Reset(stream) => {
                    self.chans.get_mut(&stream).into_iter().for_each(|c| c.reset = true);
                    self.gone(stream);
                }
                sctp::Ev::Closed(why) => {
                    let why = why.map(String::from);
                    let l: Vec<u32> = self.chans.drain().map(|c| c.1.no).chain(self.waiting.drain(..).map(|w| w.0)).collect();
                    l.into_iter().for_each(|c| (self.say)(Ev::Closed(c, why.clone())));
                    self.over = true;
                    (self.say)(Ev::Down);
                }
            }
        }
        for c in self.chans.values_mut().filter(|c| c.drained > 0) {
            (self.say)(Ev::Drained(c.no, std::mem::take(&mut c.drained)));
        }
    }
    /// A channel is closed once both directions are.
    fn gone(&mut self, stream: u16) {
        if self.chans.get(&stream).is_some_and(|c| c.ended && c.reset) {
            let c = self.chans.remove(&stream).unwrap();
            if c.drained > 0 {
                (self.say)(Ev::Drained(c.no, c.drained));
            }
            (self.say)(Ev::Closed(c.no, None));
        }
    }
    fn settle(&mut self, now: Instant) {
        if self.over {
            let l: Vec<_> = self.waiting.drain(..).collect();
            return l.into_iter().for_each(|w| (self.say)(Ev::Closed(w.0, Some("the connection is closed".into()))));
        }
        if let Some(mut s) = self.sctp.take_if(|s| s.up()) {
            self.settle_in(&mut s, now);
            self.sctp = Some(s);
        }
    }
    /// Gives streams to the channels that have none.
    fn settle_in(&mut self, s: &mut Sctp, now: Instant) {
        let taken: HashSet<u16> = self.waiting.iter().filter_map(|w| w.1).collect();
        for (no, stream, about, told) in std::mem::take(&mut self.waiting) {
            // Who has begun the encryption takes the even ones.
            let free = |i: &u16| !self.chans.contains_key(i) && !taken.contains(i);
            let stream = stream.or_else(|| (!self.client as u16..s.streams()).step_by(2).find(free));
            let Some(stream) = stream.filter(|i| *i < s.streams() && !self.chans.contains_key(i)) else {
                (self.say)(Ev::Closed(no, Some("there is no stream for it".into())));
                continue;
            };
            if !told {
                // DATA_CHANNEL_OPEN of RFC 8832.
                let (kind, n) = match (about.tries, about.life) {
                    (Some(n), _) => (1, n),
                    (_, Some(n)) => (2, n),
                    _ => (0, 0),
                };
                let long = |t: &str| (t.len() as u16).to_be_bytes();
                let b = [&[3, kind | !about.ordered as u8 * 128, 0, 0][..], &(n as u32).to_be_bytes(), &long(&about.label), &long(&about.protocol), about.label.as_bytes(), about.protocol.as_bytes()].concat();
                s.send(stream, CONTROL, b, true, Limit::None, now);
            }
            self.chans.insert(stream, Chan { no, about, known: told, drained: 0, closing: false, ended: false, reset: false });
            (self.say)(Ev::Open(no, stream));
        }
    }
    fn control(&mut self, s: &mut Sctp, stream: u16, b: &[u8], now: Instant) {
        match b {
            [2, ..] => self.chans.get_mut(&stream).into_iter().for_each(|c| c.known = true),
            [3, kind, _, _, a, x, y, z, l1, l2, p1, p2, rest @ ..] if !self.chans.contains_key(&stream) => {
                let n = u32::from_be_bytes([*a, *x, *y, *z]).min(65535) as u16;
                let (l, p) = (u16::from_be_bytes([*l1, *l2]) as usize, u16::from_be_bytes([*p1, *p2]) as usize);
                let Some((label, protocol)) = rest.split_at_checked(l).and_then(|(a, b)| Some((a, b.get(..p)?))) else { return };
                // As many as other browsers allow, and not with whole books for names.
                let long: usize = self.chans.values().map(|c| c.about.label.len() + c.about.protocol.len()).sum();
                if self.chans.len() >= 1024 || long + l + p > 4 << 20 {
                    return;
                }
                let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
                let about = About { label: text(label), protocol: text(protocol), ordered: kind & 128 == 0, tries: (kind & 127 == 1).then_some(n), life: (kind & 127 == 2).then_some(n) };
                self.next += 1;
                s.send(stream, CONTROL, vec![2], true, Limit::None, now);
                self.chans.insert(stream, Chan { no: self.next, about: about.clone(), known: true, drained: 0, closing: false, ended: false, reset: false });
                (self.say)(Ev::Came(self.next, stream, about));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::cert;
    use super::*;

    struct One {
        p: Peer,
        rx: Receiver<Ev>,
        cert: Arc<Cert>,
    }
    fn one() -> One {
        let (tx, rx) = channel();
        let tx = std::sync::Mutex::new(tx);
        One { p: Peer::open(Arc::new(move |e| _ = tx.lock().unwrap().send(e))).unwrap(), rx, cert: Arc::new(Cert::new(cert::now() + 1e9)) }
    }
    impl One {
        #[track_caller]
        fn until<T>(&self, mut f: impl FnMut(Ev) -> Option<T>) -> T {
            loop {
                let Ok(e) = self.rx.recv_timeout(Duration::from_secs(20)) else { panic!("nothing happens") };
                if let Some(t) = f(e) {
                    return t;
                }
            }
        }
    }
    fn about(label: &str) -> About {
        About { label: label.into(), protocol: "p".into(), ordered: true, tries: None, life: None }
    }
    /// Two of them that know each other.
    fn two() -> [One; 2] {
        let l = [one(), one()];
        for (i, o) in l.iter().enumerate() {
            o.p.tell(Do::Gather { user: format!("user{i}"), pass: format!("password-number-{i}-0123456789"), controlling: i == 0, hidden: false, servers: vec![] });
        }
        for i in 0..2 {
            let (host, port, prio) = l[i].until(|e| if let Ev::Way(Way::Own { host, port, prio, .. }) = e { Some((host, port, prio)) } else { None });
            let o = &l[1 - i];
            o.p.tell(Do::Add { kind: 0, host, port, prio });
            o.p.tell(Do::Far { user: format!("user{i}"), pass: format!("password-number-{i}-0123456789"), lite: false });
            o.p.secure(i == 1, o.cert.clone(), vec![("sha-256".into(), l[i].cert.print())]);
            o.p.sctp(5000, 5000);
        }
        l
    }

    #[test]
    fn channels() {
        let l = two();
        l[0].p.channel(1, None, About { ordered: false, tries: Some(3), ..about("one ä") }, false);
        // Both make this one by themselves.
        l[0].p.channel(2, Some(7), about("both"), true);
        l[1].p.channel(3, Some(7), about("both"), true);
        l[1].p.channel(4, None, about("mine"), false);
        let open = |i: usize, n: usize| {
            let mut got = vec![];
            l[i].until(|e| {
                match e {
                    Ev::Open(c, s) => got.push((c, s, String::new())),
                    Ev::Came(c, s, a) => got.push((c, s, format!("{} {} {} {:?} {:?}", a.label, a.protocol, a.ordered, a.tries, a.life))),
                    Ev::Secure("connected", _, cert) => assert!(cert == l[1 - i].cert.der),
                    _ => {}
                }
                (got.len() == n).then_some(())
            });
            got.sort();
            got
        };
        // One has the even streams, the other the odd ones.
        let top = (1 << 30) + 1;
        assert_eq!(open(0, 3), [(1, 0, String::new()), (2, 7, String::new()), (top, 1, "mine p true None None".into())]);
        assert_eq!(open(1, 3), [(3, 7, String::new()), (4, 1, String::new()), (top, 0, "one ä p false Some(3) None".into())]);
        let big: Vec<u8> = (0..200_000).map(|i| (i / 7) as u8).collect();
        for (text, d) in [(true, "hej ö".as_bytes().to_vec()), (false, vec![]), (true, vec![]), (false, big)] {
            for (a, from, b, to) in [(0, 2, 1, 3), (1, 4, 0, top)] {
                l[a].p.send(from, text, d.clone());
                let (c, t, got) = l[b].until(|e| if let Ev::Message { chan, text, data } = e { Some((chan, text, data)) } else { None });
                assert!(c == to && t == text && got == d);
                l[b].p.read(got.len());
                if !d.is_empty() {
                    let mut left = d.len();
                    l[a].until(|e| if let Ev::Drained(c, n) = e { assert_eq!(c, from); left -= n; (left == 0).then_some(()) } else { None });
                }
            }
        }
        // One closes it, and it is closed for both; what was said before still comes.
        l[1].p.send(4, true, b"last".to_vec());
        l[1].p.shut(4);
        let mut seen = vec![];
        l[0].until(|e| {
            match e {
                Ev::Message { data, .. } => seen.push(String::from_utf8(data).unwrap()),
                Ev::Closing(c) => seen.push(format!("closing {}", c == top)),
                Ev::Closed(c, None) => return Some(assert_eq!(c, top)),
                _ => {}
            }
            None
        });
        assert_eq!(seen, ["last", "closing true"]);
        l[1].until(|e| matches!(e, Ev::Closed(4, None)).then_some(()));
        // The stream is free again.
        l[1].p.channel(5, None, about("again"), false);
        l[0].until(|e| matches!(e, Ev::Came(_, 1, a) if a.label == "again").then_some(()));
        let [a, b] = l;
        drop(a);
        let mut closed = 0;
        b.until(|e| {
            closed += matches!(e, Ev::Closed(..)) as u32;
            matches!(e, Ev::Down).then_some(())
        });
        assert_eq!(closed, 3);
        b.until(|e| matches!(e, Ev::Secure("closed", ..)).then_some(()));
    }
}
