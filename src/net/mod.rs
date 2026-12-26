//! Networking: a small HTTP client (1.1 and 2) over rustls with a shared cookie jar and a cache.
//! Requests run on worker threads.
pub mod cache;
pub mod cookies;
mod h2;
mod hpack;
pub mod login;
pub mod pieces;
pub mod tape;
pub mod url;
pub mod ws;

use crate::apart::inside;
use crate::given::{Body, Gone, PIECE};
use cookies::Jar;
use rustls::pki_types::ServerName;
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use crate::util::Moment;
use url::Url;

pub const USER_AGENT: &str = concat!("Mozilla/5.0 (X11; Linux x86_64) Graviton/", env!("CARGO_PKG_VERSION"));
const MAX_PER_HOST: usize = 6;
const WORKERS: usize = 24;
/// How many of them unpack answers and read files at the same time.
const BUSY: usize = 4;
const MAX_BODY: usize = 128 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Document,
    Script,
    Style,
    Image,
    Font,
    Media,
    Fetch,
    /// The document of a frame.
    Frame,
}

/// Whether an answer that has been kept will do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kept {
    /// As long as the server has said.
    #[default]
    Fresh,
    /// Even after that, if it is not too old: for going back to a page.
    Recent,
    /// Only if the server says that it is still right.
    Checked,
    Never,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub url: Url,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
    /// Hears how much of that has gone out.
    pub gone: Option<Gone>,
    pub kind: Kind,
    /// Document that initiated the request; drives Referer, Origin and blocking.
    pub initiator: Option<Url>,
    pub cors: bool,
    pub credentials: bool,
    pub follow: bool,
    pub kept: Kept,
    /// Nothing waits for it, neither the first picture nor the parser.
    pub late: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Gets the body while it arrives. The answer may have none then.
    pub pieces: Option<Arc<pieces::Pieces>>,
    /// For pages: takes the place of the one before in the history.
    pub replace: bool,
    /// The site that the process belongs to that asks for this. It gets nothing that others have
    /// given the browser, whatever it says about itself.
    pub bound: Option<Arc<str>>,
    /// Gets the request for a page as soon as it leads to another site than that.
    pub away: Option<Away>,
    /// Asks the user if the server wants a login.
    pub asks: Option<login::Asker>,
}
#[derive(Clone)]
pub struct Away(pub Arc<dyn Fn(Request) + Send + Sync>);
impl std::fmt::Debug for Away {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Away")
    }
}

/// Which cookies the process of the site `bound` gets for an address of `site`: its own, or those that
/// others have as a part of it. `part` is what it asks for, and `from` the site of the page that does.
pub fn kept_apart(part: String, site: &str, bound: Option<&str>, from: Option<&str>) -> String {
    match bound {
        // Those of others only if the user wants that, see `strict_third_party`.
        Some(b) if site != b && part != b && !(part.is_empty() && from == Some(b)) => b.into(),
        _ => part,
    }
}

impl Request {
    pub fn get(url: Url, kind: Kind, initiator: Option<Url>) -> Self {
        Request { url, method: "GET".into(), headers: vec![], body: Body::default(), gone: None, kind, initiator, cors: false, credentials: true, follow: true, kept: Kept::Fresh, late: false, cancel: None, pieces: None, replace: false, bound: None, away: None, asks: None }
    }
    /// How soon it is needed, in the words of RFC 9218.
    fn urgency(&self) -> &'static str {
        match self.kind {
            Kind::Document | Kind::Frame => "u=0, i",
            Kind::Style if self.late => "u=5",
            Kind::Script if self.late => "u=3",
            Kind::Style | Kind::Font => "u=0",
            Kind::Script => "u=1",
            Kind::Fetch => "u=1, i",
            Kind::Image => "u=3, i",
            Kind::Media => "u=3, i",
        }
    }
    /// How long the server may think about it. Some pages, and most of what scripts wait for on purpose, take
    /// their time. That the server is not there any more is found out in other ways.
    fn patience(&self) -> Duration {
        // A file can go on where it has stopped.
        if self.pieces.as_ref().is_some_and(|p| p.stop().is_some()) {
            return Duration::from_secs(30);
        }
        Duration::from_secs(if matches!(self.kind, Kind::Document | Kind::Frame | Kind::Fetch) { 300 } else { 60 })
    }
    fn cancelled(&self) -> bool {
        self.stop().is_some_and(|c| c.load(Ordering::Relaxed))
    }
    fn stop(&self) -> Option<Arc<AtomicBool>> {
        self.pieces.as_ref().and_then(|p| p.stop()).or_else(|| self.cancel.clone())
    }
    fn endless(&self) -> bool {
        self.pieces.as_ref().is_some_and(|p| p.endless())
    }
    /// Whether it can still be sent once more.
    fn again(&self) -> bool {
        !self.pieces.as_ref().is_some_and(|p| p.begun())
    }
    /// The site whose cookies of others this deals with: what a frame gets to remember is kept apart
    /// for every site it is part of. Empty for the usual cookies.
    fn part(&self) -> String {
        let Some(i) = &self.initiator else { return self.apart(String::new()) };
        let top = i.around.top.as_ref().map(|t| t.to_string()).or_else(|| (self.kind == Kind::Frame).then(|| i.site()));
        let part = top.filter(|t| *t != self.url.site()).unwrap_or_default();
        self.apart(part)
    }
    fn apart(&self, part: String) -> String {
        if self.kind == Kind::Document || self.bound.is_none() {
            return part;
        }
        let from = self.initiator.as_ref().map(|i| i.site()).filter(|_| self.kind != Kind::Frame);
        kept_apart(part, &self.url.site(), self.bound.as_deref(), from.as_deref())
    }
    /// Whether the user does not want cookies to go along.
    fn stranger(&self) -> bool {
        self.initiator.as_ref().is_some_and(|i| i.site() != self.url.site()) && !matches!(self.kind, Kind::Document | Kind::Frame)
    }
    /// For the `SameSite` rules of cookies.
    fn reach(&self) -> cookies::Reach {
        match &self.initiator {
            Some(i) if i.around.origin.as_deref() == Some("null") => cookies::Reach::Any,
            Some(_) if !self.part().is_empty() => cookies::Reach::Any,
            Some(i) if i.scheme != "graviton" && i.site() != self.url.site() => if self.kind == Kind::Document && matches!(self.method.as_str(), "GET" | "HEAD") { cookies::Reach::Link } else { cookies::Reach::Any },
            _ => cookies::Reach::Same,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub url: Url,
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body: Arc<Vec<u8>>,
    pub redirected: bool,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn mime(&self) -> String {
        self.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase()
    }
    /// Whether it is meant to be saved instead of shown.
    pub fn attached(&self) -> bool {
        self.header("content-disposition").is_some_and(|d| d.trim_start().to_ascii_lowercase().starts_with("attachment"))
    }
    /// The same, or there is nothing that could show it.
    /// Whether it is a packed file that is said to be packed for the way, too. People want the file, and
    /// some servers say so about files that are packed only once.
    pub fn stays_packed(&self) -> bool {
        let n = self.file_name("").to_ascii_lowercase();
        let gz = ["application/gzip", "application/x-gzip", "application/x-gtar", "application/x-tgz", "application/x-compressed-tar"].contains(&&*self.mime()) || [".gz", ".tgz", ".svgz"].iter().any(|e| n.ends_with(e));
        gz && self.header("content-encoding").is_some_and(|e| matches!(e.trim().to_ascii_lowercase().as_str(), "gzip" | "x-gzip"))
    }
    pub fn for_saving(&self) -> bool {
        let m = self.mime();
        // Films only in what can be read here.
        let film = ["video/", "audio/"].iter().any(|t| m.starts_with(t)) && crate::media::mime(&m).is_some();
        let shown = m.is_empty() || film || ["text/", "image/"].iter().any(|t| m.starts_with(t)) || m.ends_with("xml") || m.ends_with("json") || m == "application/javascript";
        self.attached() || !shown
    }
    /// What it is called when it is saved: as the server says, or else as `wish`, or else like its address.
    pub fn file_name(&self, wish: &str) -> String {
        let p = params(self.header("content-disposition").unwrap_or(""));
        let named = |k: &str| p.iter().find(|p| p.0 == k).map(|p| p.1.as_str()).filter(|v| !v.trim().is_empty());
        let plain = |v: &str| String::from_utf8(url::percent_decode(v)).unwrap_or_else(|_| v.into());
        let long = named("filename*").and_then(|v| {
            let mut l = v.splitn(3, '\'');
            let (set, _, name) = (l.next()?, l.next()?, url::percent_decode(l.next()?));
            Some(if set.eq_ignore_ascii_case("iso-8859-1") { name.iter().map(|b| *b as char).collect() } else { String::from_utf8_lossy(&name).into_owned() })
        });
        if let Some(n) = long.or_else(|| named("filename").map(plain)).or_else(|| Some(wish.to_string()).filter(|w| !w.trim().is_empty())) {
            return file_name(&n);
        }
        let last = if self.url.opaque { "" } else { self.url.path.rsplit('/').next().unwrap_or("") };
        let n = file_name(&plain(last));
        if n.contains('.') { n } else { n + ending(&self.mime()) }
    }
    pub fn text(&self) -> String {
        decode_text(&self.body, self.header("content-type"))
    }
    /// The same, without a copy if nobody else has the body.
    pub fn into_text(mut self) -> String {
        let marked = |b: &[u8]| [&[0xef, 0xbb, 0xbf][..], &[0xff, 0xfe], &[0xfe, 0xff]].iter().any(|m| b.starts_with(m));
        match Arc::try_unwrap(std::mem::take(&mut self.body)) {
            Ok(b) if !marked(&b) => String::from_utf8(b).unwrap_or_else(|e| decode_text(e.as_bytes(), self.header("content-type"))),
            Ok(b) => decode_text(&b, self.header("content-type")),
            Err(b) => decode_text(&b, self.header("content-type")),
        }
    }
}

/// The encoding that a text claims to have, in lower case: from the server, else from a `<meta>` in its first part.
pub fn charset(b: &[u8], content_type: Option<&str>) -> Option<String> {
    let after = |s: &str| {
        let s = s.split_once("charset")?.1.trim_start().strip_prefix('=')?.trim_start();
        let s: String = s.trim_start_matches(['"', '\'']).chars().take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | ';' | '>' | '/' | ',')).collect();
        // There are servers that say `none` or worse.
        Some(s).filter(|s| s.starts_with("utf") || old_name(s).is_some())
    };
    if let Some(c) = content_type.and_then(|t| after(&t.to_ascii_lowercase())) {
        return Some(c);
    }
    let head = String::from_utf8_lossy(&b[..b.len().min(8 << 10)]).to_ascii_lowercase();
    let mut rest = &head[..];
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        if rest.starts_with("<body") {
            break;
        }
        let end = if rest.starts_with("<!--") { "-->" } else { ">" };
        let n = rest.find(end).map_or(rest.len(), |e| e + end.len());
        if rest.starts_with("<meta") {
            if let Some(c) = after(&rest[..n]) {
                return Some(c);
            }
        }
        rest = &rest[n..];
    }
    None
}
/// The name that the C library has for an encoding. `None` for UTF-8 and for what is not known.
fn old_name(c: &str) -> Option<String> {
    let c = c.trim_start_matches("x-").replace('_', "-");
    let digits = |p: &str| c.strip_prefix(p).filter(|n| n.len() < 5 && n.bytes().all(|b| b.is_ascii_digit()));
    Some(match c.as_str() {
        "iso-8859-1" | "iso8859-1" | "latin1" | "l1" | "us-ascii" | "ascii" => "CP1252".into(),
        "iso-8859-9" | "iso8859-9" | "latin5" => "CP1254".into(),
        "iso-8859-11" | "tis-620" => "CP874".into(),
        "latin2" => "ISO-8859-2".into(),
        "gb2312" | "gbk" | "gb18030" | "chinese" | "cp936" => "GB18030".into(),
        "big5" | "big5-hkscs" | "cn-big5" => "BIG5-HKSCS".into(),
        "shift-jis" | "sjis" | "ms-kanji" | "windows-31j" | "cp932" => "CP932".into(),
        "euc-jp" => "EUC-JP-MS".into(),
        "iso-2022-jp" => "ISO-2022-JP".into(),
        "euc-kr" | "ks-c-5601-1987" | "ksc5601" | "korean" | "windows-949" => "CP949".into(),
        "koi8-r" | "koi8" | "koi" => "KOI8-R".into(),
        "koi8-u" | "koi8-ru" => "KOI8-U".into(),
        "ibm866" | "cp866" => "CP866".into(),
        "macintosh" | "mac" | "mac-roman" => "MACINTOSH".into(),
        "mac-cyrillic" => "MAC-CYRILLIC".into(),
        "utf-16" | "utf-16le" => "UTF-16LE".into(),
        "utf-16be" => "UTF-16BE".into(),
        _ => match (digits("windows-").or(digits("cp")), digits("iso-8859-").or(digits("iso8859-"))) {
            (Some(n), _) => format!("CP{n}"),
            (_, Some(n)) => format!("ISO-8859-{n}"),
            _ => return None,
        },
    })
}
/// The parameters of a header like `content-disposition`, with small names.
fn params(h: &str) -> Vec<(String, String)> {
    let (mut l, mut c) = (vec![], h.chars().peekable());
    while c.peek().is_some() {
        let mut k = String::new();
        while let Some(x) = c.next_if(|x| !matches!(x, ';' | '=')) {
            k.push(x);
        }
        let mut v = String::new();
        if c.next() == Some('=') {
            while c.next_if(|x| x.is_whitespace()).is_some() {}
            if c.next_if_eq(&'"').is_some() {
                while let Some(x) = c.next().filter(|x| *x != '"') {
                    v.extend(if x == '\\' { c.next() } else { Some(x) });
                }
            }
            while let Some(x) = c.next_if(|x| *x != ';') {
                v.push(x);
            }
            c.next();
        }
        l.push((k.trim().to_ascii_lowercase(), v.trim().into()));
    }
    l
}

