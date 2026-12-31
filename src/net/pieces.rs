//! Responses that are used while they are still arriving: pages, so that they can ask for what they
//! need and show their beginning before the rest is there.
use super::times::Clock;
use super::{Net, Request, Response, MAX_BODY};
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What has arrived.
pub enum Piece {
    /// Status and headers. Whoever does not want the body in pieces says no.
    Head(Response),
    Body(Vec<u8>),
}
type Taker = Box<dyn FnMut(Piece) -> Took + Send>;

/// What somebody wants to do with a body.
pub enum Took {
    No,
    Pieces,
    /// It can have any size then, and nobody keeps it here.
    File(Box<dyn Sink>),
}
impl From<bool> for Took {
    fn from(yes: bool) -> Took {
        if yes { Took::Pieces } else { Took::No }
    }
}
/// Where a body goes that is saved. Whoever says no does not get the rest.
pub trait Sink: Send {
    /// The headers as the server has sent them.
    fn head(&mut self, r: &Response) -> bool;
    /// `raw`: how much had to be sent for it.
    fn body(&mut self, b: &[u8], raw: usize) -> bool;
    /// Is set when nobody wants the rest any more. What the request was for does not matter from here on.
    fn stop(&self) -> Arc<AtomicBool>;
}
struct Saving {
    to: Box<dyn Sink>,
    un: Unpacker,
    raw: u64,
    /// So many bytes were promised.
    of: Option<u64>,
}

enum State {
    /// The second is for parts of a file, too.
    Waiting(Taker, bool),
    Saving(Saving),
    /// With the size so far.
    Taking(Taker, Unpacker, usize),
    /// It comes as a whole.
    Off,
    /// Something was wrong with the data.
    Bad(String),
}

/// The second tells whether it has no end: then nobody keeps what has been passed on.
pub struct Pieces(Mutex<State>, AtomicBool);
impl std::fmt::Debug for Pieces {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Pieces")
    }
}

