//! HTTP/2 (RFC 9113): any number of requests at once over one connection.
//!
//! A thread per connection reads; whoever has something to say queues frames and writes them if
//! nobody else is writing. Finished responses go back to `Net`, so no thread waits for one.
use super::hpack::{Decoder, Encoder};
use super::sock::Sock;
use super::{Job, Net, Raw, MAX_BODY};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::sync::{Arc, Condvar, Mutex};
use crate::given::PIECE;
use crate::util::Moment;
use std::time::{Duration, Instant};

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const RESET: u8 = 3;
const SETTINGS: u8 = 4;
const PUSH: u8 = 5;
const PING: u8 = 6;
const GOAWAY: u8 = 7;
const WINDOW: u8 = 8;
const CONTINUATION: u8 = 9;

const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const PRIORITY: u8 = 0x20;

/// Largest frame either side sends; nobody asks for more.
const FRAME: usize = 16 << 10;
/// How much the server may send ahead, per response and in total.
const AHEAD: usize = 4 << 20;
const AHEAD_ALL: usize = 12 << 20;
/// The most requests at once over one connection, whatever the server allows. Servers say 100 to 256.
const MOST: usize = 256;

const QUIET: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(30);

/// How a request ended.
pub enum End {
    Done(Raw),
    Failed(String),
    /// The server has not looked at it; it may be sent again over another connection.
    Again,
    /// The server wants HTTP/1.1 for it.
    Old,
}

pub struct H2 {
    key: String,
    sock: Sock,
    /// `None` only in tests.
    tls: Option<Mutex<rustls::ClientConnection>>,
    writer: Mutex<()>,
    out: Mutex<Vec<u8>>,
    st: Mutex<State>,
    /// The server accepts more data, or never will.
    moved: Condvar,
}

struct State {
    streams: HashMap<u32, Stream>,
    next: u32,
    enc: Encoder,
    /// How much may be sent in total, and at first in each request.
    send: i64,
    initial: i64,
    limit: usize,
    closed: bool,
    /// When something last came from the server.
    heard: Moment,
}

struct Stream {
    job: Job,
    raw: Raw,
    send: i64,
    /// Received but not yet granted again.
    owed: usize,
    seen: Moment,
    begun: Moment,
    /// Its body has not gone out completely.
    open: bool,
}