/// A name for a file out of one that a server or a page has chosen: no folders, not hidden, not too long.
pub fn file_name(name: &str) -> String {
    // Marks that turn the letters around make a program look like a picture.
    let odd = |c: char| c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let n = name.split(['/', '\\']).filter(|p| !matches!(*p, "" | "." | "..")).collect::<Vec<_>>().join("_");
    let n: String = n.chars().filter(|c| !odd(*c)).collect();
    let n = n.trim_start_matches(|c: char| c == '.' || c.is_whitespace()).trim_end();
    let (stem, end) = n.rfind('.').filter(|i| n.len() - i < 20).map_or((n, ""), |i| n.split_at(i));
    // Room for a number in case there is one with this name already.
    let mut to = stem.len().min(240 - end.len());
    while !stem.is_char_boundary(to) {
        to -= 1;
    }
    if n.is_empty() { "download".into() } else { format!("{}{end}", &stem[..to]) }
}
/// What the names of files of a type end with, for the usual ones.
pub fn ending(mime: &str) -> &'static str {
    const ALL: [(&str, &str); 17] = [
        ("application/pdf", ".pdf"), ("application/zip", ".zip"), ("application/json", ".json"), ("application/gzip", ".gz"), ("application/xml", ".xml"), ("text/xml", ".xml"), ("text/csv", ".csv"),
        ("text/plain", ".txt"), ("text/html", ".html"), ("image/png", ".png"), ("image/jpeg", ".jpg"), ("image/webp", ".webp"), ("image/gif", ".gif"), ("image/svg+xml", ".svg"),
        ("video/mp4", ".mp4"), ("video/webm", ".webm"), ("audio/mpeg", ".mp3"),
    ];
    let m = mime.split(';').next().unwrap_or("").trim();
    ALL.iter().find(|e| m.eq_ignore_ascii_case(e.0)).map_or("", |e| e.1)
}

/// Whether a text that starts like this may be something other than UTF-8.
pub fn old_charset(b: &[u8], content_type: Option<&str>) -> bool {
    b.starts_with(&[0xff, 0xfe]) || b.starts_with(&[0xfe, 0xff]) || charset(b, content_type).and_then(|c| old_name(&c)).is_some()
}
/// Whether a page is in an old encoding without saying so: the first letter beyond ASCII is none in UTF-8.
/// `None` as long as there is no such letter.
pub fn unsaid(b: &[u8]) -> Option<bool> {
    let r = &b[b.iter().position(|c| !c.is_ascii())?..];
    match std::str::from_utf8(&r[..r.len().min(4)]) {
        Err(e) if e.valid_up_to() == 0 => e.error_len().map(|_| true),
        _ => Some(false),
    }
}

