//! `fetch` and `XMLHttpRequest`: request filtering, CORS checks and preflights.
use super::doc::{font_request, key, Ahead, Want};
use crate::dom::NodeId;
use super::host::Host;
use super::js::{call, Buf};
use super::Msg;
use crate::given::{Body, Gone, PIECE};
use crate::ext::pattern::Pattern;
use crate::net::csp::{self, Dir, Trust};
use crate::net::url::Url;
use crate::net::ws::{Ev, Ws};
use crate::net::pieces::{Piece, Pieces};
use crate::net::times::{self, Note, Noted};
use crate::serve::{talk::By, NOBODY};
use crate::net::{net, Callback, Kept, Kind, Request, Response};
use rquickjs::function::Rest;
use rquickjs::{Ctx, IntoJs, Value};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// Open WebSockets per page.
const MAX_SOCKETS: usize = 200;

pub struct Call {
    pub id: u32,
    pub method: String,
    pub url: String,
    /// Alternating names and values.
    pub headers: Vec<String>,
    pub body: Body,
    pub credentials: String,
    pub redirect: String,
    pub cache: String,
    pub mode: String,
    /// Script wants to read the answer while it arrives.
    pub flows: bool,
    /// It wants to know how much of the body has gone out.
    pub tells: bool,
    /// What it is, see `BY`.
    pub by: u32,
    /// What the answer has to be, as `integrity` has it.
    pub sums: String,
}
/// What scripts ask with, in the words of `initiatorType`.
const BY: [&str; 6] = ["fetch", "xmlhttprequest", "beacon", "other", "css", "link"];
const FONT: u32 = 4;
const LINK: u32 = 5;
/// What there is of an answer so far.
pub enum Part {
    Head(Box<Done>),
    /// Everything that has come since script last took something.
    Body(Arc<Mutex<Vec<u8>>>),
}
#[derive(Clone)]
pub struct Info {
    page: Url,
    include: bool,
    mode: String,
    redirect: String,
    /// 0 as long as only the page's own origin is asked. From the first other one on the rules for those
    /// apply until the end (1), also if it leads back. With 2, sent on by another one, no server hears any more who asks.
    far: Arc<AtomicU8>,
    /// For an extension: the websites that the user lets it read as if they were its own.
    free: Arc<Vec<Pattern>>,
    noted: Arc<Mutex<Option<Noted>>>,
    /// It has been sent on.
    led: Arc<AtomicBool>,
    sums: Arc<str>,
}
impl Info {
    /// Whether script may read an answer.
    fn sees(&self, r: &Response) -> bool {
        self.far() == 0 && self.own(&r.url) || self.mode != "no-cors" && self.allowed(r)
    }
    fn own(&self, u: &Url) -> bool {
        same(&self.page, u) || self.free.iter().any(|p| p.reaches(u))
    }
    fn far(&self) -> u8 {
        self.far.load(Ordering::Relaxed)
    }
    /// Checks `Access-Control-Allow-*` of a cross-origin response.
    fn allowed(&self, r: &Response) -> bool {
        allowed(r, &if self.far() > 1 { "null".into() } else { self.page.origin() }, self.include)
    }
}
pub struct Done {
    err: Option<String>,
    status: u16,
    text: String,
    url: String,
    heads: Vec<String>,
    body: Arc<Vec<u8>>,
    redirected: bool,
    /// What there really is if script must not see it. It can pass it on, see `secret.rs`.
    secret: Option<Arc<Response>>,
    /// What kind of answer it is if a service worker has given it, see `Times::sw`.
    sort: u32,
}
impl Done {
    fn fail(e: impl Into<String>) -> Done {
        Done { err: Some(e.into()), status: 0, text: String::new(), url: String::new(), heads: vec![], body: Default::default(), redirected: false, secret: None, sort: 0 }
    }
    pub fn into_values<'js>(self, h: &Host, c: &Ctx<'js>) -> rquickjs::Result<Vec<Value<'js>>> {
        let err = match self.err {
            Some(e) => e.into_js(c)?,
            None => Value::new_null(c.clone()),
        };
        let body = Arc::try_unwrap(self.body).unwrap_or_else(|b| (*b).clone());
        Ok(vec![err, self.status.into_js(c)?, self.text.into_js(c)?, self.url.into_js(c)?, self.heads.into_js(c)?, Buf(body).into_js(c)?, self.redirected.into_js(c)?, self.secret.map_or(0, |r| h.secrets.keep(r)).into_js(c)?, self.sort.into_js(c)?])
    }
}

