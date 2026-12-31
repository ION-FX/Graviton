//! When the parts of a request have happened and how large its answer was, for `performance`.
use super::url::Url;
use super::{Kind, Raw, Request, Response};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How a connection was made.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub begin: Instant,
    /// The address of the server was found.
    pub found: Instant,
    pub joined: Instant,
    /// The encryption is ready, if there is one.
    pub safe: Option<Instant>,
}

/// Times are in microseconds after the request was asked for. What has not happened is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    /// When the last server that has sent it on had done so.
    pub moved: u32,
    pub begin: u32,
    pub found: u32,
    pub joined: u32,
    pub safe: u32,
    pub asked: u32,
    pub heard: u32,
    /// How large the body was on its way, and unpacked.
    pub packed: u64,
    pub whole: u64,
    /// How it was packed, see `PACKED`.
    pub code: u8,
    /// Which HTTP it was, see `SPOKEN`. 0 if nobody was asked.
    pub http: u8,
    /// 1: the cache had it, 2: the server said that what the cache had is still right.
    pub kept: u8,
    /// How often it was sent on.
    pub hops: u8,
    /// All servers on the way have let the page see when all this was. Of its own origin it always may.
    pub open: bool,
    /// It was never sent on to another origin.
    pub own: bool,
    /// A service worker has answered, and with whose answer: a place in `serve::talk::SORT`.
    pub sw: u8,
    /// When it was asked.
    pub work: u32,
}

pub const SPOKEN: [&str; 4] = ["", "http/1.1", "h2", "http/1.0"];
pub const PACKED: [&str; 6] = ["", "gzip", "br", "deflate", "zstd", "@unknown"];
/// The place of a `content-encoding` in `PACKED`.
pub fn code(enc: &str) -> u8 {
    let enc = enc.trim();
    if enc.is_empty() || enc.eq_ignore_ascii_case("identity") {
        return 0;
    }
    PACKED.iter().position(|p| p.eq_ignore_ascii_case(enc)).unwrap_or(PACKED.len() - 1) as u8
}

/// What is known while a request is under way.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    begun: Instant,
    pub t: Times,
    /// It has been asked for at another origin than that of the page.
    away: bool,
}
impl Clock {
    pub fn new() -> Clock {
        Clock { begun: Instant::now(), t: Times { open: true, own: true, ..Times::default() }, away: false }
    }
    /// Never 0, as that means never.
    fn at(&self, t: Instant) -> u32 {
        t.saturating_duration_since(self.begun).as_micros().clamp(1, u32::MAX as u128) as u32
    }
    /// `r` sends it on to `next`.
    pub fn moved(&mut self, req: &Request, r: &Response, next: &Url) {
        self.away |= !same(req.initiator.as_ref(), &req.url);
        let (t, own) = (self.t, req.url.server() == next.server());
        self.t = Times { moved: self.at(Instant::now()), hops: t.hops.saturating_add(1), open: t.open && open(req.initiator.as_ref(), r, self.away), own: t.own && own, ..Times::default() };
    }
    /// A service worker is asked now.
    pub fn worked(&mut self) {
        self.t.work = self.at(Instant::now());
    }
    pub fn line(&mut self, l: &Line) {
        (self.t.begin, self.t.found, self.t.joined) = (self.at(l.begin), self.at(l.found), self.at(l.joined));
        self.t.safe = l.safe.map_or(0, |s| self.at(s));
    }
    /// What an answer tells of itself.
    pub(super) fn heard(&mut self, r: &Raw) {
        r.line.iter().for_each(|l| self.line(l));
        (self.t.asked, self.t.heard) = (r.asked.map_or(0, |t| self.at(t)), r.heard.map_or(0, |t| self.at(t)));
        (self.t.packed, self.t.http) = (r.body.len() as u64, r.http);
        self.t.code = r.headers.iter().find(|h| h.0 == "content-encoding").map_or(0, |h| code(&h.1));
    }
    /// The same for one that is still coming.
    pub(super) fn with(mut self, r: &Raw) -> Clock {
        self.heard(r);
        self
    }
    /// All of it, now that the last answer to `req` is there. What the page that wants it must not see stays here,
    /// unless it is for a page itself, which looks after that.
    pub fn done(&self, req: &Request, r: &Response) -> Times {
        let whole = r.times.whole.max(r.body.len() as u64);
        let packed = if self.t.sw > 0 { whole } else { self.t.packed };
        let t = Times { whole, packed, open: self.t.open && open(req.initiator.as_ref(), r, self.away), ..self.t };
        let page = matches!(req.kind, Kind::Document | Kind::Frame);
        if t.open || page { t } else { Times { own: t.own, sw: t.sw, ..Times::default() } }
    }
}