/// A byte order mark comes first, then what the server and the text itself say.
pub fn decode_text(b: &[u8], content_type: Option<&str>) -> String {
    if let Some(r) = b.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(r).into_owned();
    }
    if b.starts_with(&[0xff, 0xfe]) || b.starts_with(&[0xfe, 0xff]) {
        let le = b[0] == 0xff;
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        return String::from_utf16_lossy(&u);
    }
    let said = charset(b, content_type);
    let old = match &said {
        Some(c) => old_name(c),
        None => (content_type.is_none_or(|t| t.contains("html")) && unsaid(b) != Some(false)).then(|| "CP1252".into()),
    };
    // UTF-16 only if the server says so: what a page says about itself can be read without it.
    match old.filter(|o| !o.starts_with("UTF-16") || charset(&[], content_type).is_some()) {
        Some(o) if o != "CP1252" => {
            // Many pages are in UTF-8 whatever they say.
            if !o.starts_with("UTF-16") && !o.starts_with("ISO-2022") && !b.is_ascii() && std::str::from_utf8(b).is_ok() {
                return String::from_utf8_lossy(b).into_owned();
            }
            if let Some(s) = crate::util::recode(b, &o) {
                return s;
            }
        }
        Some(_) if std::str::from_utf8(b).is_err() => return latin(b),
        _ => {}
    }
    String::from_utf8_lossy(b).into_owned()
}
/// The same if it is known to be in that encoding, for scripts and for a page in parts.
pub fn decode_as(b: &[u8], label: &str) -> Option<String> {
    if label == "x-user-defined" {
        // Scripts read bytes like that.
        return Some(b.iter().map(|&c| char::from_u32(if c < 0x80 { c as u32 } else { 0xf700 + c as u32 }).unwrap()).collect());
    }
    let n = old_name(label)?;
    if n == "CP1252" { Some(latin(b)) } else { crate::util::recode(b, &n) }
}
/// Text in windows-1252, which is what pages mean by ISO 8859-1.
pub fn latin(b: &[u8]) -> String {
    const HI: [u16; 32] = [
        0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039, 0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x2dc, 0x2122, 0x161, 0x203a,
        0x153, 0x9d, 0x17e, 0x178,
    ];
    b.iter().map(|&c| if (0x80..0xa0).contains(&c) { char::from_u32(HI[c as usize - 0x80] as u32).unwrap() } else { c as char }).collect()
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(b),
            // Many servers drop TCP without close_notify; treat it as EOF.
            Stream::Tls(s) => match s.read(b) {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(0),
                r => r,
            },
        }
    }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(b),
            Stream::Tls(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// A connection over HTTP/1.1.
struct Wire {
    s: Stream,
    /// Whether an answer is still wanted, and how long the server may be silent.
    cancel: Option<Arc<AtomicBool>>,
    patience: Duration,
    /// Something has come since the last request.
    heard: bool,
}
impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let since = Instant::now();
        loop {
            match self.s.read(b) {
                // Nothing for the moment, see `plain`.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err(io::Error::other("aborted"));
                    }
                    if since.elapsed() > self.patience {
                        return Err(io::Error::other("timed out"));
                    }
                }
                r => {
                    self.heard |= matches!(r, Ok(1..));
                    return r;
                }
            }
        }
    }
}
impl Wire {
    /// Sends something.
    fn put(&mut self, mut b: &[u8]) -> io::Result<()> {
        let mut since = Instant::now();
        loop {
            match if b.is_empty() { self.s.flush().map(|_| 0) } else { self.s.write(b) } {
                Ok(0) if b.is_empty() => return Ok(()),
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => (b, since) = (&b[n..], Instant::now()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                        return Err(io::Error::other("aborted"));
                    }
                    if since.elapsed() > Duration::from_secs(30) {
                        return Err(io::Error::other("timed out"));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
    /// Sends the body of a request from `at` on.
    fn pass(&mut self, req: &Request, mut at: u64) -> io::Result<()> {
        if at < req.body.len() {
            little_ahead(self.sock());
        }
        let mut b = Vec::with_capacity(if at < req.body.len() { PIECE } else { 0 });
        while at < req.body.len() {
            if req.cancelled() {
                return Err(io::Error::other("aborted"));
            }
            b.clear();
            req.body.read(at, PIECE, &mut b)?;
            self.put(&b)?;
            at += b.len() as u64;
            req.gone.iter().for_each(|g| g.tell(at));
        }
        Ok(())
    }
    fn sock(&self) -> &TcpStream {
        match &self.s {
            Stream::Plain(s) => s,
            Stream::Tls(s) => &s.sock,
        }
    }
}

type Conn = BufReader<Wire>;
pub type Callback = Box<dyn FnOnce(Result<Response, String>) + Send>;

/// A response as it came over the wire.
#[derive(Default)]
struct Raw {
    status: u16,
    text: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct Job {
    req: Request,
    done: Callback,
    /// Origin that it goes to.
    key: String,
    /// The answer, if it only has to be unpacked and handed over.
    got: Option<Result<Raw, String>>,
    /// The cache has it: no connection is needed.
    local: bool,
    /// What the cache has, if the server must be asked whether it is still right.
    old: Option<cache::Entry>,
    hops: u8,
    tries: u8,
    /// The login that went along, see `login.rs`.
    login: Option<String>,
}

/// How to talk to a server.
#[derive(Clone, Default)]
enum Way {
    /// Nobody has asked yet.
    #[default]
    New,
    /// The first connection is being made; it will tell.
    Trying,
    /// HTTP/1.1: one request at a time on each connection.
    One,
    Two(Arc<h2::H2>),
    /// A recording that is as fast as a real line.
    Tape,
}

#[derive(Default)]
struct Host {
    way: Way,
    /// Requests under way.
    active: usize,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    hosts: HashMap<String, Host>,
    workers: usize,
    idle: usize,
    /// Workers that do not wait for a server but have something to compute.
    busy: usize,
}
impl Job {
    /// Whether no server is needed any more.
    fn here(&self) -> bool {
        self.got.is_some() || self.local
    }
}
impl Queue {
    /// Whether a job can go ahead now.
    fn ready(&self, j: &Job) -> bool {
        j.here() && self.busy < BUSY
            || !j.here()
            && self.hosts.get(&j.key).is_none_or(|h| match &h.way {
                Way::New => true,
                Way::Trying => false,
                Way::One => h.active < MAX_PER_HOST,
                Way::Two(c) => c.room(h.active),
                Way::Tape => h.active < 100,
            })
    }
    fn end(&mut self, key: &str) {
        if let Some(h) = self.hosts.get_mut(key) {
            h.active = h.active.saturating_sub(1);
        }
    }
}

/// A body as it came over the wire, with its `content-encoding`.
type Packed = (Arc<Vec<u8>>, String);

/// Decides whether a request may go out. Installed by the browser's blocker.
pub type Filter = Box<dyn Fn(&Url, Kind, Option<&Url>) -> Verdict + Send + Sync>;
/// The answer to a request that the blocker stopped.
pub const BLOCKED: &str = "blocked by Graviton";
/// What the content blocker says about a request.
pub enum Verdict {
    Pass,
    Block,
    /// Not sent, but answered with this type and content, so that the page goes on.
    Give(&'static str, &'static [u8]),
}

/// A request that is under way or has failed, for reports.
struct Trail {
    id: u64,
    at: Instant,
    /// Origin of the page that asked.
    from: String,
    what: String,
    /// How long it took and what went wrong.
    end: Option<(u64, String)>,
}

pub struct Net {
    trail: Mutex<(u64, VecDeque<Trail>)>,
    queue: Mutex<Queue>,
    wake: Condvar,
    idle: Mutex<HashMap<String, Vec<(Conn, Moment)>>>,
    pub jar: Mutex<Jar>,
    pub cache: cache::Cache,
    /// How to encrypt; the second is only for HTTP/1.1.
    tls: OnceLock<[Arc<rustls::ClientConfig>; 2]>,
    pub filter: RwLock<Option<Filter>>,
    pub strict_third_party: AtomicBool,
    pub bytes_in: AtomicU64,
    pub logins: login::Logins,
}

pub fn net() -> &'static Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(Net::new)
}

/// `GRAVITON_LOG=net` prints every finished request.
fn log_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("GRAVITON_LOG").is_ok_and(|v| v.contains("net")))
}

impl Net {
    fn tls(&self, old: bool) -> Arc<rustls::ClientConfig> {
        self.tls.get_or_init(|| tls_for(webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect()))[old as usize].clone()
    }

    fn new() -> Net {
        Net {
            trail: Default::default(),
            queue: Default::default(),
            wake: Condvar::new(),
            idle: Default::default(),
            jar: Default::default(),
            cache: Default::default(),
            tls: OnceLock::new(),
            filter: RwLock::new(None),
            strict_third_party: AtomicBool::new(true),
            bytes_in: AtomicU64::new(0),
            logins: Default::default(),
        }
    }

    /// Queues a request; `done` runs on a worker thread.
    pub fn fetch(&'static self, mut req: Request, done: impl FnOnce(Result<Response, String>) + Send + 'static) {
        if req.url.scheme == "data" {
            return done(data_url(&req.url));
        }
        if let Some(t) = inside::me() {
            return t.fetch(req, Box::new(done));
        }
        let id = self.begin(&req);
        let done = move |r: Result<Response, String>| {
            self.note_end(id, &r);
            done(r)
        };
        let done: Box<dyn FnOnce(Result<Response, String>) + Send> = if log_enabled() {
            static START: OnceLock<Instant> = OnceLock::new();
            let at = START.get_or_init(Instant::now).elapsed().as_millis();
            let (t, what) = (Instant::now(), format!("{at:>5}  {} {:.110}", req.method, req.url.to_string()));
            Box::new(move |r| {
                match &r {
                    Ok(r) => eprintln!("net {:>5} ms  {} {:>7} B  {what}", t.elapsed().as_millis(), r.status, r.body.len()),
                    Err(e) => eprintln!("net {:>5} ms  {e}  {what}", t.elapsed().as_millis()),
                }
                done(r)
            })
        } else {
            Box::new(done)
        };
        // Recordings have bodies as a whole.
        req.pieces.take_if(|_| tape::tape().is_some_and(|t| !t.plays()));
        let key = req.url.origin();
        let local = self.cache.has_fresh(&req);
        self.push(Job { req, done, key, got: None, local, old: None, hops: 0, tries: 0, login: None }, false);
    }

    /// Connects to a server that a page is about to need, unless it is one that is blocked anyway.
    pub fn warm(&'static self, u: Url, page: &Url) {
        if let Some(t) = inside::me() {
            return t.warm(u, page);
        }
        let blocked = |k| !matches!(self.verdict(&u, k, Some(page)), Verdict::Pass);
        let key = u.origin();
        if !u.is_http() || [Kind::Script, Kind::Image, Kind::Fetch].into_iter().any(blocked) || self.queue.lock().unwrap().hosts.get(&key).is_some_and(|h| !matches!(h.way, Way::New)) {
            return;
        }
        let mut req = Request::get(u, Kind::Fetch, Some(page.clone()));
        req.method = "CONNECT".into();
        self.push(Job { req, done: Box::new(|_| ()), key, got: None, local: false, old: None, hops: 0, tries: 0, login: None }, false);
    }

    fn begin(&self, req: &Request) -> u64 {
        let mut t = self.trail.lock().unwrap();
        t.0 += 1;
        let id = t.0;
        if t.1.len() >= 200 {
            // Old failures go first; what hangs is of more interest.
            let i = t.1.iter().position(|t| t.end.is_some()).unwrap_or(0);
            t.1.remove(i);
        }
        let from = req.initiator.as_ref().unwrap_or(&req.url).origin();
        t.1.push_back(Trail { id, at: Instant::now(), from, what: format!("{} {}", req.method, req.url.discreet()), end: None });
        id
    }
    fn note_end(&self, id: u64, r: &Result<Response, String>) {
        let mut t = self.trail.lock().unwrap();
        let Some(i) = t.1.iter().rposition(|t| t.id == id) else { return };
        let why = match r {
            Ok(r) if r.status < 400 => {
                t.1.remove(i);
                return;
            }
            Ok(r) => r.status.to_string(),
            Err(e) => e.clone(),
        };
        let ms = t.1[i].at.elapsed().as_millis() as u64;
        t.1[i].end = Some((ms, why));
    }
    /// The requests of pages from `origin` that failed or have no answer yet, a line for each.
    pub fn trouble(&self, origin: &str) -> Vec<String> {
        if let Some(t) = inside::me() {
            return t.trouble(origin);
        }
        let t = self.trail.lock().unwrap();
        let line = |t: &Trail| match &t.end {
            Some((ms, why)) => format!("{why}  {}  ({ms} ms)", t.what),
            None => format!("no answer for {} s  {}", t.at.elapsed().as_secs(), t.what),
        };
        t.1.iter().filter(|t| t.from == origin).map(line).collect()
    }

    fn push(&'static self, job: Job, first: bool) {
        let mut q = self.queue.lock().unwrap();
        // Documents, styles and scripts jump ahead of images.
        if first {
            q.jobs.push_front(job);
        } else if matches!(job.req.kind, Kind::Image) {
            q.jobs.push_back(job);
        } else {
            let at = q.jobs.iter().position(|j| matches!(j.req.kind, Kind::Image)).unwrap_or(q.jobs.len());
            q.jobs.insert(at, job);
        }
        self.staff(&mut q);
    }

    /// Sees to it that there are enough workers for what can be done.
    fn staff(&'static self, q: &mut Queue) {
        let mut room = BUSY.saturating_sub(q.busy);
        let ready = q.jobs.iter().filter(|j| {
            let ok = q.ready(j) && (!j.here() || room > 0);
            room -= (ok && j.here()) as usize;
            ok
        }).take(WORKERS).count();
        (0..ready.min(q.idle)).for_each(|_| self.wake.notify_one());
        for _ in q.idle..ready {
            if q.workers >= WORKERS || std::thread::Builder::new().name("net".into()).stack_size(512 << 10).spawn(move || self.worker()).is_err() {
                break;
            }
            q.workers += 1;
        }
    }

    /// Has the queue looked at again after something has changed.
    fn stir(&'static self) {
        self.staff(&mut self.queue.lock().unwrap());
    }

    pub fn fetch_blocking(&'static self, req: Request) -> Result<Response, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.fetch(req, move |r| {
            let _ = tx.send(r);
        });
        rx.recv().map_err(|e| e.to_string())?
    }