fn forbidden(k: &str) -> bool {
    matches!(
        k,
        "accept-charset" | "accept-encoding" | "access-control-request-headers" | "access-control-request-method" | "connection" | "content-length" | "cookie" | "cookie2" | "date" | "dnt" | "expect" | "host" | "keep-alive" | "origin" | "referer" | "set-cookie"
            | "te" | "trailer" | "transfer-encoding" | "upgrade" | "via" | "user-agent"
    ) || k.starts_with("proxy-")
        || k.starts_with("sec-")
}
/// Whether every site may send this to any other without asking.
fn simple(k: &str, v: &str) -> bool {
    let odd = |b: u8| b < 32 && b != 9 || b"\"():<>?@[\\]{}\x7f".contains(&b);
    v.len() <= 128 && match k {
        "accept" => !v.bytes().any(odd),
        "accept-language" | "content-language" => v.bytes().all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "range" => v.strip_prefix("bytes=").and_then(|r| r.split_once('-')).is_some_and(|(a, z)| !a.is_empty() && a.bytes().chain(z.bytes()).all(|b| b.is_ascii_digit())),
        "content-type" => !v.bytes().any(odd) && matches!(v.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str(), "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"),
        _ => false,
    }
}
/// Checks `Access-Control-Allow-*` of a cross-origin response for a page of the origin `page`.
pub fn allowed(r: &Response, page: &str, include: bool) -> bool {
    if let Some(open) = super::serve::open(r) {
        return open;
    }
    let o = r.header("access-control-allow-origin").unwrap_or("").trim();
    if include { o == page && r.header("access-control-allow-credentials").is_some_and(|v| v.trim() == "true") } else { o == "*" || o == page }
}
pub fn same(a: &Url, b: &Url) -> bool {
    matches!(b.scheme.as_str(), "data" | "blob" | "graviton") || a.origin() == b.origin() && a.origin() != "null"
}
fn loopback(u: &Url) -> bool {
    matches!(u.host.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

/// Whether a secure page asks for something that is not.
pub fn mixed(page: &Url, u: &Url) -> bool {
    page.scheme == "https" && u.scheme == "http" && !loopback(u)
}
/// The same for what a page loads by itself. Only what runs in it or styles it is refused, as in
/// other browsers: whoever is on the line could put in his own. Pictures and media are still shown.
pub fn mixed_load(page: &Url, u: &Url, kind: Kind) -> bool {
    matches!(kind, Kind::Script | Kind::Style | Kind::Font) && mixed(page, u)
}
/// Refuses the answer to such a request if it came over an open line in the end, sent on from elsewhere.
pub fn unmixed(r: Result<Response, String>, page: &Url, kind: Kind) -> Result<Response, String> {
    r.and_then(|r| if mixed_load(page, &r.url, kind) { Err("mixed content blocked".into()) } else { Ok(r) })
}
/// Asks for something that a page at `page` loads and waits for it, by the same rules.
pub fn wait(req: Request, page: &Url) -> Result<Response, String> {
    let kind = req.kind;
    if mixed_load(page, &req.url, kind) {
        return Err("mixed content blocked".into());
    }
    unmixed(net().fetch_blocking(req), page, kind)
}
/// Whether the server insists that the answer is nothing but what it calls it.
pub fn nosniff(r: &Response) -> bool {
    r.header("x-content-type-options").is_some_and(|v| v.trim().eq_ignore_ascii_case("nosniff"))
}

/// Builds the request.
fn prepare(h: &Host, c: &Call) -> Result<(Request, Info), String> {
    let page = h.site();
    let u = Url::parse(&c.url).ok_or("invalid URL")?;
    let u = if h.doc.borrow().csp.get().upgrades() { csp::safer(&u) } else { u };
    // An extension asks for itself, and not for the page that it is in.
    let t = Trust { free: super::bind::world() != 0, ..Default::default() };
    let (kind, dir) = if c.by == FONT { (Kind::Font, Dir::Font) } else { (Kind::Fetch, Dir::Connect) };
    if !h.doc.borrow_mut().may_load(dir, &u, &t) {
        return Err(csp::error(&[]));
    }
    if mixed(&page, &u) {
        return Err("mixed content blocked".into());
    }
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    if !word(&c.method) || matches!(c.method.to_ascii_uppercase().as_str(), "CONNECT" | "TRACE" | "TRACK") {
        return Err("not a method for scripts".into());
    }
    if matches!(u.scheme.as_str(), "file" | "graviton") && page.scheme != u.scheme {
        return Err("not allowed to load local resource".into());
    }
    let free = h.ext.borrow().free.clone();
    let own = same(&page, &u) || free.iter().any(|p| p.reaches(&u));
    if !own && c.mode == "same-origin" {
        return Err("cross-origin request in same-origin mode".into());
    }
    let include = c.credentials == "include";
    let mut r = Request::get(u.clone(), kind, Some(page.clone()));
    r.guard = h.doc.borrow().guard(dir, t);
    r.sums = c.sums.clone();
    r.method = c.method.clone();
    r.headers = c.headers.chunks_exact(2).map(|h| (h[0].clone(), h[1].clone())).filter(|(k, _)| word(k) && !forbidden(&k.to_ascii_lowercase())).collect();
    r.body = c.body.clone();
    r.cors = !own && c.mode != "no-cors";
    r.credentials = include || own && c.credentials != "omit";
    if c.mode == "no-cors" {
        if !matches!(r.method.as_str(), "GET" | "HEAD" | "POST") {
            return Err("this method needs CORS".into());
        }
        r.headers.retain(|(k, v)| !k.eq_ignore_ascii_case("range") && simple(&k.to_ascii_lowercase(), v));
    }
    // Every origin on the way has to agree, see `turn`.
    r.follow = c.redirect == "follow" && !u.is_http();
    r.note = Some(Note { to: h.doc.borrow().tally.clone(), by: BY[c.by as usize % BY.len()], held: false });
    r.headers.push(("Sec-Fetch-Mode".into(), c.mode.clone()));
    if matches!(c.cache.as_str(), "no-store" | "reload" | "no-cache") {
        r.kept = Kept::Never;
    }
    let by = h.doc.borrow().by(&r);
    r.by = by.map(|b| Box::new(By { only: true, mode: c.mode.clone(), credentials: c.credentials.clone(), cache: c.cache.clone(), redirect: c.redirect.clone(), keep: c.by == 2, ..*b }));
    Ok((r, Info { page, include, mode: c.mode.clone(), redirect: c.redirect.clone(), far: Arc::new(AtomicU8::new(!own as u8)), free, noted: Arc::default(), led: Arc::default(), sums: c.sums.as_str().into() }))
}

/// What another origin has to be asked before it may get the request.
fn preflight(r: &Request) -> Option<Request> {
    let mut custom: Vec<String> = r.headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v)).filter(|(k, v)| !forbidden(k) && !simple(k, v)).map(|h| h.0).collect();
    custom.sort();
    (r.cors && r.url.is_http() && (!custom.is_empty() || !matches!(r.method.as_str(), "GET" | "HEAD" | "POST"))).then(|| {
        let mut p = Request::get(r.url.clone(), Kind::Fetch, r.initiator.clone());
        p.method = "OPTIONS".into();
        p.headers = r.headers.iter().filter(|(k, _)| k == "Origin").cloned().collect();
        p.headers.push(("Access-Control-Request-Method".into(), r.method.clone()));
        if !custom.is_empty() {
            p.headers.push(("Access-Control-Request-Headers".into(), custom.join(",")));
        }
        (p.cors, p.credentials, p.follow, p.cancel) = (true, false, false, r.cancel.clone());
        p
    })
}