fn frame(o: &mut Vec<u8>, kind: u8, flags: u8, id: u32, body: &[u8]) {
    o.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    o.extend_from_slice(&[kind, flags]);
    o.extend_from_slice(&id.to_be_bytes());
    o.extend_from_slice(body);
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

impl H2 {
    /// Takes over a connection on which the server has agreed to speak HTTP/2.
    pub fn start(net: &'static Net, key: &str, sock: Sock, tls: Option<rustls::ClientConnection>) -> io::Result<Arc<H2>> {
        sock.set_read_timeout(Some(Duration::from_secs(5)))?;
        sock.set_nodelay(true)?;
        let mut out = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
        // No server push; response window.
        let set: Vec<u8> = [(2u16, 0u32), (4, AHEAD as u32)].iter().flat_map(|(k, v)| [&k.to_be_bytes()[..], &v.to_be_bytes()].concat()).collect();
        frame(&mut out, SETTINGS, 0, 0, &set);
        frame(&mut out, WINDOW, 0, 0, &((AHEAD_ALL - 65535) as u32).to_be_bytes());
        let st = State { streams: HashMap::new(), next: 1, enc: Encoder::new(), send: 65535, initial: 65535, limit: 100, closed: false, heard: Moment::now() };
        let c = Arc::new(H2 { key: key.into(), sock, tls: tls.map(Mutex::new), writer: Mutex::new(()), out: Mutex::new(out), st: Mutex::new(st), moved: Condvar::new() });
        let me = c.clone();
        std::thread::Builder::new().name("h2".into()).stack_size(if cfg!(windows) { 2 << 20 } else { 256 << 10 }).spawn(move || {
            let why = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.read(net))).unwrap_or_else(|_| Err("internal network error".into()));
            me.close(net, &why.err().unwrap_or_default());
        })?;
        c.flush();
        Ok(c)
    }

    /// Whether another request may be sent when `n` are under way. A closed connection says yes
    /// so that the request finds out.
    pub fn room(&self, n: usize) -> bool {
        let st = self.st.lock().unwrap();
        st.closed || n < st.limit
    }

    /// Ends the connection from here, for instance because it should never have been. The reader
    /// tells everybody.
    pub fn hang_up(&self) {
        self.st.lock().unwrap().closed = true;
        let _ = self.sock.shutdown(Shutdown::Both);
    }

    /// Sends a request, or gives it back if the connection has been closed.
    pub fn send(&self, net: &'static Net, job: Job, head: &[(String, String)]) -> Result<(), Box<Job>> {
        let (body, gone) = (job.req.body.clone(), job.req.gone.clone());
        let mut st = self.st.lock().unwrap();
        // Request numbers must not run out. And if the computer has slept, nobody is there any more.
        st.closed |= st.next > i32::MAX as u32 - 2 || st.heard.elapsed() > QUIET + PATIENCE;
        if st.closed {
            return Err(Box::new(job));
        }
        let id = st.next;
        st.next += 2;
        let packed = st.enc.encode(head);
        let send = st.initial;
        st.streams.insert(id, Stream { job, raw: Raw { http: 2, asked: Some(Instant::now()), ..Raw::default() }, send, owed: 0, seen: Moment::now(), begun: Moment::now(), open: !body.is_empty() });
        {
            // Still under the lock: requests have to go out in order.
            let mut o = self.out.lock().unwrap();
            let n = packed.chunks(FRAME).count();
            for (i, c) in packed.chunks(FRAME).enumerate() {
                let flags = if i + 1 == n { END_HEADERS } else { 0 } | if i == 0 && body.is_empty() { END_STREAM } else { 0 };
                frame(&mut o, if i == 0 { HEADERS } else { CONTINUATION }, flags, id, c);
            }
        }
        drop(st);
        self.flush();
        let (total, gone) = (body.len(), gone.filter(|_| !body.is_empty()));
        if total > PIECE as u64 {
            super::little_ahead(&self.sock);
        }
        // What has been read of it, and how much of that is on its way.
        let (mut at, mut b, mut used) = (0, vec![], 0);
        while at < total {
            if used == b.len() {
                (b.clear(), used = 0);
                if let Err(e) = body.read(at, PIECE, &mut b) {
                    self.give_up(net, id, End::Failed(e.to_string()));
                    return Ok(());
                }
            }
            let left = &b[used..];
            let mut st = self.st.lock().unwrap();
            let n = loop {
                let all = st.send;
                let Some(s) = st.streams.get(&id) else { return Ok(()) };
                if s.job.req.cancelled() {
                    drop(st);
                    self.give_up(net, id, End::Failed("aborted".into()));
                    return Ok(());
                }
                let n = s.send.min(all).min(FRAME.min(left.len()) as i64);
                if n > 0 {
                    break n as usize;
                }
                let (g, t) = self.moved.wait_timeout(st, PATIENCE).unwrap();
                st = g;
                if t.timed_out() {
                    drop(st);
                    self.give_up(net, id, End::Failed("timed out".into()));
                    return Ok(());
                }
            };
            st.send -= n as i64;
            let s = st.streams.get_mut(&id).unwrap();
            // As long as the server takes something in, all is well.
            (s.send, s.seen) = (s.send - n as i64, Moment::now());
            (at, used) = (at + n as u64, used + n);
            s.open = at < total;
            let waits = {
                let mut o = self.out.lock().unwrap();
                frame(&mut o, DATA, if at == total { END_STREAM } else { 0 }, id, &left[..n]);
                o.len()
            };
            drop(st);
            if waits > 4 * PIECE {
                // Somebody else is writing, and nothing is won by reading more before that is done.
                drop(self.writer.lock());
            }
            self.flush();
            if used == b.len() {
                gone.iter().for_each(|g| g.tell(at));
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- writing

    fn post(&self, kind: u8, flags: u8, id: u32, body: &[u8]) {
        frame(&mut self.out.lock().unwrap(), kind, flags, id, body);
    }

    fn pending(&self) -> bool {
        !self.out.lock().unwrap().is_empty() || self.tls.as_ref().is_some_and(|t| t.lock().unwrap().wants_write())
    }

    /// Writes what is queued. If somebody else is writing, they will send it.
    fn flush(&self) {
        while self.pending() {
            let Ok(_w) = self.writer.try_lock() else { return };
            while self.pending() {
                let b = std::mem::take(&mut *self.out.lock().unwrap());
                if self.write(&b).is_err() {
                    // The reader notices and tells everybody.
                    let _ = self.sock.shutdown(Shutdown::Both);
                    return;
                }
            }
        }
    }

    fn write(&self, b: &[u8]) -> io::Result<()> {
        let Some(tls) = &self.tls else { return (&self.sock).write_all(b) };
        let mut wire = Vec::with_capacity(b.len() + 256);
        {
            let mut c = tls.lock().unwrap();
            let mut parts = b.chunks(FRAME);
            loop {
                while c.wants_write() {
                    c.write_tls(&mut wire)?;
                }
                let Some(p) = parts.next() else { break };
                c.writer().write_all(p)?;
            }
        }
        (&self.sock).write_all(&wire)
    }

    // ---------------------------------------------------------------- reading

    /// Decrypts what has arrived and appends it to `to`.
    fn open(&self, mut b: &[u8], to: &mut Vec<u8>) -> io::Result<()> {
        let Some(tls) = &self.tls else {
            to.extend_from_slice(b);
            return Ok(());
        };
        let mut c = tls.lock().unwrap();
        loop {
            let n = c.process_new_packets().map_err(io::Error::other)?.plaintext_bytes_to_read();
            let at = to.len();
            to.resize(at + n, 0);
            c.reader().read_exact(&mut to[at..])?;
            if b.is_empty() {
                return Ok(());
            }
            if c.read_tls(&mut b)? == 0 {
                // The server has said goodbye.
                return Ok(());
            }
        }
    }

    fn read(&self, net: &'static Net) -> Result<(), String> {
        let (mut dec, mut owed) = (Decoder::new(), 0);
        // A header block in parts: its stream, whether it ends the response, and what is there.
        let mut block: Option<(u32, bool, Vec<u8>)> = None;
        let (mut wire, mut inp, mut quiet) = (vec![0; FRAME], vec![], Moment::now());
        // The server may have spoken already, along with the end of the handshake.
        self.open(&[], &mut inp).map_err(|e| e.to_string())?;
        loop {
            let mut at = 0;
            while let Some(h) = inp.get(at..at + 9) {
                let n = u32::from_be_bytes([0, h[0], h[1], h[2]]) as usize;
                let (kind, flags, id) = (h[3], h[4], u32_at(h, 5).unwrap() & !(1 << 31));
                if n > FRAME {
                    return Err("frame too large".into());
                }
                let Some(b) = inp.get(at + 9..at + 9 + n) else { break };
                at += 9 + n;
                if block.is_some() != (kind == CONTINUATION) {
                    return Err("header block interrupted".into());
                }
                match kind {
                    HEADERS => {
                        let mut b = unpad(b, flags)?;
                        if flags & PRIORITY != 0 {
                            b = b.get(5..).ok_or("bad frame")?;
                        }
                        block = Some((id, flags & END_STREAM != 0, b.to_vec()));
                    }
                    CONTINUATION => {
                        let have = &mut block.as_mut().unwrap().2;
                        have.extend_from_slice(b);
                        if have.len() > 512 << 10 {
                            return Err("too many headers".into());
                        }
                    }
                    DATA => {
                        owed += n;
                        self.data(net, id, unpad(b, flags)?, n, flags & END_STREAM != 0);
                        if owed > AHEAD_ALL / 4 {
                            self.post(WINDOW, 0, 0, &(owed as u32).to_be_bytes());
                            owed = 0;
                        }
                    }
                    _ => self.control(net, kind, flags, id, b)?,
                }
                if flags & END_HEADERS != 0 && matches!(kind, HEADERS | CONTINUATION) {
                    let (id, last, b) = block.take().unwrap();
                    let list = dec.decode(&b).ok_or("bad header block")?;
                    self.headers(net, id, list, last);
                }
            }
            inp.drain(..at);
            self.flush();
            // While somebody is stuck in writing, the answers to what the server goes on asking pile up. That
            // is far more than requests ever make.
            if self.out.lock().unwrap().len() > 8 << 20 {
                return Err("the server does not listen".into());
            }
            match (&self.sock).read(&mut wire) {
                Ok(0) => return Err("closed by server".into()),
                Ok(n) => {
                    self.st.lock().unwrap().heard = Moment::now();
                    self.open(&wire[..n], &mut inp).map_err(|e| e.to_string())?;
                }
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
                Err(e) => return Err(e.to_string()),
            }
            let mut st = self.st.lock().unwrap();
            if st.streams.is_empty() {
                if st.closed || quiet.elapsed() > QUIET {
                    st.closed = true;
                    drop(st);
                    self.post(GOAWAY, 0, 0, &[0; 8]);
                    self.flush();
                    return Ok(());
                }
            } else {
                quiet = Moment::now();
                // Networks lose connections without a word, for instance while the computer sleeps.
                let silent = st.heard.max(st.streams.values().map(|s| s.seen).min().unwrap()).elapsed();
                if silent > Duration::from_secs(20) {
                    return Err("connection lost".into());
                }
                if silent > Duration::from_secs(9) {
                    self.post(PING, 0, 0, b"graviton");
                }
                let over = |s: &Stream| if s.job.req.cancelled() { Some("aborted") } else { (s.seen.elapsed() > s.job.req.patience()).then_some("timed out") };
                let late: Vec<_> = st.streams.iter().filter_map(|(id, s)| Some((*id, over(s)?))).collect();
                drop(st);
                late.into_iter().for_each(|(id, why)| self.give_up(net, id, End::Failed(why.into())));
            }
        }
    }

    fn data(&self, net: &'static Net, id: u32, b: &[u8], size: usize, last: bool) {
        let mut st = self.st.lock().unwrap();
        // Unknown ones have been given up.
        let Some(s) = st.streams.get_mut(&id) else { return };
        s.seen = Moment::now();
        if s.job.req.cancelled() {
            drop(st);
            return self.give_up(net, id, End::Failed("aborted".into()));
        }
        s.owed += size;
        if !s.job.req.endless() {
            s.raw.body.extend_from_slice(b);
        }
        if let Some(p) = s.job.req.pieces.clone() {
            // Whoever gets them may want to send requests over this connection.
            drop(st);
            p.body(b);
            st = self.st.lock().unwrap();
        }
        let Some(s) = st.streams.get_mut(&id) else { return };
        if s.raw.body.len() > MAX_BODY {
            drop(st);
            return self.give_up(net, id, End::Failed("response too large".into()));
        }
        if last {
            drop(st);
            return self.done(net, id);
        }
        if s.owed > AHEAD / 4 {
            self.post(WINDOW, 0, id, &(s.owed as u32).to_be_bytes());
            s.owed = 0;
        }
    }

    fn headers(&self, net: &'static Net, id: u32, mut list: Vec<(String, String)>, last: bool) {
        let mut st = self.st.lock().unwrap();
        let Some(s) = st.streams.get_mut(&id) else { return };
        s.seen = Moment::now();
        // Trailers are of no interest, and neither are interim answers.
        if s.raw.status == 0 {
            let code = list.iter().find(|f| f.0 == ":status").and_then(|f| f.1.parse().ok()).unwrap_or(0);
            if code >= 200 {
                s.raw.heard = Some(Instant::now());
                list.retain(|f| !f.0.starts_with(':'));
                if let Some(p) = s.job.req.pieces.clone() {
                    let req = s.job.req.clone();
                    let clock = s.job.clock.with(&s.raw);
                    (s.raw.status, s.raw.headers) = (code, list.clone());
                    drop(st);
                    p.head(net, &req, code, "", &list, clock);
                    return if last { self.done(net, id) };
                }
                if let Some(n) = list.iter().find(|f| f.0 == "content-length").and_then(|f| f.1.parse::<usize>().ok()) {
                    // Little of it: the server can say any size for many requests at once and send nothing.
                    s.raw.body.reserve_exact(n.min(64 << 10));
                }
                (s.raw.status, s.raw.headers) = (code, list);
            }
        }
        drop(st);
        if last {
            self.done(net, id);
        }
    }

    fn control(&self, net: &'static Net, kind: u8, flags: u8, id: u32, b: &[u8]) -> Result<(), String> {
        let word = |i| u32_at(b, i).ok_or("bad frame");
        match kind {
            SETTINGS if flags & ACK == 0 => {
                let mut st = self.st.lock().unwrap();
                for e in b.chunks_exact(6) {
                    let v = u32_at(e, 2).unwrap();
                    match u16::from_be_bytes([e[0], e[1]]) {
                        1 => st.enc.set_max(v as usize),
                        // As many as the server likes, but not without end: each one keeps its answer in memory.
                        3 => st.limit = (v as usize).min(MOST),
                        4 => {
                            let d = v as i64 - st.initial;
                            st.initial = v as i64;
                            st.streams.values_mut().for_each(|s| s.send += d);
                        }
                        _ => {}
                    }
                }
                // Under the lock, so that nothing encoded for the new table size overtakes it.
                self.post(SETTINGS, ACK, 0, &[]);
                drop(st);
                self.moved.notify_all();
                net.stir();
            }
            PING if b.len() != 8 => return Err("bad frame".into()),
            PING if flags & ACK == 0 => self.post(PING, ACK, 0, b),
            WINDOW => {
                let n = (word(0)? & !(1 << 31)) as i64;
                let mut st = self.st.lock().unwrap();
                if id == 0 {
                    st.send += n;
                } else if let Some(s) = st.streams.get_mut(&id) {
                    s.send += n;
                }
                drop(st);
                self.moved.notify_all();
            }
            RESET => {
                let end = match word(0)? {
                    7 => End::Again,
                    13 => End::Old,
                    n => End::Failed(format!("request refused by server ({n})")),
                };
                self.end(net, id, end);
            }
            GOAWAY => {
                let last = word(0)? & !(1 << 31);
                let mut st = self.st.lock().unwrap();
                st.closed = true;
                let not: Vec<u32> = st.streams.keys().copied().filter(|&i| i > last).collect();
                drop(st);
                not.into_iter().for_each(|i| self.end(net, i, End::Again));
            }
            PUSH => return Err("unwanted push".into()),
            _ => {}
        }
        Ok(())
    }

    // ---------------------------------------------------------------- ends

    fn done(&self, net: &'static Net, id: u32) {
        if self.st.lock().unwrap().streams.get(&id).is_some_and(|s| s.open) {
            // It has seen enough of the request.
            self.post(RESET, 0, id, &8u32.to_be_bytes());
        }
        let end = |s: &mut Stream| if s.raw.status == 0 { End::Failed("malformed response".into()) } else { End::Done(std::mem::take(&mut s.raw)) };
        self.finish(net, id, end);
    }
    fn end(&self, net: &'static Net, id: u32, e: End) {
        self.finish(net, id, |_| e);
    }
    /// Ends a request that the server is still working on.
    fn give_up(&self, net: &'static Net, id: u32, e: End) {
        self.post(RESET, 0, id, &8u32.to_be_bytes());
        self.flush();
        self.end(net, id, e);
    }
    fn finish(&self, net: &'static Net, id: u32, e: impl FnOnce(&mut Stream) -> End) {
        let s = self.st.lock().unwrap().streams.remove(&id);
        if let Some(mut s) = s {
            let e = e(&mut s);
            net.ended(&self.key, s.job, e);
            self.moved.notify_all();
        }
    }

    /// The connection is gone, for the reason given.
    fn close(self: &Arc<Self>, net: &'static Net, why: &str) {
        let _ = self.sock.shutdown(Shutdown::Both);
        let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = true;
        let (left, heard) = (std::mem::take(&mut st.streams), st.heard);
        drop(st);
        net.gone(&self.key, self);
        for (id, s) in left {
            // Without any answer the server has probably closed an old connection just then. If it does so
            // with a new one, it is because of the request, and sending that again might order something twice.
            let again = s.raw.status == 0 && (s.job.req.method == "GET" || heard < s.begun && id > 1);
            net.ended(&self.key, s.job, if again { End::Again } else { End::Failed(why.into()) });
        }
        self.moved.notify_all();
    }
}

fn unpad(b: &[u8], flags: u8) -> Result<&[u8], String> {
    if flags & PADDED == 0 {
        return Ok(b);
    }
    let n = *b.first().ok_or("bad frame")? as usize;
    b.len().checked_sub(n).and_then(|end| b.get(1..end)).ok_or_else(|| "bad frame".into())
}

#[cfg(test)]
mod tests {
    use super::super::{Host, Kind, Request, Response, Way};
    use super::*;
    use super::super::sock::sock;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Receiver};

    /// The server's side of a connection.
    struct Peer {
        s: TcpStream,
        dec: Decoder,
        enc: Encoder,
    }
    impl Peer {
        fn new(l: &TcpListener) -> Peer {
            let mut p = Peer { s: l.accept().unwrap().0, dec: Decoder::new(), enc: Encoder::new() };
            p.s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            p.s.set_nodelay(true).unwrap();
            let mut hello = [0; 24];
            p.s.read_exact(&mut hello).unwrap();
            assert!(hello.starts_with(b"PRI * HTTP/2.0"));
            p
        }
        fn put(&mut self, kind: u8, flags: u8, id: u32, b: &[u8]) {
            let mut o = vec![];
            frame(&mut o, kind, flags, id, b);
            self.s.write_all(&o).unwrap();
        }
        fn get(&mut self) -> Option<(u8, u8, u32, Vec<u8>)> {
            let mut h = [0; 9];
            self.s.read_exact(&mut h).ok()?;
            let mut b = vec![0; u32::from_be_bytes([0, h[0], h[1], h[2]]) as usize];
            self.s.read_exact(&mut b).unwrap();
            Some((h[3], h[4], u32_at(&h, 5).unwrap(), b))
        }
        /// The next request: its number, path, and whether a body follows.
        fn request(&mut self) -> (u32, String, bool) {
            loop {
                let (kind, flags, id, b) = self.get().unwrap();
                if kind == HEADERS {
                    let l = self.dec.decode(&b).unwrap();
                    assert!(l.contains(&("user-agent".into(), super::super::USER_AGENT.into())));
                    return (id, l.iter().find(|f| f.0 == ":path").unwrap().1.clone(), flags & END_STREAM == 0);
                }
            }
        }
        fn head(&mut self, list: &[(&str, &str)]) -> Vec<u8> {
            self.enc.encode(list)
        }
    }

    type Answer = Receiver<Result<Response, String>>;
    /// A client with an HTTP/2 connection to a new server.
    fn pair() -> (TcpListener, Peer, impl Fn(&str, &[u8]) -> Answer) {
        let (l, p, get, _) = open();
        (l, p, get)
    }
    fn open() -> (TcpListener, Peer, impl Fn(&str, &[u8]) -> Answer, Arc<H2>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let net: &'static Net = Box::leak(Box::new(Net::new()));
        let key = format!("http://{}", l.local_addr().unwrap());
        let c = H2::start(net, &key, sock(TcpStream::connect(l.local_addr().unwrap()).unwrap()).unwrap(), None).unwrap();
        net.queue.lock().unwrap().hosts.insert(key.clone(), Host { way: Way::Two(c.clone()), active: 0 });
        let p = Peer::new(&l);
        (l, p, move |path: &str, body: &[u8]| {
            let (tx, rx) = channel();
            let method = if body.is_empty() { "GET" } else { "POST" };
            let req = Request { method: method.into(), body: body.to_vec().into(), ..Request::get(super::super::Url::parse(&format!("{key}{path}")).unwrap(), Kind::Fetch, None) };
            net.fetch(req, move |r| tx.send(r).unwrap());
            rx
        }, c)
    }
    fn wait(a: Answer) -> Result<Response, String> {
        a.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn many_at_once() {
        let (_l, mut p, get) = pair();
        // Only 20 at a time; the rest have to wait.
        p.put(SETTINGS, 0, 0, &[0, 3, 0, 0, 0, 20]);
        while p.get().unwrap().0 != SETTINGS {}
        while !matches!(p.get().unwrap(), (SETTINGS, ACK, ..)) {}
        let all: Vec<Answer> = (0..90).map(|i| get(&format!("/{i}"), &[])).collect();
        let (mut open, mut seen) = (vec![], 0);
        while seen < 90 || !open.is_empty() {
            while seen < 90 && open.len() < 20 {
                open.push(p.request());
                seen += 1;
            }
            // Answers come in another order than the questions, and in pieces.
            let (id, path, _) = open.remove(seen * 7 % open.len());
            let h = p.head(&[(":status", "103"), ("link", "x")]);
            p.put(HEADERS, END_HEADERS, id, &h);
            let h = p.head(&[(":status", "200"), ("content-type", "text/plain"), ("x-path", &path)]);
            let (a, b) = h.split_at(h.len() / 2);
            p.put(HEADERS, PADDED | PRIORITY, id, &[&[3, 0, 0, 0, 0, 9][..], a, &[0; 3]].concat());
            p.put(CONTINUATION, END_HEADERS, id, b);
            p.put(PING, 0, 0, &[1; 8]);
            p.put(DATA, 0, id, b"path ");
            p.put(DATA, PADDED, id, &[&[2][..], path.as_bytes(), &[0; 2]].concat());
            let h = p.head(&[("x-trailer", "1")]);
            p.put(HEADERS, END_HEADERS | END_STREAM, id, &h);
        }
        for (i, a) in all.into_iter().enumerate() {
            let r = wait(a).unwrap();
            assert_eq!((r.status, r.text(), r.header("x-path")), (200, format!("path /{i}"), Some(format!("/{i}").as_str())));
        }
    }

    #[test]
    fn not_as_many_as_the_server_likes() {
        let (_l, mut p, _get, c) = open();
        p.put(SETTINGS, 0, 0, &[0, 3, 0xff, 0xff, 0xff, 0xff]);
        while !matches!(p.get().unwrap(), (SETTINGS, ACK, ..)) {}
        assert_eq!(c.st.lock().unwrap().limit, MOST);
    }

    #[test]
    fn windows() {
        let (_l, mut p, get) = pair();
        // A large response: the server may only send what it has been granted.
        let a = get("/big", &[]);
        let (id, ..) = p.request();
        let h = p.head(&[(":status", "200")]);
        p.put(HEADERS, END_HEADERS, id, &h);
        let (mut one, mut all, total) = (AHEAD as i64, AHEAD_ALL as i64, 30 << 20);
        let mut sent = 0;
        while sent < total {
            while one < FRAME as i64 || all < FRAME as i64 {
                let (kind, _, to, b) = p.get().unwrap();
                if kind == WINDOW {
                    *if to == 0 { &mut all } else { &mut one } += u32_at(&b, 0).unwrap() as i64;
                }
            }
            sent += FRAME;
            (one, all) = (one - FRAME as i64, all - FRAME as i64);
            p.put(DATA, if sent == total { END_STREAM } else { 0 }, id, &[(sent >> 14) as u8; FRAME]);
        }
        let r = wait(a).unwrap();
        assert!(r.body.len() == total && r.body.chunks(FRAME).enumerate().all(|(i, c)| c.iter().all(|&x| x == (i + 1) as u8)));

        // A large request, with little space at the server.
        p.put(SETTINGS, 0, 0, &[0, 4, 0, 0, 0x40, 0]);
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let a = get("/up", &body);
        let (id, _, more) = p.request();
        assert!(more);
        let (mut got, mut last) = (vec![], false);
        let mut room = 65535i64;
        while !last {
            let (kind, flags, _, b) = p.get().unwrap();
            if kind == DATA {
                room -= b.len() as i64;
                assert!(room >= 0);
                got.extend_from_slice(&b);
                last = flags & END_STREAM != 0;
                // Whatever has been taken in may be sent again, in two steps.
                let n = b.len() as u32;
                for n in [n / 3, n - n / 3].into_iter().filter(|n| *n > 0) {
                    room += n as i64;
                    p.put(WINDOW, 0, 0, &n.to_be_bytes());
                    p.put(WINDOW, 0, id, &n.to_be_bytes());
                }
            }
        }
        assert!(got == body);
        let h = p.head(&[(":status", "204")]);
        p.put(HEADERS, END_HEADERS | END_STREAM, id, &h);
        assert_eq!(wait(a).unwrap().status, 204);
    }

    #[test]
    fn a_file_goes_out() {
        use crate::given::{tests::file, Body, Given, Gone, Part};
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let net: &'static Net = Box::leak(Box::new(Net::new()));
        let key = format!("http://{}", l.local_addr().unwrap());
        let c = H2::start(net, &key, sock(TcpStream::connect(l.local_addr().unwrap()).unwrap()).unwrap(), None).unwrap();
        net.queue.lock().unwrap().hosts.insert(key.clone(), Host { way: Way::Two(c), active: 0 });
        let mut p = Peer::new(&l);
        let bytes: Vec<u8> = (0..500_000u32).map(|i| (i % 249) as u8).collect();
        let body = Body::new(vec![Part::File { file: Given::new(file(&bytes), None).unwrap(), at: 0, n: 500_000 }]).unwrap();
        let start = |path: &str| {
            let (stop, heard, (tx, rx)) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(vec![])), channel());
            let (s, h) = (stop.clone(), heard.clone());
            let gone = Some(Gone::new(body.len(), move |n| h.lock().unwrap().push(n)));
            let req = Request { method: "POST".into(), body: body.clone(), gone, cancel: Some(s), ..Request::get(super::super::Url::parse(&format!("{key}{path}")).unwrap(), Kind::Fetch, None) };
            net.fetch(req, move |r| drop(tx.send(r)));
            (stop, heard, rx)
        };
        let (_, heard, a) = start("/up");
        let (id, _, more) = p.request();
        let (mut got, mut last) = (vec![], !more);
        while !last {
            let (kind, flags, _, b) = p.get().unwrap();
            if kind == DATA {
                last = flags & END_STREAM != 0;
                got.extend(b);
                p.put(WINDOW, 0, 0, &(FRAME as u32).to_be_bytes());
                p.put(WINDOW, 0, id, &(FRAME as u32).to_be_bytes());
            }
        }
        assert!(got == bytes);
        // The last word on it comes only after the last bytes, so the server may be sooner.
        let t = std::time::Instant::now();
        while heard.lock().unwrap().last() != Some(&500_000) {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        let h = p.head(&[(":status", "204")]);
        p.put(HEADERS, END_HEADERS | END_STREAM, id, &h);
        assert_eq!(wait(a).unwrap().status, 204);
        // Given up in the middle, while the server takes nothing more.
        let (stop, heard, a) = start("/up2");
        let (id, ..) = p.request();
        while p.get().unwrap().0 != DATA {}
        stop.store(true, Ordering::Relaxed);
        assert!(wait(a).is_err() && heard.lock().unwrap().last() != Some(&500_000));
        while !matches!(p.get().unwrap(), (RESET, _, n, _) if n == id) {}
    }

    /// Reads a request over HTTP/1.1 and answers with its path.
    fn old(l: &TcpListener) {
        let mut s = l.accept().unwrap().0;
        let mut b = vec![];
        while !b.ends_with(b"\r\n\r\n") {
            let mut c = [0];
            s.read_exact(&mut c).unwrap();
            b.push(c[0]);
        }
        let path = String::from_utf8(b).unwrap().split(' ').nth(1).unwrap().to_string();
        write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{path}", path.len()).unwrap();
    }

    #[test]
    fn endings() {
        // The server goes away: what it has begun is finished, the rest is asked again.
        let (l, mut p, get) = pair();
        let (a, b) = (get("/a", &[]), get("/b", &[]));
        let ids = [p.request(), p.request()];
        p.put(GOAWAY, 0, 0, &[&ids[0].0.to_be_bytes()[..], &[0; 4]].concat());
        let h = p.head(&[(":status", "200"), ("x", &ids[0].1)]);
        p.put(HEADERS, END_HEADERS | END_STREAM, ids[0].0, &h);
        old(&l);
        let (a, b) = (wait(a).unwrap(), wait(b).unwrap());
        assert_eq!(format!("{:?}{:?}", a.header("x"), b.header("x")).matches("Some").count(), 1);
        assert_eq!([a.text(), b.text()].concat(), ids[1].1);

        // Refused, unwanted, and broken off.
        let (l, mut p, get) = pair();
        for code in [2u32, 13] {
            let a = get("/c", &[]);
            let (id, ..) = p.request();
            p.put(RESET, 0, id, &code.to_be_bytes());
            if code == 13 {
                old(&l);
            }
            assert_eq!(wait(a).map(|r| r.text()).map_err(|_| ()), if code == 13 { Ok("/c".into()) } else { Err(()) });
        }
        let (l, mut p, get) = pair();
        let (a, b) = (get("/d", &[]), get("/e", &[]));
        let (id, d, _) = p.request();
        p.request();
        let h = p.head(&[(":status", "200")]);
        p.put(HEADERS, END_HEADERS, id, &h);
        p.put(DATA, 0, id, b"half");
        drop(p);
        old(&l);
        let (a, b) = if d == "/d" { (wait(a), wait(b)) } else { (wait(b), wait(a)) };
        assert!(a.is_err());
        assert_eq!(b.unwrap().status, 200);
    }

    #[test]
    fn new_connections() {
        // A server that hangs up on the first request it gets does not get it once more.
        let (_l, mut p, get) = pair();
        let a = get("/pay", b"100");
        p.request();
        drop(p);
        assert!(wait(a).is_err());

        // While the computer slept, everybody has forgotten the connection.
        let (l, mut p, get, c) = open();
        let a = get("/a", &[]);
        let (id, ..) = p.request();
        let h = p.head(&[(":status", "204")]);
        p.put(HEADERS, END_HEADERS | END_STREAM, id, &h);
        wait(a).unwrap();
        let mut st = c.st.lock().unwrap();
        st.heard = Moment(st.heard.0.saturating_sub(Duration::from_secs(100)));
        drop(st);
        let t = Moment::now();
        let a = get("/b", &[]);
        old(&l);
        assert_eq!(wait(a).unwrap().text(), "/b");
        assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    }

    #[test]
    fn long_uploads() {
        let (_l, mut p, get, c) = open();
        let a = get("/up", &[1; 100_000]);
        let (id, ..) = p.request();
        let mut st = c.st.lock().unwrap();
        // It was begun long ago, but goes on.
        let s = st.streams.get_mut(&id).unwrap();
        s.seen = Moment(s.seen.0.saturating_sub(Duration::from_secs(400)));
        s.send += 50_000;
        st.send += 50_000;
        drop(st);
        c.moved.notify_all();
        while p.get().unwrap().1 & END_STREAM == 0 {}
        p.put(PING, 0, 0, b"12345678");
        while p.get().unwrap().0 != PING {}
        let h = p.head(&[(":status", "204")]);
        p.put(HEADERS, END_HEADERS | END_STREAM, id, &h);
        wait(a).unwrap();
    }

    #[test]
    fn nonsense() {
        let bad: [(u8, u8, &[u8]); 7] = [(HEADERS, END_HEADERS, &[0xff; 9]), (CONTINUATION, 0, &[]), (DATA, PADDED, &[200, 1]), (PUSH, END_HEADERS, &[0; 8]), (GOAWAY, 0, &[1]), (HEADERS, PADDED, &[]), (PING, 0, &[0; 9])];
        for (kind, flags, b) in bad {
            let (l, mut p, get) = pair();
            let a = get("/x", &[]);
            let (id, ..) = p.request();
            p.put(kind, flags, id, b);
            old(&l);
            assert_eq!(wait(a).unwrap().text(), "/x");
        }
    }
}