    fn worker(&'static self) {
        let mut q = self.queue.lock().unwrap();
        loop {
            let next = q.jobs.iter().enumerate().filter(|(_, j)| q.ready(j)).min_by_key(|(i, j)| (j.req.urgency(), *i)).map(|j| j.0);
            if let Some(i) = next {
                let job = q.jobs.remove(i).unwrap();
                let here = job.here();
                q.busy += here as usize;
                let way = if here {
                    None
                } else {
                    let h = q.hosts.entry(job.key.clone()).or_default();
                    h.active += 1;
                    if matches!(h.way, Way::New) {
                        h.way = if job.req.url.scheme == "https" { Way::Trying } else { Way::One };
                    }
                    Some(h.way.clone())
                };
                drop(q);
                let _ = guard(|| {
                    self.work(job, way);
                    Ok(())
                });
                q = self.queue.lock().unwrap();
                q.busy -= here as usize;
            } else {
                q.idle += 1;
                // One stays longer, and looks after the connections when it goes.
                let long = if q.idle > 1 { 3 } else { 20 };
                let (g, t) = self.wake.wait_timeout(q, Duration::from_secs(long)).unwrap();
                q = g;
                q.idle -= 1;
                if t.timed_out() && !q.jobs.iter().any(|j| q.ready(j)) {
                    q.workers -= 1;
                    self.idle.lock().unwrap().retain(|_, v| {
                        v.retain(|(_, t)| t.elapsed() < Duration::from_secs(20));
                        !v.is_empty()
                    });
                    return;
                }
            }
        }
    }

    /// Takes a job one step further. `way` is how to reach its server, if it has to.
    fn work(&'static self, mut job: Job, way: Option<Way>) {
        if let Some(got) = job.got.take() {
            if let (Some(t), Ok(raw)) = (tape::tape(), &got) {
                t.record(&job, raw);
            }
            let r = got.and_then(|raw| guard(|| self.finish(&job.req, raw)));
            return match r {
                Ok((resp, packed)) => self.answer(job, resp, packed),
                Err(e) => (job.done)(Err(e)),
            };
        }
        let trying = matches!(way, Some(Way::Trying));
        if let Some(r) = guard(|| Ok(self.settle(&mut job))).unwrap_or_else(|e| Some(Err(e))) {
            if way.is_some() {
                self.release(&job.key, trying.then_some(Way::New));
            }
            return (job.done)(r.map(|r| Response { redirected: job.hops > 0, ..r }));
        }
        if let Some(t) = tape::tape().filter(|t| t.plays() && way.is_some()) {
            return t.play(self, job, trying);
        }
        job.login = self.logins.of(&job.req);
        let mut conn = None;
        let way = match way {
            // The cache has let it go in the meantime.
            None => {
                job.local = false;
                return self.push(job, true);
            }
            Some(Way::Trying) => match guard(|| self.connect(&job.req.url, false)).and_then(|(s, tls)| self.link(&job.key, s, tls)) {
                Ok((way, c)) => {
                    conn = c;
                    let mut q = self.queue.lock().unwrap();
                    q.hosts.entry(job.key.clone()).or_default().way = way.clone();
                    self.staff(&mut q);
                    way
                }
                Err(e) => {
                    // The others would only find out the same.
                    let mut q = self.queue.lock().unwrap();
                    let (same, rest) = std::mem::take(&mut q.jobs).into_iter().partition(|j| j.key == job.key && !j.local && j.got.is_none());
                    q.jobs = rest;
                    drop(q);
                    self.release(&job.key, Some(Way::New));
                    let same: VecDeque<Job> = same;
                    return std::iter::once(job).chain(same).for_each(|j| (j.done)(Err(e.clone())));
                }
            },
            Some(w) => w,
        };
        if job.req.method == "CONNECT" {
            if let Some(c) = conn {
                self.idle.lock().unwrap().entry(job.key.clone()).or_default().push((c, Moment::now()));
            }
            self.release(&job.key, None);
            return (job.done)(Err("nothing was asked for".into()));
        }
        if let Way::Two(c) = way {
            let head = self.fields(&job);
            if let Err(job) = c.send(self, job, &head) {
                self.gone(&job.key, &c);
                self.release(&job.key, None);
                self.push(*job, true);
            }
            return;
        }
        let r = guard(|| self.exchange(&job, conn));
        self.release(&job.key, None);
        job.got = Some(r);
        self.work(job, None)
    }