/// Whether an address is of the origin of the page that wants it. Nobody's page has none.
fn same(page: Option<&Url>, u: &Url) -> bool {
    page.is_none_or(|p| p.origin() != "null" && p.origin() == u.origin())
}
/// Whether the page that wants an answer may see when its parts have happened: `Timing-Allow-Origin`.
/// `away`: another origin has sent it on, and then its own has to say so as well.
pub fn open(page: Option<&Url>, r: &Response, away: bool) -> bool {
    if !away && same(page, &r.url) {
        return true;
    }
    let page = page.map_or(String::new(), |p| p.origin());
    let named = |v: &str| v.split(',').any(|v| v.trim() == "*" || v.trim() == page);
    r.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("timing-allow-origin") && named(v))
}

/// Something that a document has asked for.
#[derive(Clone, Debug)]
pub struct Entry {
    pub url: String,
    /// What has asked for it, such as `img`.
    pub by: &'static str,
    pub begin: Instant,
    /// From when on `t` counts: `begin`, or where it was last sent on if the page itself goes there.
    base: Instant,
    pub end: Option<Instant>,
    pub t: Times,
    /// How the server has answered, and with what. Nothing if the page must not know.
    pub status: u16,
    pub mime: String,
    /// What the server says of its own times, if they are for the page.
    pub server: String,
    /// The page has not been painted or read on without it.
    pub held: bool,
}
impl Entry {
    /// When a service worker was asked, or 0.
    pub fn worked(&self, zero: Instant) -> f64 {
        // That is the page's own worker, so it may know, whoever has answered.
        if self.t.work == 0 {
            return 0.;
        }
        let at = self.base + Duration::from_micros(self.t.work as u64);
        self.end.map_or(at, |e| e.min(at)).saturating_duration_since(zero).as_micros() as f64 / 1000.
    }
    /// `startTime redirectStart redirectEnd fetchStart domainLookupStart domainLookupEnd connectStart connectEnd
    /// secureConnectionStart requestStart responseStart responseEnd` in milliseconds after `zero`. `page`: it is for the
    /// document itself, which sees all but where it was sent on by others.
    pub fn marks(&self, zero: Instant, page: bool) -> [f64; 12] {
        let ms = |t: Instant| t.saturating_duration_since(zero).as_micros() as f64 / 1000.;
        let t = &self.t;
        let (begin, end) = (ms(self.begin), self.end.map_or(0., ms));
        if !t.open && !page {
            return [begin, 0., 0., self.worked(zero).max(begin), 0., 0., 0., 0., 0., 0., 0., end];
        }
        // Another process has counted, and nothing can be later than the end.
        let at = |n: u32| self.end.map_or(self.base + Duration::from_micros(n as u64), |e| e.min(self.base + Duration::from_micros(n as u64)));
        let went = t.hops > 0;
        let from = if went && t.moved > 0 { ms(at(t.moved)) } else { ms(self.base) };
        let seen = went && if page { t.own } else { t.open };
        let start = if seen { begin } else if went && !page { from } else { begin };
        // A service worker comes before all of the rest.
        let went = from;
        let from = if t.work > 0 { ms(at(t.work)).max(from) } else { from };
        // There was a connection already, or none was needed.
        let or = |n: u32| if n > 0 { ms(at(n)).max(from) } else { from };
        let safe = if t.joined > 0 { if t.safe > 0 { or(t.joined) } else { 0. } } else if self.url.starts_with("https:") && t.http > 0 { from } else { 0. };
        let ready = if t.safe > 0 { t.safe } else { t.joined };
        let asked = or(t.asked).max(or(ready));
        let heard = if t.heard > 0 { or(t.heard).max(asked) } else if self.end.is_some() { end } else { 0. };
        [start, if !seen { 0. } else if page { ms(self.base) } else { begin }, if seen { went } else { 0. }, from, or(t.begin), or(t.found), or(t.found), or(ready), safe, asked, heard, end]
    }
}

/// So many are kept at most until the page looks at them.
const MANY: usize = 10_000;
/// Longer addresses are left out.
const LONG: usize = 64 << 10;

