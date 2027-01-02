//! Networking: a small HTTP client (1.1 and 2) over rustls with a shared cookie jar and a cache.
//! Requests run on worker threads.
pub mod cache;
pub mod cookies;
pub mod csp;
mod h2;
mod hpack;
mod kem;
pub mod labels;
pub mod login;
pub mod pieces;
pub mod sock;
pub mod tape;
pub mod times;
pub mod url;
pub mod ws;

use crate::ext::rules::Fate;
use crate::ext::traffic::{self, Track};
use crate::apart::inside;
use crate::given::{Body, Gone, PIECE};
use crate::serve::{self, talk::By, Got};
use cookies::Jar;
use sock::{sock, Sock};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use crate::util::Moment;
use url::Url;

/// Graviton goes by its own name. The words around that are there because many sites look for them, and send what was made
/// for very old browsers or phones to those that do not have them.
macro_rules! user_agent {
    ($system:literal) => {
        concat!("Mozilla/5.0 (", $system, "; rv:140.0) Gecko/20100101 Graviton/", env!("CARGO_PKG_VERSION"), " Firefox/140.0")
    };
}
/// Tells sites the system, by which they choose downloads and names of keys, and nothing about its version:
/// all browsers say the same there.
pub const USER_AGENT: &str = if cfg!(windows) {
    user_agent!("Windows NT 10.0; Win64; x64")
} else if cfg!(target_os = "macos") {
    user_agent!("Macintosh; Intel Mac OS X 10_15_7")
} else {
    user_agent!("X11; Linux x86_64")
};
/// `navigator.platform`.
pub const PLATFORM: &str = if cfg!(windows) { "Win32" } else if cfg!(target_os = "macos") { "MacIntel" } else { "Linux x86_64" };
const MAX_PER_HOST: usize = 6;
const WORKERS: usize = 24;
/// How many of them unpack answers and read files at the same time.
const BUSY: usize = 4;
/// How many of them may wait for servers at the same time for the pages of one site: a server can keep
/// one for as long as it likes, and the others need some too. As many as `BUSY` never wait for a server.
const SHARE: usize = 16;
pub const MAX_BODY: usize = 128 << 20;
/// All the lines before the body of an answer may be this long together, as in other browsers.
const MAX_HEAD: usize = 256 << 10;
/// Ports of other services, which a page could talk to in the words of HTTP: the list of the Fetch standard.
const BAD_PORTS: &[u16] = &[
    0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465, 512, 513, 514,
    515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
];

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