    /// Hands over a response, or follows it to another address.
    fn answer(&'static self, mut job: Job, resp: Response, packed: Option<Packed>) {
        if let Some(e) = job.old.take().filter(|_| resp.status == 304) {
            let r = guard(|| self.cache.renew(&job.req, e, &resp).open());
            // It may have been kept with another fragment.
            let url = job.req.url.clone();
            return (job.done)(r.map(|r| Response { redirected: job.hops > 0, url, ..r }));
        }
        if (200..400).contains(&resp.status) && !matches!(job.req.method.as_str(), "GET" | "HEAD" | "OPTIONS") {
            self.cache.changed(&job.req);
        }
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) && job.req.follow {
            if let Some(next) = resp.header("location").filter(|l| !l.is_empty()).and_then(|l| job.req.url.join(l)) {
                let req = &mut job.req;
                if job.hops >= 20 {
                    return (job.done)(Err("too many redirects".into()));
                }
                if resp.status == 303 && req.method != "HEAD" || (resp.status <= 302 && req.method == "POST") {
                    req.method = "GET".into();
                    req.body.clear();
                    req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
                }
                if next.origin() != req.url.origin() {
                    req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                }
                let frag = req.url.fragment.take();
                req.url = next;
                if req.url.fragment.is_none() {
                    req.url.fragment = frag;
                }
                if let Some(a) = job.req.away.take_if(|_| job.req.url.is_http() && job.req.bound.as_deref() != Some(&job.req.url.site())) {
                    a.0(job.req);
                    return (job.done)(Err(crate::apart::ELSEWHERE.into()));
                }
                job.hops += 1;
                job.tries = 0;
                job.key = job.req.url.origin();
                job.local = self.cache.has_fresh(&job.req);
                return self.push(job, true);
            }
        }
        if let Some((job, resp)) = self.log_in(job, resp) {
            self.done(job, resp, packed);
        }
    }

    /// The end of a job.
    fn done(&'static self, job: Job, mut resp: Response, packed: Option<Packed>) {
        resp.redirected = job.hops > 0;
        if !job.req.endless() {
            self.cache.put(&job.req, &resp, packed);
        }
        (job.done)(Ok(resp))
    }

    /// A request over HTTP/2 has ended.
    fn ended(&'static self, key: &str, mut job: Job, end: h2::End) {
        let mut q = self.queue.lock().unwrap();
        q.end(key);
        job.tries += 1;
        match end {
            h2::End::Done(raw) => job.got = Some(Ok(raw)),
            h2::End::Failed(e) => job.got = Some(Err(e)),
            _ if job.tries > 3 || !job.req.again() => job.got = Some(Err("refused by server".into())),
            h2::End::Again => {}
            h2::End::Old => q.hosts.entry(key.into()).or_default().way = Way::One,
        }
        drop(q);
        self.push(job, true);
    }

    /// Forgets a connection that has been closed.
    fn gone(&self, key: &str, c: &Arc<h2::H2>) {
        if let Some(h) = self.queue.lock().unwrap().hosts.get_mut(key) {
            if matches!(&h.way, Way::Two(x) if Arc::ptr_eq(x, c)) {
                h.way = Way::New;
            }
        }
    }

    fn release(&'static self, key: &str, way: Option<Way>) {
        let mut q = self.queue.lock().unwrap();
        q.end(key);
        if let (Some(h), Some(w)) = (q.hosts.get_mut(key), way) {
            h.way = w;
        }
        self.staff(&mut q);
    }

    /// What script sees of the cookies for an address.
    pub fn cookies(&self, u: &Url, reach: cookies::Reach, part: &str) -> String {
        match inside::me() {
            Some(t) => t.cookies(u, reach, part),
            None => self.jar.lock().unwrap().get(u, true, reach, part),
        }
    }
    pub fn set_cookie(&self, u: &Url, text: &str, reach: cookies::Reach, part: &str) {
        match inside::me() {
            Some(t) => t.set_cookie(u, text, reach, part),
            None => self.jar.lock().unwrap().set(u, text, true, reach, part),
        }
    }

    pub fn verdict(&self, u: &Url, kind: Kind, page: Option<&Url>) -> Verdict {
        self.filter.read().unwrap().as_ref().map_or(Verdict::Pass, |f| f(u, kind, page))
    }

    /// What can be said without asking the server.
    fn settle(&self, job: &mut Job) -> Option<Result<Response, String>> {
        let req = &job.req;
        if req.cancelled() {
            return Some(Err("aborted".into()));
        }
        if !req.url.is_http() {
            return Some(Err(format!("unsupported scheme {}", req.url.scheme)));
        }
        match self.verdict(&req.url, req.kind, req.initiator.as_ref()) {
            Verdict::Pass => {}
            Verdict::Block => return Some(Err(BLOCKED.into())),
            Verdict::Give(mime, body) => {
                let headers = vec![("content-type".into(), mime.into()), ("access-control-allow-origin".into(), "*".into())];
                return Some(Ok(Response { url: req.url.clone(), status: 200, status_text: "OK".into(), headers, body: Arc::new(body.into()), redirected: false }));
            }
        }
        job.old = self.cache.get(req);
        // If it cannot be unpacked, the server has to be asked after all.
        job.old.take_if(|e| e.good(req.kept)).and_then(|e| e.open().ok()).map(|r| Ok(Response { url: req.url.clone(), ..r }))
    }

    fn connect(&self, u: &Url, old: bool) -> Result<(TcpStream, Option<rustls::ClientConnection>), String> {
        let port = u.port.or(url::default_port(&u.scheme)).unwrap_or(80);
        let host = u.host.trim_matches(['[', ']']);
        let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("DNS lookup failed for {host}: {e}"))?.collect();
        let mut last = "no address".to_string();
        // IPv4 first: broken IPv6 is far more common than broken IPv4.
        for a in addrs.iter().filter(|a| a.is_ipv4()).chain(addrs.iter().filter(|a| a.is_ipv6())) {
            match TcpStream::connect_timeout(a, Duration::from_secs(8)) {
                Ok(mut s) => {
                    let _ = s.set_nodelay(true);
                    watch(&s);
                    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
                    if !matches!(u.scheme.as_str(), "https" | "wss") {
                        return Ok((s, None));
                    }
                    let name = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
                    let mut c = rustls::ClientConnection::new(self.tls(old), name).map_err(|e| e.to_string())?;
                    while c.is_handshaking() {
                        c.complete_io(&mut s).map_err(|e| why_not_safe(host, e))?;
                    }
                    return Ok((s, Some(c)));
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("could not connect to {host}: {last}"))
    }

    /// Finds out what a new connection speaks.
    fn link(&'static self, key: &str, s: TcpStream, tls: Option<rustls::ClientConnection>) -> Result<(Way, Option<Conn>), String> {
        if tls.as_ref().is_some_and(|c| c.alpn_protocol() == Some(b"h2")) {
            return Ok((Way::Two(h2::H2::start(self, key, s, tls).map_err(|e| e.to_string())?), None));
        }
        Ok((Way::One, Some(plain(s, tls))))
    }

    /// Request headers for HTTP/2.
    fn fields(&self, job: &Job) -> Vec<(String, String)> {
        let (req, u) = (&job.req, &job.req.url);
        let first = [(":method", req.method.clone()), (":scheme", u.scheme.clone()), (":authority", u.host_port()), (":path", u.path_query())];
        let rest = self.head(job).into_iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).filter(|h| !matches!(h.0.as_str(), "connection" | "host" | "transfer-encoding" | "upgrade" | "keep-alive" | "priority" | "te"));
        first.into_iter().map(|(k, v)| (k.to_string(), v)).chain(rest).chain([("priority".to_string(), req.urgency().to_string())]).collect()
    }

    /// Request headers that both protocols send.
    fn head(&self, job: &Job) -> Vec<(String, String)> {
        let (req, u) = (&job.req, &job.req.url);
        let mut h: Vec<(String, String)> = vec![];
        let has = |n: &str| req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(n));
        let mut put = |k: &str, v: &str| {
            if !has(k) && !v.is_empty() {
                h.push((k.into(), v.into()));
            }
        };
        put("User-Agent", USER_AGENT);
        put(
            "Accept",
            match req.kind {
                Kind::Document | Kind::Frame => "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
                Kind::Style => "text/css,*/*;q=0.1",
                Kind::Image => "image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5",
                _ => "*/*",
            },
        );
        put("Accept-Language", "en-US,en;q=0.9");
        put("Accept-Encoding", "gzip, deflate, br");
        if let Some(i) = &req.initiator {
            // strict-origin-when-cross-origin
            if i.is_http() && !(i.scheme == "https" && u.scheme == "http") {
                let r = if i.origin() == u.origin() { Url { fragment: None, username: String::new(), password: String::new(), ..i.clone() }.to_string() } else { format!("{}/", i.origin()) };
                put("Referer", &r);
            }
            if (req.cors && i.origin() != u.origin()) || !matches!(req.method.as_str(), "GET" | "HEAD") {
                put("Origin", &i.origin());
            }
        }
        put(
            "Sec-Fetch-Dest",
            match req.kind {
                Kind::Document => "document",
                Kind::Frame => "iframe",
                Kind::Script => "script",
                Kind::Style => "style",
                Kind::Image => "image",
                Kind::Font => "font",
                Kind::Media => "video",
                Kind::Fetch => "empty",
            },
        );
        put("Sec-Fetch-Mode", if matches!(req.kind, Kind::Document | Kind::Frame) { "navigate" } else if req.cors { "cors" } else { "no-cors" });
        put(
            "Sec-Fetch-Site",
            match &req.initiator {
                None => "none",
                Some(i) if i.origin() == u.origin() => "same-origin",
                Some(i) if i.site() == u.site() => "same-site",
                _ => "cross-site",
            },
        );
        if matches!(req.kind, Kind::Document | Kind::Frame) {
            put("Upgrade-Insecure-Requests", "1");
        }
        if req.credentials && !(req.stranger() && self.strict_third_party.load(Ordering::Relaxed)) {
            let c = self.jar.lock().unwrap().get(u, false, req.reach(), &req.part());
            put("Cookie", &c);
        }
        put("Authorization", job.login.as_deref().unwrap_or(""));
        if job.req.kept == Kept::Checked {
            h.push(("Cache-Control".into(), "max-age=0".into()));
        }
        job.old.iter().flat_map(|e| e.conditions()).for_each(|(k, v)| h.push((k.into(), v.into())));
        for (k, v) in &req.headers {
            h.push((k.clone(), v.replace(['\r', '\n'], " ")));
        }
        if !req.body.is_empty() || matches!(req.method.as_str(), "POST" | "PUT" | "PATCH") {
            h.push(("Content-Length".into(), req.body.len().to_string()));
        }
        h
    }

    /// One request over HTTP/1.1, on `conn` if there is one already.
    fn exchange(&self, job: &Job, mut first: Option<Conn>) -> Result<Raw, String> {
        let req = &job.req;
        let key = req.url.origin();
        let fields: String = self.head(job).iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let mut msg = format!("{} {} HTTP/1.1\r\nHost: {}\r\n{fields}Connection: keep-alive\r\n\r\n", req.method, req.url.path_query(), req.url.host_port()).into_bytes();
        // Large ones follow piece by piece.
        let begun = if req.body.len() <= PIECE as u64 { req.body.len() } else { 0 };
        req.body.read(0, begun as usize, &mut msg).map_err(why)?;
        loop {
            let pooled = loop {
                let Some((mut c, t)) = self.idle.lock().unwrap().get_mut(&key).filter(|_| first.is_none()).and_then(|v| v.pop()) else { break None };
                if t.elapsed() < Duration::from_secs(45) && silent(&mut c) {
                    break Some(c);
                }
            };
            let reused = pooled.is_some();
            let mut conn = match pooled.or(first.take()) {
                Some(c) => c,
                // Not HTTP/2, even if the server could: it may have asked for this.
                None => self.connect(&req.url, true).map(|(s, tls)| plain(s, tls))?,
            };
            let w = conn.get_mut();
            (w.cancel, w.patience, w.heard) = (req.cancel.clone(), req.patience(), false);
            let sent = w.put(&msg).and_then(|_| w.pass(req, begun)).map_err(why);
            let r = match sent {
                Err(e) if !e.starts_with("closed") => Err(e),
                // Some answer and hang up before they have heard everything.
                sent => read_response(self, req, &mut conn).map_err(|e| sent.err().unwrap_or(e)),
            };
            match r {
                Ok((raw, keep)) => {
                    if keep {
                        let mut idle = self.idle.lock().unwrap();
                        let v = idle.entry(key).or_default();
                        if v.len() < MAX_PER_HOST {
                            v.push((conn, Moment::now()));
                        }
                    }
                    return Ok(raw);
                }
                // The server closed a pooled connection under us: retry on a fresh one. But not once it has
                // begun to answer, as something might be ordered twice.
                Err(e) if reused && req.again() && !req.cancelled() && (e.starts_with("closed") && !conn.get_ref().heard || req.method == "GET" && e != "timed out") => continue,
                Err(e) => return Err(e),
            }
        }
    }

    fn take_cookies(&self, req: &Request, headers: &[(String, String)]) {
        if req.credentials && !(req.stranger() && self.strict_third_party.load(Ordering::Relaxed)) {
            // A page may always set its own, also as the answer to a form at another site: many logins end that way.
            let reach = if req.kind == Kind::Document { cookies::Reach::Link } else { req.reach() };
            let mut jar = self.jar.lock().unwrap();
            headers.iter().filter(|(k, _)| k == "set-cookie").for_each(|(_, v)| jar.set(&req.url, v, false, reach, &req.part()));
        }
    }

    /// Takes in cookies and unpacks the body.
    fn finish(&self, req: &Request, raw: Raw) -> Result<(Response, Option<Packed>), String> {
        let Raw { status, text, mut headers, mut body } = raw;
        self.bytes_in.fetch_add(body.len() as u64, Ordering::Relaxed);
        let taken = req.pieces.as_ref().and_then(|p| p.end()).transpose()?.is_some();
        if !taken {
            self.take_cookies(req, &headers);
        }
        let mut packed = None;
        if let Some(enc) = headers.iter().find(|(k, _)| k == "content-encoding").map(|(_, v)| v.to_ascii_lowercase()) {
            body.shrink_to_fit();
            let raw = Arc::new(body);
            body = if taken { vec![] } else { unpack(&enc, &raw)? };
            packed = Some((raw, enc));
            headers.retain(|(k, _)| k != "content-encoding" && k != "content-length");
        }
        Ok((Response { url: req.url.clone(), status, status_text: text, headers, body: Arc::new(body), redirected: false }, packed))
    }
}