impl Pieces {
    /// `f` runs on threads of the network and has to be quick. It gets the head first.
    pub fn new<R: Into<Took>>(mut f: impl FnMut(Piece) -> R + Send + 'static) -> Arc<Pieces> {
        Arc::new(Pieces(Mutex::new(State::Waiting(Box::new(move |p| f(p).into()), false)), AtomicBool::new(false)))
    }
    /// For a request that is there for a file, or a part of one.
    pub fn file(to: impl Sink + 'static) -> Arc<Pieces> {
        let mut to = Some(Box::new(to));
        Arc::new(Pieces(Mutex::new(State::Waiting(Box::new(move |_| to.take().map_or(Took::No, |t| Took::File(t))), true)), AtomicBool::new(false)))
    }
    /// What says that nobody wants the rest of a file that is being saved. `None` if it is something else.
    pub(super) fn stop(&self) -> Option<Arc<AtomicBool>> {
        match &*self.0.lock().unwrap() {
            State::Saving(s) => Some(s.to.stop()),
            State::Bad(_) if self.endless() => Some(Arc::new(AtomicBool::new(true))),
            _ => None,
        }
    }
    /// Whether somebody has taken the beginning. It cannot be asked for again then.
    pub fn begun(&self) -> bool {
        matches!(*self.0.lock().unwrap(), State::Taking(..) | State::Saving(_) | State::Bad(_))
    }
    pub(super) fn head(&self, net: &Net, req: &Request, status: u16, text: &str, headers: &[(String, String)], clock: Clock) {
        let mut s = self.0.lock().unwrap();
        // Redirects and errors come as a whole.
        if !matches!(*s, State::Waiting(_, parts) if status == 200 || parts && status == 206) {
            return;
        }
        let State::Waiting(mut f, _) = std::mem::replace(&mut *s, State::Off) else { return };
        // As extensions have changed them, except for how the body is packed.
        let changed = req.track.as_ref().map(|t| {
            let h = t.over(headers);
            t.head(status, text, &h);
            h
        });
        let enc = headers.iter().find(|h| h.0 == "content-encoding").map_or("", |h| &h.1);
        let Some(un) = Unpacker::new(enc) else { return };
        let mut resp = Response { url: req.url.clone(), status, status_text: text.into(), headers: changed.as_deref().unwrap_or(headers).to_vec(), body: Default::default(), redirected: false, times: Default::default() };
        if !matches!(un, Unpacker::Plain) {
            resp.headers.retain(|(k, _)| k != "content-encoding" && k != "content-length");
        }
        resp.times = clock.done(req, &resp);
        // What the page asks for next needs them.
        net.take_cookies(req, changed.as_deref().unwrap_or(headers));
        let endless = resp.mime() == "text/event-stream";
        match f(Piece::Head(resp)) {
            Took::No => {}
            Took::Pieces => {
                self.1.store(endless, Ordering::Relaxed);
                *s = State::Taking(f, un, 0);
            }
            Took::File(mut to) => {
                let resp = Response { url: req.url.clone(), status, status_text: text.into(), headers: headers.to_vec(), body: Default::default(), redirected: false, times: Default::default() };
                let of = resp.header("content-length").and_then(|n| n.trim().parse().ok()).filter(|_| resp.header("transfer-encoding").is_none());
                self.1.store(true, Ordering::Relaxed);
                *s = if !to.head(&resp) { State::Bad("not wanted".into()) } else { State::Saving(Saving { to, un: if resp.stays_packed() { Unpacker::Plain } else { un }, raw: 0, of }) };
            }
        }
    }
    pub(super) fn body(&self, b: &[u8]) {
        let mut s = self.0.lock().unwrap();
        if let State::Saving(f) = &mut *s {
            f.raw += b.len() as u64;
            let r = match &mut f.un {
                Unpacker::Plain => Ok(f.to.body(b, b.len())),
                un => un.add(b).map(|v| f.to.body(&v, b.len())),
            };
            if let Unpacker::Brotli(w) = &mut f.un {
                // Only what it has in memory is limited here.
                w.get_mut().before = 0;
            }
            if r != Ok(true) {
                *s = State::Bad(r.err().unwrap_or("not wanted".into()));
            }
            return;
        }
        let State::Taking(f, un, n) = &mut *s else { return };
        let r = un.add(b).and_then(|v| {
            *n += v.len();
            if *n > MAX_BODY && !self.endless() { Err("response too large".to_string()) } else { Ok(v) }
        });
        match r {
            Ok(v) if v.is_empty() => {}
            Ok(v) => drop(f(Piece::Body(v))),
            Err(e) => *s = State::Bad(e),
        }
    }
    /// The same for an answer out of another process, where it has been unpacked already.
    pub fn offer(&self, r: Response) -> bool {
        let mut s = self.0.lock().unwrap();
        let State::Waiting(mut f, _) = std::mem::replace(&mut *s, State::Off) else { return false };
        let yes = matches!(f(Piece::Head(r)), Took::Pieces);
        if yes {
            *s = State::Taking(f, Unpacker::Plain, 0);
        }
        yes
    }
    /// The answer of a service worker. Unlike a server's, it can also become a file.
    pub fn start(&self, r: &Response) -> bool {
        let mut s = self.0.lock().unwrap();
        let State::Waiting(mut f, _) = std::mem::replace(&mut *s, State::Off) else { return false };
        *s = match f(Piece::Head(r.clone())) {
            Took::No => return false,
            Took::Pieces => State::Taking(f, Unpacker::Plain, 0),
            Took::File(mut to) => {
                self.1.store(true, Ordering::Relaxed);
                if to.head(r) { State::Saving(Saving { to, un: Unpacker::Plain, raw: 0, of: None }) } else { State::Bad("not wanted".into()) }
            }
        };
        true
    }
    pub fn feed(&self, b: Vec<u8>) {
        let mut s = self.0.lock().unwrap();
        match &mut *s {
            State::Taking(f, ..) => drop(f(Piece::Body(b))),
            State::Saving(f) => {
                f.raw += b.len() as u64;
                if !f.to.body(&b, b.len()) {
                    *s = State::Bad("not wanted".into());
                }
            }
            _ => {}
        }
    }
    pub fn endless(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }
    /// How it went, once everything is there, and how much it was. `None` if nothing has been taken in pieces.
    pub(super) fn end(&self) -> Option<Result<usize, String>> {
        match &*self.0.lock().unwrap() {
            State::Taking(_, _, n) => Some(Ok(*n)),
            State::Saving(s) => Some(if s.of.is_none_or(|n| n == s.raw) { Ok(s.raw as usize) } else { Err("closed too early".into()) }),
            State::Bad(e) => Some(Err(e.clone())),
            _ => None,
        }
    }
}

/// What there is of packed data that has been cut off, which other browsers show as well.
pub(super) fn part(b: &[u8], zlib: bool) -> Result<Vec<u8>, String> {
    Unpacker::Inflate(InflateState::new_boxed(if zlib { DataFormat::Zlib } else { DataFormat::Raw })).add(b)
}

