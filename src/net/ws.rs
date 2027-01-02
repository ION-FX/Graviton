//! WebSocket (RFC 6455). Each connection has a thread that reads and writes in turns; the page
//! queues what it has to say and is told what happens through a callback.
use super::cookies::Reach;
use super::sock::{poll, Poll, Sock, READ, WRITE};
use super::{log_enabled, url::Url, Fate, Kind, Net, Request, Track, MAX_BODY, USER_AGENT};
use std::io::{self, Read, Write};
#[cfg(windows)]
use std::net::TcpStream;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(windows)]
use std::os::windows::io::AsRawSocket;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// How much the page may have waiting before the server has to wait as well.
const AHEAD: usize = 8 << 20;
/// How long the other side may take to say goodbye.
const FAREWELL: Duration = Duration::from_secs(3);
/// How many answers to its pings a server may leave lying before it is asked to take them first.
const OWED: usize = 1 << 20;
/// How much all pages together may have said that the network has not taken yet. Past that, a connection
/// with more than a little of it is at its end, as the standard has it for when no more can be kept.
const KEEP: usize = 4 * MAX_BODY;
static KEPT: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, PartialEq)]
pub enum Ev {
    /// Connected, with the protocol that the server chose.
    Open(String),
    Text(String),
    Binary(Vec<u8>),
    /// The last event.
    Closed { code: u16, reason: String, clean: bool },
}

#[derive(Default)]
struct Queue {
    out: Vec<(u8, Vec<u8>)>,
    close: Option<(Option<u16>, String)>,
    /// The page is no longer there.
    gone: bool,
    /// The page has said more than is kept for it.
    full: bool,
}

#[derive(Default)]
struct Shared {
    q: Mutex<Queue>,
    /// Bytes that the page has sent and the network has not taken yet.
    unsent: AtomicUsize,
    /// Bytes that have come in and the page has not seen yet.
    unseen: AtomicUsize,
    /// Bytes that the page has sent and that are still here, waiting or on their way out.
    kept: AtomicUsize,
}
impl Drop for Shared {
    fn drop(&mut self) {
        KEPT.fetch_sub(*self.kept.get_mut(), Ordering::Relaxed);
    }
}

/// The page's end of a connection. Dropping it closes the connection.
pub enum Ws {
    Here(Here),
    /// Another process has it.
    There(crate::apart::inside::Socket),
}
pub struct Here {
    sh: Arc<Shared>,
    wake: Wake,
}

#[cfg(unix)]
type Wake = UnixStream;
#[cfg(windows)]
type Wake = TcpStream;

/// A local pair that wakes the socket's thread from another thread. Windows can only wait for real sockets
/// together with others.
#[cfg(unix)]
fn bell_pair() -> io::Result<(Wake, Wake)> {
    UnixStream::pair()
}
#[cfg(windows)]
fn bell_pair() -> io::Result<(Wake, Wake)> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    let a = TcpStream::connect(l.local_addr()?)?;
    let me = a.local_addr()?;
    // Another program could be faster.
    let b = loop {
        let (b, from) = l.accept()?;
        if from == me {
            break b;
        }
    };
    a.set_nodelay(true)?;
    b.set_nodelay(true)?;
    Ok((a, b))
}