/// Reads the next `n` bytes of a body.
fn read_part(req: &Request, c: &mut Conn, mut n: usize, body: &mut Vec<u8>) -> Result<(), String> {
    if n > MAX_BODY.saturating_sub(body.len()) && !req.endless() {
        return Err("response too large".into());
    }
    let mut b = vec![0; n.min(32 << 10)];
    while n > 0 {
        if req.cancelled() {
            return Err("aborted".into());
        }
        let k = c.read(&mut b[..n.min(32 << 10)]).map_err(why)?;
        if k == 0 {
            return Err("failed to fill whole buffer".into());
        }
        n -= k;
        if !req.endless() {
            body.extend_from_slice(&b[..k]);
        }
        req.pieces.iter().for_each(|p| p.body(&b[..k]));
    }
    Ok(())
}

/// Reads a response over HTTP/1.1. Also returns whether the connection can be used again.
fn read_response(net: &Net, req: &Request, c: &mut Conn) -> Result<(Raw, bool), String> {
    let line = |c: &mut Conn| -> Result<String, String> {
        let mut b = Vec::new();
        c.by_ref().take(64 << 10).read_until(b'\n', &mut b).map_err(why)?;
        if b.is_empty() {
            return Err("closed by server".into());
        }
        while matches!(b.last(), Some(b'\n' | b'\r')) {
            b.pop();
        }
        Ok(String::from_utf8(b).unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect()))
    };
    let body = |c: &mut Conn, status: u16, headers: &[(String, String)], keep: &mut bool| -> Result<Vec<u8>, String> {
        let get = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.to_ascii_lowercase());
        let mut body = Vec::new();
        if req.method == "HEAD" || matches!(status, 204 | 205 | 304) {
        } else if get("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
            loop {
                let l = line(c)?;
                let n = usize::from_str_radix(l.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "bad chunk")?;
                if n == 0 {
                    while !line(c)?.is_empty() {}
                    break;
                }
                read_part(req, c, n, &mut body)?;
                line(c).map(|_| ()).or_else(|e| if e.starts_with("closed") { Ok(()) } else { Err(e) })?;
            }
        } else if let Some(n) = get("content-length").and_then(|v| v.parse::<usize>().ok()) {
            body.reserve_exact(n.min(8 << 20));
            read_part(req, c, n, &mut body)?;
        } else {
            let mut b = vec![0; 32 << 10];
            while body.len() < MAX_BODY && !req.cancelled() {
                match c.read(&mut b).map_err(why)? {
                    0 => break,
                    k => {
                        if !req.endless() {
                            body.extend_from_slice(&b[..k]);
                        }
                        req.pieces.iter().for_each(|p| p.body(&b[..k]));
                    }
                }
            }
            *keep = false;
            if req.cancelled() {
                return Err("aborted".into());
            }
        }
        Ok(body)
    };
    loop {
        let mut st = line(c)?;
        // Some have sent an empty line too many after the answer before.
        while st.is_empty() {
            st = line(c)?;
        }
        let mut p = st.splitn(3, ' ');
        let v10 = p.next() == Some("HTTP/1.0");
        let status: u16 = p.next().and_then(|s| s.parse().ok()).ok_or("malformed response")?;
        let text = p.next().unwrap_or("").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let l = line(c)?;
            if l.is_empty() {
                break;
            }
            if headers.len() > 500 {
                return Err("too many headers".into());
            }
            if let Some((_, v)) = headers.last_mut().filter(|_| l.starts_with([' ', '\t'])) {
                // In the old days long ones could go on in the next line.
                *v += &format!(" {}", l.trim());
            } else if let Some((k, v)) = l.split_once(':') {
                headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        if (100..200).contains(&status) {
            continue;
        }
        let get = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.to_ascii_lowercase());
        let mut keep = !v10 && get("connection").map_or(true, |v| !v.contains("close"));
        if let Some(p) = &req.pieces {
            p.head(net, req, status, &text, &headers);
            if let Some(s) = p.stop() {
                (c.get_mut().cancel, c.get_mut().patience) = (Some(s), req.patience());
            }
        }
        // What comes along with a redirect is for nobody, so it may be as broken as it likes.
        let goes = req.follow && matches!(status, 301 | 302 | 303 | 307 | 308) && get("location").is_some();
        if goes {
            c.get_mut().patience = Duration::from_secs(1);
        }
        let body = body(c, status, &headers, &mut keep).or_else(|e| if goes && !req.cancelled() { keep = false; Ok(vec![]) } else { Err(e) })?;
        return Ok((Raw { status, text, headers, body }, keep));
    }
}

/// How to encrypt for servers that these roots vouch for, and the same only for HTTP/1.1.
fn tls_for(roots: rustls::RootCertStore) -> [Arc<rustls::ClientConfig>; 2] {
    // ring has no post-quantum key exchange; the alternative would bring in a large C library.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().expect("tls versions").with_root_certificates(roots).with_no_client_auth();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tls1 = Arc::new(tls.clone());
    tls.alpn_protocols.insert(0, b"h2".to_vec());
    [Arc::new(tls), tls1]
}

/// A panic while handling one response must not take the request's answer with it.
fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("internal network error".into()))
}

fn plain(s: TcpStream, tls: Option<rustls::ClientConnection>) -> Conn {
    // Whoever waits looks up now and then, see `Wire`.
    let _ = (s.set_read_timeout(Some(Duration::from_millis(500))), s.set_write_timeout(Some(Duration::from_millis(500))));
    let s = match tls {
        Some(c) => Stream::Tls(Box::new(rustls::StreamOwned::new(c, s))),
        None => Stream::Plain(s),
    };
    BufReader::with_capacity(16 << 10, Wire { s, cancel: None, patience: Duration::ZERO, heard: false })
}

/// Whether the server has neither hung up nor said something that is no answer to anything.
fn silent(c: &mut Conn) -> bool {
    c.buffer().is_empty()
        && c.get_ref().sock().set_nonblocking(true).is_ok()
        && matches!(c.get_mut().s.read(&mut [0]), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
        && c.get_ref().sock().set_nonblocking(false).is_ok()
}

/// What went wrong with a connection. All that begins with "closed" was the end of it.
fn why(e: io::Error) -> String {
    use io::ErrorKind::*;
    if matches!(e.kind(), ConnectionReset | ConnectionAborted | BrokenPipe | NotConnected) { format!("closed by server: {e}") } else { e.to_string() }
}

/// Why there is no encrypted connection, in words that say what to do.
fn why_not_safe(host: &str, e: io::Error) -> String {
    use rustls::CertificateError::*;
    let what = match e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
        Some(rustls::Error::InvalidCertificate(c)) => match c {
            Expired | ExpiredContext { .. } => "its certificate has expired, or the clock of this computer is wrong",
            NotValidYet | NotValidYetContext { .. } => "its certificate is not valid yet, or the clock of this computer is wrong",
            NotValidForName | NotValidForNameContext { .. } => "its certificate is for another address",
            UnknownIssuer => "its certificate comes from somebody unknown",
            _ => return format!("no safe connection to {host}: {c:?}"),
        },
        _ => return format!("no safe connection to {host}: {e}"),
    };
    format!("no safe connection to {host}: {what}")
}

/// Has the system find out when a server cannot be reached any more: networks lose connections without a word.
fn watch(s: &TcpStream) {
    // SO_KEEPALIVE; TCP_KEEPIDLE and TCP_KEEPINTVL in seconds; TCP_USER_TIMEOUT, for what it does not confirm.
    set(s, &[(1, 9, 1), (6, 4, 45), (6, 5, 10), (6, 18, 60_000)]);
}
/// The system takes no more of an upload than it can send soon, so that it is known how far that is.
fn little_ahead(s: &TcpStream) {
    // TCP_NOTSENT_LOWAT
    set(s, &[(6, 25, 2 * PIECE as i32)]);
}
fn set(s: &TcpStream, l: &[(i32, i32, i32)]) {
    extern "C" {
        fn setsockopt(fd: i32, level: i32, name: i32, v: *const i32, n: u32) -> i32;
    }
    for &(level, name, v) in l {
        // SAFETY: the descriptor is open and `v` is as long as it says.
        unsafe { setsockopt(std::os::fd::AsRawFd::as_raw_fd(s), level, name, &v, 4) };
    }
}

fn unpack(enc: &str, b: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enc.split(',').rev();
    let first = decompress(l.next().unwrap_or("").trim(), b)?;
    l.try_fold(first, |b, e| decompress(e.trim(), &b))
}

fn decompress(enc: &str, b: &[u8]) -> Result<Vec<u8>, String> {
    if b.is_empty() {
        return Ok(vec![]);
    }
    match enc {
        "gzip" | "x-gzip" => gunzip(b),
        "deflate" => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(b, MAX_BODY).or_else(|_| miniz_oxide::inflate::decompress_to_vec_with_limit(b, MAX_BODY)).or_else(|_| pieces::part(b, true)),
        "br" => unbrotli(b),
        _ => Ok(b.to_vec()),
    }
}

pub fn unbrotli(b: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(b.len() * 4);
    brotli_decompressor::Decompressor::new(b, 16 << 10).take(MAX_BODY as u64).read_to_end(&mut out).map_err(|e| e.to_string())?;
    out.shrink_to_fit();
    Ok(out)
}

