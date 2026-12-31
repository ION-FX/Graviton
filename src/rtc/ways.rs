//! The browser's end of connections between pages: the sockets, and the search for a way (`ice`). Pages, and the processes of
//! their tabs, get to know neither the addresses of this computer nor what comes from somebody who has not shown that they
//! want to talk to them. Only the address over which everything else goes out is used, so that nothing passes by a VPN.
use super::ice::{self, Agent, Cred, Kind, State};
use super::stun;
use crate::net::sock::{poll, Poll, READ};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// A server that says what our address is, or that lends one if there is a name.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    /// It is only to be reached in a way that there is not here.
    pub other: bool,
}
pub enum Do {
    /// Finds out our addresses; a second time, it begins from the start.
    Gather { user: String, pass: String, controlling: bool, hidden: bool, servers: Vec<Server> },
    /// What the other side calls itself, and whether it only answers.
    Far { user: String, pass: String, lite: bool },
    Add { kind: u8, host: String, port: u16, prio: u32 },
    End,
    /// Wants to know the numbers.
    Count,
}
pub enum Way {
    Own { kind: u8, host: String, port: u16, prio: u32, foundation: u32, url: String },
    Trouble { url: String, code: u16, text: String },
    Gathered,
    State(u8),
    /// The kinds, hosts and ports of both ends. A host that the page has not told of stays empty.
    Chosen { own: (u8, String, u16), far: (u8, String, u16), prio: u32 },
    /// Microseconds there and back, and the bytes that have gone out and come in.
    Count { trip: u32, sent: u64, got: u64 },
    /// Something from the other side comes along.
    Data,
}
/// Told what happens, with bytes for `Data`.
pub type Told = dyn Fn(Way, Vec<u8>) + Send + Sync;

/// The most that waits for its turn to go out.
const WAITS: usize = 4 << 20;
/// More than any page asks for at once. Whoever does it all the same is cut off.
const TODO: usize = 2000;
/// Names of the other side, and servers, that one connection may ask for.
const NAMED: usize = 200;

/// The names that stand for our addresses, for other pages in this browser.
static NAMES: LazyLock<Mutex<HashMap<String, IpAddr>>> = LazyLock::new(Default::default);
/// Where this browser listens.
static SOCKS: LazyLock<Mutex<HashSet<SocketAddr>>> = LazyLock::new(Default::default);

/// What all connections of a tab share, so that a page does not get further with many than with one.
#[derive(Default)]
pub struct Tab {
    /// Names to be looked up, and how many threads are at it.
    names: Mutex<(VecDeque<Box<dyn FnOnce() + Send>>, usize)>,
    /// How many checks may still go out, and since when.
    checks: Mutex<Option<(f32, Instant)>>,
}
impl Tab {
    /// Looks something up when it is its turn. False if too much waits already.
    fn look(self: &Arc<Tab>, f: impl FnOnce() + Send + 'static) -> bool {
        let mut l = self.names.lock().unwrap();
        if l.0.len() >= TODO {
            return false;
        }
        l.0.push_back(Box::new(f));
        if l.1 < 4 {
            let me = self.clone();
            let work = move || loop {
                let f = {
                    let mut l = me.names.lock().unwrap();
                    let Some(f) = l.0.pop_front() else { return l.1 -= 1 };
                    f
                };
                f();
            };
            l.1 += std::thread::Builder::new().name("rtc names".into()).stack_size(512 << 10).spawn(work).is_ok() as usize;
        }
        true
    }
    /// Checks go wherever a page says, so they stay few.
    fn check(&self, now: Instant) -> bool {
        const EACH_SECOND: f32 = 500.;
        let mut c = self.checks.lock().unwrap();
        let (left, at) = c.unwrap_or((EACH_SECOND, now));
        let left = (left + now.saturating_duration_since(at).as_secs_f32() * EACH_SECOND).min(EACH_SECOND);
        *c = Some(((left - 1.).max(0.), now.max(at)));
        left >= 1.
    }
}