impl Ws {
    /// `bound` is the site of the process that asks, and `who` its instance, as in a `Request`.
    pub fn open(net: &'static Net, url: Url, page: Option<Url>, protocols: Vec<String>, (bound, who): (Option<Arc<str>>, u32), out: impl Fn(Ev) + Send + 'static) -> io::Result<Ws> {
        if let Some(t) = crate::apart::inside::me() {
            return Ok(Ws::There(t.socket(url, page, protocols, out)));
        }
        let (wake, bell) = bell_pair()?;
        wake.set_nonblocking(true)?;
        bell.set_nonblocking(true)?;
        let sh = Arc::new(Shared::default());
        let s = sh.clone();
        std::thread::Builder::new().name("ws".into()).stack_size(512 << 10).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (link, proto, rest) = link(net, &url, page.as_ref(), &protocols, bound.as_deref(), who)?;
                if log_enabled() {
                    eprintln!("net websocket open  {:.110}", url.to_string());
                }
                if s.q.lock().unwrap().close.is_some() {
                    return Err("closed before it was open".into());
                }
                out(Ev::Open(proto));
                Talk { link, sh: &s, bell: &bell, out: &out, inp: rest, part: None, left: None, told: None, owed: 0, handed: 0 }.run()
            }));
            let end = r.unwrap_or_else(|_| Err("internal network error".into()));
            if log_enabled() {
                eprintln!("net websocket closed {end:?}  {:.110}", url.to_string());
            }
            let (code, reason, clean) = match end {
                Ok((code, reason)) => (code, reason, true),
                Err(_) => (1006, String::new(), false),
            };
            out(Ev::Closed { code, reason, clean });
        })?;
        Ok(Ws::Here(Here { sh, wake }))
    }
    pub fn send(&self, text: bool, data: Vec<u8>) {
        match self {
            Ws::Here(w) => w.send(text, data),
            Ws::There(w) => w.send(text, data),
        }
    }
    pub fn close(&self, code: Option<u16>, reason: String) {
        match self {
            Ws::Here(w) => w.close(code, reason),
            Ws::There(w) => w.close(code, reason),
        }
    }
    pub fn unsent(&self) -> usize {
        match self {
            Ws::Here(w) => w.sh.unsent.load(Ordering::Relaxed),
            Ws::There(w) => w.unsent(),
        }
    }
    /// The page has got a message of `n` bytes.
    pub fn seen(&self, n: usize) {
        match self {
            Ws::Here(w) => w.seen(n),
            Ws::There(w) => w.seen(n),
        }
    }
}

impl Here {

    fn ring(&self) {
        // A full pipe wakes the thread just as well.
        let _ = (&self.wake).write(&[1]);
    }
    fn send(&self, text: bool, data: Vec<u8>) {
        let n = data.len();
        let mut q = self.sh.q.lock().unwrap();
        // A server that does not listen must not make pages fill this process instead of their own. Who has
        // little waiting does not pay for the others.
        if q.full || KEPT.load(Ordering::Relaxed) + n > KEEP && self.sh.kept.load(Ordering::Relaxed) + n > 1 << 20 {
            q.full = true;
        } else {
            self.sh.unsent.fetch_add(n, Ordering::Relaxed);
            self.sh.kept.fetch_add(n, Ordering::Relaxed);
            KEPT.fetch_add(n, Ordering::Relaxed);
            q.out.push((if text { TEXT } else { BINARY }, data));
        }
        drop(q);
        self.ring();
    }
    fn close(&self, code: Option<u16>, reason: String) {
        self.sh.q.lock().unwrap().close.get_or_insert((code, reason));
        self.ring();
    }
    fn seen(&self, n: usize) {
        if self.sh.unseen.fetch_sub(n, Ordering::Relaxed) > AHEAD {
            self.ring();
        }
    }
}
impl Drop for Here {
    fn drop(&mut self) {
        let mut q = self.sh.q.lock().unwrap();
        q.gone = true;
        q.close.get_or_insert((Some(1001), String::new()));
        drop(q);
        self.ring();
    }
}