fn preflight_ok(res: &Result<Response, String>, req: &Request, info: &Info) -> Result<(), String> {
    let r = res.as_ref().map_err(|e| e.clone())?;
    let list = |k: &str| r.header(k).unwrap_or("").split(',').map(|s| s.trim().to_ascii_lowercase()).collect::<Vec<_>>();
    let (methods, heads) = (list("access-control-allow-methods"), list("access-control-allow-headers"));
    let star = |l: &Vec<String>| !info.include && l.iter().any(|m| m == "*");
    let m = req.method.to_ascii_lowercase();
    if !(200..300).contains(&r.status) || !info.allowed(r) {
        return Err("blocked by CORS policy (preflight)".into());
    }
    if !matches!(m.as_str(), "get" | "head" | "post") && !star(&methods) && !methods.contains(&m) {
        return Err(format!("method {} is not allowed by CORS preflight", req.method));
    }
    for (k, v) in &req.headers {
        let k = k.to_ascii_lowercase();
        // The standard wants `authorization` named even where there is a star. No browser insists on it.
        if !forbidden(&k) && !simple(&k, v) && !heads.contains(&k) && !star(&heads) {
            return Err(format!("header {k} is not allowed by CORS preflight"));
        }
    }
    Ok(())
}

/// Sends a request that the page hears of in `performance`: of all of it as one, wherever servers send it on to.
fn noted(mut req: Request, info: Info, done: Callback) {
    let Some(n) = req.note.take().map(|n| n.begin(&req.url)) else { return first(req, info, 0, done) };
    let n = Arc::new(Mutex::new(Some(n)));
    let of = info.clone();
    let info = Info { noted: n.clone(), ..info };
    first(req, info, 0, Box::new(move |r| {
        if let Some(n) = n.lock().unwrap().take() {
            let (seen, open) = r.as_ref().map_or((false, false), |r| (of.sees(r), times::open(Some(&of.page), r, of.far() > 0)));
            n.end(&r, seen, open);
        }
        done(r)
    }));
}
/// Asks the service worker of the page before anybody else, also before another origin is asked whether it agrees.
fn first(mut req: Request, info: Info, hops: u8, done: Callback) {
    if req.by.is_none() {
        return send(req, info, hops, done);
    }
    net().fetch(Request { gone: None, ..req.clone() }, move |r| match r {
        Err(e) if e == NOBODY => {
            req.by = None;
            send(req, info, hops, done);
        }
        r => turned(r, (info.redirect == "follow").then_some(req), info, hops, done),
    });
}
/// Sends a request, after a preflight if there has to be one, and goes where it is sent from there.
fn send(req: Request, info: Info, hops: u8, done: Callback) {
    match preflight(&req) {
        None => ask(req, info, hops, done),
        Some(p) => net().fetch(p, move |r| match preflight_ok(&r, &req, &info) {
            Err(e) => done(Err(e)),
            Ok(()) => ask(req, info, hops, done),
        }),
    }
}
fn ask(req: Request, info: Info, hops: u8, done: Callback) {
    let again = (!req.follow && info.redirect == "follow").then(|| req.clone());
    net().fetch(req, move |r| turned(r, again, info, hops, done));
}
/// The answer to a request, or the way to it. `again`: what to go there with.
fn turned(r: Result<Response, String>, again: Option<Request>, info: Info, hops: u8, done: Callback) {
    match (r, again) {
        (Ok(r), Some(q)) if matches!(r.status, 301 | 302 | 303 | 307 | 308) && r.header("location").is_some() => {
            info.led.store(true, Ordering::Relaxed);
            info.noted.lock().unwrap().iter_mut().for_each(|n| n.moved(times::open(Some(&info.page), &r, info.far() > 0)));
            match turn(q, &r, &info, hops) {
                Err(e) => done(Err(e)),
                // Where the worker sends somebody goes through it as well, but not where a server does.
                Ok(q) => first(q, info, hops + 1, done),
            }
        }
        (r, _) => done(r.map(|r| Response { redirected: r.redirected || hops > 0, ..r })),
    }
}
/// The request that follows a redirect. Where it leads can be a secret, so another origin has to
/// allow the page to see even that.
fn turn(mut q: Request, r: &Response, info: &Info, hops: u8) -> Result<Request, String> {
    let far = info.far();
    let cors = info.mode != "no-cors";
    if cors && far > 0 && !info.allowed(r) {
        return Err(format!("{} blocked by CORS policy (redirect)", q.url));
    }
    if r.times.sw == 0 {
        q.by = None;
    }
    let mut next = r.header("location").and_then(|l| if r.times.sw == crate::serve::talk::OWN { Url::parse(l) } else { q.url.join(l) }).filter(|u| u.is_http() || u.is_ext()).ok_or("redirect to a wrong address")?;
    if let Some(g) = &q.guard {
        next = g.turn(&next)?;
    }
    if hops >= 20 {
        return Err("too many redirects".into());
    }
    if mixed(&info.page, &next) {
        return Err("mixed content blocked".into());
    }
    let own = info.own(&next);
    if !own && info.mode == "same-origin" {
        return Err("cross-origin redirect in same-origin mode".into());
    }
    if r.status == 303 && q.method != "HEAD" || r.status <= 302 && q.method == "POST" {
        q.method = "GET".into();
        q.body.clear();
        q.headers.retain(|(k, _)| !k.to_ascii_lowercase().starts_with("content-"));
    }
    if next.origin() != q.url.origin() {
        q.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
        if far == 1 {
            info.far.store(2, Ordering::Relaxed);
            if cors || !matches!(q.method.as_str(), "GET" | "HEAD") {
                q.headers.push(("Origin".into(), "null".into()));
            }
        }
    }
    if !own && far == 0 {
        info.far.store(1, Ordering::Relaxed);
    }
    q.cors = cors && info.far() > 0;
    q.credentials &= info.include || info.far() == 0;
    next.fragment = next.fragment.take().or(q.url.fragment.take());
    q.url = next;
    Ok(q)
}

