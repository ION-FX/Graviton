//! ICE (RFC 8445): two computers tell each other all the addresses at which they might be reached, and try them in pairs
//! until one works. Nothing here touches the network or the clock: what comes in, what is to go out and the time are
//! handed over, so that it can be tested.
use super::stun::{self, Id, Msg, Write};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

/// Checks do not go out faster than this.
const PACE: Duration = Duration::from_millis(20);
/// How soon something without an answer is said again, and how often.
const AGAIN: Duration = Duration::from_millis(300);
const TRIES: u8 = 7;
/// How often the other side has to say that it still wants something (RFC 7675), when it is seen as gone, and when for good.
const CONSENT: Duration = Duration::from_millis(2500);
const QUIET: Duration = Duration::from_secs(6);
const DEAD: Duration = Duration::from_secs(30);
/// How long it is worth waiting for a better pair once there is one.
const BETTER: Duration = Duration::from_millis(400);
/// Without any pair that could still work, addresses may come for so long.
const HOPE: Duration = Duration::from_secs(15);
/// More addresses than anybody has. Checks go wherever the page says.
const MOST: usize = 100;
/// Permissions of a relay last five minutes, and numbers for addresses ten.
const RENEW: Duration = Duration::from_secs(240);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Host,
    /// Seen by a server or by the other side: the address of a router.
    Server,
    Peer,
    Relay,
}
impl Kind {
    fn weight(self) -> u32 {
        match self {
            Kind::Host => 126,
            Kind::Peer => 110,
            Kind::Server => 100,
            Kind::Relay => 2,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cred {
    pub user: String,
    pub pass: String,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    New,
    Checking,
    Connected,
    /// The same, and nothing better can come any more.
    Completed,
    Disconnected,
    Failed,
}
/// An address of ours.
#[derive(Clone, Debug)]
pub struct Own {
    pub kind: Kind,
    pub addr: SocketAddr,
    /// Where it leads to.
    pub prio: u32,
    pub foundation: u32,
    /// The server that has told of it.
    pub url: String,
}
pub enum Out {
    Send { sock: usize, to: SocketAddr, data: Vec<u8> },
    Own(Own),
    /// A server has not done what it was asked for.
    Trouble { url: String, code: u16, text: String },
    /// There are no more addresses.
    Gathered,
    State(State),
    /// The pair in use: the kinds and addresses of both ends.
    /// The way that is taken now, from here to there, with how much the other side likes its end of it, and whether that
    /// is only a guess of the page's, see `add`.
    Chosen((Kind, SocketAddr), (Kind, SocketAddr), u32, bool),
    Data(Vec<u8>),
}

/// Something of ours that datagrams go out from.
struct Base {
    sock: usize,
    /// The place of the relay among the servers.
    relay: Option<usize>,
    addr: SocketAddr,
    prio: u32,
}
struct Far {
    addr: SocketAddr,
    kind: Kind,
    prio: u32,
    round: u32,
    /// See `add`.
    guess: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Is {
    Waiting,
    Going,
    Valid,
    Failed,
}
/// One that has gone out.
struct Check {
    id: Id,
    at: Instant,
    /// It said that this is the pair to use.
    naming: bool,
    controlling: bool,
}
struct Pair {
    base: usize,
    far: usize,
    is: Is,
    /// The other side has asked over it, so it comes first.
    hot: bool,
    asks: Vec<Check>,
    tries: u8,
    next: Instant,
    /// The other side wants to use this one.
    wanted: Option<Instant>,
    /// The last answer.
    heard: Option<Instant>,
    trip: Duration,
}
/// What a server is asked for.
#[derive(Clone, Copy, PartialEq)]
enum What {
    Address,
    Relay,
    Longer,
    Permit(IpAddr),
    Number(SocketAddr, u16),
}
struct Ask {
    id: Id,
    what: What,
    data: Vec<u8>,
    tries: u8,
    next: Instant,
}
struct Server {
    url: String,
    sock: usize,
    to: SocketAddr,
    /// For relays: the name and the password.
    login: Option<(String, String)>,
    realm: String,
    nonce: String,
    /// How often it has been asked once more with something else.
    turned: u8,
    asks: Vec<Ask>,
    /// It has not yet said what our address is, or not at all.
    open: bool,
    relayed: bool,
    renew: Option<Instant>,
    permits: HashMap<IpAddr, Option<Instant>>,
    /// A zero stands for a number that the server did not want to give.
    numbers: HashMap<SocketAddr, (u16, Option<Instant>)>,
    last: u16,
    /// The page does not want this one any more. What goes over it already may go on.
    off: bool,
}
struct Round {
    no: u32,
    own: Cred,
    far: Option<Cred>,
}

pub struct Agent {
    pub controlling: bool,
    /// So that nobody finds out what a foundation was made from.
    salt: u128,
    /// The other side only answers.
    lite: bool,
    tie: u64,
    /// The one before is still used until this one has found something.
    round: Round,
    before: Option<Round>,
    bases: Vec<Base>,
    fars: Vec<Far>,
    pairs: Vec<Pair>,
    servers: Vec<Server>,
    chosen: Option<usize>,
    /// Only over relays.
    hidden: bool,
    asked_all: bool,
    gathered: bool,
    /// The other side has no more addresses.
    ended: bool,
    since: Option<Instant>,
    /// When there was the first pair that works.
    first: Option<Instant>,
    pace: Instant,
    /// When it was last seen what is due.
    seen: Instant,
    state: State,
    pub out: VecDeque<Out>,
    pub sent: u64,
    pub got: u64,
}

fn prio(kind: Kind, addr: &SocketAddr, nth: usize) -> u32 {
    let place = if addr.is_ipv6() { 65535 } else { 65279 } - nth.min(100) as u32;
    kind.weight() << 24 | place << 8 | 255
}

impl Agent {
    pub fn new(own: Cred, controlling: bool, hidden: bool, now: Instant) -> Agent {
        Agent {
            controlling, salt: u128::from_be_bytes(stun::random()), lite: false, tie: u64::from_be_bytes(stun::random()), round: Round { no: 0, own, far: None }, before: None, bases: vec![], fars: vec![], pairs: vec![], servers: vec![], chosen: None, hidden,
            asked_all: false, gathered: false, ended: false, since: None, first: None, pace: now, seen: now, state: State::New, out: VecDeque::new(), sent: 0, got: 0,
        }
    }

    // ---------------------------------------------------------------- our own addresses

    /// A socket that can be reached at this address. Its number is its place among them.
    pub fn socket(&mut self, sock: usize, addr: SocketAddr, now: Instant) {
        let prio = prio(Kind::Host, &addr, sock);
        self.bases.push(Base { sock, relay: None, addr, prio });
        self.tell_host(self.bases.len() - 1);
        self.pair_up(now);
    }
    fn tell_host(&mut self, i: usize) {
        let Base { addr, prio, .. } = self.bases[i];
        if !self.hidden {
            self.out.push_back(Out::Own(Own { kind: Kind::Host, addr, prio, foundation: stun::foundation(&format!("{} host {}", self.salt, addr.ip())), url: String::new() }));
        }
    }
    /// Asks a server what our address is, or for one of its own if there is a login.
    pub fn server(&mut self, url: String, sock: usize, to: SocketAddr, login: Option<(String, String)>, now: Instant) {
        self.servers.push(Server { url, sock, to, login, realm: String::new(), nonce: String::new(), turned: 0, asks: vec![], open: true, relayed: false, renew: None, permits: HashMap::new(), numbers: HashMap::new(), last: 0x3fff, off: false });
        let i = self.servers.len() - 1;
        self.ask(i, if self.servers[i].login.is_some() { What::Relay } else { What::Address }, now);
    }
    /// Whether it has been asked already.
    pub fn has(&self, url: &str, login: Option<(&str, &str)>) -> bool {
        self.servers.iter().any(|s| s.url == url && s.login.as_ref().map(|l| (&l.0[..], &l.1[..])) == login)
    }
    pub fn servers(&self) -> usize {
        self.servers.len()
    }
    /// No more of them come.
    pub fn asked_all(&mut self) {
        self.asked_all = true;
        self.enough();
    }
    fn enough(&mut self) {
        if self.asked_all && !self.gathered && !self.servers.iter().any(|s| s.open) {
            self.gathered = true;
            self.out.push_back(Out::Gathered);
        }
    }
    fn ask(&mut self, i: usize, what: What, now: Instant) {
        let s = &mut self.servers[i];
        let id = stun::random();
        let m = match what {
            What::Address => Write::new(stun::BINDING, &id),
            // Over UDP, which is 17.
            What::Relay => Write::new(stun::ALLOCATE, &id).put(stun::TRANSPORT, &[17, 0, 0, 0]),
            What::Longer => Write::new(stun::REFRESH, &id),
            What::Permit(ip) => Write::new(stun::PERMIT, &id).addr(stun::PEER, SocketAddr::new(ip, 0)),
            What::Number(a, n) => {
                let [x, y] = n.to_be_bytes();
                Write::new(stun::CHANNEL, &id).put(stun::NUMBER, &[x, y, 0, 0]).addr(stun::PEER, a)
            }
        };
        let m = match s.login.as_ref().filter(|_| !s.realm.is_empty()) {
            Some((user, pass)) => m.put(stun::USERNAME, user.as_bytes()).put(stun::REALM, s.realm.as_bytes()).put(stun::NONCE, s.nonce.as_bytes()).sign(&stun::relay_key(user, &s.realm, pass)),
            None => m,
        };
        s.asks.push(Ask { id, what, data: m.bare(), tries: 0, next: now });
    }
    /// The server has not helped.
    fn refused(&mut self, i: usize, code: u16, text: &str) {
        let s = &mut self.servers[i];
        if std::mem::take(&mut s.open) {
            self.out.push_back(Out::Trouble { url: s.url.clone(), code, text: text.into() });
        }
        self.enough();
    }
    fn told(&mut self, i: usize, kind: Kind, addr: SocketAddr, base: SocketAddr) {
        if self.hidden && kind != Kind::Relay {
            return;
        }
        let s = &self.servers[i];
        let (url, sock) = (s.url.clone(), s.sock);
        let own = Own { kind, addr, prio: prio(kind, &addr, sock), foundation: stun::foundation(&format!("{} {kind:?} {} {}", self.salt, base.ip(), s.to.ip())), url };
        self.out.push_back(Out::Own(own));
    }
    /// An answer of a server.
    fn served(&mut self, i: usize, m: &Msg, now: Instant) {
        let s = &mut self.servers[i];
        let Some(k) = s.asks.iter().position(|a| a.id == m.id) else { return };
        // It has to be an answer to just that.
        let kind = match s.asks[k].what {
            What::Address => stun::BINDING,
            What::Relay => stun::ALLOCATE,
            What::Longer => stun::REFRESH,
            What::Permit(_) => stun::PERMIT,
            What::Number(..) => stun::CHANNEL,
        };
        if ![kind | stun::OK, kind | stun::ERROR].contains(&m.kind) {
            return;
        }
        let what = s.asks.remove(k).what;
        let base = self.bases.iter().find(|b| b.sock == s.sock).map(|b| b.addr);
        if m.kind & 0x110 == stun::ERROR {
            let (code, realm, nonce) = (m.code(), m.text(stun::REALM), m.text(stun::NONCE));
            // It wants to know who we are, or has forgotten it.
            if let (401 | 438, Some(nonce), true) = (code, nonce, s.login.is_some() && s.turned < 3 && nonce.is_some_and(|n| n != s.nonce)) {
                (s.nonce, s.turned) = (nonce.into(), s.turned + 1);
                if let Some(r) = realm {
                    s.realm = r.into();
                }
                return self.ask(i, what, now);
            }
            let text = m.get(stun::CODE).and_then(|v| std::str::from_utf8(v.get(4..)?).ok()).unwrap_or_default().to_string();
            match what {
                What::Address | What::Relay => self.refused(i, code, &text),
                What::Longer => self.lose_relay(i),
                What::Permit(ip) => drop(s.permits.remove(&ip)),
                What::Number(a, _) => drop(s.numbers.insert(a, (0, None))),
            }
            return;
        }
        s.turned = 0;
        let later = |s: Option<u32>| Some(now + Duration::from_secs(s.unwrap_or(600).clamp(120, 3600) as u64 - 60));
        match (what, base) {
            (What::Address, Some(base)) => match m.addr(stun::XOR_MAPPED).or(m.addr(stun::MAPPED)) {
                Some(a) => {
                    s.open = false;
                    self.told(i, Kind::Server, a, base);
                    self.enough();
                }
                None => self.refused(i, 701, "no address in the answer"),
            },
            (What::Relay, Some(base)) => match m.addr(stun::RELAYED) {
                Some(addr) => {
                    (s.open, s.relayed, s.renew) = (false, true, later(m.u32(stun::LIFETIME)));
                    let sock = s.sock;
                    if let Some(a) = m.addr(stun::XOR_MAPPED) {
                        self.told(i, Kind::Server, a, base);
                    }
                    self.told(i, Kind::Relay, addr, m.addr(stun::XOR_MAPPED).unwrap_or(base));
                    self.bases.push(Base { sock, relay: Some(i), addr, prio: prio(Kind::Relay, &addr, sock) });
                    self.enough();
                    self.pair_up(now);
                }
                None => self.refused(i, 701, "no address in the answer"),
            },
            (What::Longer, _) => s.renew = later(m.u32(stun::LIFETIME)),
            (What::Permit(ip), _) => drop(s.permits.insert(ip, Some(now + RENEW))),
            (What::Number(a, n), _) => drop(s.numbers.insert(a, (n, Some(now + RENEW)))),
            (_, None) => {}
        }
    }
    fn lose_relay(&mut self, i: usize) {
        self.servers[i].relayed = false;
        self.servers[i].renew = None;
        for p in &mut self.pairs {
            if self.bases[p.base].relay == Some(i) {
                p.is = Is::Failed;
            }
        }
    }

    // ---------------------------------------------------------------- the other side

    /// What the other side calls itself. From now on it can be asked.
    pub fn far(&mut self, cred: Cred, lite: bool, now: Instant) {
        self.lite |= lite;
        self.controlling |= lite;
        if self.round.far.as_ref() != Some(&cred) {
            self.round.far = Some(cred);
            self.since = Some(now);
            self.pair_up(now);
        }
    }
    /// An address of the other side. `guess`: the page has named one of this computer's own that it cannot know. Nothing goes
    /// there, but all the rest is as if somebody else had it who does not answer.
    pub fn add(&mut self, kind: Kind, addr: SocketAddr, prio: u32, guess: bool, now: Instant) {
        self.ended = false;
        let round = self.round.no;
        if addr.port() == 0 || self.fars.iter().filter(|f| f.round == round).count() >= MOST {
            return;
        }
        // It may have been seen before it was told of.
        match self.fars.iter_mut().find(|f| f.addr == addr && f.round == round && f.guess == guess) {
            // Told twice, as itself and as what a server has seen: the better one counts.
            Some(f) if f.kind != Kind::Peer && f.prio >= prio => {}
            Some(f) => {
                let new = f.kind != kind;
                (f.kind, f.prio) = (kind, prio);
                if let Some(i) = self.chosen.filter(|i| new && (self.fars[self.pairs[*i].far].addr, self.fars[self.pairs[*i].far].guess) == (addr, guess)) {
                    self.tell_chosen(i);
                }
            }
            None => self.fars.push(Far { addr, kind, prio, round, guess }),
        }
        self.pair_up(now);
    }
    pub fn end(&mut self) {
        self.ended = true;
    }
    /// Begins from the start, with other names, maybe only over relays from now on, and with those of the servers that are
    /// still wanted. What works goes on until there is something new. `asked_all` comes later.
    pub fn restart(&mut self, own: Cred, controlling: bool, hidden: bool, keep: impl Fn(&str, Option<(&str, &str)>) -> bool, now: Instant) {
        self.hidden = hidden;
        self.servers.iter_mut().for_each(|s| s.off = !keep(&s.url, s.login.as_ref().map(|l| (&l.0[..], &l.1[..]))));
        let new = Round { no: self.round.no + 1, own, far: None };
        self.forget();
        self.before = Some(std::mem::replace(&mut self.round, new));
        (self.controlling, self.lite, self.ended, self.since, self.first, self.gathered) = (controlling, false, false, None, None, false);
        self.asked_all = false;
        // All of the addresses are told once more, and the servers are asked again.
        for i in 0..self.bases.len() {
            if self.bases[i].relay.is_none() {
                self.tell_host(i);
            } else if let Some(k) = self.bases[i].relay.filter(|k| self.servers[*k].relayed && !self.servers[*k].off) {
                let (a, b) = (self.bases[i].addr, self.bases.iter().find(|b| b.sock == self.bases[i].sock).unwrap().addr);
                self.told(k, Kind::Relay, a, b);
            }
        }
        for i in 0..self.servers.len() {
            let s = &mut self.servers[i];
            if s.off {
                s.open = false;
            } else if !s.relayed && s.asks.is_empty() {
                s.open = true;
                self.ask(i, if self.servers[i].login.is_some() { What::Relay } else { What::Address }, now);
            }
        }
    }

    /// Forgets what is from rounds before this one.
    fn forget(&mut self) {
        let no = self.round.no;
        let mut place = vec![None; self.fars.len()];
        let mut n = 0;
        for (i, _) in self.fars.iter().enumerate().filter(|f| f.1.round == no) {
            (place[i], n) = (Some(n), n + 1);
        }
        self.fars.retain(|f| f.round == no);
        let used = self.chosen.map(|c| (self.pairs[c].base, self.pairs[c].far));
        self.pairs.retain_mut(|p| place[p.far].inspect(|f| p.far = *f).is_some());
        for s in &mut self.servers {
            s.permits.retain(|ip, _| self.fars.iter().any(|f| f.addr.ip() == *ip));
            s.asks.retain(|a| !matches!(a.what, What::Permit(ip) if !s.permits.contains_key(&ip)));
        }
        self.chosen = used.and_then(|(b, f)| Some((b, place[f]?))).and_then(|u| self.pairs.iter().position(|p| (p.base, p.far) == u));
    }

    /// Puts everything of ours together with everything of theirs.
    fn pair_up(&mut self, now: Instant) {
        if self.round.far.is_none() {
            return;
        }
        for far in 0..self.fars.len() {
            for base in 0..self.bases.len() {
                self.pair(base, far, now);
            }
        }
    }
    fn pair(&mut self, base: usize, far: usize, now: Instant) -> Option<usize> {
        let (b, f) = (&self.bases[base], &self.fars[far]);
        if let Some(i) = self.pairs.iter().position(|p| (p.base, p.far) == (base, far)) {
            return Some(i);
        }
        let gone = b.relay.is_some_and(|s| !self.servers[s].relayed || self.servers[s].off);
        if b.addr.is_ipv4() != f.addr.is_ipv4() || self.hidden && b.relay.is_none() || gone || f.round != self.round.no || self.pairs.len() >= 4 * MOST {
            return None;
        }
        self.pairs.push(Pair { base, far, is: Is::Waiting, hot: false, asks: vec![], tries: 0, next: now, wanted: None, heard: None, trip: Duration::ZERO });
        Some(self.pairs.len() - 1)
    }
    fn weight(&self, p: &Pair) -> u64 {
        let (own, far) = (self.bases[p.base].prio as u64, self.fars[p.far].prio as u64);
        let (g, d) = if self.controlling { (own, far) } else { (far, own) };
        (g.min(d) << 32) + 2 * g.max(d) + (g > d) as u64
    }
    fn round_of(&self, p: &Pair) -> Option<&Round> {
        let no = self.fars[p.far].round;
        if no == self.round.no { Some(&self.round) } else { self.before.as_ref().filter(|b| b.no == no) }
    }

    /// Asks over a pair whether the other side is there.
    fn check(&mut self, i: usize, naming: bool, now: Instant) {
        let p = &self.pairs[i];
        let Some(Round { own, far: Some(far), .. }) = self.round_of(p) else { return };
        let (id, role) = (stun::random(), if self.controlling { stun::CONTROLLING } else { stun::CONTROLLED });
        let base = &self.bases[p.base];
        // What our side would be to them if they had not heard of it.
        let as_peer = Kind::Peer.weight() << 24 | base.prio & 0xff_ffff;
        let mut m = Write::new(stun::BINDING, &id).put(stun::USERNAME, format!("{}:{}", far.user, own.user).as_bytes()).put(role, &self.tie.to_be_bytes()).put(stun::PRIORITY, &as_peer.to_be_bytes());
        if naming && self.controlling {
            m = m.put(stun::USE, &[]);
        }
        let (data, base, to) = (m.sign(far.pass.as_bytes()).end(), p.base, self.fars[p.far].addr);
        let p = &mut self.pairs[i];
        if p.asks.len() >= 8 {
            p.asks.remove(0);
        }
        p.asks.push(Check { id, at: now, naming, controlling: role == stun::CONTROLLING });
        // A relay may know somebody there, but from here it leads nowhere.
        if self.bases[base].relay.is_some() || !self.fars[self.pairs[i].far].guess {
            self.through(base, to, data, now);
        }
    }
    /// Sends something from one of our addresses, by way of a relay if that is what it is.
    fn through(&mut self, base: usize, to: SocketAddr, data: Vec<u8>, now: Instant) {
        let b = &self.bases[base];
        let sock = b.sock;
        let Some(i) = b.relay else { return self.out.push_back(Out::Send { sock, to, data }) };
        if !self.servers[i].relayed {
            return;
        }
        if let std::collections::hash_map::Entry::Vacant(e) = self.servers[i].permits.entry(to.ip()) {
            e.insert(None);
            self.ask(i, What::Permit(to.ip()), now);
            self.serve(now);
        }
        let s = &self.servers[i];
        let data = match s.numbers.get(&to) {
            Some((n @ 1.., Some(_))) => [&n.to_be_bytes()[..], &(data.len() as u16).to_be_bytes(), &data].concat(),
            _ => Write::new(stun::SEND, &stun::random()).addr(stun::PEER, to).put(stun::DATA, &data).bare(),
        };
        self.out.push_back(Out::Send { sock, to: s.to, data });
    }

    // ---------------------------------------------------------------- what comes in

    pub fn hear(&mut self, sock: usize, from: SocketAddr, data: &[u8], now: Instant) {
        // By way of a relay.
        let relay = self.servers.iter().position(|s| s.sock == sock && s.to == from && s.login.is_some());
        if let Some(i) = relay {
            if let [a @ 0x40..=0x7f, b, x, y, rest @ ..] = data {
                let (no, len) = (u16::from_be_bytes([*a, *b]), u16::from_be_bytes([*x, *y]) as usize);
                let peer = self.servers[i].numbers.iter().find(|n| n.1 .0 == no).map(|n| *n.0);
                if let (Some(peer), Some(data), Some(base)) = (peer, rest.get(..len), self.relay_base(i)) {
                    self.get(base, peer, data, now);
                }
                return;
            }
        }
        if stun::is(data) {
            let Some(m) = Msg::read(data) else { return };
            if let (Some(i), stun::DATA_FROM) = (relay, m.kind) {
                if let (Some(peer), Some(data), Some(base)) = (m.addr(stun::PEER), m.get(stun::DATA), self.relay_base(i)) {
                    self.get(base, peer, data, now);
                }
                return;
            }
            if let Some(i) = self.servers.iter().position(|s| s.sock == sock && s.to == from && s.asks.iter().any(|a| a.id == m.id)) {
                self.served(i, &m, now);
                return self.settle(now);
            }
        }
        if let Some(base) = self.bases.iter().position(|b| b.sock == sock && b.relay.is_none()) {
            self.get(base, from, data, now);
        }
    }
    fn relay_base(&self, i: usize) -> Option<usize> {
        self.bases.iter().position(|b| b.relay == Some(i))
    }
    fn get(&mut self, base: usize, from: SocketAddr, data: &[u8], now: Instant) {
        if !stun::is(data) {
            // Only from somebody who has shown that it is them.
            let known = |p: &Pair| p.base == base && self.fars[p.far].addr == from && (p.is == Is::Valid || p.wanted.is_some() || p.hot);
            if self.pairs.iter().any(known) {
                self.got += data.len() as u64;
                self.out.push_back(Out::Data(data.to_vec()));
            }
            return;
        }
        let Some(m) = Msg::read(data) else { return };
        match m.kind {
            stun::BINDING => self.asked(base, from, &m, now),
            _ if m.kind & 0xfeef == stun::BINDING => self.answered(base, from, &m, now),
            _ => {}
        }
        self.settle(now);
    }
    /// The other side checks a pair.
    fn asked(&mut self, base: usize, from: SocketAddr, m: &Msg, now: Instant) {
        let direct = self.bases[base].relay.is_none();
        let to = m.text(stun::USERNAME).and_then(|u| u.split_once(':')).map_or("", |u| u.0);
        let Some(r) = [Some(&self.round), self.before.as_ref()].into_iter().flatten().find(|r| r.own.user == to && m.signed(r.own.pass.as_bytes())) else { return };
        let (no, pass, new) = (r.no, r.own.pass.clone(), r.no == self.round.no);
        // Over relays only, nobody is to see the address of this computer but those who know it from before.
        if self.hidden && direct && new {
            return;
        }
        let far = match self.fars.iter().position(|f| f.addr == from && f.round == no && !(f.guess && direct)) {
            Some(i) => i,
            None if !new || self.fars.iter().filter(|f| f.kind == Kind::Peer).count() >= MOST => return,
            None => {
                self.fars.push(Far { addr: from, kind: Kind::Peer, prio: m.u32(stun::PRIORITY).unwrap_or(1), round: no, guess: false });
                self.fars.len() - 1
            }
        };
        let answer = |kind: u16| Write::new(stun::BINDING | kind, &m.id);
        // Both cannot have the last word. Whose number is smaller changes over.
        let theirs = if self.controlling { m.u64(stun::CONTROLLING) } else { m.u64(stun::CONTROLLED) };
        if let (Some(t), true) = (theirs, new) {
            if (self.tie >= t) == self.controlling {
                let b = answer(stun::ERROR).put(stun::CODE, &[0, 0, 4, 87]).sign(pass.as_bytes()).end();
                return self.through(base, from, b, now);
            }
            self.controlling = !self.controlling;
        }
        self.through(base, from, answer(stun::OK).addr(stun::XOR_MAPPED, from).sign(pass.as_bytes()).end(), now);
        let Some(i) = self.pair(base, far, now) else { return };
        let p = &mut self.pairs[i];
        if m.get(stun::USE).is_some() {
            p.wanted = Some(now);
        }
        if p.is != Is::Valid {
            if p.is == Is::Failed {
                p.tries = 0;
            }
            // Now that they have opened their door, ours may be let in.
            if !p.hot || p.is == Is::Failed {
                (p.hot, p.is, p.next) = (true, Is::Waiting, now);
            }
        }
        self.follow(i, now);
    }
    /// Uses the pair that the other side has named, if it is up to them.
    fn follow(&mut self, i: usize, now: Instant) {
        let p = &self.pairs[i];
        if self.controlling || p.is != Is::Valid || p.wanted.is_none() || self.chosen == Some(i) {
            return;
        }
        let better = self.chosen.is_none_or(|c| {
            let c = &self.pairs[c];
            // One that they have not named for a while is not the one that they use any more.
            self.fars[c.far].round != self.fars[p.far].round || c.wanted.is_none_or(|t| now.duration_since(t) > CONSENT * 2) || self.weight(p) > self.weight(c)
        });
        if better {
            self.choose(i);
        }
    }
    fn choose(&mut self, i: usize) {
        if self.chosen == Some(i) {
            return;
        }
        self.chosen = Some(i);
        if self.fars[self.pairs[i].far].round == self.round.no {
            self.before = None;
        }
        self.tell_chosen(i);
    }
    fn tell_chosen(&mut self, i: usize) {
        let p = &self.pairs[i];
        let (b, f) = (&self.bases[p.base], &self.fars[p.far]);
        let kind = if b.relay.is_some() { Kind::Relay } else { Kind::Host };
        self.out.push_back(Out::Chosen((kind, b.addr), (f.kind, f.addr), f.prio, f.guess));
    }
    /// An answer to a check.
    fn answered(&mut self, base: usize, from: SocketAddr, m: &Msg, now: Instant) {
        let found = self.pairs.iter().enumerate().find_map(|(i, p)| (p.base == base && self.fars[p.far].addr == from).then(|| p.asks.iter().find(|a| a.id == m.id).map(|a| (i, a.at, a.naming, a.controlling)))?);
        let Some((i, sent, naming, was)) = found else { return };
        let signed = self.round_of(&self.pairs[i]).and_then(|r| r.far.as_ref()).is_some_and(|f| m.signed(f.pass.as_bytes()));
        if !signed {
            return;
        }
        let p = &mut self.pairs[i];
        p.asks.retain(|a| a.id != m.id);
        if m.kind & 0x110 == stun::ERROR {
            if m.code() == 487 {
                // They have the last word instead, or want us to have it. We may know that by now.
                self.controlling = !was;
                (p.is, p.hot, p.next) = (Is::Waiting, true, now);
            } else if p.is != Is::Valid {
                p.is = Is::Failed;
            }
            return;
        }
        (p.is, p.hot, p.tries, p.heard, p.trip) = (Is::Valid, false, 0, Some(now), now.duration_since(sent));
        p.next = now + CONSENT;
        self.first.get_or_insert(now);
        if naming && self.controlling {
            self.choose(i);
        }
        self.follow(i, now);
    }

    // ---------------------------------------------------------------- time

    /// Whatever is due by now.
    pub fn tick(&mut self, now: Instant) {
        self.seen = now;
        self.serve(now);
        self.renew(now);
        // Those that have been asked over come first, then the best ones.
        if now >= self.pace {
            let new = |p: &&(usize, &Pair)| p.1.is == Is::Waiting && p.1.next <= now;
            let next = self.pairs.iter().enumerate().collect::<Vec<_>>().iter().filter(new).max_by_key(|(_, p)| (p.hot, self.weight(p))).map(|p| p.0);
            if let Some(i) = next {
                let p = &mut self.pairs[i];
                (p.is, p.tries, p.next) = (Is::Going, 1, now + AGAIN);
                self.pace = now + PACE;
                self.check(i, false, now);
            }
        }
        for i in 0..self.pairs.len() {
            let p = &mut self.pairs[i];
            if p.is == Is::Going && p.next <= now {
                if p.tries >= TRIES {
                    p.is = Is::Failed;
                    continue;
                }
                p.next = now + AGAIN * (1 << p.tries.min(3));
                p.tries += 1;
                self.check(i, false, now);
            }
        }
        self.name(now);
        self.ask_consent(now);
        self.settle(now);
    }
    /// Whoever has the last word names the best pair that works.
    fn name(&mut self, now: Instant) {
        let Some(first) = self.first.filter(|_| self.controlling) else { return };
        let current = |p: &Pair| self.fars[p.far].round == self.round.no;
        // One that does not answer any more has had its time, if there is another one.
        let quiet = |p: &Pair| p.heard.is_none_or(|t| now.duration_since(t) > QUIET);
        if self.chosen.is_some_and(|c| current(&self.pairs[c]) && !quiet(&self.pairs[c])) {
            return;
        }
        let best = self.pairs.iter().enumerate().filter(|(_, p)| p.is == Is::Valid && current(p) && !quiet(p)).max_by_key(|(_, p)| self.weight(p));
        let Some((i, p)) = best else { return };
        let better = self.pairs.iter().any(|o| matches!(o.is, Is::Waiting | Is::Going) && current(o) && self.weight(o) > self.weight(p));
        if (!better || now.duration_since(first) >= BETTER) && p.asks.iter().all(|a| !a.naming || now.duration_since(a.at) >= AGAIN) {
            self.check(i, true, now);
        }
    }
    /// Those that work are asked again and again whether they still want something.
    fn ask_consent(&mut self, now: Instant) {
        for i in 0..self.pairs.len() {
            let p = &self.pairs[i];
            if p.is != Is::Valid || p.next > now {
                continue;
            }
            let (used, quiet) = (self.chosen == Some(i), p.heard.map_or(DEAD, |t| now.duration_since(t)));
            if quiet >= DEAD {
                self.pairs[i].is = Is::Failed;
                continue;
            }
            // Soon again if there is no answer; with one it is put off.
            self.pairs[i].next = now + if used { CONSENT / 5 } else { CONSENT * 4 };
            self.check(i, used, now);
        }
    }
    /// Says things to servers, again if they do not answer.
    fn serve(&mut self, now: Instant) {
        let mut lost = vec![];
        for (i, s) in self.servers.iter_mut().enumerate() {
            for a in s.asks.iter_mut().filter(|a| a.next <= now) {
                if a.tries >= TRIES {
                    lost.push((i, a.id, a.what));
                    continue;
                }
                a.next = now + AGAIN * (1 << a.tries.min(3));
                a.tries += 1;
                self.out.push_back(Out::Send { sock: s.sock, to: s.to, data: a.data.clone() });
            }
        }
        for (i, id, what) in lost {
            self.servers[i].asks.retain(|a| a.id != id);
            match what {
                What::Address | What::Relay => self.refused(i, 701, "The server does not answer."),
                What::Longer => self.lose_relay(i),
                What::Permit(ip) => drop(self.servers[i].permits.remove(&ip)),
                What::Number(a, _) => drop(self.servers[i].numbers.insert(a, (0, None))),
            }
        }
    }
    /// What a relay has given lasts only for some time.
    fn renew(&mut self, now: Instant) {
        let used = self.chosen.map(|c| (self.bases[self.pairs[c].base].relay, self.fars[self.pairs[c].far].addr));
        for i in 0..self.servers.len() {
            let s = &mut self.servers[i];
            if !s.relayed {
                continue;
            }
            let mut l = vec![];
            if s.renew.is_some_and(|t| t <= now) {
                s.renew = None;
                l.push(What::Longer);
            }
            for (ip, t) in s.permits.iter_mut().filter(|p| p.1.is_some_and(|t| t <= now)) {
                *t = None;
                l.push(What::Permit(*ip));
            }
            // With a number for the address there is less to send each time.
            if let Some((_, a)) = used.filter(|u| u.0 == Some(i) && !s.numbers.contains_key(&u.1) && s.last < 0x4fff) {
                s.last += 1;
                let n = s.last;
                s.numbers.insert(a, (n, None));
                l.push(What::Number(a, n));
            }
            for (a, (n, t)) in s.numbers.iter_mut().filter(|p| p.1 .1.is_some_and(|t| t <= now)) {
                // It goes on working while it is renewed.
                *t = Some(now + RENEW);
                l.push(What::Number(*a, *n));
            }
            l.into_iter().for_each(|w| self.ask(i, w, now));
        }
        self.serve(now);
    }
    /// What all of that comes to.
    fn settle(&mut self, now: Instant) {
        let current = |p: &&Pair| self.fars[p.far].round == self.round.no;
        let going = self.pairs.iter().filter(current).any(|p| matches!(p.is, Is::Waiting | Is::Going));
        let hopeless = !going && !self.pairs.iter().filter(current).any(|p| p.is == Is::Valid);
        let state = match self.chosen {
            Some(c) => match self.pairs[c].heard.map_or(DEAD, |t| now.duration_since(t)) {
                q if q >= DEAD || self.pairs[c].is == Is::Failed => State::Failed,
                q if q >= QUIET => State::Disconnected,
                _ if self.ended && self.gathered && !going && self.controlling => State::Completed,
                _ => State::Connected,
            },
            None => match self.since {
                None => State::New,
                Some(t) if hopeless && (self.ended && self.gathered || now.duration_since(t) > HOPE) => State::Failed,
                // Without any address of theirs there is nothing to check.
                Some(_) if self.pairs.is_empty() && !self.ended => State::New,
                Some(_) => State::Checking,
            },
        };
        if state != self.state {
            self.state = state;
            self.out.push_back(Out::State(state));
        }
    }
    /// When something is due next.
    pub fn next(&self) -> Instant {
        let mut t = self.seen + Duration::from_secs(1);
        let mut at = |n: Instant| t = t.min(n);
        self.servers.iter().flat_map(|s| s.asks.iter().map(|a| a.next)).for_each(&mut at);
        for p in &self.pairs {
            match p.is {
                Is::Waiting => at(self.pace.max(p.next)),
                Is::Going | Is::Valid => at(p.next),
                Is::Failed => {}
            }
        }
        if self.controlling && self.chosen.is_none() && self.first.is_some() {
            at(self.seen + PACE);
        }
        t
    }
    /// Sends something of the page. False if there is no way yet.
    pub fn send(&mut self, data: Vec<u8>, now: Instant) -> bool {
        let best = || self.pairs.iter().enumerate().filter(|p| p.1.is == Is::Valid).max_by_key(|p| self.weight(p.1)).map(|p| p.0);
        let Some(i) = self.chosen.or_else(best).filter(|i| self.pairs[*i].is == Is::Valid) else { return false };
        self.sent += data.len() as u64;
        let (base, to) = (self.pairs[i].base, self.fars[self.pairs[i].far].addr);
        self.through(base, to, data, now);
        true
    }
    /// How long a datagram takes to them and back.
    pub fn trip(&self) -> Option<Duration> {
        Some(self.pairs[self.chosen?].trip)
    }
    #[cfg(test)]
    pub fn state(&self) -> State {
        self.state
    }
    /// Gives back what relays have lent.
    pub fn leave(&mut self) {
        for i in 0..self.servers.len() {
            let s = &self.servers[i];
            if let (true, Some((user, pass))) = (s.relayed, &s.login) {
                let m = Write::new(stun::REFRESH, &stun::random()).put(stun::LIFETIME, &[0; 4]).put(stun::USERNAME, user.as_bytes()).put(stun::REALM, s.realm.as_bytes()).put(stun::NONCE, s.nonce.as_bytes());
                self.out.push_back(Out::Send { sock: s.sock, to: s.to, data: m.sign(&stun::relay_key(user, &s.realm, pass)).bare() });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A router: what is behind it, what others see instead, and to whom that has spoken.
    struct Router(SocketAddr, SocketAddr, Vec<SocketAddr>);
    /// A relay with its clients: who, the address for them, and whom they let in.
    struct Relay(SocketAddr, Vec<(SocketAddr, SocketAddr, Vec<IpAddr>, HashMap<u16, SocketAddr>)>);
    struct Net {
        now: Instant,
        agents: Vec<(SocketAddr, Agent, Vec<String>, Vec<Vec<u8>>)>,
        routers: Vec<Router>,
        relay: Relay,
        /// Every so many datagrams one gets lost.
        lose: usize,
        n: usize,
        /// Nothing gets through between these.
        walls: Vec<(SocketAddr, SocketAddr)>,
        flying: VecDeque<(Instant, SocketAddr, SocketAddr, Vec<u8>)>,
    }
    fn a(t: &str) -> SocketAddr {
        t.parse().unwrap()
    }
    const SERVER: &str = "9.9.9.9:3478";
    impl Net {
        fn new() -> Net {
            Net { now: Instant::now(), agents: vec![], routers: vec![], relay: Relay(a(SERVER), vec![]), lose: 0, n: 0, walls: vec![], flying: VecDeque::new() }
        }
        fn agent(&mut self, at: &str, controlling: bool, hidden: bool, login: Option<&str>) {
            let n = self.agents.len();
            let mut g = Agent::new(Cred { user: format!("u{n}"), pass: format!("password-of-{n}-long-enough") }, controlling, hidden, self.now);
            g.socket(0, a(at), self.now);
            g.server("stun:x".into(), 0, a(SERVER), login.map(|p| ("me".to_string(), p.to_string())), self.now);
            g.asked_all();
            self.agents.push((a(at), g, vec![], vec![]));
        }
        fn send(&mut self, from: SocketAddr, to: SocketAddr, data: Vec<u8>) {
            self.n += 1;
            if self.lose == 0 || self.n % self.lose != 0 {
                self.flying.push_back((self.now + Duration::from_millis(10), from, to, data));
            }
        }
        /// Something arrives somewhere.
        fn arrive(&mut self, mut from: SocketAddr, mut to: SocketAddr, data: Vec<u8>) {
            if self.walls.contains(&(from, to)) || self.walls.contains(&(to, from)) {
                return;
            }
            let house = |r: &Router| r.0;
            // Out through a router, unless both are behind the same one.
            if let Some(r) = self.routers.iter_mut().find(|r| r.0 == from) {
                if !r.2.contains(&to) {
                    r.2.push(to);
                }
                from = r.1;
            }
            if let Some(r) = self.routers.iter().find(|r| r.1 == to) {
                if !r.2.contains(&from) {
                    return;
                }
                to = house(r);
            } else if self.routers.iter().any(|r| r.0 == to) {
                return;
            }
            if to == self.relay.0 {
                return self.relayed(from, &data);
            }
            if let Some(i) = self.relay.1.iter().position(|c| c.1 == to) {
                let c = &self.relay.1[i];
                if c.2.contains(&from.ip()) {
                    let n = c.3.iter().find(|n| *n.1 == from).map(|n| *n.0);
                    let m = match n {
                        Some(n) => [&n.to_be_bytes()[..], &(data.len() as u16).to_be_bytes(), &data].concat(),
                        None => Write::new(stun::DATA_FROM, &stun::random()).addr(stun::PEER, from).put(stun::DATA, &data).bare(),
                    };
                    let (s, c) = (self.relay.0, c.0);
                    self.send(s, c, m);
                }
                return;
            }
            let now = self.now;
            if let Some(g) = self.agents.iter_mut().find(|g| g.0 == to) {
                g.1.hear(0, from, &data, now);
            }
        }
        fn relayed(&mut self, from: SocketAddr, data: &[u8]) {
            let (s, key) = (self.relay.0, stun::relay_key("me", "realm", "secret"));
            let at = self.relay.1.iter().position(|c| c.0 == from);
            if let ([x @ 0x40..=0x7f, y, _, _, rest @ ..], Some(i)) = (data, at) {
                let to = self.relay.1[i].3[&u16::from_be_bytes([*x, *y])];
                return self.send(self.relay.1[i].1, to, rest.to_vec());
            }
            let m = Msg::read(data).unwrap();
            let ok = Write::new(m.kind | stun::OK, &m.id);
            match m.kind {
                stun::BINDING => return self.send(s, from, ok.addr(stun::XOR_MAPPED, from).end()),
                stun::SEND => {
                    let (c, to) = (&self.relay.1[at.unwrap()], m.addr(stun::PEER).unwrap());
                    let d = m.get(stun::DATA).unwrap().to_vec();
                    if c.2.contains(&to.ip()) {
                        self.send(c.1, to, d);
                    }
                    return;
                }
                _ => {}
            }
            if !m.signed(&key) {
                let b = Write::new(m.kind | stun::ERROR, &m.id).put(stun::CODE, b"\0\0\x04\x01Who?").put(stun::REALM, b"realm").put(stun::NONCE, b"once").end();
                return self.send(s, from, b);
            }
            let ok = match m.kind {
                stun::ALLOCATE => {
                    let to = SocketAddr::new(s.ip(), 50000 + self.relay.1.len() as u16);
                    self.relay.1.push((from, to, vec![], HashMap::new()));
                    ok.addr(stun::RELAYED, to).addr(stun::XOR_MAPPED, from).put(stun::LIFETIME, &600u32.to_be_bytes())
                }
                stun::PERMIT => {
                    self.relay.1[at.unwrap()].2.push(m.addr(stun::PEER).unwrap().ip());
                    ok
                }
                stun::CHANNEL => {
                    let n = m.get(stun::NUMBER).unwrap();
                    self.relay.1[at.unwrap()].3.insert(u16::from_be_bytes([n[0], n[1]]), m.addr(stun::PEER).unwrap());
                    ok
                }
                stun::REFRESH => {
                    if m.u32(stun::LIFETIME) == Some(0) {
                        self.relay.1.remove(at.unwrap());
                    }
                    ok.put(stun::LIFETIME, &600u32.to_be_bytes())
                }
                _ => panic!(),
            };
            self.send(s, from, ok.sign(&key).end());
        }
        /// Lets time go by. Whatever the agents tell each other comes a moment later, as from a page.
        fn run(&mut self, ms: u64) {
            let end = self.now + Duration::from_millis(ms);
            while self.now < end {
                self.now += Duration::from_millis(5);
                let now = self.now;
                for i in 0..self.agents.len() {
                    if self.agents[i].1.next() <= now {
                        self.agents[i].1.tick(now);
                    }
                    while let Some(o) = self.agents[i].1.out.pop_front() {
                        match o {
                            Out::Send { to, data, .. } => self.send(self.agents[i].0, to, data),
                            Out::Own(o) => {
                                self.agents[i].2.push(format!("{:?} {}", o.kind, o.addr));
                                if let Some(b) = self.agents.get_mut(i ^ 1) {
                                    b.1.add(o.kind, o.addr, o.prio, false, now);
                                }
                            }
                            Out::Gathered => {
                                self.agents[i].2.push("end".into());
                                if let Some(b) = self.agents.get_mut(i ^ 1) {
                                    b.1.end();
                                }
                            }
                            Out::State(s) => self.agents[i].2.push(format!("{s:?}")),
                            Out::Trouble { code, .. } => self.agents[i].2.push(format!("trouble {code}")),
                            Out::Chosen((a, _), (b, _), ..) => self.agents[i].2.push(format!("{a:?} to {b:?}")),
                            Out::Data(d) => self.agents[i].3.push(d),
                        }
                    }
                }
                while self.flying.front().is_some_and(|f| f.0 <= now) {
                    let (_, from, to, data) = self.flying.pop_front().unwrap();
                    self.arrive(from, to, data);
                }
            }
        }
        fn meet(&mut self) {
            let creds = [0, 1].map(|i| self.agents[i].1.round.own.clone());
            let [x, y] = creds;
            self.agents[0].1.far(y, false, self.now);
            self.agents[1].1.far(x, false, self.now);
        }
        fn states(&self) -> [State; 2] {
            [0, 1].map(|i| self.agents[i].1.state())
        }
        /// Something goes from each to the other.
        fn talk(&mut self) -> bool {
            let now = self.now;
            self.agents.iter_mut().for_each(|g| g.3.clear());
            let sent = [0, 1].map(|i| self.agents[i].1.send(vec![200, i as u8], now));
            self.run(100);
            sent == [true; 2] && self.agents[0].3 == [[200, 1]] && self.agents[1].3 == [[200, 0]]
        }
    }

    #[test]
    fn next_to_each_other() {
        for (lose, roles) in [(0, [true, false]), (3, [true, false]), (0, [true, true]), (0, [false, false])] {
            let mut n = Net::new();
            n.lose = lose;
            n.agent("10.0.0.1:1000", roles[0], false, None);
            n.agent("10.0.0.2:1000", roles[1], false, None);
            n.run(50);
            assert!(!n.agents[0].1.send(vec![200], n.now));
            n.meet();
            n.run(if lose > 0 { 6000 } else { 1200 });
            n.lose = 0;
            assert!(n.talk(), "{lose} {roles:?} {:?}", n.agents[0].2);
            // One of them has the last word in the end.
            assert_ne!(n.agents[0].1.controlling, n.agents[1].1.controlling);
            assert!(n.states().iter().all(|s| matches!(s, State::Connected | State::Completed)), "{:?}", n.states());
            assert!(n.agents[0].2.contains(&"Host to Host".to_string()));
            // Hours later it is still there.
            n.run(60_000);
            assert!(n.talk());
        }
    }
    #[test]
    fn behind_routers() {
        let mut n = Net::new();
        n.routers = vec![Router(a("10.0.0.1:1000"), a("1.1.1.1:7000"), vec![]), Router(a("10.0.0.2:1000"), a("2.2.2.2:7000"), vec![])];
        n.agent("10.0.0.1:1000", true, false, None);
        n.agent("10.0.0.2:1000", false, false, None);
        n.run(100);
        assert_eq!(n.agents[0].2, ["Host 10.0.0.1:1000", "Server 1.1.1.1:7000", "end"]);
        n.meet();
        n.run(5000);
        assert!(n.talk());
        assert!(n.agents[0].2.contains(&"Host to Server".to_string()), "{:?}", n.agents[0].2);
    }
    #[test]
    fn over_a_relay() {
        for hidden in [false, true] {
            let mut n = Net::new();
            // Neither sees the other: a wall stands between them.
            n.walls.push((a("10.0.0.1:1000"), a("10.0.0.2:1000")));
            n.agent("10.0.0.1:1000", true, hidden, Some("secret"));
            n.agent("10.0.0.2:1000", false, false, None);
            n.run(100);
            let l = &n.agents[0].2;
            // Here others see it as it is. That is told as well, as pages only get a name for the first one.
            assert_eq!(*l, if hidden { vec!["Relay 9.9.9.9:50000", "end"] } else { vec!["Host 10.0.0.1:1000", "Server 10.0.0.1:1000", "Relay 9.9.9.9:50000", "end"] });
            n.meet();
            n.run(9000);
            assert!(n.talk(), "{:?}", n.agents[0].2);
            assert!(n.agents[0].2.contains(&"Relay to Host".to_string()), "{:?}", n.agents[0].2);
            // By now there is a number for the address.
            assert_eq!(n.relay.1[0].3.len(), 1);
            // What it has lent is renewed.
            n.run(700_000);
            assert!(n.talk());
            n.agents[0].1.leave();
            n.run(50);
            assert!(n.relay.1.is_empty());
        }
        let mut n = Net::new();
        n.agent("10.0.0.1:1000", true, true, Some("wrong"));
        n.run(200);
        assert_eq!(n.agents[0].2, ["trouble 401", "end"]);
    }
    #[test]
    fn when_nobody_is_there() {
        let mut n = Net::new();
        n.agent("10.0.0.1:1000", true, false, None);
        n.agent("10.0.0.2:1000", false, false, None);
        n.walls.push((a("10.0.0.1:1000"), a("10.0.0.2:1000")));
        n.run(100);
        n.meet();
        n.run(500);
        assert_eq!(n.states(), [State::Checking; 2]);
        n.run(20_000);
        assert_eq!(n.states(), [State::Failed; 2]);
        // It was there, and goes away.
        n.walls.clear();
        n.agents.clear();
        n.agent("10.0.0.1:1000", true, false, None);
        n.agent("10.0.0.2:1000", false, false, None);
        n.run(100);
        n.meet();
        n.run(2000);
        assert!(n.talk());
        n.walls.push((a("10.0.0.1:1000"), a("10.0.0.2:1000")));
        n.run(10_000);
        assert_eq!(n.states(), [State::Disconnected; 2]);
        n.walls.clear();
        n.run(3000);
        assert!(n.talk() && n.states() == [State::Completed, State::Connected], "{:?}", n.states());
        n.walls.push((a("10.0.0.1:1000"), a("10.0.0.2:1000")));
        n.run(40_000);
        assert_eq!(n.states(), [State::Failed; 2]);
        assert!(!n.agents[0].1.send(vec![200], n.now));
    }
    #[test]
    fn beginning_again() {
        let mut n = Net::new();
        n.agent("10.0.0.1:1000", true, false, None);
        n.agent("10.0.0.2:1000", false, false, None);
        n.run(100);
        n.meet();
        n.run(1000);
        for round in 0..3 {
            let now = n.now;
            for i in 0..2 {
                n.agents[i].2.clear();
                n.agents[i].1.restart(Cred { user: format!("new{round}{i}"), pass: format!("another-password-{round}-{i}") }, i == 0, false, |_, _| true, now);
                n.agents[i].1.asked_all();
            }
            // Until they have found each other again, the old way still works.
            assert!(n.talk());
            n.run(200);
            assert!(n.agents[0].2.contains(&"Host 10.0.0.1:1000".to_string()) && n.agents[0].2.contains(&"end".to_string()), "{:?}", n.agents[0].2);
            n.meet();
            n.run(1000);
            assert!(n.talk() && n.agents[0].1.before.is_none() && n.agents[1].1.before.is_none());
        }
        assert!(n.agents[0].1.pairs.len() < 12);
    }
    /// Whoever does not know the password changes nothing and hears nothing.
    #[test]
    fn strangers() {
        let mut n = Net::new();
        n.agent("10.0.0.1:1000", true, false, None);
        n.agent("10.0.0.2:1000", false, false, None);
        n.run(100);
        n.meet();
        n.run(1000);
        let (now, bad) = (n.now, a("6.6.6.6:6"));
        let g = &mut n.agents[0].1;
        let forged = Write::new(stun::BINDING, &stun::random()).put(stun::USERNAME, b"u0:u1").put(stun::PRIORITY, &[255; 4]).put(stun::USE, &[]).sign(b"guess").end();
        for d in [forged, vec![200, 1], vec![], vec![0; 20], vec![0x40, 0, 0, 9]] {
            g.hear(0, bad, &d, now);
            g.hear(5, bad, &d, now);
        }
        assert!(g.out.is_empty() && !g.fars.iter().any(|f| f.addr == bad));
        // Somebody who knows the password, but seems to be in very many places: only some of them get an answer.
        let word = g.round.own.clone();
        for i in 0..1000u32 {
            let from = SocketAddr::new(std::net::Ipv4Addr::from(0x0808_0000 + i).into(), 5000);
            let m = Write::new(stun::BINDING, &stun::random()).put(stun::USERNAME, format!("{}:u1", word.user).as_bytes()).put(stun::PRIORITY, &[1; 4]).sign(word.pass.as_bytes()).end();
            g.hear(0, from, &m, now);
        }
        assert!(g.out.iter().filter(|o| matches!(o, Out::Send { .. })).count() <= MOST && g.fars.len() <= MOST + 5 && g.pairs.len() <= 4 * MOST);
    }
    /// The page changes its mind: from now on only over relays.
    #[test]
    fn in_hiding_from_now_on() {
        let mut n = Net::new();
        n.agent("10.0.0.1:1000", true, false, None);
        n.agent("10.0.0.2:1000", false, false, None);
        n.run(100);
        n.meet();
        n.run(1000);
        assert!(n.talk());
        let now = n.now;
        for i in 0..2 {
            n.agents[i].2.clear();
            n.agents[i].1.restart(Cred { user: format!("new{i}"), pass: format!("another-password-{i}") }, i == 0, i == 0, |_, _| i == 1, now);
        }
        // The server that it had is not wanted any more; there is another one.
        n.agents[0].1.server("turn:y".into(), 0, a(SERVER), Some(("me".into(), "secret".into())), now);
        n.agents.iter_mut().for_each(|g| g.1.asked_all());
        // It goes on as before until there is something else.
        assert!(n.talk());
        assert!(n.agents[0].2.contains(&"Relay 9.9.9.9:50000".to_string()), "{:?}", n.agents[0].2);
        n.meet();
        n.run(3000);
        assert!(n.agents[0].2.contains(&"Relay to Host".to_string()), "{:?}", n.agents[0].2);
        assert!(!n.agents[0].2.iter().any(|t| t.starts_with("Host")));
        assert!(n.talk());
    }
}