/// What a document has asked for, and itself.
pub struct Tally {
    /// When somebody wanted the document to be there, and what the clock on the wall said in milliseconds.
    pub zero: Instant,
    pub wall: f64,
    log: Mutex<Log>,
}
type Wake = Box<dyn Fn() + Send>;
#[derive(Default)]
struct Log {
    list: VecDeque<Entry>,
    /// So many came before the first of them.
    gone: usize,
    /// So many have been read by the page.
    read: usize,
    /// Who wants to know as soon as there are more than that.
    wake: Option<(usize, Wake)>,
    page: Option<Entry>,
    /// When the document itself was asked for.
    asked: Option<Instant>,
}
impl Default for Tally {
    fn default() -> Tally {
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0., |t| t.as_micros() as f64 / 1000.);
        Tally { zero: Instant::now(), wall, log: Mutex::default() }
    }
}
impl std::fmt::Debug for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Tally")
    }
}
impl Tally {
    fn add(&self, e: Entry) {
        let mut l = self.log.lock().unwrap();
        if l.list.len() >= MANY {
            // Whoever has never looked keeps the first ones, as in other browsers.
            if l.read <= l.gone {
                return;
            }
            l.list.pop_front();
            l.gone += 1;
        }
        l.list.push_back(e);
        let n = l.gone + l.list.len();
        if let Some((_, f)) = l.wake.take_if(|w| n > w.0) {
            f();
        }
    }
    /// Those after the first `from` of all, and how many there have been.
    pub fn after(&self, from: usize) -> (Vec<Entry>, usize) {
        let mut l = self.log.lock().unwrap();
        let n = l.gone + l.list.len();
        l.read = l.read.max(n);
        let skip = from.saturating_sub(l.gone);
        (l.list.iter().skip(skip).cloned().collect(), n)
    }
    /// Calls `f` once, as soon as there have been more than `n`.
    pub fn wake(&self, n: usize, f: impl Fn() + Send + 'static) {
        let mut l = self.log.lock().unwrap();
        if l.gone + l.list.len() > n {
            return f();
        }
        // Scripts of extensions may want to know as well.
        let n = l.wake.as_ref().map_or(n, |w| w.0.min(n));
        l.wake = Some((n, Box::new(f)));
    }
    /// What is known of the document itself.
    pub fn page(&self) -> Option<Entry> {
        self.log.lock().unwrap().page.clone()
    }
    /// The document itself is asked for now.
    pub fn ask(&self) {
        self.log.lock().unwrap().asked = Some(Instant::now());
    }
    /// The document has begun to come, or is there. Both can be told at the same time, and then it is there.
    pub fn came(&self, r: &Response, whole: bool) {
        let mut l = self.log.lock().unwrap();
        if !whole && l.page.is_some() {
            return;
        }
        let end = whole.then(Instant::now);
        l.page = Some(Entry { url: r.url.to_string(), by: "navigation", begin: self.zero, base: l.asked.unwrap_or(self.zero), end, t: r.times, status: r.status, mime: r.mime(), server: said(r), held: false });
    }
}

/// The `Server-Timing` headers.
fn said(r: &Response) -> String {
    let l: Vec<&str> = r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("server-timing")).map(|h| h.1.as_str()).collect();
    l.join(",")
}

/// Whether the page may read the answer to `req`, whose address it has got from somewhere at first.
pub fn seen(req: &Request) -> impl Fn(&Response) -> bool {
    let (page, own) = (req.initiator.clone(), same(req.initiator.as_ref(), &req.url));
    let (cors, include) = (req.cors || req.kind == Kind::Font, req.credentials && !own && req.kind != Kind::Font);
    move |r| own && r.times.own && same(page.as_ref(), &r.url) || cors && page.as_ref().is_some_and(|p| crate::page::fetch::allowed(r, &p.origin(), include))
}