/// Under which name something waits in `Doc::ahead` that `fetch` or `XMLHttpRequest` may want.
fn kept_as(mode: &str, credentials: &str, u: &Url) -> String {
    format!("fetch {mode} {credentials} {}", Url { fragment: None, ..u.clone() })
}
/// `<link rel=preload as=fetch>`. `cross`: whether `crossorigin` is there, and wants cookies.
pub fn ahead(h: &Host, n: NodeId, url: String, cross: Option<bool>) {
    let (mode, credentials) = match cross {
        None => ("no-cors", "include"),
        Some(c) => ("cors", if c { "include" } else { "same-origin" }),
    };
    let c = Call { id: 0, method: "GET".into(), url, headers: vec![], body: Default::default(), credentials: credentials.into(), redirect: "follow".into(), cache: "default".into(), mode: mode.into(), flows: false, tells: false, by: LINK, sums: String::new() };
    let r = prepare(h, &c);
    let mut d = h.doc.borrow_mut();
    let Ok((mut req, info)) = r else { return d.sheet_events.push((n, false)) };
    if !req.url.is_http() {
        return d.sheet_events.push((n, true));
    }
    let k = kept_as(mode, credentials, &req.url);
    if d.ahead.contains_key(&k) {
        return d.sheet_events.push((n, true));
    }
    d.ahead.insert(k.clone(), Ahead::Coming);
    h.infos.borrow_mut().insert(k.clone(), info.clone());
    let (want, stop) = d.begin(Want::Ahead(n, k, String::new()));
    d.remember(want, &req);
    let (tx, gen) = (d.tx.clone(), d.gen);
    req.cancel = Some(stop);
    noted(req, info, Box::new(move |res| drop(tx.send(Msg::Net { gen, id: want, res }))));
}
pub fn start(h: &Host, c: Call) {
    let id = c.id;
    match prepare(h, &c) {
        Err(e) => {
            let mut d = h.doc.borrow_mut();
            let (want, _) = d.begin(Want::Js(id));
            let _ = d.tx.send(Msg::Net { gen: d.gen, id: want, res: Err(e) });
        }
        Ok((mut req, info)) => {
            let plain = c.method == "GET" && c.headers.is_empty() && c.redirect == "follow" && c.by < 2 && req.kept == Kept::Fresh && req.sums.is_empty() && super::bind::world() == 0;
            let k = kept_as(&c.mode, &c.credentials, &req.url);
            let there = plain && h.doc.borrow().ahead.contains_key(&k);
            if let Some(info) = Some(()).filter(|_| there).and_then(|_| h.infos.borrow_mut().remove(&k)) {
                // A link has asked for it.
                h.fetches.borrow_mut().insert(id, info);
                let mut d = h.doc.borrow_mut();
                let (want, _) = d.begin(Want::Js(id));
                d.remember(want, &req);
                let (tx, gen) = (d.tx.clone(), d.gen);
                return d.claim(&k, Box::new(move |res| drop(tx.send(Msg::Net { gen, id: want, res }))));
            }
            let k = if c.by == FONT { key(&font_request(req.url.clone(), h.site())) } else { String::new() };
            if h.doc.borrow().ahead.contains_key(&k) {
                h.fetches.borrow_mut().insert(id, info.clone());
                let mut d = h.doc.borrow_mut();
                let (want, stop) = d.begin(Want::Js(id));
                d.remember(want, &req);
                req.cancel = Some(stop);
                let (tx, gen) = (d.tx.clone(), d.gen);
                let done = move |res| drop(tx.send(Msg::Net { gen, id: want, res }));
                return d.claim(&k, Box::new(move |res| match res {
                    Err(_) => noted(req, info, Box::new(done)),
                    res => done(res),
                }));
            }
            h.fetches.borrow_mut().insert(id, info.clone());
            let mut d = h.doc.borrow_mut();
            if c.flows {
                req.pieces = Some(flow(d.tx.clone(), d.gen, id, req.url.clone(), info.clone()));
            }
            if c.tells && req.body.len() > PIECE as u64 {
                let (tx, gen, all) = (d.tx.clone(), d.gen, req.body.len());
                req.gone = Some(Gone::new(all, move |n| drop(tx.send(Msg::Files { gen, ev: super::files::Ev::Sent(id, n) }))));
            }
            if !req.url.is_http() {
                d.request(req, Want::Js(id));
                return;
            }
            let (want, stop) = d.begin(Want::Js(id));
            d.remember(want, &req);
            let (tx, gen) = (d.tx.clone(), d.gen);
            req.cancel = Some(stop);
            noted(req, info, Box::new(move |res| drop(tx.send(Msg::Net { gen, id: want, res }))));
        }
    }
}