pub fn gunzip(b: &[u8]) -> Result<Vec<u8>, String> {
    let i = gzip_start(b)?.ok_or("bad gzip header")?;
    let mut v = miniz_oxide::inflate::decompress_to_vec_with_limit(&b[i..], MAX_BODY).or_else(|_| pieces::part(&b[i..], false))?;
    v.shrink_to_fit();
    Ok(v)
}

/// Packs or unpacks for scripts: `gzip`, `deflate` (zlib) or `deflate-raw`.
pub fn zip(format: &str, pack: bool, b: &[u8]) -> Option<Vec<u8>> {
    use miniz_oxide::{deflate::*, inflate::*};
    match (format, pack) {
        ("gzip", true) => Some([&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff][..], &compress_to_vec(b, 6), &crate::gfx::image::crc(b).to_le_bytes(), &(b.len() as u32).to_le_bytes()].concat()),
        ("gzip", false) => gunzip(b).ok(),
        ("deflate", true) => Some(compress_to_vec_zlib(b, 6)),
        ("deflate", false) => decompress_to_vec_zlib_with_limit(b, MAX_BODY).ok(),
        (_, true) => Some(compress_to_vec(b, 6)),
        (_, false) => decompress_to_vec_with_limit(b, MAX_BODY).ok(),
    }
}

/// Where the data of a gzip file starts; `None` if that cannot be told yet.
fn gzip_start(b: &[u8]) -> Result<Option<usize>, String> {
    if b.len() < 18 {
        return Ok(None);
    }
    if b[0] != 0x1f || b[1] != 0x8b {
        return Err("bad gzip header".into());
    }
    let flg = b[3];
    let mut i = 10;
    if flg & 4 != 0 {
        i += 2 + u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    }
    for bit in [8, 16] {
        if flg & bit != 0 {
            let Some(n) = b.get(i..).and_then(|s| s.iter().position(|&c| c == 0)) else { return Ok(None) };
            i += n + 1;
        }
    }
    if flg & 2 != 0 {
        i += 2;
    }
    Ok((i <= b.len()).then_some(i))
}

pub fn base64_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in s {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn data_url(u: &Url) -> Result<Response, String> {
    let (meta, data) = u.path.split_once(',').ok_or("bad data url")?;
    let raw = url::percent_decode(data);
    let (mime, body) = match meta.strip_suffix(";base64") {
        Some(m) => (m, base64_decode(&raw)),
        None => (meta, raw),
    };
    let mime = if mime.is_empty() { "text/plain;charset=US-ASCII" } else { mime };
    Ok(Response { url: u.clone(), status: 200, status_text: "OK".into(), headers: vec![("content-type".into(), mime.into())], body: Arc::new(body), redirected: false })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver};

    /// A server: `f` gets the number of the connection and the request, and has the answer and whether
    /// to hang up after it.
    fn server(f: impl Fn(usize, &str) -> (String, bool) + Send + Sync + 'static) -> String {
        let (l, f) = (TcpListener::bind("127.0.0.1:0").unwrap(), Arc::new(f));
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for (i, s) in l.incoming().enumerate() {
                let (mut s, f) = (BufReader::new(s.unwrap()), f.clone());
                std::thread::spawn(move || loop {
                    let mut h = String::new();
                    while !h.ends_with("\r\n\r\n") {
                        if s.read_line(&mut h).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let n = h.split("Content-Length: ").nth(1).map_or(0, |t| t.split('\r').next().unwrap().parse().unwrap());
                    let mut b = vec![0; n];
                    s.read_exact(&mut b).unwrap();
                    let (a, bye) = f(i, &(h + &String::from_utf8(b).unwrap()));
                    s.get_mut().write_all(a.as_bytes()).unwrap();
                    if bye {
                        return drop(s.get_mut().shutdown(std::net::Shutdown::Both));
                    }
                });
            }
        });
        at
    }
    fn client() -> &'static Net {
        Box::leak(Box::new(Net::new()))
    }
    fn ask(net: &'static Net, method: &str, url: &str, change: impl FnOnce(&mut Request)) -> Receiver<Result<Response, String>> {
        let mut r = Request { method: method.into(), ..Request::get(Url::parse(url).unwrap(), Kind::Fetch, None) };
        change(&mut r);
        let (tx, rx) = channel();
        net.fetch(r, move |r| drop(tx.send(r)));
        rx
    }
    /// Files go out in pieces, once more if the server sends the request on, and not at all if they have changed.
    #[test]
    fn files_on_the_way() {
        use crate::given::{tests::file, Given, Part};
        let at = server(|_, h| {
            let (path, body) = (h.split(' ').nth(1).unwrap(), h.split("\r\n\r\n").nth(1).unwrap());
            if path == "/on" {
                return ("HTTP/1.1 307 On\r\nLocation: /up\r\nContent-Length: 0\r\n\r\n".into(), false);
            }
            let t = h[..4].to_string() + body;
            (format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{t}", t.len()), false)
        });
        let text: String = (0..400_000u32).map(|i| char::from(b'a' + (i * i % 23) as u8)).collect();
        let g = Given::new(file(text.as_bytes()), None).unwrap();
        let part = |at, n| Part::File { file: g.clone(), at, n };
        let body = Body::new(vec![Part::Bytes(Arc::new(b"head".to_vec())), part(7, 300_000), part(0, 0), part(399_990, 10)]).unwrap();
        let all = format!("head{}{}", &text[7..300_007], &text[399_990..]);
        let (net, heard) = (client(), Arc::new(Mutex::new(vec![])));
        for path in ["/up", "/on"] {
            let l = heard.clone();
            let r = ask(net, "POST", &format!("{at}{path}"), |r| (r.body, r.gone) = (body.clone(), Some(Gone::new(body.len(), move |n| l.lock().unwrap().push(n)))));
            assert!(wait(r).unwrap() == format!("POST{all}"), "{path}");
            let l = std::mem::take(&mut *heard.lock().unwrap());
            assert!(l.last() == Some(&(all.len() as u64)) && l.windows(2).all(|w| w[0] < w[1]), "{l:?}");
        }
        assert!(Body::new(vec![part(399_990, 11)]).is_none());
    }

    fn wait(r: Receiver<Result<Response, String>>) -> Result<String, String> {
        r.recv_timeout(Duration::from_secs(20)).unwrap().map(|r| r.text())
    }
    fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    }

    #[test]
    fn nothing_is_ordered_twice() {
        let posts = Arc::new(AtomicU64::new(0));
        let n = posts.clone();
        let at = server(move |i, h| {
            if h.starts_with("POST") {
                n.fetch_add(1, Ordering::Relaxed);
            }
            match h.split(' ').nth(1).unwrap() {
                "/half" => ("HTTP/1.1 200 OK\r\nX: ".into(), true),
                "/chunks" => ("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n".into(), true),
                "/last" => (ok("last"), true),
                "/more" => (ok("more") + &ok("something else"), false),
                _ => (ok(&format!("{i}")), false),
            }
        });
        let net = client();
        let get = |p: &str| wait(ask(net, "GET", &format!("{at}{p}"), |_| ()));
        let post = |p: &str, n: usize| wait(ask(net, "POST", &format!("{at}{p}"), |r| r.body = vec![b'x'; n].into()));
        // The server has got it, whatever happens to its answer.
        for p in ["/half", "/chunks"] {
            get("/").unwrap();
            assert!(post(p, 3).is_err());
        }
        assert_eq!(posts.load(Ordering::Relaxed), 2);
        // It has hung up in the meantime.
        for size in [3, 3_000_000] {
            get("/last").unwrap();
            std::thread::sleep(Duration::from_millis(50));
            post("/", size).unwrap();
        }
        assert_eq!(posts.load(Ordering::Relaxed), 4);
        // What nobody has asked for is not the answer to the next question.
        get("/more").unwrap();
        assert_ne!(get("/").unwrap(), "something else");
        get("/more").unwrap();
        assert_ne!(post("/", 3).unwrap(), "something else");
    }

    #[test]
    fn logins() {
        let right = crate::page::js::base64(b"admin:a:b");
        let at = server(move |_, h| {
            let (path, given) = (h.split(' ').nth(1).unwrap().to_string(), h.split("Authorization: ").nth(1).map(|a| a.split('\r').next().unwrap()));
            match given {
                _ if path == "/free" => (ok(given.unwrap_or("none")), false),
                Some(g) if g == format!("Basic {right}") => (ok("in"), false),
                _ if path == "/digest" => ("HTTP/1.1 401 No\r\nWWW-Authenticate: Digest realm=\"x\", nonce=\"y\"\r\nContent-Length: 3\r\n\r\nout".into(), false),
                _ => ("HTTP/1.1 401 No\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 3\r\n\r\nout".into(), false),
            }
        });
        let net = client();
        // What the user types, one after the other. `None` is a click on Cancel.
        let (asked, says) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(std::collections::VecDeque::new())));
        let (a, s) = (asked.clone(), says.clone());
        let asker = login::Asker(Arc::new(move |l| {
            a.lock().unwrap().push((l.realm.clone(), l.again, l.safe));
            let who: Option<(&str, &str)> = s.lock().unwrap().pop_front().flatten();
            l.answer(who.map(|w| (w.0.into(), w.1.into())));
        }));
        let own = Url::parse(&at).unwrap();
        let get = |p: &str, from: Option<&Url>, change: &dyn Fn(&mut Request)| {
            wait(ask(net, "GET", &format!("{at}{p}"), |r| {
                (r.initiator, r.kind, r.asks) = (from.cloned(), if from.is_none() { Kind::Document } else { Kind::Image }, Some(asker.clone()));
                change(r);
            })).unwrap()
        };
        let times = || std::mem::take(&mut *asked.lock().unwrap());
        let x = |again| ("x".to_string(), again, false);
        // Cancelled, a kind that is not known, a part from elsewhere, and one that has its own.
        assert_eq!((get("/", None, &|_| ()), times()), ("out".into(), vec![x(false)]));
        assert_eq!((get("/digest", None, &|_| ()), times()), ("out".into(), vec![]));
        let other = Url::parse("https://evil.example/").unwrap();
        assert_eq!((get("/", Some(&other), &|_| ()), times()), ("out".into(), vec![]));
        assert_eq!((get("/", Some(&own), &|r| r.headers.push(("Authorization".into(), "Bearer x".into()))), times()), ("out".into(), vec![]));
        // Wrong first, and then it is known for the whole origin, but for nobody else.
        *says.lock().unwrap() = [Some(("admin", "wrong")), Some(("admin", "a:b"))].into();
        assert_eq!((get("/", None, &|_| ()), times()), ("in".into(), vec![x(false), x(true)]));
        assert_eq!((get("/free", Some(&own), &|_| ()), times()), (format!("Basic {}", crate::page::js::base64(b"admin:a:b")), vec![]));
        assert_eq!((get("/free", Some(&other), &|_| ()), times()), ("none".into(), vec![]));
        assert_eq!(get("/free", Some(&own), &|r| r.credentials = false), "none");
        net.logins.clear();
        assert_eq!(get("/free", Some(&own), &|_| ()), "none");
        // In the address.
        let named = Url::parse(&at.replace("http://", "http://admin:a%3Ab@")).unwrap();
        assert_eq!((get("/", None, &|r| r.url = named.clone()), times()), ("in".into(), vec![]));
    }

    #[test]
    fn after_a_long_sleep() {
        let n = AtomicU64::new(0);
        let at = server(move |i, _| {
            if i == 0 && n.fetch_add(1, Ordering::Relaxed) > 0 {
                std::thread::sleep(Duration::from_secs(25));
            }
            (ok(&i.to_string()), false)
        });
        let net = client();
        assert_eq!(wait(ask(net, "GET", &at, |_| ())).unwrap(), "0");
        net.idle.lock().unwrap().values_mut().flatten().for_each(|c| c.1 = Moment(c.1.0.saturating_sub(Duration::from_secs(100))));
        assert_eq!(wait(ask(net, "GET", &at, |_| ())).unwrap(), "1");
    }

    #[test]
    fn broken_answers() {
        let at = server(|_, h| {
            let to = "HTTP/1.1 302 Found\r\nLocation: /ok\r\nContent-Length: 99\r\n\r\nless";
            match h.split(' ').nth(1).unwrap() {
                "/cut" => (to.into(), true),
                "/empty" => ("\r\n".to_string() + &to.replace("/ok", "").replace("99", "4"), false),
                "/slow" => (to.into(), false),
                p => (ok(p), false),
            }
        });
        for (p, want) in [("/cut", "/ok"), ("/slow", "/ok"), ("/empty", "less")] {
            assert_eq!(wait(ask(client(), "GET", &format!("{at}{p}"), |_| ())).unwrap(), want);
        }
        // Some hang up when they have seen enough of a request, but not without a word.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut s = l.accept().unwrap().0;
            s.read_exact(&mut [0; 100]).unwrap();
            s.write_all(ok("too much").as_bytes()).unwrap();
        });
        assert_eq!(wait(ask(client(), "POST", &at, |r| r.body = vec![0; 20 << 20].into())).unwrap(), "too much");
        // Packed data without its end.
        let z = miniz_oxide::deflate::compress_to_vec(&[7; 100_000], 6);
        let gz = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &z].concat();
        assert_eq!(gunzip(&gz).unwrap().len(), 100_000);
        let part = gunzip(&gz[..gz.len() - 9]).unwrap();
        assert!(part.len() > 1000 && part.iter().all(|&b| b == 7), "{}", part.len());
        assert!(gunzip(&[&gz[..10], &[0xff; 50]].concat()).is_err());
    }

    #[test]
    fn who_is_cancelled_makes_room() {
        let at = server(|_, h| {
            if h.contains("/slow") {
                std::thread::sleep(Duration::from_secs(25));
            }
            (ok("x"), false)
        });
        let net = client();
        let stop = Arc::new(AtomicBool::new(false));
        let all: Vec<_> = (0..MAX_PER_HOST).map(|_| ask(net, "GET", &format!("{at}/slow"), |r| r.cancel = Some(stop.clone()))).collect();
        std::thread::sleep(Duration::from_millis(300));
        stop.store(true, Ordering::Relaxed);
        let t = Instant::now();
        assert_eq!(wait(ask(net, "GET", &format!("{at}/"), |_| ())).unwrap(), "x");
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        all.into_iter().for_each(|r| assert_eq!(wait(r).unwrap_err(), "aborted"));
    }

    #[test]
    fn a_change_makes_the_kept_page_old() {
        let n = AtomicU64::new(0);
        let at = server(move |_, _| (ok(&n.fetch_add(1, Ordering::Relaxed).to_string()).replacen("\r\n", "\r\nCache-Control: max-age=60\r\n", 1), false));
        let net = client();
        let page = Url::parse(&at).unwrap();
        for kind in [Kind::Document, Kind::Fetch] {
            let ask = |m: &str| wait(ask(net, m, &format!("{at}/cart"), |r| (r.kind, r.initiator) = (kind, Some(page.clone())))).unwrap();
            let was = ask("GET");
            assert_eq!(ask("GET"), was);
            let new = ask("POST");
            assert!(ask("GET") > new);
        }
    }

    /// Logins at other sites often come back with a form.
    #[test]
    fn a_form_from_elsewhere_may_sign_in() {
        let at = server(|_, _| (ok("x").replacen("\r\n", "\r\nSet-Cookie: s=1; SameSite=Lax\r\nSet-Cookie: t=1; SameSite=Strict\r\n", 1), false));
        let net = client();
        for (kind, want) in [(Kind::Fetch, ""), (Kind::Document, "s=1; t=1")] {
            net.strict_third_party.store(false, Ordering::Relaxed);
            wait(ask(net, "POST", &at, |r| (r.kind, r.initiator) = (kind, Url::parse("https://login.example/")))).unwrap();
            assert_eq!(net.cookies(&Url::parse(&at).unwrap(), cookies::Reach::Same, ""), want);
        }
    }

    /// A server that speaks HTTP/2 but wants HTTP/1.1 for some things.
    #[test]
    fn back_to_the_old_protocol() {
        let (cert, key) = (include_bytes!("../../tests/tls.crt").to_vec(), include_bytes!("../../tests/tls.key").to_vec());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut s = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![cert.clone().into()], rustls::pki_types::PrivateKeyDer::Pkcs8(key.into())).unwrap();
        s.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let (l, s) = (TcpListener::bind("127.0.0.1:0").unwrap(), Arc::new(s));
        let at = format!("https://localhost:{}/", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = rustls::StreamOwned::new(rustls::ServerConnection::new(s.clone()).unwrap(), c.unwrap());
                std::thread::spawn(move || {
                    let mut b = [0; 4096];
                    let n = c.read(&mut b).unwrap_or(0);
                    if c.conn.alpn_protocol() == Some(b"h2") {
                        std::thread::sleep(Duration::from_millis(200));
                        // Settings, and the first request is refused: HTTP_1_1_REQUIRED.
                        let _ = c.write_all(&[0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 4, 3, 0, 0, 0, 0, 1, 0, 0, 0, 13]);
                        while c.read(&mut b).unwrap_or(0) > 0 {}
                    } else if b[..n].starts_with(b"GET / HTTP/1.1") {
                        let _ = c.write_all(ok("old").as_bytes());
                    }
                });
            }
        });
        let net = client();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.into()).unwrap();
        let _ = net.tls.set(tls_for(roots));
        assert_eq!(wait(ask(net, "GET", &at, |_| ())).unwrap(), "old");
    }
}