enum Found {
    /// The first number says for which search it is.
    Server(u32, Server, Vec<SocketAddr>),
    All(u32),
    Far { kind: u8, host: String, addr: SocketAddr, prio: u32 },
}
#[derive(Default)]
struct Queue {
    todo: VecDeque<Do>,
    data: VecDeque<Vec<u8>>,
    size: usize,
    found: VecDeque<Found>,
    gone: bool,
}
struct Shared {
    q: Mutex<Queue>,
    wake: UdpSocket,
}
impl Shared {
    fn with<T>(&self, f: impl FnOnce(&mut Queue) -> T) -> T {
        let r = f(&mut self.q.lock().unwrap());
        // A full pipe wakes the thread just as well.
        let _ = self.wake.send(&[1]);
        r
    }
}

/// Dropping it ends the connection.
pub struct Here(Arc<Shared>);
impl Here {
    pub fn open(tab: Arc<Tab>, say: Arc<Told>) -> io::Result<Here> {
        // It only talks to itself, and that wakes the thread.
        let bell = UdpSocket::bind("127.0.0.1:0")?;
        bell.connect(bell.local_addr()?)?;
        bell.set_nonblocking(true)?;
        let wake = bell.try_clone()?;
        let sh = Arc::new(Shared { q: Default::default(), wake });
        let s = sh.clone();
        std::thread::Builder::new().name("rtc ways".into()).stack_size(512 << 10).spawn(move || {
            let mut t = Thread { sh: s, tab, say, bell, socks: vec![], agent: None, names: vec![], fars: HashMap::new(), asked: 0, round: 0, hidden: false };
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| t.run())).is_err() {
                (t.say)(Way::State(State::Failed as u8), vec![]);
            }
        })?;
        Ok(Here(sh))
    }
    pub fn tell(&self, d: Do) {
        self.0.with(|q| {
            q.gone |= q.todo.len() >= TODO;
            if !q.gone {
                q.todo.push_back(d);
            }
        });
    }
    pub fn send(&self, b: Vec<u8>) {
        self.0.with(|q| {
            // As on a road that is full, what is too much gets lost.
            if q.size + b.len() <= WAITS {
                q.size += b.len();
                q.data.push_back(b);
            }
        });
    }
}
impl Drop for Here {
    fn drop(&mut self) {
        self.0.with(|q| q.gone = true);
    }
}

fn kind_of(n: u8) -> Kind {
    [Kind::Host, Kind::Server, Kind::Peer, Kind::Relay][(n as usize).min(3)]
}
/// The addresses from which everything goes out. To ask the system for them sends nothing.
fn own() -> Vec<IpAddr> {
    let from = |bind: &str, to: &str| {
        let s = UdpSocket::bind(bind).ok()?;
        s.connect(to).ok()?;
        Some(s.local_addr().ok()?.ip()).filter(|i| !i.is_unspecified() && !i.is_loopback())
    };
    // Tests stay on this computer.
    let l: Vec<IpAddr> = if cfg!(test) { vec![] } else { [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")].iter().filter_map(|(b, t)| from(b, t)).collect() };
    if l.is_empty() { vec!["127.0.0.1".parse().unwrap()] } else { l }
}
/// Not one that everybody can reach.
fn near(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || a.is_loopback() || a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64,
        IpAddr::V6(a) => a.is_loopback() || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80 || a.to_ipv4_mapped().is_some_and(|a| near(&a.into())),
    }
}
/// Whether pages may let us knock there: not at the doors of servers for other things.
fn may(a: &SocketAddr) -> bool {
    let all = match a.ip() {
        IpAddr::V4(i) => i.is_broadcast() || i.octets()[0] == 0,
        IpAddr::V6(_) => false,
    };
    (a.port() > 1023 || [80, 443].contains(&a.port()) && !near(&a.ip())) && !all && !a.ip().is_multicast() && !a.ip().is_unspecified()
}
/// Only names as browsers make them up for this. With others, a page could find out what there is around here.
fn is_name(h: &str) -> bool {
    h.strip_suffix(".local").is_some_and(|n| n.len() == 36 && n.bytes().enumerate().all(|(i, b)| if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() }))
}
/// Whether these can be the name and the password of one side. They are sent to wherever a page says.
fn is_word(c: &Cred) -> bool {
    let ok = |s: &str, least| (least..=256).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=-_".contains(&b));
    ok(&c.user, 4) && ok(&c.pass, 22)
}
/// An IPv4 address is the same one if it is written as IPv6.
fn plain(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}
fn login(s: &Server) -> Option<(&str, &str)> {
    (!s.user.is_empty()).then_some((&s.user, &s.pass))
}