/// Up to this size, an answer is there almost at once and comes as a whole.
const SHORT: usize = 32 << 10;

/// Passes an answer on while it arrives.
fn flow(tx: Sender<Msg>, gen: u32, id: u32, from: Url, info: Info) -> Arc<Pieces> {
    let new: Arc<Mutex<Vec<u8>>> = Arc::default();
    Pieces::new(move |p| match p {
        Piece::Head(mut r) => {
            if r.header("content-length").and_then(|v| v.parse().ok()).is_some_and(|n: usize| n <= SHORT) {
                return false;
            }
            r.redirected |= info.led.load(Ordering::Relaxed) || r.times.sw == 0 && r.url != from;
            let d = check(r, &info);
            // What script must not see is reported when it is complete.
            d.err.is_none() && d.status != 0 && tx.send(Msg::Part { gen, id, part: Part::Head(Box::new(d)) }).is_ok()
        }
        Piece::Body(b) => {
            let mut n = new.lock().unwrap();
            // A page that is busy gets all of it at once.
            if n.is_empty() {
                *n = b;
                let _ = tx.send(Msg::Part { gen, id, part: Part::Body(new.clone()) });
            } else {
                n.extend_from_slice(&b);
            }
            true
        }
    })
}
pub fn part(cx: &Ctx, h: &Host, id: u32, p: Part) {
    let cx = &h.worlds.whose(cx, id);
    match p {
        Part::Head(d) => {
            if let Ok(v) = d.into_values(h, cx) {
                call::<_, ()>(cx, h, "flow", (id, true, Rest(v)));
            }
        }
        Part::Body(b) => {
            let b = std::mem::take(&mut *b.lock().unwrap());
            call::<_, ()>(cx, h, "flow", (id, false, Buf(b)));
        }
    }
}