#[cfg(test)]
mod names {
    use super::*;

    #[test]
    fn of_downloads() {
        let of = |head: &str, url: &str, mime: &str, wish: &str| {
            let headers = vec![("content-type".into(), mime.into()), ("content-disposition".into(), head.into())];
            Response { url: Url::parse(url).unwrap(), status: 200, status_text: String::new(), headers, body: Default::default(), redirected: false }.file_name(wish)
        };
        for (head, name) in [
            ("attachment; filename=\"a;b, c.txt\"", "a;b, c.txt"),
            ("attachment; filename=\"with \\\"quote\\\".txt\"; size=5", "with \"quote\".txt"),
            ("attachment; filename=\"x.txt\"; filename*=UTF-8''%e2%82%ac%20rates.txt", "€ rates.txt"),
            ("attachment; filename*=ISO-8859-1'en'%E9t%E9.txt", "été.txt"),
            ("ATTACHMENT; FILENAME = plain.txt ", "plain.txt"),
            ("attachment; filename=\"a%20b.txt\"", "a b.txt"),
            ("attachment; filename=\"100%.txt\"", "100%.txt"),
            ("attachment; filename=\"../../.evil.txt\"", "evil.txt"),
            ("attachment; filename=\"12/2025.pdf\"", "12_2025.pdf"),
            ("attachment; filename=\"x\u{202e}fdp.exe\"", "xfdp.exe"),
            ("attachment; filename=\"\"", "to.zip"),
            ("attachment; filename=\"..\"", "download"),
            ("attachment", "to.zip"),
            ("attachment; filename=\"open", "open"),
        ] {
            assert_eq!(of(head, "https://a.b/way/to.zip?x=y.z", "", ""), name, "{head}");
        }
        assert_eq!(of("", "https://a.b/way/to.zip", "", "my/wish.zip"), "my_wish.zip");
        assert_eq!(of("", "https://a.b/export%20all", "text/csv; charset=utf-8", " "), "export all.csv");
        assert_eq!(of("", "https://a.b/", "application/pdf", ""), "download.pdf");
        assert_eq!(of("", "data:text/plain,a.b", "text/plain", ""), "download.txt");
        let long = file_name(&format!("{}.tar", "名".repeat(200)));
        assert!(long.len() <= 240 && long.ends_with("名.tar"), "{long}");
    }
}