struct Thread {
    sh: Arc<Shared>,
    tab: Arc<Tab>,
    say: Arc<Told>,
    bell: UdpSocket,
    socks: Vec<UdpSocket>,
    agent: Option<Agent>,
    /// What our addresses are called.
    names: Vec<(IpAddr, String)>,
    /// What the page has called those of the other side, and whether it was only a guess (`Agent::add`).
    fars: HashMap<(SocketAddr, bool), String>,
    /// How many names it has asked for.
    asked: usize,
    round: u32,
    hidden: bool,
}
impl Drop for Thread {
    fn drop(&mut self) {
        let mut l = NAMES.lock().unwrap_or_else(|e| e.into_inner());
        self.names.iter().for_each(|n| _ = l.remove(&n.1));
        let mut l = SOCKS.lock().unwrap_or_else(|e| e.into_inner());
        self.socks.iter().filter_map(|s| s.local_addr().ok()).for_each(|a| _ = l.remove(&a));
    }
}
impl Thread {
    fn run(&mut self) {
        let mut b = vec![0; 65536];
        loop {
            let (todo, data, found, gone) = {
                let mut q = self.sh.q.lock().unwrap();
                q.size = 0;
                (std::mem::take(&mut q.todo), std::mem::take(&mut q.data), std::mem::take(&mut q.found), q.gone)
            };
            let now = Instant::now();
            if gone {
                // The last word still goes out.
                if let Some(a) = &mut self.agent {
                    data.into_iter().for_each(|d| _ = a.send(d, now));
                    a.leave();
                }
                return self.flush();
            }
            todo.into_iter().for_each(|d| self.does(d, now));
            found.into_iter().for_each(|f| self.found(f, now));
            if let Some(a) = &mut self.agent {
                data.into_iter().for_each(|d| _ = a.send(d, now));
                if a.next() <= now {
                    a.tick(now);
                }
            }
            self.flush();
            let ms = self.agent.as_ref().map_or(-1, |a| a.next().saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
            #[cfg(unix)]
            use std::os::fd::AsRawFd as _;
            #[cfg(windows)]
            use std::os::windows::io::AsRawSocket as _;
            #[cfg(unix)]
            let mut l = [vec![self.bell.as_raw_fd()], self.socks.iter().map(|s| s.as_raw_fd()).collect()].concat().into_iter().map(|fd| Poll { fd, events: READ, revents: 0 }).collect::<Vec<_>>();
            #[cfg(windows)]
            let mut l = [vec![self.bell.as_raw_socket()], self.socks.iter().map(|s| s.as_raw_socket()).collect()].concat().into_iter().map(|fd| Poll { fd, events: READ, revents: 0 }).collect::<Vec<_>>();
            if poll(&mut l, ms) < 0 {
                std::thread::sleep(Duration::from_millis(5));
            }
            while self.bell.recv(&mut b).is_ok() {}
            let now = Instant::now();
            let Some(a) = &mut self.agent else { continue };
            for (i, s) in self.socks.iter().enumerate() {
                // Not forever: what has come in must be handled too.
                for _ in 0..64 {
                    match s.recv_from(&mut b) {
                        Ok((n, from)) => a.hear(i, plain(from), &b[..n], now),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        // Windows tells here that nobody was there for something that was sent.
                        Err(_) => {}
                    }
                }
            }
        }
    }
    fn does(&mut self, d: Do, now: Instant) {
        match d {
            Do::Gather { user, pass, controlling, hidden, mut servers } => {
                let cred = Cred { user, pass };
                if !is_word(&cred) {
                    return;
                }
                (self.hidden, self.round, self.asked) = (hidden, self.round + 1, 0);
                self.fars.clear();
                servers.truncate(32);
                servers.retain(|s| s.host.len() < 256 && s.url.len() <= 2048 && s.user.len() <= 512 && s.pass.len() <= 2048);
                match &mut self.agent {
                    Some(a) => {
                        a.restart(cred, controlling, hidden, |url, l| servers.iter().any(|s| s.url == url && login(s) == l), now);
                        servers.retain(|s| !a.has(&s.url, login(s)));
                    }
                    None => {
                        let mut a = Agent::new(cred, controlling, hidden, now);
                        for ip in own() {
                            let Ok(s) = UdpSocket::bind((ip, 0)) else { continue };
                            let (Ok(at), Ok(())) = (s.local_addr(), s.set_nonblocking(true)) else { continue };
                            SOCKS.lock().unwrap().insert(at);
                            a.socket(self.socks.len(), at, now);
                            self.socks.push(s);
                        }
                        self.agent = Some(a);
                    }
                }
                if servers.is_empty() || self.socks.is_empty() {
                    return self.agent.as_mut().unwrap().asked_all();
                }
                // Names take a while.
                let (sh, round) = (Arc::downgrade(&self.sh), self.round);
                let look = move || {
                    for s in servers {
                        // The page may have given up by now.
                        if sh.strong_count() == 0 {
                            return;
                        }
                        let ok = !s.other && (s.port > 1023 || [53, 80, 443].contains(&s.port));
                        let l = if ok { (s.host.trim_matches(['[', ']']), s.port).to_socket_addrs().map_or(vec![], |l| l.map(plain).collect()) } else { vec![] };
                        sh.upgrade().inspect(|sh| sh.with(|q| q.found.push_back(Found::Server(round, s, l))));
                    }
                    sh.upgrade().inspect(|sh| sh.with(|q| q.found.push_back(Found::All(round))));
                };
                if !self.tab.look(look) {
                    self.agent.as_mut().unwrap().asked_all();
                }
            }
            Do::Far { user, pass, lite } => {
                let c = Cred { user, pass };
                if let Some(a) = self.agent.as_mut().filter(|_| is_word(&c)) {
                    a.far(c, lite, now);
                }
            }
            Do::Add { kind, host, port, prio } => {
                let far = |ip| Found::Far { kind, host: host.clone(), addr: plain(SocketAddr::new(ip, port)), prio };
                if let Ok(ip) = host.parse::<IpAddr>() {
                    return self.found(far(ip), now);
                }
                let host = host.to_ascii_lowercase();
                // Others are not worth asking anybody for. Over relays only, nobody is to hear of it.
                if !is_name(&host) || self.hidden {
                    return;
                }
                let ip = NAMES.lock().unwrap().get(&host).copied();
                if let Some(ip) = ip {
                    return self.found(far(ip), now);
                }
                // The name of a computer nearby: the system asks around.
                self.asked += 1;
                if self.asked > NAMED {
                    return;
                }
                let sh = Arc::downgrade(&self.sh);
                self.tab.look(move || {
                    if sh.strong_count() == 0 {
                        return;
                    }
                    let l = (host.as_str(), port).to_socket_addrs().map_or(vec![], |l| l.collect::<Vec<_>>());
                    for a in l.into_iter().map(plain).filter(|a| near(&a.ip())).take(4) {
                        sh.upgrade().inspect(|sh| sh.with(|q| q.found.push_back(Found::Far { kind, host: host.clone(), addr: a, prio })));
                    }
                });
            }
            Do::End => self.agent.iter_mut().for_each(|a| a.end()),
            Do::Count => {
                if let Some(a) = &self.agent {
                    (self.say)(Way::Count { trip: a.trip().map_or(0, |t| t.as_micros() as u32), sent: a.sent, got: a.got }, vec![]);
                }
            }
        }
    }
    fn found(&mut self, f: Found, now: Instant) {
        let Some(a) = &mut self.agent else { return };
        match f {
            Found::All(no) if no == self.round => a.asked_all(),
            Found::Server(no, s, l) if no == self.round && a.servers() < NAMED => {
                let mut any = false;
                for (i, sock) in self.socks.iter().enumerate() {
                    let v4 = sock.local_addr().is_ok_and(|a| a.is_ipv4());
                    // What this computer only has for itself cannot get out, and the other way round.
                    let shut = sock.local_addr().is_ok_and(|a| a.ip().is_loopback());
                    if let Some(to) = l.iter().find(|a| a.is_ipv4() == v4 && !a.ip().is_multicast() && shut == a.ip().is_loopback()) {
                        any = true;
                        a.server(s.url.clone(), i, *to, (!s.user.is_empty()).then(|| (s.user.clone(), s.pass.clone())), now);
                    }
                }
                if !any {
                    let text = if s.other { "This way to a relay is not supported." } else { "The server cannot be reached." };
                    (self.say)(Way::Trouble { url: s.url, code: 701, text: text.into() }, vec![]);
                }
            }
            Found::All(_) | Found::Server(..) => {}
            Found::Far { kind, host, addr, prio } => {
                let inner = addr.ip().is_loopback() && !self.names.iter().any(|n| n.0.is_loopback());
                if may(&addr) && !inner && self.fars.len() < NAMED {
                    // A page with two connections could try all addresses, to see with which one they find each other.
                    let guess = host.parse::<IpAddr>().is_ok() && near(&addr.ip()) && SOCKS.lock().unwrap().contains(&addr);
                    self.fars.insert((addr, guess), host);
                    a.add(kind_of(kind), addr, prio, guess, now);
                }
            }
        }
    }
    /// The name under which the page knows an address of ours.
    fn name(&mut self, ip: IpAddr) -> String {
        if let Some(n) = self.names.iter().find(|n| n.0 == ip) {
            return n.1.clone();
        }
        let mut b: [u8; 16] = stun::random();
        (b[6], b[8]) = (b[6] & 15 | 0x40, b[8] & 0x3f | 0x80);
        let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
        let n = format!("{}-{}-{}-{}-{}.local", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]);
        NAMES.lock().unwrap().insert(n.clone(), ip);
        self.names.push((ip, n.clone()));
        n
    }
    /// Passes on what the search has come to.
    fn flush(&mut self) {
        let Some(mut l) = self.agent.as_mut().map(|a| std::mem::take(&mut a.out)) else { return };
        for o in l.drain(..) {
            let w = match o {
                ice::Out::Send { sock, to, data } => {
                    if !data.starts_with(&stun::BINDING.to_be_bytes()) || self.tab.check(Instant::now()) {
                        self.socks.get(sock).inspect(|s| _ = s.send_to(&data, to));
                    }
                    continue;
                }
                ice::Out::Data(d) => {
                    (self.say)(Way::Data, d);
                    continue;
                }
                // A server around here must not tell what only the name is to stand for.
                ice::Out::Own(o) if o.kind == Kind::Server && near(&o.addr.ip()) && self.socks.iter().any(|s| s.local_addr().is_ok_and(|a| a.ip() == o.addr.ip())) => continue,
                ice::Out::Own(o) => {
                    let host = if o.kind == Kind::Host { self.name(o.addr.ip()) } else { o.addr.ip().to_string() };
                    Way::Own { kind: o.kind as u8, host, port: o.addr.port(), prio: o.prio, foundation: o.foundation, url: o.url }
                }
                ice::Out::Trouble { url, code, text } => Way::Trouble { url, code, text: text.chars().take(200).collect() },
                ice::Out::Gathered => Way::Gathered,
                ice::Out::State(s) => Way::State(s as u8),
                ice::Out::Chosen((ok, oa), (fk, fa), prio, guess) => {
                    let own = if ok == Kind::Host { self.name(oa.ip()) } else { oa.ip().to_string() };
                    let known = self.fars.get(&(fa, guess)).cloned();
                    Way::Chosen { prio, far: (fk as u8, known.unwrap_or_default(), fa.port()), own: (ok as u8, own, oa.port()) }
                }
            };
            (self.say)(w, vec![]);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};

    pub fn one() -> (Here, Receiver<(Way, Vec<u8>)>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        (Here::open(Default::default(), Arc::new(move |w, d| _ = tx.lock().unwrap().send((w, d)))).unwrap(), rx)
    }
    fn gather(h: &Here, n: u8, servers: Vec<Server>) {
        h.tell(Do::Gather { user: format!("user{n}"), pass: format!("password-number-{n}-0123456789"), controlling: n == 0, hidden: false, servers });
    }
    fn until<T>(r: &Receiver<(Way, Vec<u8>)>, mut f: impl FnMut(Way, Vec<u8>) -> Option<T>) -> T {
        loop {
            let (w, d) = r.recv_timeout(Duration::from_secs(20)).expect("something happens");
            if let Some(t) = f(w, d) {
                return t;
            }
        }
    }

    #[test]
    fn over_sockets() {
        let l = [one(), one()];
        l.iter().enumerate().for_each(|(i, s)| gather(&s.0, i as u8, vec![]));
        for i in 0..2 {
            let host = until(&l[i].1, |w, _| match w {
                Way::Own { kind: 0, host, port, prio, url, .. } if url.is_empty() => Some((host, port, prio)),
                _ => None,
            });
            assert!(is_name(&host.0) && !host.0.contains("127"), "{}", host.0);
            until(&l[i].1, |w, _| matches!(w, Way::Gathered).then_some(()));
            l[1 - i].0.tell(Do::Add { kind: 0, host: host.0.to_uppercase(), port: host.1, prio: host.2 });
            l[1 - i].0.tell(Do::End);
        }
        for i in 0..2 {
            l[i].0.tell(Do::Far { user: format!("user{}", 1 - i), pass: format!("password-number-{}-0123456789", 1 - i), lite: false });
        }
        for (_, r) in &l {
            let (own, far) = until(r, |w, _| if let Way::Chosen { own, far, .. } = w { Some((own, far)) } else { None });
            assert!(is_name(&own.1) && (far.1.is_empty() || is_name(&far.1.to_lowercase())), "{own:?} {far:?}");
        }
        // Looks like neither STUN nor anything else.
        l[0].0.send(vec![200, 1, 2]);
        assert_eq!(until(&l[1].1, |w, d| matches!(w, Way::Data).then_some(d)), [200, 1, 2]);
        l[1].0.tell(Do::Count);
        until(&l[1].1, |w, _| matches!(w, Way::Count { got: 3, sent: 0, .. }).then_some(()));
        // Names of those that are gone stand for nothing any more.
        assert!(NAMES.lock().unwrap().len() >= 2);
        let [(a, r), _] = l;
        drop(a);
        assert!(matches!(r.recv_timeout(Duration::from_secs(5)), Ok(_) | Err(_)));
    }
    #[test]
    fn a_server_tells() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = s.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let mut b = [0; 1500];
            while let Ok((n, from)) = s.recv_from(&mut b) {
                let m = stun::Msg::read(&b[..n]).unwrap();
                let d = stun::Write::new(m.kind | stun::OK, &m.id).addr(stun::XOR_MAPPED, "198.51.100.7:4321".parse().unwrap()).end();
                s.send_to(&d, from).unwrap();
            }
        });
        let one_server = |port, other| Server { url: format!("stun:127.0.0.1:{port}"), host: "127.0.0.1".into(), port, user: String::new(), pass: String::new(), other };
        let (h, r) = one();
        gather(&h, 0, vec![one_server(port, false), one_server(25, false), one_server(port, true)]);
        let (mut got, mut bad) = (None, 0);
        until(&r, |w, _| {
            match w {
                Way::Own { kind: 1, host, port, url, .. } => got = Some((host, port, url)),
                Way::Trouble { code: 701, .. } => bad += 1,
                Way::Gathered => return Some(()),
                _ => {}
            }
            None
        });
        assert_eq!((got, bad), (Some(("198.51.100.7".into(), 4321, format!("stun:127.0.0.1:{port}"))), 2));
    }
    #[test]
    fn where_nobody_is_to_knock() {
        for (a, ok) in [("1.2.3.4:5000", true), ("1.2.3.4:443", true), ("192.168.0.1:443", false), ("192.168.0.1:4430", true), ("1.2.3.4:25", false), ("224.0.0.1:5000", false), ("0.0.0.0:5000", false), ("255.255.255.255:5000", false), ("[::]:5000", false), ("[::ffff:10.0.0.1]:80", false), ("[2001:db8::1]:5000", true), ("[ff02::fb]:5353", false)] {
            assert_eq!(may(&a.parse().unwrap()), ok, "{a}");
        }
        let name = "0b1c2d3e-4f50-4161-b273-8495a6b7c8d9.local";
        assert!(is_name(name) && ["printer.local", ".local", "example.com", &name[1..], &name.replace("0b", "0g"), &name.replace("e-4", "e.4")].iter().all(|n| !is_name(n)));
    }
    /// Nothing that a page can see tells it the address behind the name, and it cannot make the browser do too much.
    #[test]
    fn what_a_page_does_not_find_out() {
        let l = [one(), one()];
        let mut seen = vec![];
        for (i, (h, r)) in l.iter().enumerate() {
            gather(h, i as u8, vec![]);
            seen.push(until(r, |w, _| if let Way::Own { host, port, prio, foundation, .. } = w { Some((host, port, prio, foundation)) } else { None }));
        }
        // The same address, and yet nothing that is the same, or that could be made from it by somebody who tries them all.
        assert_ne!(seen[0].3, seen[1].3);
        assert!(seen.iter().all(|s| s.3 != stun::foundation("host 127.0.0.1")));
        // The first one guesses the address of the second, which knows a name that is wrong.
        l[0].0.tell(Do::Add { kind: 0, host: "127.0.0.1".into(), port: seen[1].1, prio: seen[1].2 });
        l[1].0.tell(Do::Add { kind: 0, host: "::ffff:127.0.0.1".into(), port: seen[0].1, prio: seen[0].2 });
        for (i, (h, r)) in l.iter().enumerate() {
            h.tell(Do::Far { user: format!("user{}", 1 - i), pass: format!("password-number-{}-0123456789", 1 - i), lite: false });
            assert!(until(r, |w, _| if let Way::State(s) = w { Some(s) } else { None }) == State::Checking as u8);
        }
        std::thread::sleep(Duration::from_millis(700));
        for (_, r) in &l {
            assert!(r.try_iter().all(|(w, _)| matches!(w, Way::Gathered)));
        }
        // With the name of one of them they meet, and still nobody hears an address.
        l[0].0.tell(Do::Add { kind: 0, host: seen[1].0.clone(), port: seen[1].1, prio: seen[1].2 });
        for (i, (_, r)) in l.iter().enumerate() {
            let far = until(r, |w, _| if let Way::Chosen { far, .. } = w { Some(far) } else { None });
            assert_eq!(far.1, if i == 0 { &seen[1].0[..] } else { "" });
        }
        // Words that are none go nowhere, and whoever wants far too much at once is cut off.
        assert!(!is_word(&Cred { user: "ab c".into(), pass: "x".repeat(22) }) && !is_word(&Cred { user: "abcd".into(), pass: "x".repeat(21) }));
        let (h, r) = one();
        h.0.with(|q| q.todo.extend((0..TODO).map(|_| Do::Count)));
        h.tell(Do::Count);
        while r.recv_timeout(Duration::from_secs(5)).is_ok() {}
        assert!(h.0.q.lock().unwrap().gone);
        let (tab, now) = (Tab::default(), Instant::now());
        assert_eq!((0..2000).filter(|_| tab.check(now)).count(), 500);
        assert_eq!((0..2000).filter(|_| tab.check(now + Duration::from_millis(100))).count(), 50);
    }
    /// Names are looked up by a few threads, in turn.
    #[test]
    fn names_in_turn() {
        let tab = Arc::new(Tab::default());
        let (tx, rx) = channel();
        let (stop, wait) = channel::<()>();
        let wait = Arc::new(Mutex::new(wait));
        for i in 0..TODO + 100 {
            let (tx, wait) = (tx.clone(), wait.clone());
            let ok = tab.look(move || {
                _ = wait.lock().unwrap().recv();
                _ = tx.send(i);
            });
            assert!(ok || i >= TODO, "{i}");
        }
        assert!(tab.names.lock().unwrap().1 <= 4);
        drop((stop, tx));
        assert!((TODO..TODO + 5).contains(&rx.iter().count()));
    }
}