/// Applies the CORS rules to a finished response.
pub fn finish(h: &Host, id: u32, r: Result<Response, String>) -> Done {
    let info = h.fetches.borrow_mut().remove(&id);
    match (r, info) {
        (Err(e), _) => Done::fail(e),
        (Ok(_), None) => Done::fail("aborted"),
        (Ok(r), Some(i)) => {
            let d = check(r, &i);
            // What script cannot read has nothing that could be compared.
            if d.err.is_none() && !i.sums.is_empty() && (d.status == 0 || !csp::holds(&i.sums, &d.body)) {
                return Done::fail("the file is not the one that `integrity` stands for");
            }
            d
        }
    }
}
fn check(r: Response, i: &Info) -> Done {
    let opaque = |url: String, r: Response| Done { err: None, status: 0, text: String::new(), url, heads: vec![], body: Default::default(), redirected: false, sort: r.times.sw as u32, secret: Some(Arc::new(r)) };
    let sort = r.times.sw as u32;
    if matches!(r.status, 301 | 302 | 303 | 307 | 308) && i.redirect != "follow" {
        if i.mode != "no-cors" && i.far() > 0 && !i.allowed(&r) {
            return Done::fail(format!("{} blocked by CORS policy", r.url));
        }
        return if i.redirect == "manual" { Done { sort: if sort > 0 { 5 } else { 0 }, ..opaque(r.url.to_string(), r) } } else { Done::fail("unexpected redirect") };
    }
    let own = super::serve::open(&r).unwrap_or_else(|| i.far() == 0 && i.own(&r.url));
    if !own && i.mode == "no-cors" {
        return opaque(String::new(), r);
    }
    if !own && !i.allowed(&r) {
        return Done::fail(format!("{} blocked by CORS policy", r.url));
    }
    let expose: Vec<String> = r.header("access-control-expose-headers").unwrap_or("").split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
    let safe = |k: &str| matches!(k, "cache-control" | "content-language" | "content-length" | "content-type" | "expires" | "last-modified" | "pragma") || expose.iter().any(|e| e == k || e == "*" && !i.include);
    let heads = r.headers.iter().filter(|(k, _)| {
        let k = k.to_ascii_lowercase();
        !k.starts_with("set-cookie") && (own || safe(&k))
    });
    Done { err: None, status: r.status, text: r.status_text.clone(), url: r.url.to_string(), heads: heads.flat_map(|(k, v)| [k.to_ascii_lowercase(), v.clone()]).collect(), body: r.body.clone(), redirected: r.redirected, secret: None, sort }
}

/// Synchronous `XMLHttpRequest`.
pub fn sync(h: &Host, c: Call) -> Done {
    let (req, info) = match prepare(h, &c) {
        Ok(v) => v,
        Err(e) => return Done::fail(e),
    };
    let (guard, asked) = (req.guard.clone(), req.url.clone());
    let r = if req.url.scheme == "blob" {
        h.doc.borrow().blob(&req.url).ok_or("blob not found".to_string())
    } else if req.url.is_http() || req.url.is_ext() || req.url.scheme == "data" {
        let (tx, rx) = std::sync::mpsc::channel();
        noted(req, info.clone(), Box::new(move |r| drop(tx.send(r))));
        rx.recv().unwrap_or_else(|e| Err(e.to_string()))
    } else {
        super::local(&req.url)
    };
    let r = match guard {
        Some(g) => h.doc.borrow_mut().judged(&g, &asked, r, |r| r.redirected.then(|| r.url.clone())),
        None => r,
    };
    match r {
        Ok(r) => check(r, &info),
        Err(e) => Done::fail(e),
    }
}

/// Opens a WebSocket. What becomes of it is always told later. `unsafe_line`: it is one that a page with a safe line may
/// not have, so that this only finds out whether its policy has something against it already. If not, it returns false.
pub fn open_socket(h: &Host, id: u32, url: &str, protocols: Vec<String>, unsafe_line: bool) -> bool {
    let (tx, gen, page) = {
        let d = h.doc.borrow();
        (d.tx.clone(), d.gen, h.site())
    };
    let say = move |ev| drop(tx.send(Msg::Socket { gen, id, ev }));
    let mut l = h.sockets.borrow_mut();
    let mut d = h.doc.borrow_mut();
    let up = d.csp.get().upgrades();
    let u = Url::parse(url).map(|u| if up { csp::safer(&u) } else { u });
    let u = u.filter(|u| d.may_load(Dir::Connect, u, &Trust { free: super::bind::world() != 0, ..Default::default() }));
    drop(d);
    if unsafe_line && u.is_some() {
        return false;
    }
    let w = u.filter(|_| l.len() < MAX_SOCKETS).map(|u| Ws::open(net(), u, Some(page), protocols, (None, crate::ext::traffic::me()), say.clone()));
    match w {
        Some(Ok(w)) => drop(l.insert(id, w)),
        _ => say(Ev::Closed { code: 1006, reason: String::new(), clean: false }),
    }
    true
}