/// What a script or a film is, for servers that want to know.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Use {
    #[default]
    None,
    /// The script of a worker itself, and of a service worker.
    Worker,
    Service,
    /// Only to be heard.
    Audio,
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
    pub role: Use,
    /// Document that initiated the request; drives Referer, Origin and blocking.
    pub initiator: Option<Url>,
    pub cors: bool,
    pub credentials: bool,
    /// Those go to every origin, as the page has said (`use-credentials`), and what it says about the file
    /// (`integrity`). Only for its service worker to know.
    pub always: bool,
    pub sums: String,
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
    /// The instance whose page wants it, or 0 for the browser itself.
    pub who: u32,
    /// What extensions have to do with it.
    pub track: Option<Arc<Track>>,
    /// What the page has ruled out, which goes for every address that a server sends it on to.
    pub guard: Option<Arc<csp::Guard>>,
    /// The document that hears of it, see `performance`.
    pub note: Option<times::Note>,
    /// What the service worker of who wants it has to know. Without this none is asked.
    pub by: Option<Box<By>>,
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
        Request { url, method: "GET".into(), headers: vec![], body: Body::default(), gone: None, kind, role: Use::None, initiator, cors: false, credentials: true, always: false, sums: String::new(), follow: true, kept: Kept::Fresh, late: false, cancel: None, pieces: None, replace: false, bound: None, away: None, asks: None, who: traffic::me(), track: None, guard: None, note: None, by: None }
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
        // The page in a tab is no part of anything, whatever the one that sent the tab there says it is in.
        if self.kind == Kind::Document {
            return String::new();
        }
        self.within()
    }
    /// The same as the sender tells it, also for a page: for whether it comes from somewhere else.
    fn within(&self) -> String {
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
    /// Whether it comes from an extension that the user has allowed to get at this website. Nobody but its own
    /// process can speak for it.
    fn granted(&self) -> bool {
        let from = self.initiator.as_ref().filter(|i| i.is_ext() && !matches!(self.kind, Kind::Document | Kind::Frame));
        from.is_some_and(|i| {
            let me = i.site();
            let own = self.bound.as_ref().is_none_or(|b| **b == *me) && i.around.top.as_ref().is_none_or(|t| **t == *me);
            own && crate::ext::store::by_id(&i.host).is_some_and(|l| l.reaches(&self.url))
        })
    }
    /// Whether the user does not want cookies to go along.
    fn stranger(&self) -> bool {
        !self.granted() && self.initiator.as_ref().is_some_and(|i| i.site() != self.url.site()) && !matches!(self.kind, Kind::Document | Kind::Frame)
    }
    /// For the `SameSite` rules of cookies.
    fn reach(&self) -> cookies::Reach {
        match &self.initiator {
            Some(i) if i.around.origin.as_deref() == Some("null") => cookies::Reach::Any,
            Some(_) if self.granted() => cookies::Reach::Same,
            Some(_) if !self.within().is_empty() => cookies::Reach::Any,
            // A page that came without `https` is a stranger to what its own site has with it: whoever sits on the
            // network between can put anything into such a page.
            Some(i) if i.scheme != "graviton" && (i.site() != self.url.site() || (i.scheme == "http" && self.url.scheme == "https")) => if self.kind == Kind::Document && matches!(self.method.as_str(), "GET" | "HEAD") { cookies::Reach::Link } else { cookies::Reach::Any },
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
    /// When what of it has happened.
    pub times: times::Times,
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
        Some(s).filter(|s| s.starts_with("utf") || labels::encoding(s).is_some() || old_name(s).is_some())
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
                // Only servers can say that.
                return Some(if c == "x-user-defined" { "windows-1252".into() } else { c });
            }
        }
        rest = &rest[n..];
    }
    None
}
/// The encoding of a page, by the name that its scripts see. One that says nothing is in windows-1252 unless its
/// letters show that it is in UTF-8.
pub fn page_charset(b: &[u8], content_type: Option<&str>) -> &'static str {
    if b.starts_with(&[0xef, 0xbb, 0xbf]) {
        return "UTF-8";
    } else if b.starts_with(&[0xfe, 0xff]) || b.starts_with(&[0xff, 0xfe]) {
        return if b[0] == 0xfe { "UTF-16BE" } else { "UTF-16LE" };
    }
    match charset(b, content_type).and_then(|c| labels::encoding(&c)) {
        // What a page says about itself can be read, so it is not in that.
        Some(c) if c.starts_with("UTF-16") && charset(&[], content_type).is_none() => "UTF-8",
        Some(c) => c,
        None if unsaid(b) == Some(false) || content_type.is_some_and(|t| t.contains("xml")) => "UTF-8",
        None => "windows-1252",
    }
}
/// The name that the C library has for an encoding. `None` for UTF-8 and for what is not known.
fn old_name(c: &str) -> Option<String> {
    let c = labels::encoding(c).filter(|e| *e != "UTF-8").map_or(c.into(), |e| e.to_ascii_lowercase());
    let c = c.trim_start_matches("x-").replace('_', "-");
    let digits = |p: &str| c.strip_prefix(p).filter(|n| n.len() < 5 && n.bytes().all(|b| b.is_ascii_digit()));
    Some(match c.as_str() {
        "iso-8859-1" | "iso8859-1" | "latin1" | "l1" | "us-ascii" | "ascii" => "CP1252".into(),
        "iso-8859-9" | "iso8859-9" | "latin5" => "CP1254".into(),
        "iso-8859-11" | "tis-620" => "CP874".into(),
        "iso-8859-8-i" => "ISO-8859-8".into(),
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
    let n = if n.is_empty() { "download".into() } else { format!("{}{end}", &stem[..to]) };
    if cfg!(windows) { for_windows(&n) } else { n }
}
/// Windows cannot have these letters in names, nor names that end with a dot, nor those of its old devices.
fn for_windows(n: &str) -> String {
    let n = n.replace(['<', '>', ':', '"', '|', '?', '*'], "_");
    let n = n.trim_end_matches(['.', ' ']);
    let stem = n.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let port = |p: &str| stem.strip_prefix(p).is_some_and(|d| matches!(d, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}"));
    if n.is_empty() {
        "download".into()
    } else if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || port("COM") || port("LPT") {
        format!("_{n}")
    } else {
        n.into()
    }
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
/// How many bytes at the end are only the start of a letter, in the encodings where letters have several.
/// `label` is one from `labels`.
pub fn unfinished(b: &[u8], label: &str) -> usize {
    let label = label.to_ascii_lowercase();
    let double = match label.as_str() {
        // What bytes mean depends on all that came before.
        "iso-2022-jp" => return b.len(),
        "shift_jis" | "gbk" | "gb18030" | "big5" | "euc-kr" | "euc-jp" => true,
        _ => false,
    };
    let mut i = if double { 0 } else { b.len() };
    while i < b.len() {
        let next = b.get(i + 1).copied();
        let n = match b[i] {
            0..=0x80 | 0xff => 1,
            0xa0..=0xdf if label == "shift_jis" => 1,
            0x8f if label == "euc-jp" => 3,
            _ if label.starts_with("gb") && next.is_some_and(|c| c.is_ascii_digit()) => 4,
            // It does not belong to the one before.
            _ if next.is_some_and(|c| c < 0x40) => 1,
            _ => 2,
        };
        if i + n > b.len() {
            return b.len() - i;
        }
        i += n;
    }
    0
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
    Plain(Sock),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, Sock>>),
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
    fn sock(&self) -> &Sock {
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
    /// The version of HTTP.
    http: u8,
    /// When it was asked for and the first line of the answer came, and the connection if it was made for this.
    asked: Option<Instant>,
    heard: Option<Instant>,
    line: Option<times::Line>,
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
    /// The answer is not from a server: an extension leads elsewhere with it.
    led: bool,
    /// The content blocker has changed its address. It does so once, or a server that changes it back would go on for ever.
    cleaned: bool,
    hops: u8,
    tries: u8,
    /// The login that went along, see `login.rs`.
    login: Option<String>,
    clock: times::Clock,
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
    /// Workers that wait for a server over HTTP/1.1 or for a new connection, and how many of them for each
    /// site that a process belongs to.
    held: usize,
    sites: HashMap<Arc<str>, usize>,
}
impl Job {
    /// Whether no server is needed any more.
    fn here(&self) -> bool {
        self.got.is_some() || self.local
    }
    /// When all of it has happened, now that the last answer is there.
    fn timed(&self, r: &Response) -> times::Times {
        self.clock.done(&self.req, r)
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
            && (self.hosts.get(&j.key).is_some_and(|h| matches!(h.way, Way::Two(_) | Way::Tape)) || self.spare(j))
    }
    /// Whether there is a worker for a job that keeps it until its server has answered: not the last
    /// ones, and not more for a site than its share.
    fn spare(&self, j: &Job) -> bool {
        self.held < WORKERS - BUSY && j.req.bound.as_ref().is_none_or(|b| self.sites.get(b).is_none_or(|n| *n < SHARE))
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
    /// Goes to this address instead.
    To(String),
    /// A page that lists warn of. It is only loaded if the user wants that all the same.
    Warn,
}
/// Begins the error of such a page. The token for going on follows, and then the address.
pub const LISTED_ERR: &str = "page-listed\t";

/// The answer to a request that the blocker answers itself. Whoever has asked may read it, also with
/// cookies and after a preflight, or the page would see the same error as without an answer. Nothing
/// in it comes from the server.
pub fn stand_in(req: &Request, mime: &str, body: &[u8]) -> Response {
    let sent = |k: &str| req.headers.iter().find(|h| h.0.eq_ignore_ascii_case(k)).map(|h| h.1.clone());
    // A request that another site has sent on says itself that it comes from nowhere.
    let from = sent("origin").or_else(|| req.initiator.as_ref().map(Url::origin)).unwrap_or("*".into());
    let mut headers = vec![("content-type".into(), mime.into()), ("access-control-allow-origin".into(), from), ("access-control-allow-credentials".into(), "true".into())];
    let asked = [("access-control-allow-methods", sent("access-control-request-method")), ("access-control-allow-headers", sent("access-control-request-headers"))];
    headers.extend(asked.into_iter().filter_map(|(k, v)| Some((k.into(), v?))));
    Response { url: req.url.clone(), status: 200, status_text: "OK".into(), headers, body: Arc::new(body.into()), redirected: false, times: Default::default() }
}

/// The answer that leads a request elsewhere. Nobody has asked the server, so it cannot allow the page to see
/// where this leads.
fn lead(req: &Request, to: String) -> Response {
    let from = req.initiator.as_ref().map_or("*".into(), Url::origin);
    let headers = vec![("location".into(), to), ("access-control-allow-origin".into(), from), ("access-control-allow-credentials".into(), "true".into())];
    Response { url: req.url.clone(), status: 307, status_text: "Internal Redirect".into(), headers, body: Default::default(), redirected: false, times: Default::default() }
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
    /// One-time permissions to see a site's bad certificate page and choose to go on. Never written to disk.
    cert_tokens: Mutex<HashMap<String, PendingCert>>,
    /// The same for pages that filter lists warn of, with the address of each.
    listed_tokens: Mutex<HashMap<String, (Url, Instant)>>,
    /// Hosts that the user has opened in spite of such a warning, until the browser ends.
    passed: Mutex<std::collections::HashSet<String>>,
    /// Certificates the user approved for this session, by host and port, with the leaf's SHA-256.
    cert_ok: Mutex<HashMap<(String, u16), (Vec<u8>, Instant)>>,
    /// Every host and port that has been in `cert_ok` since the start, also once it is taken back: an answer
    /// may still be on its way then. Nothing that such a server says is kept.
    cert_was: Mutex<Vec<(String, u16)>>,
    /// Negotiated TLS details and presented certificate summary of completed handshakes, by (host, port).
    tls_info: Mutex<HashMap<(String, u16), Arc<crate::shell::secinfo::TlsRecord>>>,
    /// Hosts that have asked to be reached over `https` only (RFC 6797): until when, and whether that goes
    /// for the names below them too. Not written to disk.
    hsts: Mutex<HashMap<String, (Instant, bool)>>,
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
            cert_tokens: Default::default(),
            listed_tokens: Default::default(),
            passed: Default::default(),
            cert_ok: Default::default(),
            cert_was: Default::default(),
            tls_info: Default::default(),
            hsts: Default::default(),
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
        let done: Callback = match req.note.take().map(|n| n.begin(&req.url)) {
            Some(n) => {
                let seen = times::seen(&req);
                Box::new(move |r| {
                    n.end(&r, r.as_ref().is_ok_and(&seen), true);
                    done(r)
                })
            }
            None => Box::new(done),
        };
        if let Some(t) = inside::me() {
            return t.fetch(req, done);
        }
        let clock = times::Clock::new();
        let id = self.begin(&req);
        req.track = Track::new(&req);
        let track = req.track.clone();
        let done = move |r: Result<Response, String>| {
            let r = match track {
                Some(t) => t.end(r),
                None => r,
            };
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
        // A server that wants to be reached safely is not asked openly. The safe address is another origin,
        // so this is as if the server had sent the request on: who follows that by itself is told to.
        let mut hops = 0;
        if let Some(to) = self.safely(&req.url) {
            if !req.follow {
                let from = req.initiator.iter().flat_map(|i| [("access-control-allow-origin".to_string(), i.origin()), ("access-control-allow-credentials".to_string(), "true".to_string())]);
                let headers = std::iter::once(("location".to_string(), to.to_string())).chain(from).collect();
                return done(Ok(Response { url: req.url, status: 307, status_text: "Internal Redirect".into(), headers, body: Default::default(), redirected: false, times: Default::default() }));
            }
            req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
            (req.url, hops) = (to, 1);
        }
        let key = req.url.server();
        let local = self.cache.has_fresh(&req);
        let job = Job { req, done, key, got: None, local, old: None, led: false, cleaned: false, hops, tries: 0, login: None, clock };
        // A one-time link from a certificate warning, which only a document navigation may follow.
        if job.req.url.scheme == "graviton-cert" {
            return self.open_cert_token(job);
        }
        self.enter(job, false);
    }

    /// Spends a one-time token from a certificate warning and opens the exact `https:` address that failed.
    fn open_cert_token(&'static self, mut job: Job) {
        let req = &job.req;
        if req.kind != Kind::Document || req.method != "GET" || req.url.query.is_some() || !valid_token(&req.url.path) {
            return (job.done)(Err(CERT_EXPIRED.into()));
        }
        let listed = self.listed_tokens.lock().unwrap().remove(&req.url.path).filter(|l| l.1.elapsed() < CERT_TOKEN_TTL);
        if let Some((u, _)) = listed {
            self.passed.lock().unwrap().insert(u.host.clone());
            job.key = u.server();
            job.req.url = u;
            job.local = self.cache.has_fresh(&job.req);
            job.hops += 1;
            return self.push(job, true);
        }
        match self.redeem_cert(&req.url.path, Instant::now()) {
            Ok(t) => {
                // Old pooled connections were made before this approval; start with a fresh one.
                self.idle.lock().unwrap().remove(&t.server());
                job.req.url = t;
                job.key = job.req.url.server();
                job.local = self.cache.has_fresh(&job.req);
                job.hops += 1;
                self.push(job, true);
            }
            Err(e) => (job.done)(Err(e)),
        }
    }

    /// The error for a page that filter lists warn of, with what the user needs to open it all the same.
    fn listed(&self, u: &Url) -> String {
        use ring::rand::SecureRandom;
        let mut raw = [0u8; 32];
        if ring::rand::SystemRandom::new().fill(&mut raw).is_err() {
            return BLOCKED.into();
        }
        let (token, mut l) = (hex_lower(&raw), self.listed_tokens.lock().unwrap());
        l.retain(|_, t| t.1.elapsed() < CERT_TOKEN_TTL);
        if l.len() >= CERT_PENDING {
            let oldest = l.iter().min_by_key(|t| t.1 .1).map(|t| t.0.clone());
            oldest.iter().for_each(|k| drop(l.remove(k)));
        }
        let mut u = Url { fragment: None, ..u.clone() };
        if u.to_string().len() > CERT_TARGET {
            (u.path, u.query) = ("/".into(), None);
        }
        let e = format!("{LISTED_ERR}{token}\t{u}");
        l.insert(token, (u, Instant::now()));
        e
    }

    /// Takes a token out of the map (once, even if it is expired), approves that exact certificate
    /// for that exact host and port, and returns the address to open.
    fn redeem_cert(&self, token: &str, now: Instant) -> Result<Url, String> {
        let Some(p) = self.cert_tokens.lock().unwrap().remove(token) else { return Err(CERT_EXPIRED.into()) };
        if now >= p.expires {
            return Err(CERT_EXPIRED.into());
        }
        let Some(t) = Url::parse(&p.target).filter(|u| u.scheme == "https" && u.fragment.is_none()) else { return Err(CERT_EXPIRED.into()) };
        let port = t.port.or(url::default_port(&t.scheme)).unwrap_or(443);
        if port != p.port || !t.host.trim_matches(['[', ']']).eq_ignore_ascii_case(&p.host) {
            return Err(CERT_EXPIRED.into());
        }
        // First this: no answer comes under the approval before it is known here.
        self.cert_was.lock().unwrap().push((p.host.clone(), p.port));
        self.cert_ok.lock().unwrap().insert((p.host, p.port), (p.sha256, now));
        Ok(t)
    }

    /// Whether nothing that this server says may be kept: its certificate holds, or held, only because the
    /// user said so. What is kept would be used without that question, also after a restart.
    fn on_trust(&self, u: &Url) -> bool {
        let was = self.cert_was.lock().unwrap();
        u.scheme == "https" && !was.is_empty() && was.contains(&(u.host.trim_matches(['[', ']']).to_ascii_lowercase(), u.port.unwrap_or(443)))
    }

    pub fn is_cert_bypassed(&self, host: &str, port: u16) -> bool {
        let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
        self.cert_ok.lock().unwrap().contains_key(&(h, port))
    }

    /// Withdraws session approval for a certificate and drops idle connections made under it.
    pub fn revoke_cert(&self, host: &str, port: u16) -> bool {
        let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
        let removed = self.cert_ok.lock().unwrap().remove(&(h.clone(), port)).is_some();
        let authority = if h.contains(':') { format!("[{h}]:{port}") } else { format!("{h}:{port}") };
        if let Some(u) = Url::parse(&format!("https://{authority}/")) {
            let key = u.server();
            self.idle.lock().unwrap().remove(&key);
            // One over HTTP/2 is never idle: it would go on taking requests.
            let two = self.queue.lock().unwrap().hosts.get_mut(&key).and_then(|h| match h.way.clone() {
                Way::Two(c) => {
                    h.way = Way::New;
                    Some(c)
                }
                _ => None,
            });
            two.iter().for_each(|c| c.hang_up());
        }
        removed
    }

    pub fn tls_info(&self, host: &str, port: u16) -> Option<Arc<crate::shell::secinfo::TlsRecord>> {
        let h = host.trim_matches(['[', ']']).to_ascii_lowercase();
        self.tls_info.lock().unwrap().get(&(h, port)).cloned()
    }

    fn note_tls(&self, host: &str, port: u16, u: &Url, c: &rustls::ClientConnection) {
        if let Some(rec) = crate::shell::secinfo::TlsRecord::from_conn(&u.server(), c) {
            let mut m = self.tls_info.lock().unwrap();
            if m.len() >= 256 {
                m.clear();
            }
            m.insert((host.to_ascii_lowercase(), port), Arc::new(rec));
        }
    }

    /// The TLS settings for a connection, using the pinned certificate only when this host and port were approved.
    fn tls_for_host(&self, host: &str, port: u16, old: bool) -> Arc<rustls::ClientConfig> {
        if let Some((sha, _)) = self.cert_ok.lock().unwrap().get(&(host.to_string(), port)).cloned() {
            let v = Arc::new(PinnedCertVerifier { host: host.to_string(), sha256: sha, inner: webpki_verifier() });
            return custom_tls(v, old);
        }
        self.tls(old)
    }

    /// Takes note of a server that says it is to be reached over `https` only from now on.
    fn learn_safe(&self, u: &Url, headers: &[(String, String)]) {
        let host = u.host.trim_end_matches('.');
        // Only a name can ask for it, and only over a connection whose certificate holds without the user's help.
        if u.scheme != "https" || host.is_empty() || host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok() || self.is_cert_bypassed(&u.host, u.port.unwrap_or(443)) {
            return;
        }
        // The first one counts.
        let Some((_, said)) = headers.iter().find(|(k, _)| k == "strict-transport-security") else { return };
        let (mut age, mut below) = (None, false);
        for d in said.split(';') {
            let (k, v) = d.split_once('=').unwrap_or((d, ""));
            match k.trim().to_ascii_lowercase().as_str() {
                "max-age" => age = v.trim().trim_matches('"').parse::<u64>().ok(),
                "includesubdomains" => below = true,
                _ => {}
            }
        }
        let Some(age) = age else { return };
        let (mut known, now) = (self.hsts.lock().unwrap(), Instant::now());
        if age == 0 {
            known.remove(host);
            return;
        }
        // A page can make up names without end. Those that are known are not given up for them.
        if known.len() >= 20_000 && !known.contains_key(host) {
            known.retain(|_, e| e.0 > now);
            if known.len() >= 20_000 {
                return;
            }
        }
        known.insert(host.into(), (now + Duration::from_secs(age.min(2 * 365 * 86400)), below));
    }

    /// Whether a host has asked to be reached over `https` only, itself or through a name above it.
    fn safe_only(&self, host: &str) -> bool {
        let (known, now) = (self.hsts.lock().unwrap(), Instant::now());
        let host = host.trim_end_matches('.');
        let mut name = host;
        loop {
            if known.get(name).is_some_and(|e| e.0 > now && (e.1 || name.len() == host.len())) {
                return true;
            }
            match name.split_once('.') {
                Some((_, rest)) => name = rest,
                None => return false,
            }
        }
    }

    /// The same address over `https`, if it is an open one and its server has asked for that.
    fn safely(&self, u: &Url) -> Option<Url> {
        if !matches!(u.scheme.as_str(), "http" | "ws") || !self.safe_only(&u.host) {
            return None;
        }
        let mut to = u.clone();
        to.set_scheme(if u.scheme == "ws" { "wss" } else { "https" });
        Some(to)
    }

    /// When a handshake failed because of the certificate, look at the leaf once more on its own connection
    /// so the warning names that exact certificate, and hand back an error carrying a one-time token.
    /// `page`: it is for the page in a tab, which alone can show the warning. What else asks is a page's
    /// script or for one, and would read the token in the error.
    fn cert_failed(&self, u: &Url, addrs: &[std::net::SocketAddr], host: &str, port: u16, e: io::Error, page: bool) -> String {
        let Some(cert) = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()).and_then(|r| match r {
            rustls::Error::InvalidCertificate(c) => Some(c.clone()),
            _ => None,
        }) else {
            return why_not_safe(host, e);
        };
        // Nor is there a way on where the server has asked for safe connections only (RFC 6797, 8.4).
        if u.scheme != "https" || !page || self.safe_only(host) {
            return format!("no safe connection to {host}: {}", cert_why(&cert));
        }
        let mut seen = None;
        for a in addrs.iter().take(2) {
            let Ok(mut s) = TcpStream::connect_timeout(a, Duration::from_secs(5)) else { continue };
            let _ = s.set_read_timeout(Some(Duration::from_secs(8)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(8)));
            let slot = Arc::new(Mutex::new(None));
            let v = Arc::new(CapturingVerifier { inner: webpki_verifier(), seen: slot.clone() });
            let Ok(name) = ServerName::try_from(host.to_string()) else { break };
            if let Ok(mut c) = rustls::ClientConnection::new(custom_tls(v, true), name) {
                while c.is_handshaking() {
                    if c.complete_io(&mut s).is_err() {
                        break;
                    }
                }
            }
            let got = slot.lock().unwrap().take();
            if let Some(sha) = got {
                seen = Some(sha);
                break;
            }
        }
        // The warning is about the certificate that going on accepts: the server may show another one each time.
        let Some((sha256, Some(cert))) = seen else { return format!("no safe connection to {host}: {}", cert_why(&cert)) };
        let mut raw = [0u8; 32];
        use ring::rand::SecureRandom;
        if ring::rand::SystemRandom::new().fill(&mut raw).is_err() {
            return format!("no safe connection to {host}: {}", cert_why(&cert));
        }
        let token = hex_lower(&raw);
        let now = Instant::now();
        let mut target = Url { fragment: None, ..u.clone() }.to_string();
        // A page can make as many of these as it likes, as long as it likes. Going on then leads to the
        // server's first page, and the oldest warning has to be loaded once more.
        if target.len() > CERT_TARGET {
            target = format!("{}/", u.server());
        }
        let mut tokens = self.cert_tokens.lock().unwrap();
        tokens.retain(|_, p| p.expires > now);
        if tokens.len() >= CERT_PENDING {
            let oldest = tokens.iter().min_by_key(|(_, p)| p.expires).map(|(k, _)| k.clone());
            oldest.iter().for_each(|k| drop(tokens.remove(k)));
        }
        tokens.insert(token.clone(), PendingCert { host: host.to_string(), port, sha256, target: target.clone(), expires: now + CERT_TOKEN_TTL });
        format!("{CERT_ERR}{token}\t{target}\t{}", cert_why(&cert))
    }

    /// Connects to a server that a page is about to need, unless it is one that is blocked anyway.
    pub fn warm(&'static self, u: Url, page: &Url) {
        if let Some(t) = inside::me() {
            return t.warm(u, page);
        }
        let u = self.safely(&u).unwrap_or(u);
        let blocked = |k| !matches!(self.verdict(&u, k, Some(page)), Verdict::Pass);
        let key = u.server();
        if !u.is_http() || traffic::shuns(&u, page) || [Kind::Script, Kind::Image, Kind::Fetch].into_iter().any(blocked) || self.queue.lock().unwrap().hosts.get(&key).is_some_and(|h| !matches!(h.way, Way::New)) {
            return;
        }
        let mut req = Request::get(u, Kind::Fetch, Some(page.clone()));
        req.method = "CONNECT".into();
        self.push(Job { req, done: Box::new(|_| ()), key, got: None, local: false, old: None, led: false, cleaned: false, hops: 0, tries: 0, login: None, clock: times::Clock::new() }, false);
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
            if q.workers >= WORKERS || std::thread::Builder::new().name("net".into()).stack_size(if cfg!(windows) { 4 << 20 } else { 512 << 10 }).spawn(move || self.worker()).is_err() {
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
                // These keep the thread until the server is done, see `spare`.
                let held = matches!(way, Some(Way::Trying | Way::One));
                let site = job.req.bound.clone().filter(|_| held);
                q.held += held as usize;
                if let Some(s) = &site {
                    *q.sites.entry(s.clone()).or_default() += 1;
                }
                drop(q);
                let _ = guard(|| {
                    self.work(job, way);
                    Ok(())
                });
                q = self.queue.lock().unwrap();
                q.busy -= here as usize;
                q.held -= held as usize;
                if let Some(s) = site {
                    if q.sites.get_mut(&s).is_some_and(|n| {
                        *n -= 1;
                        *n == 0
                    }) {
                        q.sites.remove(&s);
                    }
                }
                if held {
                    // Somebody may have waited for just this.
                    self.staff(&mut q);
                }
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
            got.iter().for_each(|raw| job.clock.heard(raw));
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
            return match r {
                // A rule of an extension leads elsewhere.
                Ok(r) if std::mem::take(&mut job.led) => self.answer(job, r, None),
                r => {
                    job.clock.t.kept = 1;
                    let r = r.map(|r| {
                        (job.clock.t.packed, job.clock.t.code) = (r.times.packed, r.times.code);
                        Response { redirected: job.hops > 0, times: job.timed(&r), ..r }
                    });
                    (job.done)(r)
                }
            };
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
            Some(Way::Trying) => match guard(|| self.connect(&job.req.url, false, job.req.kind == Kind::Document)).and_then(|(s, tls, line)| Ok((self.link(&job.key, s, tls)?, line))) {
                Ok(((way, c), line)) => {
                    conn = c;
                    job.clock.line(&line);
                    let mut q = self.queue.lock().unwrap();
                    q.hosts.entry(job.key.clone()).or_default().way = way.clone();
                    self.staff(&mut q);
                    way
                }
                Err(e) => {
                    // The others would only find out the same. But the warning with its token is for pages
                    // alone, whoever was first: a page that waited behind something else asks by itself, and
                    // whatever else waited behind a page gets the words without the token.
                    let page = |j: &Job| j.req.kind == Kind::Document;
                    let alone = !page(&job) && e.starts_with("no safe connection to ");
                    let plain = without_token(&e, &job.req.url);
                    let mut q = self.queue.lock().unwrap();
                    let (same, rest) = std::mem::take(&mut q.jobs).into_iter().partition(|j| j.key == job.key && !j.local && j.got.is_none() && !(alone && page(j)));
                    q.jobs = rest;
                    drop(q);
                    self.release(&job.key, Some(Way::New));
                    let same: VecDeque<Job> = same;
                    return std::iter::once(job).chain(same).for_each(|j| {
                        let e = if page(&j) { e.clone() } else { plain.clone() };
                        (j.done)(Err(e))
                    });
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

    /// Before anybody else, the service worker of who wants it is asked.
    fn enter(&'static self, mut job: Job, again: bool) {
        // For a document of another site this is not the one to ask. Its own process does.
        let req = &job.req;
        let strange = req.bound.as_deref().is_some_and(|b| b != "?" && b != crate::apart::outside::site(&req.url)) || req.kind == Kind::Frame && !req.within().is_empty();
        if req.by.as_ref().is_some_and(|b| b.new) && strange {
            job.req.by.take().iter().for_each(|b| serve::let_go(b));
        }
        // What the content blocker has something to say about does not get there.
        let asks = job.req.by.is_some() && job.req.url.is_http() && !job.req.cancelled() && matches!(self.verdict(&job.req.url, job.req.kind, job.req.initiator.as_ref()), Verdict::Pass);
        if !asks {
            let only = job.req.by.as_ref().is_some_and(|b| b.only || b.part);
            return if only { (job.done)(Err(serve::NOBODY.into())) } else { self.push(job, again) };
        }
        let part = job.req.by.as_ref().is_some_and(|b| b.part);
        job.clock.worked();
        let req = job.req.clone();
        serve::ask(&req, move |got| match got {
            Got::Pass | Got::None if job.req.by.as_ref().is_some_and(|b| b.only) => (job.done)(Err(serve::NOBODY.into())),
            Got::Pass | Got::None => {
                if matches!(got, Got::None) {
                    job.clock.t.work = 0;
                }
                self.push(job, again);
            }
            Got::No(e) => (job.done)(Err(e)),
            Got::With(r) if part => (job.done)(Ok(r)),
            // The answer leads elsewhere. Scripts follow that themselves.
            Got::With(r) if matches!(r.status, 301 | 302 | 303 | 307 | 308) && job.req.follow && !job.req.by.as_ref().is_some_and(|b| b.only) => self.answer(job, r, None),
            Got::With(r) => {
                job.clock.t.sw = r.times.sw;
                let redirected = r.redirected || job.hops > 0;
                let times = job.timed(&r);
                (job.done)(Ok(Response { redirected, times, ..r }))
            }
        });
    }

    /// Hands over a response, or follows it to another address.
    fn answer(&'static self, mut job: Job, resp: Response, packed: Option<Packed>) {
        if let Some(e) = job.old.take().filter(|_| resp.status == 304) {
            // A server that is only taken on trust does not say how long something is good for.
            let r = guard(|| if self.on_trust(&job.req.url) { e.open() } else { self.cache.renew(&job.req, e, &resp).open() });
            // It may have been kept with another fragment.
            let url = job.req.url.clone();
            job.clock.t.kept = 2;
            let r = r.map(|r| {
                (job.clock.t.packed, job.clock.t.code) = (r.times.packed, r.times.code);
                Response { redirected: job.hops > 0, url, times: job.clock.done(&job.req, &r), ..r }
            });
            return (job.done)(r);
        }
        if (200..400).contains(&resp.status) && !matches!(job.req.method.as_str(), "GET" | "HEAD" | "OPTIONS") {
            self.cache.changed(&job.req);
        }
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) && job.req.follow {
            if let Some(next) = resp.header("location").filter(|l| !l.is_empty()).and_then(|l| if resp.times.sw == serve::talk::OWN { Url::parse(l) } else { resp.url.join(l) }) {
                // Not openly to a server that wants to be reached safely.
                let next = self.safely(&next).unwrap_or(next);
                let next = match job.req.guard.as_ref().map_or(Ok(next.clone()), |g| g.turn(&next)) {
                    Ok(u) => u,
                    Err(e) => return (job.done)(Err(e)),
                };
                job.clock.moved(&job.req, &resp, &next);
                let req = &mut job.req;
                if job.hops >= 20 {
                    return (job.done)(Err("too many redirects".into()));
                }
                if resp.status == 303 && req.method != "HEAD" || (resp.status <= 302 && req.method == "POST") {
                    req.method = "GET".into();
                    req.body.clear();
                    req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
                }
                if next.server() != req.url.server() {
                    req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                }
                let frag = req.url.fragment.take();
                let from = std::mem::replace(&mut req.url, next);
                if req.url.fragment.is_none() {
                    req.url.fragment = frag;
                }
                // A server can only lead to what an extension lends. Nobody has asked for more than that: the user has gone to the
                // server, and only the process of an extension can speak for it.
                let foreign = |i: &Url| i.is_ext() && job.req.bound.as_deref().is_some_and(|b| *b != *i.site());
                if job.req.url.is_ext() && !from.is_ext() && job.req.initiator.as_ref().is_none_or(foreign) {
                    job.req.initiator = Some(from);
                }
                if let Some(a) = job.req.away.take_if(|_| job.req.url.is_http() && job.req.bound.as_deref() != Some(&job.req.url.site())) {
                    a.0(job.req);
                    return (job.done)(Err(crate::apart::ELSEWHERE.into()));
                }
                if let Some(t) = &job.req.track {
                    t.moved(&resp, &job.req.url);
                }
                job.hops += 1;
                job.tries = 0;
                job.key = job.req.url.server();
                job.local = self.cache.has_fresh(&job.req);
                // What a server says does not go through the service worker again, except for pages wherever they are sent.
                if resp.times.sw != 0 || job.req.by.as_ref().is_some_and(|b| b.new) && job.req.kind != Kind::Script {
                    return self.enter(job, true);
                }
                return self.push(job, true);
            }
        }
        if let Some((job, resp)) = self.log_in(job, resp) {
            self.done(job, resp, packed);
        }
    }

    /// The end of a job.
    fn done(&'static self, job: Job, mut resp: Response, packed: Option<Packed>) {
        (resp.redirected, resp.times) = (job.hops > 0, job.timed(&resp));
        if !job.req.endless() && !self.on_trust(&job.req.url) {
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
        if req.url.is_ext() {
            return Some(crate::ext::store::serve(&req.url, req.initiator.as_ref(), req.kind == Kind::Document));
        }
        if !req.url.is_http() {
            return Some(Err(format!("unsupported scheme {}", req.url.scheme)));
        }
        // What is in this address is for an extension that waits for it. Nobody else has to hear of it.
        if req.url.host.ends_with(crate::ext::more::ENDS_AT) {
            return Some(Err("this address only ends a login for an extension".into()));
        }
        match req.track.as_ref().map_or(Fate::Pass, |t| t.begin(req, job.hops)) {
            Fate::Pass => {}
            Fate::Block => return Some(Err(BLOCKED.into())),
            Fate::To(u) if u.starts_with("data:") => return Some(Url::parse(&u).ok_or("bad address".into()).and_then(|u| data_url(&u)).map(|r| {
                let headers = [r.headers, vec![("access-control-allow-origin".into(), "*".into())]].concat();
                Response { url: req.url.clone(), headers, ..r }
            })),
            Fate::To(u) => {
                job.led = true;
                return Some(Ok(lead(req, u)));
            }
        }
        // What a page that came safely is made of does not come openly, wherever a server sends the request
        // on to. Pictures and films are let through as before: they cannot do anything to the page.
        let open = req.url.scheme == "http" && !matches!(req.url.host.as_str(), "localhost" | "127.0.0.1" | "[::1]");
        if open && !matches!(req.kind, Kind::Document | Kind::Image | Kind::Media) && req.initiator.as_ref().is_some_and(|i| i.scheme == "https") {
            return Some(Err("mixed content blocked".into()));
        }
        match self.verdict(&req.url, req.kind, req.initiator.as_ref()) {
            Verdict::Pass => {}
            Verdict::Block => return Some(Err(BLOCKED.into())),
            Verdict::Give(mime, body) => return Some(Ok(stand_in(req, mime, body))),
            Verdict::To(u) if !job.cleaned && req.method == "GET" => {
                (job.led, job.cleaned) = (true, true);
                return Some(Ok(lead(req, u)));
            }
            Verdict::Warn if !self.passed.lock().unwrap().contains(&req.url.host) => return Some(Err(self.listed(&req.url))),
            Verdict::To(_) | Verdict::Warn => {}
        }
        job.old = self.cache.get(req);
        // If it cannot be unpacked, the server has to be asked after all.
        job.old.take_if(|e| e.good(req.kept)).and_then(|e| e.open().ok()).map(|r| Ok(Response { url: req.url.clone(), ..r }))
    }

    /// `page`: for the page in a tab, which may be offered to go on where the certificate is wrong.
    fn connect(&self, u: &Url, old: bool, page: bool) -> Result<(Sock, Option<rustls::ClientConnection>, times::Line), String> {
        let port = u.port.or(url::default_port(&u.scheme)).unwrap_or(80);
        if BAD_PORTS.contains(&port) {
            return Err(format!("port {port} is not for the web"));
        }
        let host = u.host.trim_matches(['[', ']']);
        let begin = Instant::now();
        let addrs: Vec<_> = (host, port).to_socket_addrs().map_err(|e| format!("DNS lookup failed for {host}: {e}"))?.collect();
        let mut last = "no address".to_string();
        let found = Instant::now();
        // IPv4 first: broken IPv6 is far more common than broken IPv4.
        for a in addrs.iter().filter(|a| a.is_ipv4()).chain(addrs.iter().filter(|a| a.is_ipv6())) {
            match TcpStream::connect_timeout(a, Duration::from_secs(8)).and_then(sock) {
                Ok(mut s) => {
                    let line = times::Line { begin, found, joined: Instant::now(), safe: None };
                    let _ = s.set_nodelay(true);
                    watch(&s);
                    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
                    let _ = s.set_write_timeout(Some(Duration::from_secs(30)));
                    if !matches!(u.scheme.as_str(), "https" | "wss") {
                        return Ok((s, None, line));
                    }
                    let name = ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
                    let host_key = host.to_ascii_lowercase();
                    let mut c = rustls::ClientConnection::new(self.tls_for_host(&host_key, port, old), name).map_err(|e| e.to_string())?;
                    while c.is_handshaking() {
                        if let Err(e) = c.complete_io(&mut s) {
                            return Err(self.cert_failed(u, &addrs, &host_key, port, e, page));
                        }
                    }
                    self.note_tls(&host_key, port, u, &c);
                    return Ok((s, Some(c), times::Line { safe: Some(Instant::now()), ..line }));
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("could not connect to {host}: {last}"))
    }

    /// Finds out what a new connection speaks.
    fn link(&'static self, key: &str, s: Sock, tls: Option<rustls::ClientConnection>) -> Result<(Way, Option<Conn>), String> {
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
        put("Accept-Language", &crate::system::accepted());
        put("Accept-Encoding", "gzip, deflate, br");
        if let Some(i) = &req.initiator {
            // strict-origin-when-cross-origin
            if i.is_http() && !(i.scheme == "https" && u.scheme == "http") {
                let r = if i.origin() == u.server() { Url { fragment: None, username: String::new(), password: String::new(), ..i.clone() }.to_string() } else { format!("{}/", i.origin()) };
                put("Referer", &r);
            }
            if (req.cors && i.origin() != u.server()) || !matches!(req.method.as_str(), "GET" | "HEAD") {
                put("Origin", &i.origin());
            }
        }
        put(
            "Sec-Fetch-Dest",
            match req.kind {
                _ if req.role == Use::Worker => "worker",
                _ if req.role == Use::Service => "serviceworker",
                _ if req.role == Use::Audio => "audio",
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
        let mode = match req.kind {
            Kind::Document | Kind::Frame => "navigate",
            _ if matches!(req.role, Use::Worker | Use::Service) => "same-origin",
            _ if req.cors => "cors",
            _ => "no-cors",
        };
        put("Sec-Fetch-Mode", mode);
        put(
            "Sec-Fetch-Site",
            match &req.initiator {
                None => "none",
                Some(i) if i.origin() == u.server() => "same-origin",
                // A page that is locked away from its origin is a stranger everywhere.
                Some(i) if i.around.origin.is_none() && i.site() == u.site() => "same-site",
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
        if let Some(t) = &req.track {
            t.sends(&mut h);
        }
        h
    }

    /// One request over HTTP/1.1, on `conn` if there is one already.
    fn exchange(&self, job: &Job, mut first: Option<Conn>) -> Result<Raw, String> {
        let req = &job.req;
        let key = req.url.server();
        // Whether the user has let a wrong certificate through for this server.
        let let_in = || self.is_cert_bypassed(&req.url.host, req.url.port.or(url::default_port(&req.url.scheme)).unwrap_or(80));
        let under = let_in();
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
            let mut line = None;
            let mut conn = match pooled.or(first.take()) {
                Some(c) => c,
                // Not HTTP/2, even if the server could: it may have asked for this.
                None => self.connect(&req.url, true, req.kind == Kind::Document).map(|(s, tls, l)| {
                    line = Some(l);
                    plain(s, tls)
                })?,
            };
            let asked = Instant::now();
            let w = conn.get_mut();
            (w.cancel, w.patience, w.heard) = (req.cancel.clone(), req.patience(), false);
            let sent = w.put(&msg).and_then(|_| w.pass(req, begun)).map_err(why);
            let r = match sent {
                Err(e) if !e.starts_with("closed") => Err(e),
                // Some answer and hang up before they have heard everything.
                sent => read_response(self, req, &mut conn, Raw { http: 1, asked: Some(asked), line, ..Raw::default() }, job.clock).map_err(|e| sent.err().unwrap_or(e)),
            };
            match r {
                Ok((raw, keep)) => {
                    if keep {
                        let mut idle = self.idle.lock().unwrap();
                        let v = idle.entry(key).or_default();
                        // Not if that has been taken back meanwhile: `revoke_cert` could not find this one.
                        if v.len() < MAX_PER_HOST && (!under || let_in()) {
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
        let Raw { status, text, mut headers, mut body, .. } = raw;
        self.bytes_in.fetch_add(body.len() as u64, Ordering::Relaxed);
        let parts = req.pieces.as_ref().and_then(|p| p.end()).transpose()?;
        let taken = parts.is_some();
        if !taken {
            // An extension can keep the server from setting some. What the cache keeps is as the server has sent it.
            match &req.track {
                Some(t) => self.take_cookies(req, &t.over(&headers)),
                None => self.take_cookies(req, &headers),
            }
        }
        self.learn_safe(&req.url, &headers);
        let mut packed = None;
        if let Some(enc) = headers.iter().find(|(k, _)| k == "content-encoding").map(|(_, v)| v.to_ascii_lowercase()) {
            body.shrink_to_fit();
            let raw = Arc::new(body);
            body = if taken { vec![] } else { unpack(&enc, &raw)? };
            packed = Some((raw, enc));
            headers.retain(|(k, _)| k != "content-encoding" && k != "content-length");
        }
        Ok((Response { url: req.url.clone(), status, status_text: text, headers, body: Arc::new(body), redirected: false, times: times::Times { whole: parts.unwrap_or(0) as u64, ..Default::default() } }, packed))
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

/// Reads a response over HTTP/1.1 into `raw`. Also returns whether the connection can be used again.
fn read_response(net: &Net, req: &Request, c: &mut Conn, mut raw: Raw, clock: times::Clock) -> Result<(Raw, bool), String> {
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
    // A server could go on for ever with answers that come before the answer. More than a few are rare.
    for _ in 0..100 {
        let mut st = line(c)?;
        raw.heard = Some(Instant::now());
        // Some have sent an empty line too many after the answer before.
        while st.is_empty() {
            st = line(c)?;
        }
        let mut p = st.splitn(3, ' ');
        let v10 = p.next() == Some("HTTP/1.0");
        raw.http = if v10 { 3 } else { 1 };
        let status: u16 = p.next().and_then(|s| s.parse().ok()).ok_or("malformed response")?;
        let text = p.next().unwrap_or("").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut size = 0;
        loop {
            let l = line(c)?;
            if l.is_empty() {
                break;
            }
            size += l.len();
            // Lines that go on from the one before make no new header, but they are not without end either.
            if headers.len() > 500 || size > MAX_HEAD {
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
            p.head(net, req, status, &text, &headers, clock.with(&raw));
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
        return Ok((Raw { status, text, headers, body, ..raw }, keep));
    }
    Err("malformed response".into())
}

/// How to encrypt for servers that these roots vouch for, and the same only for HTTP/1.1.
fn tls_for(roots: rustls::RootCertStore) -> [Arc<rustls::ClientConfig>; 2] {
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(kem::provider())).with_safe_default_protocol_versions().expect("tls versions").with_root_certificates(roots).with_no_client_auth();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    let tls1 = Arc::new(tls.clone());
    tls.alpn_protocols.insert(0, b"h2".to_vec());
    [Arc::new(tls), tls1]
}

/// A panic while handling one response must not take the request's answer with it.
fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("internal network error".into()))
}

fn plain(s: Sock, tls: Option<rustls::ClientConnection>) -> Conn {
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
    match e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
        Some(rustls::Error::InvalidCertificate(c)) => format!("no safe connection to {host}: {}", cert_why(c)),
        _ => format!("no safe connection to {host}: {e}"),
    }
}

/// Prefix of a certificate failure string that carries a token, the target URL and the reason, tab-separated.
const CERT_ERR: &str = "cert-error\t";
const CERT_EXPIRED: &str = "that permission to open this site has expired or was already used — reload it and try again";
const CERT_TOKEN_TTL: Duration = Duration::from_secs(10 * 60);
/// How many warnings can wait for the user at a time, and how long the address of one may be: servers
/// do not take longer ones either.
const CERT_PENDING: usize = 128;
const CERT_TARGET: usize = 8 << 10;

/// A permission the user has not granted yet: shown once on a warning page, spent by the first click.
struct PendingCert {
    host: String,
    port: u16,
    sha256: Vec<u8>,
    target: String,
    expires: Instant,
}

/// The same failure in words alone, for who must not get the token.
fn without_token(e: &str, u: &Url) -> String {
    if e.starts_with(LISTED_ERR) {
        return format!("{} is on a list of harmful pages", u.host);
    }
    match e.strip_prefix(CERT_ERR).and_then(|r| r.splitn(3, '\t').nth(2)) {
        Some(why) => format!("no safe connection to {}: {why}", u.host.trim_matches(['[', ']'])),
        None => e.into(),
    }
}

pub fn valid_token(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex_lower(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

fn sha256_of(b: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref().to_vec()
}

/// Plain words for a certificate problem, without `Other(OtherError(...))` wrappers.
fn cert_why(c: &rustls::CertificateError) -> String {
    use rustls::CertificateError::*;
    let what = match c {
        Expired | ExpiredContext { .. } => "its certificate has expired, or this computer's clock is wrong",
        NotValidYet | NotValidYetContext { .. } => "its certificate is not valid yet, or this computer's clock is wrong",
        NotValidForName | NotValidForNameContext { .. } => "its certificate is for another name or address, not this one",
        UnknownIssuer => "its certificate is self-signed or not signed by a trusted certificate authority",
        Revoked => "its certificate has been revoked by its issuer",
        BadEncoding => "its certificate could not be read",
        InvalidPurpose | InvalidPurposeContext { .. } => "its certificate is not meant for securing websites",
        _ if format!("{c:?}").contains("CaUsedAsEndEntity") => "its certificate is self-signed (it is marked as a certificate authority, which a website must not use)",
        _ => "its certificate is not trusted by this browser",
    };
    what.to_string()
}

/// The normal web roots and algorithms, for chain/signature checks we still want to run.
#[allow(deprecated)]
fn webpki_verifier() -> Arc<rustls::client::WebPkiServerVerifier> {
    static V: OnceLock<Arc<rustls::client::WebPkiServerVerifier>> = OnceLock::new();
    V.get_or_init(|| {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots: rustls::RootCertStore = webpki_roots::TLS_SERVER_ROOTS.iter().cloned().collect();
        rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider).build().expect("webpki roots")
    })
    .clone()
}

fn custom_tls(v: Arc<dyn ServerCertVerifier>, old: bool) -> Arc<rustls::ClientConfig> {
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(kem::provider()))
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .dangerous()
        .with_custom_certificate_verifier(v)
        .with_no_client_auth();
    tls.alpn_protocols = if old { vec![b"http/1.1".to_vec()] } else { vec![b"h2".to_vec(), b"http/1.1".to_vec()] };
    Arc::new(tls)
}

/// Whether the name the TLS handshake asked about is the host that was approved.
fn name_matches(server_name: &ServerName<'_>, host: &str) -> bool {
    match server_name {
        ServerName::DnsName(d) => host.parse::<std::net::IpAddr>().is_err() && d.as_ref().eq_ignore_ascii_case(host),
        ServerName::IpAddress(ip) => host.parse::<std::net::IpAddr>().is_ok_and(|want| want == std::net::IpAddr::from(*ip)),
        _ => false,
    }
}

/// Lets through only the exact leaf certificate the user approved for this host, while still checking
/// that the server proves possession of the matching private key in the TLS handshake.
#[derive(Debug)]
struct PinnedCertVerifier {
    host: String,
    sha256: Vec<u8>,
    inner: Arc<rustls::client::WebPkiServerVerifier>,
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(&self, end_entity: &CertificateDer<'_>, intermediates: &[CertificateDer<'_>], server_name: &ServerName<'_>, ocsp_response: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        if let Ok(r) = self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
            return Ok(r);
        }
        if name_matches(server_name, &self.host) && sha256_of(end_entity.as_ref()) == self.sha256 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer))
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Records the leaf's fingerprint during one extra handshake that is still expected to fail, and what is
/// wrong with that very certificate.
#[derive(Debug)]
struct CapturingVerifier {
    inner: Arc<rustls::client::WebPkiServerVerifier>,
    seen: Arc<Mutex<Option<(Vec<u8>, Option<rustls::CertificateError>)>>>,
}

impl ServerCertVerifier for CapturingVerifier {
    fn verify_server_cert(&self, end_entity: &CertificateDer<'_>, intermediates: &[CertificateDer<'_>], server_name: &ServerName<'_>, ocsp_response: &[u8], now: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let r = self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now);
        let why = match &r {
            Err(rustls::Error::InvalidCertificate(c)) => Some(c.clone()),
            _ => None,
        };
        *self.seen.lock().unwrap() = Some((sha256_of(end_entity.as_ref()), why));
        r
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Has the system find out when a server cannot be reached any more: networks lose connections without a word.
fn watch(s: &Sock) {
    // SO_KEEPALIVE; TCP_KEEPIDLE and TCP_KEEPINTVL in seconds; TCP_USER_TIMEOUT, for what it does not confirm.
    #[cfg(target_os = "linux")]
    set(s, &[(1, 9, 1), (6, 4, 45), (6, 5, 10), (6, 18, 60_000)]);
    // The last two have other names here: TCP_KEEPCNT, and TCP_RXT_CONNDROPTIME or TCP_MAXRT in seconds.
    #[cfg(target_os = "macos")]
    set(s, &[(0xffff, 8, 1), (6, 0x10, 45), (6, 0x101, 10), (6, 0x102, 6), (6, 0x80, 60)]);
    #[cfg(windows)]
    set(s, &[(0xffff, 8, 1), (6, 3, 45), (6, 17, 10), (6, 16, 6), (6, 5, 60)]);
}
/// The system takes no more of an upload than it can send soon, so that it is known how far that is.
/// Windows decides that by itself.
fn little_ahead(s: &Sock) {
    // TCP_NOTSENT_LOWAT
    #[cfg(unix)]
    set(s, &[(6, if cfg!(target_os = "macos") { 0x201 } else { 25 }, 2 * PIECE as i32)]);
    #[cfg(windows)]
    let _ = s;
}
fn set(s: &Sock, l: &[(i32, i32, i32)]) {
    #[cfg(unix)]
    use std::os::fd::{AsRawFd, RawFd as Raw};
    #[cfg(windows)]
    use std::os::windows::io::{AsRawSocket, RawSocket as Raw};
    #[cfg_attr(windows, link(name = "ws2_32"))]
    extern "C" {
        fn setsockopt(s: Raw, level: i32, name: i32, v: *const i32, n: u32) -> i32;
    }
    #[cfg(unix)]
    let raw = s.as_raw_fd();
    #[cfg(windows)]
    let raw = s.as_raw_socket();
    for &(level, name, v) in l {
        // SAFETY: the socket is open and `v` is as long as it says.
        unsafe { setsockopt(raw, level, name, &v, 4) };
    }
}

fn unpack(enc: &str, b: &[u8]) -> Result<Vec<u8>, String> {
    // Nobody packs more than twice, and every step can be a copy of all of it.
    if enc.split(',').count() > 5 {
        return Err("packed too many times".into());
    }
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

/// The file with this name out of a ZIP archive, in whichever folder it is. `None` if anything about it is wrong.
pub fn out_of_zip(b: &[u8], name: &str) -> Option<Vec<u8>> {
    let n16 = |at: usize| Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize);
    let n32 = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    // The list of files is found from the end, where there may be a comment of up to 64 KiB.
    let end = (b.len().saturating_sub(22 + 0xffff)..=b.len().checked_sub(22)?).rev().find(|i| b[*i..].starts_with(b"PK\x05\x06"))?;
    let mut at = n32(end + 16)?;
    for _ in 0..n16(end + 10)? {
        if !b.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (method, crc, packed, size, from) = (n16(at + 10)?, n32(at + 16)?, n32(at + 20)?, n32(at + 24)?, n32(at + 42)?);
        let next = at + 46 + n16(at + 28)?;
        if b.get(at + 46..next)?.rsplit(|c| *c == b'/').next() == Some(name.as_bytes()) {
            let data = from + 30 + n16(from + 26)? + n16(from + 28)?;
            let data = b.get(data..data.checked_add(packed)?)?;
            let out = match method {
                0 => data.to_vec(),
                8 if size <= MAX_BODY => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size).ok()?,
                _ => return None,
            };
            return (out.len() == size && crate::gfx::image::crc(&out) as usize == crc).then_some(out);
        }
        at = next + n16(at + 30)? + n16(at + 32)?;
    }
    None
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

pub fn data_url(u: &Url) -> Result<Response, String> {
    let (meta, data) = u.path.split_once(',').ok_or("bad data url")?;
    let raw = url::percent_decode(data);
    let (mime, body) = match meta.strip_suffix(";base64") {
        Some(m) => (m, base64_decode(&raw)),
        None => (meta, raw),
    };
    let mime = if mime.is_empty() { "text/plain;charset=US-ASCII" } else { mime };
    Ok(Response { url: u.clone(), status: 200, status_text: "OK".into(), headers: vec![("content-type".into(), mime.into())], body: Arc::new(body), redirected: false, times: Default::default() })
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
    fn letters_in_pieces() {
        for (b, label, want) in [
            (&b"a\x83"[..], "Shift_JIS", 1),
            (b"\x83\x83\xb1", "Shift_JIS", 0),
            (b"\x83\x83\x83", "Shift_JIS", 1),
            (b"\x81\x30\x81", "gb18030", 3),
            (b"\x81\x30\x81\x30", "gb18030", 0),
            (b"\x8f\xa2", "EUC-JP", 2),
            (b"\xc7\xd1\xb1", "EUC-KR", 1),
            (b"\xa4 \xa4", "Big5", 1),
            (b"\x1b$", "ISO-2022-JP", 2),
            (b"\xe9", "windows-1252", 0),
            (b"", "GBK", 0),
        ] {
            assert_eq!(unfinished(b, label), want, "{b:?} {label}");
        }
        assert_eq!(charset(b"<meta charset=x-user-defined>", None).unwrap(), "windows-1252");
        assert_eq!(charset(b"", Some("text/html;charset=x-user-defined")).unwrap(), "x-user-defined");
    }
    #[test]
    fn a_page_without_https_is_a_stranger_to_its_site_with_it() {
        let ask = |from: &str, to: &str, kind| Request::get(Url::parse(to).unwrap(), kind, Url::parse(from)).reach();
        assert!(ask("http://bank.example/", "https://bank.example/pay", Kind::Fetch) == cookies::Reach::Any);
        assert!(ask("http://bank.example/", "https://bank.example/pay", Kind::Document) == cookies::Reach::Link);
        assert!(ask("https://bank.example/", "https://bank.example/pay", Kind::Fetch) == cookies::Reach::Same);
        assert!(ask("http://bank.example/", "http://bank.example/pay", Kind::Fetch) == cookies::Reach::Same);
        assert!(ask("https://bank.example/", "http://bank.example/pay", Kind::Fetch) == cookies::Reach::Same);
    }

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
        let text: String = (0..400_000u32).map(|i| char::from(b'a' + (i.wrapping_mul(i) % 23) as u8)).collect();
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
    fn servers_lead_to_no_files_of_extensions() {
        use crate::ext::{folder, store::{self, Agreed, Entry, Shelf}};
        let _alone = store::tests::alone();
        let (shelf, id) = (Shelf(folder::tests::place("led")), "c".repeat(32));
        let m = r#"{"manifest_version": 3, "name": "x", "version": "1", "web_accessible_resources": [{"resources": ["lent.txt"], "matches": ["http://127.0.0.1/*"]}]}"#;
        shelf.keep(&id, &vec![("manifest.json".into(), m.into()), ("lent.txt".into(), b"lent".to_vec()), ("own.txt".into(), b"own".to_vec())]).unwrap();
        let e = Entry { id: id.clone(), on: true, agreed: Some(Agreed::to(&shelf.manifest(&id).unwrap().0)), ..Default::default() };
        store::set_live(vec![Arc::new(shelf.start(&e, vec![]).unwrap())]);
        let to = id.clone();
        let at = server(move |_, h| (format!("HTTP/1.1 302 Go\r\nLocation: chrome-extension://{to}{}\r\nContent-Length: 0\r\n\r\n", h.split(' ').nth(1).unwrap()), false));
        let net = client();
        let me = format!("chrome-extension://{id}");
        let get = |file: &str, kind, from: Option<&str>, bound: Option<&str>| {
            wait(ask(net, "GET", &format!("{at}/{file}"), |r| (r.kind, r.initiator, r.bound) = (kind, from.map(|f| Url::parse(f).unwrap()), bound.map(Into::into))))
        };
        // The user goes there, a page asks, and a page says that it is the extension.
        for (from, bound) in [(None, None), (Some(&*at), Some("127.0.0.1")), (Some(&*me), Some("127.0.0.1"))] {
            for kind in [Kind::Document, Kind::Fetch] {
                assert_eq!(get("lent.txt", kind, from, bound).as_deref(), Ok("lent"));
                assert!(get("own.txt", kind, from, bound).unwrap_err().contains("web_accessible_resources"), "{from:?}");
            }
        }
        // It may read its own files, however it gets to them.
        assert_eq!(get("own.txt", Kind::Fetch, Some(&me), Some(&me)).as_deref(), Ok("own"));
        store::set_live(vec![]);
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
            // Windows forgets what has come when the other side ends a connection without reading the rest.
            if cfg!(windows) {
                std::io::copy(&mut s, &mut std::io::sink()).unwrap();
            }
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

    #[test]
    fn cert_token_urls_parse_cleanly() {
        let hex = "0123456789abcdef".repeat(4);
        let s = format!("graviton-cert:{hex}");
        let u = Url::parse(&s).expect("parses");
        assert_eq!((u.scheme.as_str(), u.host.as_str(), u.path.as_str(), u.opaque), ("graviton-cert", "", hex.as_str(), true));
        assert_eq!(u.to_string(), s);
        assert_eq!(Url::parse(&u.to_string()).unwrap(), u);
        assert!(u.query.is_none() && valid_token(&u.path));
        assert!(!valid_token(&format!("{hex}x")) && !valid_token(&hex.to_uppercase()));
    }

    #[test]
    fn cert_tokens_are_single_use_and_expire() {
        let net = client();
        let now = Instant::now();
        let tok = "a".repeat(64);
        net.cert_tokens.lock().unwrap().insert(tok.clone(), PendingCert { host: "example.test".into(), port: 8443, sha256: vec![7; 32], target: "https://example.test:8443/a/b?q=1".into(), expires: now + Duration::from_secs(60) });
        let t = net.redeem_cert(&tok, now).expect("first use works");
        assert_eq!(t.to_string(), "https://example.test:8443/a/b?q=1");
        assert!(net.cert_ok.lock().unwrap().get(&("example.test".into(), 8443)).is_some_and(|(sha, _)| *sha == vec![7; 32]));
        assert!(net.redeem_cert(&tok, now).is_err(), "second use of the same token must fail");

        // Expired: removed, nothing approved.
        net.cert_tokens.lock().unwrap().insert(tok.clone(), PendingCert { host: "other.test".into(), port: 8443, sha256: vec![8; 32], target: "https://other.test:8443/".into(), expires: now });
        assert!(net.redeem_cert(&tok, now).is_err());
        assert!(!net.cert_ok.lock().unwrap().contains_key(&("other.test".into(), 8443)));

        // Only exact https targets can ever approve anything, and only document loads redeem.
        net.cert_tokens.lock().unwrap().insert(tok.clone(), PendingCert { host: "plain.test".into(), port: 80, sha256: vec![9; 32], target: "http://plain.test/".into(), expires: now + Duration::from_secs(60) });
        assert!(net.redeem_cert(&tok, now).is_err());
        assert!(!net.cert_ok.lock().unwrap().contains_key(&("plain.test".into(), 80)));

        let tok2 = "b".repeat(64);
        net.cert_tokens.lock().unwrap().insert(tok2.clone(), PendingCert { host: "sub.test".into(), port: 443, sha256: vec![1; 32], target: "https://sub.test/".into(), expires: now + Duration::from_secs(60) });
        assert_eq!(wait(ask(net, "GET", &format!("graviton-cert:{tok2}"), |r| r.kind = Kind::Fetch)).unwrap_err(), CERT_EXPIRED);
        assert!(net.cert_tokens.lock().unwrap().contains_key(&tok2), "refused non-document load did not spend or approve");
        assert!(net.cert_ok.lock().unwrap().get(&("sub.test".into(), 443)).is_none());
    }

    /// One answer for each connection: `route` says what for.
    #[test]
    fn listed_pages_open_only_when_the_user_says_so() {
        let net = client();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            let mut b = [0; 4096];
            let n = std::io::Read::read(&mut s, &mut b).unwrap_or(0);
            let body = String::from_utf8_lossy(&b[..n]).lines().next().unwrap_or("").to_string();
            let _ = std::io::Write::write_all(&mut s, format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        });
        *net.filter.write().unwrap() = Some(Box::new(|u, k, _| match (k, u.path.as_str(), &u.query) {
            (Kind::Document, "/bad", _) => Verdict::Warn,
            (_, "/to", _) => Verdict::To(format!("{}/there?again", u.origin())),
            // It would go on for ever if it could.
            (_, "/there", Some(_)) => Verdict::To(format!("{}/to", u.origin())),
            _ => Verdict::Pass,
        }));
        let page = |p: &str| wait(ask(net, "GET", p, |r| r.kind = Kind::Document));
        let e = page(&format!("{at}/bad?x")).unwrap_err();
        let (token, target) = e.strip_prefix(LISTED_ERR).and_then(|r| r.split_once('\t')).expect("a warning");
        assert_eq!(target, format!("{at}/bad?x"));
        // Only a page can use the link, and only once.
        assert!(wait(ask(net, "GET", &format!("graviton-cert:{token}"), |r| r.kind = Kind::Fetch)).is_err());
        assert_eq!(page(&format!("graviton-cert:{token}")).unwrap(), "GET /bad?x HTTP/1.1");
        assert!(page(&format!("graviton-cert:{token}")).is_err());
        // From then on the host is let through, without anything that is said about certificates.
        assert!(page(&format!("{at}/bad")).is_ok() && net.cert_ok.lock().unwrap().is_empty());
        assert_eq!(page(&format!("{at}/to")).unwrap(), "GET /there?again HTTP/1.1");
    }

    #[test]
    fn pinned_verifier_checks_fingerprint_and_name() {
        let cert: CertificateDer<'static> = include_bytes!("../../tests/tls.crt").to_vec().into();
        let sha = sha256_of(cert.as_ref());
        let v = PinnedCertVerifier { host: "localhost".into(), sha256: sha.clone(), inner: webpki_verifier() };
        let name = ServerName::try_from("localhost").unwrap();
        let now = UnixTime::now();
        assert!(v.verify_server_cert(&cert, &[], &name, &[], now).is_ok());
        let wrong_name = ServerName::try_from("other.example").unwrap();
        assert!(v.verify_server_cert(&cert, &[], &wrong_name, &[], now).is_err());
        let bad_sha = PinnedCertVerifier { host: "localhost".into(), sha256: vec![0; 32], inner: webpki_verifier() };
        assert!(bad_sha.verify_server_cert(&cert, &[], &name, &[], now).is_err());

        assert!(name_matches(&ServerName::try_from("127.0.0.1").unwrap(), "127.0.0.1"));
        assert!(!name_matches(&ServerName::try_from("127.0.0.2").unwrap(), "127.0.0.1"));
        assert!(name_matches(&ServerName::try_from("LOCALHOST").unwrap(), "localhost"));
        assert!(!name_matches(&ServerName::try_from("127.0.0.1").unwrap(), "localhost"));
        assert_eq!(v.supported_verify_schemes(), v.inner.supported_verify_schemes());
        assert!(!v.supported_verify_schemes().is_empty());
    }

    #[test]
    fn tokens_are_for_pages_only() {
        let u = Url::parse("https://[::1]:8443/a").unwrap();
        let e = format!("{CERT_ERR}{}\thttps://[::1]:8443/a\tits certificate has expired", "a".repeat(64));
        assert_eq!(without_token(&e, &u), "no safe connection to ::1: its certificate has expired");
        assert_eq!(without_token("timed out", &u), "timed out");
        assert!(!without_token(&client().listed(&u), &u).contains('\t'));
    }

    #[test]
    fn safely_from_then_on() {
        let net = client();
        let u = |s: &str| Url::parse(s).unwrap();
        let say = |at: &str, v: &str| net.learn_safe(&u(at), &[("strict-transport-security".to_string(), v.to_string())]);
        let to = |at: &str| net.safely(&u(at)).map(|u| u.to_string());
        // Not over an open connection, not for an address in numbers, not without an age, and not where
        // the user has let a wrong certificate through.
        net.cert_ok.lock().unwrap().insert(("c.example".into(), 443), (vec![], Instant::now()));
        for (at, v) in [("http://a.example/", "max-age=600"), ("https://127.0.0.1/", "max-age=600"), ("https://a.example/", "includeSubDomains"), ("https://c.example/", "max-age=600")] {
            say(at, v);
        }
        assert!(to("http://a.example/").is_none() && to("http://127.0.0.1/").is_none() && to("http://c.example/").is_none());
        say("https://a.example/", "max-age=\"600\"; includeSubDomains");
        say("https://b.example/", "MAX-AGE=600");
        assert_eq!(to("http://a.example/x?y").as_deref(), Some("https://a.example/x?y"));
        assert_eq!(to("ws://www.a.example:8080/").as_deref(), Some("wss://www.a.example:8080/"));
        assert_eq!(to("http://b.example./").as_deref(), Some("https://b.example./"));
        assert!(to("http://www.b.example/").is_none() && to("http://example/").is_none() && to("https://a.example/").is_none());
        // Who follows by itself is told where to, and sees that it is another origin.
        let r = ask(net, "GET", "http://a.example/x", |r| r.follow = false).recv().unwrap().unwrap();
        assert_eq!((r.status, r.header("location")), (307, Some("https://a.example/x")));
        // The server can take it back.
        say("https://a.example/", "max-age=0");
        assert!(to("http://a.example/").is_none());
    }

    #[test]
    fn what_is_not_asked_at_all() {
        let net = client();
        // Other services, and parts of a safe page that would come openly.
        assert_eq!(wait(ask(net, "GET", "http://127.0.0.1:6667/", |_| ())).unwrap_err(), "port 6667 is not for the web");
        let from = Url::parse("https://a.example/");
        for (kind, to, mixed) in [(Kind::Script, "http://b.example/", true), (Kind::Frame, "http://b.example/", true), (Kind::Script, "http://localhost:6667/", false), (Kind::Image, "http://127.0.0.1:6667/", false)] {
            let e = wait(ask(net, "GET", to, |r| (r.kind, r.initiator) = (kind, from.clone()))).unwrap_err();
            assert_eq!(e == "mixed content blocked", mixed, "{kind:?} {to}: {e}");
        }
        assert!(unpack("x,x,x,x,x,x", b"a").is_err());
        assert_eq!(unpack("x, identity", b"a").unwrap(), b"a");
    }

    #[test]
    fn nothing_is_kept_on_trust() {
        let net = client();
        let now = Instant::now();
        let tok = "c".repeat(64);
        net.cert_tokens.lock().unwrap().insert(tok.clone(), PendingCert { host: "example.test".into(), port: 8443, sha256: vec![7; 32], target: "https://example.test:8443/".into(), expires: now + Duration::from_secs(60) });
        let on = |s: &str| net.on_trust(&Url::parse(s).unwrap());
        assert!(!on("https://example.test:8443/a"));
        net.redeem_cert(&tok, now).unwrap();
        assert!(on("https://example.test:8443/a") && !on("https://example.test/a") && !on("http://example.test:8443/a") && !on("https://www.example.test:8443/a"));
        // Also once it is taken back: an answer may still be on its way.
        assert!(net.revoke_cert("example.test", 8443) && !net.is_cert_bypassed("example.test", 8443));
        assert!(on("https://example.test:8443/a"));
    }

    /// A page that is locked away from its origin is a stranger to its own server as well.
    #[test]
    fn locked_away() {
        let at = server(|_, h| (ok(&format!("{} {}", h.contains("Cookie: s=1"), h.split("Sec-Fetch-Site: ").nth(1).map_or("", |t| t.split('\r').next().unwrap()))), false));
        let net = client();
        let page = Url::parse(&at).unwrap();
        net.set_cookie(&page, "s=1; SameSite=Strict", cookies::Reach::Same, "");
        let mut shut = page.clone();
        shut.around.origin = Some("null".into());
        for (from, want) in [(page, "true same-origin"), (shut, "false cross-site")] {
            assert_eq!(wait(ask(net, "GET", &format!("{at}/x"), |r| r.initiator = Some(from))).unwrap(), want);
        }
    }
}

#[cfg(test)]
mod names {
    use super::*;

    #[test]
    fn of_downloads() {
        let of = |head: &str, url: &str, mime: &str, wish: &str| {
            let headers = vec![("content-type".into(), mime.into()), ("content-disposition".into(), head.into())];
            Response { url: Url::parse(url).unwrap(), status: 200, status_text: String::new(), headers, body: Default::default(), redirected: false, times: Default::default() }.file_name(wish)
        };
        for (head, name) in [
            ("attachment; filename=\"a;b, c.txt\"", "a;b, c.txt"),
            ("attachment; filename=\"with \\\"quote\\\".txt\"; size=5", if cfg!(windows) { "with _quote_.txt" } else { "with \"quote\".txt" }),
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