/// Undoes `content-encoding` piece by piece.
enum Unpacker {
    Plain,
    /// The header of the file until it is complete.
    Gzip(Vec<u8>),
    Inflate(Box<InflateState>),
    Brotli(Box<brotli_decompressor::DecompressorWriter<Basket>>),
}
/// Takes `MAX_BODY` bytes in all. Few bytes can become gigabytes, so the end must come while they are unpacked.
#[derive(Default)]
struct Basket {
    now: Vec<u8>,
    before: usize,
}
impl Write for Basket {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.before + self.now.len() + b.len() > MAX_BODY {
            return Err(std::io::Error::other("response too large"));
        }
        self.now.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl Unpacker {
    fn new(enc: &str) -> Option<Unpacker> {
        Some(match enc.trim().to_ascii_lowercase().as_str() {
            "" | "identity" => Unpacker::Plain,
            "gzip" | "x-gzip" => Unpacker::Gzip(vec![]),
            "br" => Unpacker::Brotli(Box::new(brotli_decompressor::DecompressorWriter::new(Basket::default(), 16 << 10))),
            _ => return None,
        })
    }
    fn add(&mut self, b: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            Unpacker::Plain => Ok(b.to_vec()),
            Unpacker::Gzip(have) => {
                have.extend_from_slice(b);
                // A name or a comment in it ends where the file says, which may be never. Real ones are short.
                let Some(at) = super::gzip_start(have)? else { return if have.len() > 128 << 10 { Err("bad gzip header".into()) } else { Ok(vec![]) } };
                let rest = have.split_off(at);
                *self = Unpacker::Inflate(InflateState::new_boxed(DataFormat::Raw));
                self.add(&rest)
            }
            Unpacker::Inflate(st) => {
                let (mut out, mut at, mut b) = (vec![0; b.len() * 4 + 1024], 0, b);
                loop {
                    let r = inflate(st, b, &mut out[at..], MZFlush::None);
                    at += r.bytes_written;
                    b = &b[r.bytes_consumed..];
                    match r.status {
                        Ok(MZStatus::StreamEnd) => break,
                        Err(MZError::Buf) | Ok(_) if at > MAX_BODY => return Err("response too large".into()),
                        Err(MZError::Buf) | Ok(_) if at == out.len() => out.resize(at * 2, 0),
                        Err(MZError::Buf) => break,
                        Ok(_) if b.is_empty() => break,
                        Ok(_) => {}
                        Err(e) => return Err(format!("{e:?}")),
                    }
                }
                out.truncate(at);
                Ok(out)
            }
            Unpacker::Brotli(w) => {
                w.write_all(b).map_err(|e| e.to_string())?;
                let k = w.get_mut();
                k.before += k.now.len();
                Ok(std::mem::take(&mut k.now))
            }
        }
    }
}

/// Text out of bytes that arrive in pieces, which may end within a letter.
#[derive(Default)]
pub struct Utf8(Vec<u8>);
impl Utf8 {
    pub fn add(&mut self, b: Vec<u8>) -> String {
        let b = if self.0.is_empty() {
            b
        } else {
            let mut all = std::mem::take(&mut self.0);
            all.extend(b);
            all
        };
        match String::from_utf8(b) {
            Ok(s) => s,
            Err(e) => {
                let mut b = e.into_bytes();
                // At most three bytes of a letter are here before its last.
                let from = b.len().saturating_sub(3);
                let cut = (from..b.len()).rev().find(|&i| b[i] >= 0xc0).filter(|&i| std::str::from_utf8(&b[i..]).is_err_and(|e| e.error_len().is_none())).unwrap_or(b.len());
                self.0 = b.split_off(cut);
                String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
            }
        }
    }
    /// What is left of a letter that never came to an end.
    pub fn end(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.0)).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacking() {
        let text = (0..9000).map(|i| format!("{} {}, ", i * 7919 % 1000, i / 50)).collect::<String>();
        let z = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
        let gz = [&[0x1f, 0x8b, 8, 8 | 4, 0, 0, 0, 0, 0, 3, 2, 0, b'x', b'y'][..], b"name\0", &z, &[0; 8]].concat();
        for step in [1, 7, 1000, 1 << 20] {
            for (enc, b) in [("gzip", &gz[..]), ("", text.as_bytes())] {
                let mut u = Unpacker::new(enc).unwrap();
                let out: Vec<u8> = b.chunks(step).flat_map(|c| u.add(c).unwrap()).collect();
                assert!(out == text.as_bytes(), "{enc} {step}");
            }
        }
        assert!(Unpacker::new("deflate").is_none());
        assert!(Unpacker::new("gzip").unwrap().add(&[0; 30]).is_err());
        // A name without an end is not kept for ever.
        let mut u = Unpacker::new("gzip").unwrap();
        assert_eq!(u.add(&[0x1f, 0x8b, 8, 8]).unwrap(), b"");
        assert!((0..200).any(|_| u.add(&[b'a'; 1 << 10]).is_err()));
        let mut u = Unpacker::new("br").unwrap();
        assert!((0..200u32).any(|i| u.add(&[(i * 37) as u8; 64]).is_err()));
    }

    #[test]
    fn few_bytes_cannot_fill_the_memory() {
        // 361 bytes that become 400 MB.
        let bomb = include_bytes!("../../tests/bomb.br");
        let mut u = Unpacker::new("br").unwrap();
        assert_eq!(u.add(bomb).unwrap_err(), "response too large");
        let z = miniz_oxide::deflate::compress_to_vec(&vec![0; MAX_BODY + (1 << 20)], 9);
        let gz = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &z].concat();
        assert_eq!(Unpacker::new("gzip").unwrap().add(&gz).unwrap_err(), "response too large");
    }

    #[test]
    fn letters_in_parts() {
        let text = "aé€𝄞z";
        for (raw, want) in [(text.as_bytes().to_vec(), text.to_string()), (b"a\xffb\xe2\x82".to_vec(), "a\u{fffd}b\u{fffd}".into()), (b"\xe2\x28\xf0\x9f".to_vec(), "\u{fffd}(\u{fffd}".into())] {
            for step in 1..=raw.len() {
                let mut u = Utf8::default();
                let mut s: String = raw.chunks(step).map(|c| u.add(c.to_vec())).collect();
                s += &u.end();
                assert_eq!(s, want, "{step}");
            }
        }
    }
}