/// Passes on what a WebSocket has to say.
pub fn socket(cx: &Ctx, h: &Host, id: u32, ev: Ev) {
    let cx = &h.worlds.whose(cx, id);
    match ev {
        Ev::Open(p) => call::<_, ()>(cx, h, "socket", (id, "open", p)),
        Ev::Text(t) => {
            let n = t.len();
            let r = call::<_, ()>(cx, h, "socket", (id, "message", t));
            h.sockets.borrow().get(&id).inspect(|w| w.seen(n));
            r
        }
        Ev::Binary(b) => {
            let n = b.len();
            let r = call::<_, ()>(cx, h, "socket", (id, "message", Buf(b)));
            h.sockets.borrow().get(&id).inspect(|w| w.seen(n));
            r
        }
        Ev::Closed { code, reason, clean } => {
            h.sockets.borrow_mut().remove(&id);
            call::<_, ()>(cx, h, "socket", (id, "close", code, reason, clean))
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    fn res(url: &str, status: u16, h: &[(&str, &str)]) -> Response {
        Response { url: Url::parse(url).unwrap(), status, status_text: String::new(), headers: h.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), body: Arc::new(b"x".to_vec()), redirected: false, times: Default::default() }
    }
    fn info(include: bool, mode: &str) -> Info {
        Info { page: Url::parse("https://a.test/p").unwrap(), include, mode: mode.into(), redirect: "follow".into(), far: Arc::new(AtomicU8::new(1)), free: Default::default(), noted: Default::default(), led: Default::default(), sums: Default::default() }
    }
    fn near(mode: &str) -> Info {
        Info { far: Default::default(), ..info(false, mode) }
    }
    #[test]
    fn cors_rules() {
        let star = [("Access-Control-Allow-Origin", "*"), ("X-Secret", "1"), ("Content-Type", "text/plain")];
        let own = [("Access-Control-Allow-Origin", "https://a.test"), ("Access-Control-Allow-Credentials", "true"), ("Access-Control-Expose-Headers", "x-secret"), ("X-Secret", "1")];
        assert!(check(res("https://b.test/", 200, &[]), &info(false, "cors")).err.is_some());
        let d = check(res("https://b.test/", 200, &star), &info(false, "cors"));
        assert_eq!((d.err, d.heads), (None, vec!["content-type".into(), "text/plain".into()]));
        assert!(check(res("https://b.test/", 200, &star), &info(true, "cors")).err.is_some(), "wildcard with credentials");
        assert!(check(res("https://b.test/", 200, &own), &info(true, "cors")).heads.contains(&"x-secret".to_string()));
        assert!(check(res("https://a.test/z", 200, &[]), &near("cors")).err.is_none());
        assert!(check(res("https://a.test/z", 200, &[]), &info(false, "cors")).err.is_some(), "by way of another site");
        let o = check(res("https://b.test/", 200, &[]), &info(false, "no-cors"));
        assert_eq!((o.err, o.status, o.body.len()), (None, 0, 0));
    }
    #[test]
    fn redirects() {
        let q = |u: &str, method: &str| {
            let mut q = Request::get(Url::parse(u).unwrap(), Kind::Fetch, None);
            (q.method, q.credentials) = (method.into(), true);
            q.headers = [("Authorization", "x"), ("Content-Type", "text/plain")].map(|(a, b)| (a.into(), b.into())).to_vec();
            q
        };
        let to = |s, u: &str, h: &[(&str, &str)]| {
            let mut l = vec![("location", u)];
            l.extend(h);
            res("https://x.test/", s, &l)
        };
        let star = [("access-control-allow-origin", "*")];
        // Out of the own origin: from here on it is a request to another one.
        let i = near("cors");
        let n = turn(q("https://a.test/", "POST"), &to(302, "https://b.test/x", &[]), &i, 0).unwrap();
        assert_eq!((n.method.as_str(), n.headers.len(), n.cors, n.credentials, i.far()), ("GET", 0, true, false, 1));
        // Another one has to agree before it sends the request on, and then nobody hears who asks.
        assert!(turn(q("https://b.test/", "GET"), &to(302, "https://a.test/", &[]), &i, 1).is_err());
        let n = turn(q("https://b.test/", "PUT"), &to(307, "https://c.test/", &star), &i, 1).unwrap();
        assert!(n.method == "PUT" && n.headers.contains(&("Origin".into(), "null".into())) && i.far() == 2);
        assert!(!i.allowed(&res("https://c.test/", 200, &[("access-control-allow-origin", "https://a.test")])) && i.allowed(&res("https://c.test/", 200, &[("access-control-allow-origin", "null")])));
        for (mode, l, hops) in [("same-origin", "https://b.test/", 0), ("cors", "http://b.test/", 0), ("cors", "javascript:1", 0), ("cors", "/", 20)] {
            assert!(turn(q("https://a.test/", "GET"), &to(302, l, &[]), &near(mode), hops).is_err(), "{mode} {l}");
        }
        // Where a service worker sends it, it is asked again. A server's word does not come back to it.
        for (sw, l, want) in [(0, "/b", None), (2, "/b", Some("https://a.test/b")), (crate::serve::talk::OWN, "https://a.test/c", Some("https://a.test/c"))] {
            let mut r = to(302, l, &[]);
            r.times.sw = sw;
            let n = turn(Request { by: Some(Default::default()), ..q("https://a.test/", "GET") }, &r, &near("cors"), 0).unwrap();
            assert_eq!(n.by.as_ref().map(|_| n.url.to_string()).as_deref(), want, "{sw}");
        }
    }
    #[test]
    fn mixed_loads() {
        let u = |s: &str| Url::parse(s).unwrap();
        let (page, open) = (u("https://a.test/p"), u("http://b.test/x"));
        assert!(mixed_load(&page, &open, Kind::Script) && mixed_load(&page, &open, Kind::Style) && mixed_load(&page, &open, Kind::Font));
        assert!(!mixed_load(&page, &open, Kind::Image) && !mixed_load(&page, &u("http://localhost:8080/x"), Kind::Script) && !mixed_load(&u("http://a.test/"), &open, Kind::Script));
        // Where it was sent on to counts as well.
        assert!(unmixed(Ok(res("http://b.test/x", 200, &[])), &page, Kind::Script).is_err());
        assert!(unmixed(Ok(res("https://b.test/x", 200, &[])), &page, Kind::Script).is_ok() && unmixed(Ok(res("http://b.test/x", 200, &[])), &page, Kind::Image).is_ok());
    }
    #[test]
    fn simple_headers() {
        assert!(simple("content-type", "text/plain; charset=utf-8") && simple("range", "bytes=0-") && simple("accept", "*/*"));
        assert!(![("content-type", "application/json"), ("content-type", "text/plain; a=\"{\""), ("range", "bytes=-5"), ("accept", "a\u{1}"), ("accept-language", "a\"b"), ("x-a", "1")].iter().any(|(k, v)| simple(k, v)));
        assert!(!simple("accept", &"a".repeat(129)));
    }
    #[test]
    fn preflights() {
        let mut q = Request::get(Url::parse("https://b.test/").unwrap(), Kind::Fetch, None);
        q.method = "PUT".into();
        q.headers.push(("X-A".into(), "1".into()));
        let ok = |h: &[(&str, &str)], inc| preflight_ok(&Ok(res("https://b.test/", 204, h)), &q, &info(inc, "cors")).is_ok();
        assert!(ok(&[("access-control-allow-origin", "*"), ("access-control-allow-methods", "GET, PUT"), ("access-control-allow-headers", "x-a")], false));
        assert!(!ok(&[("access-control-allow-origin", "*"), ("access-control-allow-methods", "PUT")], false));
        assert!(!ok(&[("access-control-allow-origin", "*"), ("access-control-allow-methods", "*"), ("access-control-allow-headers", "*")], true));
        assert!(!ok(&[("access-control-allow-methods", "PUT"), ("access-control-allow-headers", "x-a")], false));
    }
    /// What the blocker puts in the place of an answer gets through, however the page has asked.
    #[test]
    fn stand_ins_may_be_read() {
        for (method, include, origin) in [("POST", true, None), ("PUT", true, None), ("DELETE", false, None), ("POST", true, Some("null"))] {
            let mut q = Request::get(Url::parse("https://b.test/log?format=json").unwrap(), Kind::Fetch, Url::parse("https://a.test/p"));
            (q.method, q.cors, q.credentials) = (method.into(), true, include);
            q.headers = vec![("X-Goog-AuthUser".into(), "0".into()), ("Content-Encoding".into(), "gzip".into())];
            q.headers.extend(origin.map(|o| ("Origin".to_string(), o.to_string())));
            let i = info(include, "cors");
            i.far.store(1 + origin.is_some() as u8, Ordering::Relaxed);
            let give = |q: &Request| crate::net::stand_in(q, "text/plain", b"");
            assert_eq!(preflight_ok(&Ok(give(&preflight(&q).unwrap())), &q, &i), Ok(()));
            assert!(i.allowed(&give(&q)) && !allowed(&give(&q), "https://c.test", include));
        }
    }
}