/// For whom something is asked, and by what.
#[derive(Clone, Debug)]
pub struct Note {
    pub to: Arc<Tally>,
    pub by: &'static str,
    /// See `Entry`.
    pub held: bool,
}
impl Note {
    pub fn begin(self, url: &Url) -> Noted {
        let (now, url) = (Instant::now(), url.to_string());
        Noted { note: self, url, begin: now, base: now, hops: 0, open: true }
    }
}
/// It is on its way.
pub struct Noted {
    note: Note,
    url: String,
    begin: Instant,
    base: Instant,
    hops: u8,
    open: bool,
}
impl Noted {
    /// The page itself goes to where a server sends it on to. `open`: it may see when all this was.
    pub fn moved(&mut self, open: bool) {
        self.base = Instant::now();
        self.hops = self.hops.saturating_add(1);
        self.open &= open;
    }
    /// `seen`: the page may read the answer. `open`: it may see when all this was, as far as only it can tell.
    pub fn end(self, res: &Result<Response, String>, seen: bool, open: bool) {
        if self.url.len() > LONG || !self.url.starts_with("http") {
            return;
        }
        let mut t = res.as_ref().map_or(Times::default(), |r| r.times);
        (t.hops, t.open) = (t.hops.saturating_add(self.hops), t.open && self.open && open);
        if !t.open {
            t = Times::default();
        }
        let r = res.as_ref().ok();
        let (status, mime) = r.filter(|_| seen).map_or((0, String::new()), |r| (r.status, r.mime()));
        let server = r.filter(|_| t.open).map_or(String::new(), said);
        self.note.to.add(Entry { url: self.url, by: self.note.by, begin: self.begin, base: self.base, end: Some(Instant::now()), t, status, mime, server, held: self.note.held });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(to: &str, v: Option<&str>) -> Response {
        Response { url: Url::parse(to).unwrap(), status: 200, status_text: String::new(), headers: v.iter().map(|v| ("Timing-Allow-Origin".to_string(), v.to_string())).collect(), body: Default::default(), redirected: false, times: Times::default() }
    }

    #[test]
    fn who_may_see_it() {
        let u = |s: &str| Url::parse(s).unwrap();
        let see = |page: &str, to: &str, v: Option<&str>| open(Some(&u(page)), &answer(to, v), false);
        assert!(see("https://a.org/x", "https://a.org/y.png", None));
        assert!(!see("https://a.org/x", "https://b.org/y.png", None));
        assert!(!see("https://a.org/x", "http://a.org/y.png", None));
        assert!(see("https://a.org/x", "https://b.org/y.png", Some("*")));
        assert!(see("https://a.org/x", "https://b.org/y.png", Some("https://c.org, https://a.org")));
        assert!(!see("https://a.org/x", "https://b.org/y.png", Some("https://a.org.evil.org")));
        // Nobody's page is not of the origin of another one that is nobody's.
        let mut own = u("https://a.org/x");
        own.around.origin = Some("null".into());
        assert!(!open(Some(&own), &answer("https://a.org/x", None), false));
    }

    #[test]
    fn who_may_read_it() {
        let u = |s: &str| Url::parse(s).unwrap();
        let ask = |to: &str| Request::get(u(to), Kind::Image, Some(u("https://a.org/x")));
        let of = |r: Response, own| Response { times: Times { own, ..Times::default() }, ..r };
        let (own, far) = ("https://a.org/y", "https://b.org/y");
        assert!(seen(&ask(own))(&of(answer(own, None), true)));
        assert!(!seen(&ask(own))(&of(answer(far, None), false)));
        // Back again from elsewhere.
        assert!(!seen(&ask(own))(&of(answer(own, None), false)));
        assert!(!seen(&ask(far))(&of(answer(far, Some("*")), true)));
        assert!(!seen(&ask(far))(&of(answer(own, None), false)));
        let mut r = of(answer(far, None), true);
        r.headers.push(("access-control-allow-origin".into(), "*".into()));
        assert!(!seen(&ask(far))(&r));
        assert!(seen(&Request { cors: true, credentials: false, ..ask(far) })(&r));
        assert!(!seen(&Request { cors: true, ..ask(far) })(&r));
        assert!(seen(&Request { kind: Kind::Font, ..ask(far) })(&r));
    }

    #[test]
    fn what_goes_on_begins_again() {
        let u = |s: &str| Url::parse(s).unwrap();
        let ask = |to: &str, k| Request::get(u(to), k, Some(u("https://a.org/x")));
        let (own, far) = ("https://a.org/y", "https://b.org/y");
        let mut c = Clock::new();
        (c.t.asked, c.t.heard, c.t.http) = (3, 4, 2);
        c.moved(&ask(own, Kind::Image), &answer(own, None), &u(own));
        assert_eq!((c.t.asked, c.t.heard, c.t.http, c.t.hops, c.t.open, c.t.own), (0, 0, 0, 1, true, true));
        assert!(c.t.moved > 0);
        assert!(c.done(&ask(own, Kind::Image), &answer(own, None)).open);
        c.moved(&ask(own, Kind::Image), &answer(own, None), &u(far));
        // What the page must not see does not even leave here, only for a page itself.
        assert_eq!(c.done(&ask(far, Kind::Image), &answer(far, None)), Times::default());
        assert_eq!(c.done(&ask(far, Kind::Frame), &answer(far, None)), Times { open: false, ..c.t });
        assert!(c.done(&ask(far, Kind::Image), &answer(far, Some("*"))).open);
        // Back from there its own server has to say so too.
        c.moved(&ask(far, Kind::Image), &answer(far, Some("*")), &u(own));
        assert_eq!((c.t.hops, c.t.open, c.t.own), (3, true, false));
        assert!(!c.done(&ask(own, Kind::Image), &answer(own, None)).open);
        assert!(c.done(&ask(own, Kind::Image), &answer(own, Some("https://a.org"))).open);
        c.moved(&ask(far, Kind::Image), &answer(far, None), &u(own));
        assert!(!c.done(&ask(own, Kind::Image), &answer(own, Some("*"))).open);
    }

    #[test]
    fn marks_are_in_order() {
        let zero = Instant::now();
        let at = |ms: u64| zero + Duration::from_millis(ms);
        let t = Times { begin: 1000, found: 2000, joined: 3000, safe: 5000, asked: 5100, heard: 9000, http: 2, open: true, own: true, ..Times::default() };
        let mut e = Entry { url: "https://a.org/x".into(), by: "img", begin: at(10), base: at(10), end: Some(at(20)), t, status: 200, mime: String::new(), server: String::new(), held: false };
        assert_eq!(e.marks(zero, false), [10., 0., 0., 10., 11., 12., 12., 15., 13., 15.1, 19., 20.]);
        // On a connection that was there.
        e.t = Times { begin: 0, found: 0, joined: 0, safe: 0, ..t };
        assert_eq!(e.marks(zero, false), [10., 0., 0., 10., 10., 10., 10., 10., 10., 15.1, 19., 20.]);
        // Sent on.
        e.t = Times { moved: 4000, begin: 0, found: 0, joined: 0, safe: 0, hops: 1, ..t };
        assert_eq!(e.marks(zero, false), [10., 10., 14., 14., 14., 14., 14., 14., 14., 15.1, 19., 20.]);
        // A document that others have sent on does not hear of it.
        e.t.own = false;
        assert_eq!(e.marks(zero, true)[..4], [10., 0., 0., 14.]);
        assert_eq!(e.worked(zero), 0.);
        // The service worker was asked first, and has then asked the server.
        e.t = Times { work: 500, ..t };
        assert_eq!(e.marks(zero, false), [10., 0., 0., 10.5, 11., 12., 12., 15., 13., 15.1, 19., 20.]);
        assert_eq!(e.worked(zero), 10.5);
        // Whatever another process says, that was not after the end. Of what comes from elsewhere it is all that a page sees.
        e.t = Times { work: 50_000, open: false, ..t };
        assert_eq!((e.worked(zero), e.marks(zero, false)), (20., [10., 0., 0., 20., 0., 0., 0., 0., 0., 0., 0., 20.]));
        // A clock that says more than there was.
        e.t = Times { asked: 50_000, heard: 60_000, ..t };
        assert_eq!(e.marks(zero, false)[9..], [20., 20., 20.]);
        e.t.open = false;
        assert_eq!(e.marks(zero, false), [10., 0., 0., 10., 0., 0., 0., 0., 0., 0., 0., 20.]);
    }

    /// Two threads tell of the document, and either can be first.
    #[test]
    fn a_document_that_is_there_stays_there() {
        let t = Tally::default();
        t.came(&answer("https://a.org/", None), false);
        assert!(t.page().unwrap().end.is_none());
        t.came(&answer("https://a.org/", None), true);
        let end = t.page().unwrap().end;
        t.came(&answer("https://a.org/", None), false);
        assert!(end.is_some() && t.page().unwrap().end == end);
    }

    #[test]
    fn a_tally_does_not_grow_for_ever() {
        let t = Arc::new(Tally::default());
        let u = Url::parse("https://a.org/x#y").unwrap();
        let add = |t: &Arc<Tally>| Note { to: t.clone(), by: "img", held: false }.begin(&u).end(&Err("no".into()), true, true);
        let n = Arc::new(Mutex::new(0));
        let hear = |at| {
            let n = n.clone();
            t.wake(at, move || *n.lock().unwrap() += 1)
        };
        hear(2);
        (0..4).for_each(|_| add(&t));
        assert_eq!(*n.lock().unwrap(), 1);
        hear(2);
        assert_eq!(*n.lock().unwrap(), 2);
        let (l, k) = t.after(1);
        assert_eq!((l.len(), k, l[0].url.as_str()), (3, 4, "https://a.org/x#y"));
        (0..MANY).for_each(|_| add(&t));
        assert_eq!((t.after(0).0.len(), t.after(0).1), (MANY, MANY + 4));
        assert_eq!(t.after(MANY + 3).0.len(), 1);
        // Nobody has looked.
        let t = Arc::new(Tally::default());
        (0..MANY + 5).for_each(|_| add(&t));
        assert_eq!(t.after(0).1, MANY);
        // Not for what no server was asked for.
        Note { to: t.clone(), by: "img", held: false }.begin(&Url::parse("data:,x").unwrap()).end(&Err("no".into()), true, true);
        assert_eq!(t.after(0).1, MANY);
    }
}