struct Link {
    s: Sock,
    tls: Option<Box<rustls::ClientConnection>>,
    /// Bytes for a connection without TLS.
    out: Vec<u8>,
}
impl Link {
    fn waits(&self) -> bool {
        !self.out.is_empty() || self.tls.as_ref().is_some_and(|t| t.wants_write())
    }
    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        match &mut self.tls {
            Some(t) => t.writer().write_all(b),
            None => {
                self.out.extend_from_slice(b);
                Ok(())
            }
        }
    }
    /// Writes as much as the network takes.
    fn flush(&mut self) -> io::Result<()> {
        while self.waits() {
            let r = match &mut self.tls {
                Some(t) => t.write_tls(&mut self.s),
                None => self.s.write(&self.out).inspect(|&n| {
                    self.out.drain(..n);
                }),
            };
            match r {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    /// Reads what is there. Returns false once the server has hung up.
    fn read(&mut self, to: &mut Vec<u8>) -> io::Result<bool> {
        let mut b = [0; 16 << 10];
        // Not forever: what has come in must be handled too.
        for _ in 0..16 {
            let r = match &mut self.tls {
                Some(t) => {
                    // The handshake may have brought some along.
                    let r = t.read_tls(&mut self.s);
                    let n = t.process_new_packets().map_err(io::Error::other)?.plaintext_bytes_to_read();
                    let at = to.len();
                    to.resize(at + n, 0);
                    t.reader().read_exact(&mut to[at..])?;
                    r
                }
                None => self.s.read(&mut b).inspect(|&n| to.extend_from_slice(&b[..n])),
            };
            match r {
                Ok(0) => return Ok(false),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }
}

fn accept_key(key: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    crate::page::js::base64(d.as_ref())
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b);
    b
}

/// Connects and shakes hands. Returns the chosen protocol and what the server has said since.
fn link(net: &'static Net, url: &Url, page: Option<&Url>, protocols: &[String], bound: Option<&str>, who: u32) -> Result<(Link, String, Vec<u8>), String> {
    // To a server that wants safe connections only, this is one as well.
    let safe = net.safely(url);
    let url = safe.as_ref().unwrap_or(url);
    let req = Request { who, ..Request::get(url.clone(), Kind::Fetch, page.cloned()) };
    let track = Track::new(&req);
    // Sockets cannot be led elsewhere.
    if track.as_ref().is_some_and(|t| t.begin(&req, 0) != Fate::Pass) {
        track.into_iter().for_each(|t| _ = t.end(Err(super::BLOCKED.into())));
        return Err("blocked".into());
    }
    if !matches!(net.verdict(url, Kind::Fetch, page), super::Verdict::Pass) {
        return Err("blocked".into());
    }
    // No page of a tab: nobody could be asked about a wrong certificate.
    let (s, tls, _) = net.connect(url, true, false)?;
    let mut l = Link { s, tls: tls.map(Box::new), out: vec![] };
    let key = crate::page::js::base64(&random::<16>());
    // As for a request: a page that came without `https` is a stranger to what its own site has with it.
    let third = page.is_some_and(|p| p.site() != url.site() || (p.scheme == "http" && matches!(url.scheme.as_str(), "wss" | "https")));
    // A page that is locked away from its origin is a stranger everywhere, as it is for a request.
    let shut = page.is_some_and(|p| p.around.origin.is_some());
    let part = page.and_then(|p| p.around.top.as_deref()).filter(|t| *t != url.site()).unwrap_or_default();
    let part = &super::kept_apart(part.into(), &url.site(), bound, page.map(|p| p.site()).as_deref());
    let reach = if third || shut || !part.is_empty() { Reach::Any } else { Reach::Same };
    let port = url.port.map_or(String::new(), |p| format!(":{p}"));
    let q = url.query.as_ref().map_or(String::new(), |q| format!("?{q}"));
    let mut head = format!("GET {}{q} HTTP/1.1\r\nHost: {}{port}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {key}\r\nUser-Agent: {USER_AGENT}\r\nAccept-Language: {}\r\nPragma: no-cache\r\nCache-Control: no-cache\r\nSec-Fetch-Dest: websocket\r\nSec-Fetch-Mode: websocket\r\n", url.path, url.host, crate::system::accepted());
    if let Some(p) = page {
        // A socket has the same origin as the page at the same host.
        let own = !shut && (&p.host, p.port) == (&url.host, url.port) && (p.scheme == "https") == (url.scheme == "wss");
        head += &format!("Origin: {}\r\nSec-Fetch-Site: {}\r\n", if p.is_http() { p.origin() } else { "null".into() }, if own { "same-origin" } else if !third && !shut { "same-site" } else { "cross-site" });
        if let Some(a) = net.logins.at(&p.server()).filter(|_| own && p.around.origin.is_none() && bound.is_none_or(|b| b == url.site())) {
            head += &format!("Authorization: {a}\r\n");
        }
    }
    if !protocols.is_empty() {
        head += &format!("Sec-WebSocket-Protocol: {}\r\n", protocols.join(", "));
    }
    if !(third && net.strict_third_party.load(Ordering::Relaxed)) {
        let c = net.jar.lock().unwrap().get(url, false, reach, part);
        if !c.is_empty() {
            head += &format!("Cookie: {c}\r\n");
        }
    }
    let e = |e: io::Error| e.to_string();
    // The connection still waits for each answer here, for at most half a minute.
    l.put((head + "\r\n").as_bytes()).and_then(|_| l.flush()).map_err(e)?;
    let mut inp = vec![];
    let end = loop {
        if let Some(i) = inp.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        let mut b = [0; 4096];
        let n = match &mut l.tls {
            Some(t) => rustls::Stream::new(&mut **t, &mut l.s).read(&mut b),
            None => l.s.read(&mut b),
        };
        match n.map_err(e)? {
            _ if inp.len() > 64 << 10 => return Err("too many headers".into()),
            0 => return Err("closed by server".into()),
            n => inp.extend_from_slice(&b[..n]),
        }
    };
    let rest = inp.split_off(end + 4);
    let head = String::from_utf8_lossy(&inp).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or("").to_string();
    let heads: Vec<(String, &str)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim())).collect();
    let get = |n: &str| heads.iter().find(|h| h.0 == n).map_or("", |h| h.1);
    if !third || !net.strict_third_party.load(Ordering::Relaxed) {
        let mut jar = net.jar.lock().unwrap();
        heads.iter().filter(|h| h.0 == "set-cookie").for_each(|h| jar.set(url, h.1, false, reach, part));
    }
    if status.split(' ').nth(1) != Some("101") {
        return Err(format!("refused: {status}"));
    }
    let proto = get("sec-websocket-protocol").to_string();
    let upgrade = get("connection").split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade"));
    if !get("upgrade").eq_ignore_ascii_case("websocket") || !upgrade || get("sec-websocket-accept") != accept_key(&key) {
        return Err("not a WebSocket server".into());
    }
    // Extensions were not offered; protocols only if the page did.
    if !get("sec-websocket-extensions").is_empty() || !proto.is_empty() && !protocols.contains(&proto) {
        return Err("the server chose something that was not offered".into());
    }
    l.s.set_nonblocking(true).map_err(e)?;
    if let Some(t) = &mut l.tls {
        t.set_buffer_limit(None);
    }
    Ok((l, proto, rest))
}

/// Adds a frame as clients send it.
fn frame(o: &mut Vec<u8>, op: u8, body: &[u8]) {
    o.push(0x80 | op);
    match body.len() {
        n @ ..126 => o.push(0x80 | n as u8),
        n @ ..65536 => {
            o.push(0x80 | 126);
            o.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            o.push(0x80 | 127);
            o.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    let mask = random::<4>();
    o.extend_from_slice(&mask);
    o.extend(body.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
}

/// The frame at the start of `b`: whether it is the last of its message, kind, and where its
/// content is. `Err` has the code to close with.
#[allow(clippy::type_complexity)]
fn parse(b: &[u8]) -> Result<Option<(bool, u8, std::ops::Range<usize>)>, u16> {
    let [h, l, ..] = *b else { return Ok(None) };
    let (fin, op) = (h & 0x80 != 0, h & 15);
    // Reserved bits belong to extensions; servers do not mask.
    if h & 0x70 != 0 || l & 0x80 != 0 || !matches!(op, 0..=2 | 8..=10) || op >= 8 && (!fin || l > 125) {
        return Err(1002);
    }
    let (at, n) = match l {
        126 => (4, b.get(2..4).map(|b| u16::from_be_bytes(b.try_into().unwrap()) as u64)),
        127 => (10, b.get(2..10).map(|b| u64::from_be_bytes(b.try_into().unwrap()))),
        n => (2, Some(n as u64)),
    };
    match n {
        Some(n) if n > MAX_BODY as u64 => Err(1009),
        Some(n) if b.len() >= at + n as usize => Ok(Some((fin, op, at..at + n as usize))),
        _ => Ok(None),
    }
}

struct Talk<'a> {
    link: Link,
    sh: &'a Shared,
    bell: &'a Wake,
    out: &'a dyn Fn(Ev),
    inp: Vec<u8>,
    /// A message that comes in several frames.
    part: Option<(u8, Vec<u8>)>,
    /// When we said goodbye.
    left: Option<Instant>,
    /// What the server said as its goodbye.
    told: Option<(u16, String)>,
    /// Bytes of answers to pings since the network last had taken everything.
    owed: usize,
    /// Bytes of the page that the network had not taken when it was last looked at.
    handed: usize,
}
impl Talk<'_> {
    fn bye(&mut self, code: Option<u16>, reason: &str) {
        if self.left.is_none() {
            let mut b = code.map_or(vec![], |c| c.to_be_bytes().to_vec());
            b.extend_from_slice(reason.as_bytes());
            let mut o = vec![];
            frame(&mut o, CLOSE, &b);
            let _ = self.link.put(&o);
            self.left = Some(Instant::now());
        }
    }

    /// Handles what has come in. `Err` has the code to close with.
    fn take(&mut self) -> Result<(), u16> {
        let mut at = 0;
        while self.told.is_none() {
            let Some((fin, op, r)) = parse(&self.inp[at..])? else { break };
            let body = self.inp[at + r.start..at + r.end].to_vec();
            at += r.end;
            match op {
                CLOSE => {
                    let code = match body.len() {
                        0 => 1005,
                        1 => return Err(1002),
                        _ => u16::from_be_bytes([body[0], body[1]]),
                    };
                    if !matches!(code, 1000..=1003 | 1005 | 1007..=1014 | 3000..=4999) {
                        return Err(1002);
                    }
                    let reason = std::str::from_utf8(body.get(2..).unwrap_or(&[])).map_err(|_| 1007u16)?;
                    self.told = Some((code, reason.into()));
                    self.bye(Some(code).filter(|c| *c != 1005), "");
                }
                PING => {
                    let mut o = vec![];
                    frame(&mut o, PONG, &body);
                    let _ = self.link.put(&o);
                    self.owed += o.len();
                }
                PONG => {}
                _ => {
                    let (kind, all) = match (self.part.take(), op) {
                        (None, TEXT | BINARY) => (op, body),
                        (Some((k, mut b)), 0) => {
                            if b.len() + body.len() > MAX_BODY {
                                return Err(1009);
                            }
                            b.extend_from_slice(&body);
                            (k, b)
                        }
                        _ => return Err(1002),
                    };
                    if !fin {
                        self.part = Some((kind, all));
                        continue;
                    }
                    // After our goodbye the page does not hear any more.
                    if self.left.is_some() {
                        continue;
                    }
                    self.sh.unseen.fetch_add(all.len(), Ordering::Relaxed);
                    (self.out)(if kind == TEXT { Ev::Text(String::from_utf8(all).map_err(|_| 1007u16)?) } else { Ev::Binary(all) });
                }
            }
        }
        self.inp.drain(..at);
        if self.inp.is_empty() && self.inp.capacity() > 64 << 10 {
            self.inp = vec![];
        }
        Ok(())
    }

    /// Once the network has taken everything, nothing of it is kept here any more, and no answer is owed.
    fn taken(&mut self) {
        if !self.link.waits() {
            let n = std::mem::take(&mut self.handed);
            self.sh.kept.fetch_sub(n, Ordering::Relaxed);
            KEPT.fetch_sub(n, Ordering::Relaxed);
            self.owed = 0;
        }
    }

    /// Takes over what the page has queued, once the network has taken what came before.
    fn give(&mut self) -> io::Result<bool> {
        self.taken();
        if self.link.waits() || self.left.is_some() {
            return Ok(self.sh.q.lock().unwrap().gone);
        }
        let (out, close, gone) = {
            let mut q = self.sh.q.lock().unwrap();
            (std::mem::take(&mut q.out), q.close.clone(), q.gone)
        };
        let mut o = vec![];
        for (op, b) in &out {
            frame(&mut o, *op, b);
        }
        self.link.put(&o)?;
        if let Some((code, reason)) = close {
            self.bye(code, &reason);
        }
        self.link.flush()?;
        self.handed = out.iter().map(|m| m.1.len()).sum();
        self.sh.unsent.fetch_sub(self.handed, Ordering::Relaxed);
        self.taken();
        Ok(gone)
    }

    /// Returns the code and reason that the server closed with.
    fn run(mut self) -> Result<(u16, String), String> {
        let r = self.talk();
        self.told.ok_or_else(|| r.err().unwrap_or_default())
    }

    fn talk(&mut self) -> Result<(), String> {
        let e = |e: io::Error| e.to_string();
        // The end of the handshake may have brought some along.
        let mut open = self.link.read(&mut self.inp).map_err(e)?;
        let mut failed = None;
        loop {
            if failed.is_none() {
                if let Err(code) = self.take() {
                    self.bye(Some(code), "");
                    failed = Some(code);
                }
            }
            // In this order: nobody rings again for what is queued when the last bytes leave.
            self.link.flush().map_err(e)?;
            let gone = self.give().map_err(e)?;
            if self.sh.q.lock().unwrap().full {
                return Err("the page says more than the network takes".into());
            }
            if let Some(t) = self.left {
                // The server hangs up first, unless it takes too long.
                let over = t.elapsed() > FAREWELL || !open || gone && !self.link.waits();
                if over || failed.is_some() && !self.link.waits() {
                    return Err(failed.map_or("no goodbye".into(), |c| format!("protocol error {c}")));
                }
            } else if !open {
                return Err("connection lost".into());
            }
            // A server that pings on and on without taking the answers waits until it has taken them.
            let full = self.sh.unseen.load(Ordering::Relaxed) > AHEAD || self.owed > OWED;
            #[cfg(unix)]
            let (sfd, bfd) = (self.link.s.as_raw_fd(), self.bell.as_raw_fd());
            #[cfg(windows)]
            let (sfd, bfd) = (self.link.s.as_raw_socket(), self.bell.as_raw_socket());
            let mut f = [
                Poll { fd: sfd, events: if full { 0 } else { READ } | if self.link.waits() { WRITE } else { 0 }, revents: 0 },
                Poll { fd: bfd, events: READ, revents: 0 },
            ];
            let ms = self.left.map_or(-1, |t| (FAREWELL.saturating_sub(t.elapsed()).as_millis() as i32) + 1);
            poll(&mut f, ms);
            if f[1].revents != 0 {
                let mut b = [0; 64];
                let mut bell = self.bell;
                while matches!(bell.read(&mut b), Ok(1..)) {}
            }
            if f[0].revents & !WRITE != 0 {
                open = self.link.read(&mut self.inp).map_err(e)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{channel, Receiver};

    /// The server's side: shakes hands, then sends and reads frames.
    struct Peer(TcpStream);
    impl Peer {
        fn new(l: &TcpListener, more: &str) -> (Peer, String) {
            let mut s = l.accept().unwrap().0;
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut h = vec![];
            while !h.ends_with(b"\r\n\r\n") {
                let mut b = [0];
                s.read_exact(&mut b).unwrap();
                h.push(b[0]);
            }
            let h = String::from_utf8(h).unwrap();
            let key = h.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap();
            // The first message comes along with the answer.
            s.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: WebSocket\r\nConnection: keep-alive, upgrade\r\nSec-WebSocket-Accept: {}\r\n{more}\r\n\x01\x03hel", accept_key(key)).as_bytes()).unwrap();
            (Peer(s), h)
        }
        fn put(&mut self, h: u8, b: &[u8]) {
            self.0.write_all(&[h]).unwrap();
            match b.len() {
                n @ ..126 => self.0.write_all(&[n as u8]).unwrap(),
                n => self.0.write_all(&[&[127][..], &(n as u64).to_be_bytes()].concat()).unwrap(),
            }
            self.0.write_all(b).unwrap();
        }
        fn get(&mut self) -> (u8, Vec<u8>) {
            let mut h = [0; 2];
            self.0.read_exact(&mut h).unwrap();
            assert!(h[1] & 0x80 != 0, "clients mask");
            let mut n = (h[1] & 127) as usize;
            if n > 125 {
                let mut l = vec![0; if n == 126 { 2 } else { 8 }];
                self.0.read_exact(&mut l).unwrap();
                n = l.iter().fold(0, |a, b| a << 8 | *b as usize);
            }
            let mut b = vec![0; n + 4];
            self.0.read_exact(&mut b).unwrap();
            let m = b[..4].to_vec();
            (h[0], b[4..].iter().zip(m.iter().cycle()).map(|(a, m)| a ^ m).collect())
        }
    }
    fn start(protocols: &[&str]) -> (TcpListener, Ws, Receiver<Ev>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let net: &'static Net = Box::leak(Box::new(Net::new()));
        let u = |s: &str| Url::parse(&format!("{s}://{}/chat?a=1", l.local_addr().unwrap())).unwrap();
        net.jar.lock().unwrap().set(&u("http"), "k=v; HttpOnly", false, Reach::Same, "");
        let (tx, rx) = channel();
        let w = Ws::open(net, u("ws"), Some(u("http")), protocols.iter().map(|p| p.to_string()).collect(), (None, 0), move |e| drop(tx.send(e))).unwrap();
        (l, w, rx)
    }
    fn next(rx: &Receiver<Ev>) -> Ev {
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn conversation() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let (l, w, rx) = start(&["a", "b"]);
        let (mut p, head) = Peer::new(&l, "Sec-WebSocket-Protocol: b\r\n");
        for h in ["GET /chat?a=1 HTTP/1.1", "Sec-WebSocket-Protocol: a, b", "Cookie: k=v", "Sec-Fetch-Site: same-origin", "Origin: http://127.0.0.1:"] {
            assert!(head.contains(h), "{h} in {head}");
        }
        assert_eq!(next(&rx), Ev::Open("b".into()));
        // A ping in the middle of a message.
        p.put(0x89, b"there?");
        assert_eq!(p.get(), (0x8a, b"there?".to_vec()));
        p.put(0x80, "lö".as_bytes());
        assert_eq!(next(&rx), Ev::Text("hellö".into()));
        // More than fits into any buffer on the way.
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        w.send(false, big.clone());
        w.send(true, b"end".to_vec());
        assert_eq!(p.get(), (0x82, big.clone()));
        assert_eq!(p.get(), (0x81, b"end".to_vec()));
        p.put(0x82, &big);
        assert_eq!(next(&rx), Ev::Binary(big));
        assert_eq!(w.unsent(), 0);
        w.close(Some(3001), "bye".into());
        assert_eq!(p.get(), (0x88, [&3001u16.to_be_bytes()[..], b"bye"].concat()));
        p.put(0x88, &[&3001u16.to_be_bytes()[..], b"ok"].concat());
        drop(p);
        assert_eq!(next(&rx), Ev::Closed { code: 3001, reason: "ok".into(), clean: true });
    }

    /// A page that is locked away from its origin is a stranger to its own server too.
    #[test]
    fn from_a_page_locked_away() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let net: &'static Net = Box::leak(Box::new(Net::new()));
        let u = |s: &str| Url::parse(&format!("{s}://{}/chat", l.local_addr().unwrap())).unwrap();
        for c in ["k=v; SameSite=Strict", "open=1"] {
            net.jar.lock().unwrap().set(&u("http"), c, false, Reach::Same, "");
        }
        let mut page = u("http");
        page.around.origin = Some("null".into());
        let (tx, rx) = channel();
        let _w = Ws::open(net, u("ws"), Some(page), vec![], (None, 0), move |e| drop(tx.send(e))).unwrap();
        let (_p, head) = Peer::new(&l, "");
        for h in ["Origin: null\r\n", "Sec-Fetch-Site: cross-site\r\n", "Cookie: open=1\r\n"] {
            assert!(head.contains(h), "{h} in {head}");
        }
        assert_eq!(next(&rx), Ev::Open(String::new()));
    }

    /// What the page says while the network is still busy with what it said before must go out as well.
    #[test]
    fn one_after_the_other() {
        let (l, w, rx) = start(&[]);
        let (mut p, _) = Peer::new(&l, "");
        assert_eq!(next(&rx), Ev::Open(String::new()));
        let big = vec![7; 24 << 20];
        w.send(false, big.clone());
        let t = Instant::now();
        while w.unsent() > 0 && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
        }
        w.send(true, b"then".to_vec());
        assert!(p.get() == (0x82, big));
        assert_eq!(p.get(), (0x81, b"then".to_vec()));
    }

    #[test]
    fn endings() {
        // The server says goodbye.
        let (l, _w, rx) = start(&[]);
        let (mut p, _) = Peer::new(&l, "");
        assert_eq!(next(&rx), Ev::Open(String::new()));
        p.put(0x88, &[]);
        assert_eq!(p.get(), (0x88, vec![]));
        drop(p);
        assert_eq!(next(&rx), Ev::Closed { code: 1005, reason: String::new(), clean: true });
        let lost = || Ev::Closed { code: 1006, reason: String::new(), clean: false };
        // The connection breaks.
        let (l, _w, rx) = start(&[]);
        drop(Peer::new(&l, ""));
        assert_eq!((next(&rx), next(&rx)), (Ev::Open(String::new()), lost()));
        // Text that is none.
        let (l, _w, rx) = start(&[]);
        let (mut p, _) = Peer::new(&l, "");
        p.put(0x80, &[0xff]);
        assert_eq!(p.get(), (0x88, 1007u16.to_be_bytes().to_vec()));
        assert_eq!((next(&rx), next(&rx)), (Ev::Open(String::new()), lost()));
        // A protocol nobody asked for.
        let (l, _w, rx) = start(&["a"]);
        let _p = Peer::new(&l, "Sec-WebSocket-Protocol: z\r\n");
        assert_eq!(next(&rx), lost());
        // The page goes away.
        let (l, w, rx) = start(&[]);
        let (mut p, _) = Peer::new(&l, "");
        assert_eq!(next(&rx), Ev::Open(String::new()));
        w.send(true, b"last".to_vec());
        drop(w);
        assert_eq!((p.get(), p.get()), ((0x81, b"last".to_vec()), (0x88, 1001u16.to_be_bytes().to_vec())));
        // Nobody listens.
        let (l, _w, rx) = start(&[]);
        drop(l);
        assert_eq!(next(&rx), lost());
    }
}
