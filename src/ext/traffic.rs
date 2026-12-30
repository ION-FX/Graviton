//! What extensions have to do with the requests of pages: the rules of `chrome.declarativeNetRequest` are carried out
//! here, on the threads of the network, and `chrome.webRequest` hears from here what happens. As long as no extension
//! wants any of that a request only looks at one number.
use super::hub::{first, now, Env, Got, Hub, Now, Res, DONE};
use super::rules::{self, Act, Ask, Book, Books, Fate, Head, Hit};
use super::store::Live;
use crate::json::{self, Json};
use crate::net::url::Url;
use crate::net::{Request, Response};
use crate::obj;
use crate::shell::regex::Regex;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

/// The most rules that one extension can have, of those in its files, those that it adds and those until the end.
const STATIC: usize = 330_000;
const DYNAMIC: usize = 30_000;
const SESSION: usize = 5_000;
/// So many files with rules can be in use at once.
const SETS: usize = 50;
/// So much of what has happened can wait for the hub.
const NEWS: usize = 5_000;
/// The largest body of a request that extensions get to see.
const BODY: u64 = 1 << 20;
/// Requests wait for so long at most until the rules are there.
const PATIENCE: Duration = Duration::from_secs(5);

/// The rules of one extension.
struct Guard {
    live: Arc<Live>,
    books: Books,
    /// It may only do something where it could do anything.
    bound: bool,
    /// It wants to know which rules have done something.
    counts: bool,
}
/// Something that an extension listens for: an event with its filter.
struct Eye {
    live: Arc<Live>,
    /// The event as `chrome.js` calls it, with the filter in it.
    name: String,
    what: String,
    urls: Vec<super::pattern::Pattern>,
    types: u16,
    tab: Option<i32>,
    extra: Vec<String>,
}
#[derive(Default)]
struct All {
    /// The one that has been added last comes first.
    guards: Vec<Arc<Guard>>,
    eyes: Vec<Arc<Eye>>,
}
static ALL: RwLock<Option<Arc<All>>> = RwLock::new(None);
static ON: AtomicBool = AtomicBool::new(false);
/// Which tab an instance is.
static SEATS: RwLock<Vec<(u32, i32)>> = RwLock::new(vec![]);
/// How many books are being read.
static READING: (Mutex<u32>, Condvar) = (Mutex::new(0), Condvar::new());

pub enum News {
    Event { id: String, name: String, args: String },
    Hit { id: String, tab: i32, hit: Hit, request: Json },
    /// A tab gets another page.
    Page(i32),
    Trouble { id: String, text: String },
}
static HEARD: Mutex<Vec<News>> = Mutex::new(vec![]);
type Bell = Box<dyn Fn() + Send>;
static BELL: Mutex<Option<Bell>> = Mutex::new(None);
/// `f` is called when there is something for `Hub::traffic` again.
pub fn bell(f: Bell) {
    *BELL.lock().unwrap() = Some(f);
}
fn tell(n: News) {
    let mut l = HEARD.lock().unwrap();
    if l.len() < NEWS {
        l.push(n);
    }
    if l.len() == 1 {
        drop(l);
        BELL.lock().unwrap().iter().for_each(|f| f());
    }
}

thread_local! {
    /// The instance whose page runs on this thread, if tabs are not processes.
    static ME: Cell<u32> = const { Cell::new(0) };
}
pub fn me() -> u32 {
    ME.get()
}
pub fn be(inst: u32) {
    ME.set(inst);
}
/// An instance shows a tab from now on.
pub fn seat(inst: u32, tab: u32) {
    let mut l = SEATS.write().unwrap();
    l.retain(|s| s.0 != inst);
    // The page before it may still have something under way.
    if l.iter().filter(|s| s.1 == tab as i32).count() > 2 {
        let i = l.iter().position(|s| s.1 == tab as i32).unwrap();
        l.remove(i);
    }
    l.push((inst, tab as i32));
}
fn tab_of(inst: u32) -> i32 {
    SEATS.read().unwrap().iter().find(|s| s.0 == inst).map_or(-1, |s| s.1)
}
/// A tab is not there any more.
pub fn unseat(tab: u32) {
    SEATS.write().unwrap().retain(|s| s.1 != tab as i32);
}
fn all() -> Option<Arc<All>> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    ALL.read().unwrap().clone()
}
fn set(f: impl FnOnce(&mut All)) {
    let mut l = ALL.write().unwrap();
    let mut a = l.as_ref().map_or_else(All::default, |a| All { guards: a.guards.clone(), eyes: a.eyes.clone() });
    f(&mut a);
    ON.store(!a.guards.is_empty() || !a.eyes.is_empty(), Ordering::Relaxed);
    *l = Some(Arc::new(a));
}
/// The first page after the start must not be there sooner than the rules.
fn ready() {
    let n = READING.0.lock().unwrap();
    if *n > 0 {
        drop(READING.1.wait_timeout_while(n, PATIENCE, |n| *n > 0));
    }
}

// ---------------------------------------------------------------- on the way

/// What extensions do with a request, from its beginning to its end.
pub struct Track {
    no: u64,
    tab: i32,
    now: Mutex<Way>,
}
/// Where a request is. It can lead elsewhere several times.
#[derive(Default)]
struct Way {
    hop: Option<u8>,
    url: Option<Url>,
    method: String,
    types: u16,
    from: Option<Url>,
    question: Vec<Head>,
    answer: Vec<Head>,
    eyes: Vec<Arc<Eye>>,
    sent: bool,
    begun: bool,
}
impl std::fmt::Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Track({})", self.no)
    }
}
/// Which headers extensions only see if they ask for that as well.
fn hidden(name: &str) -> bool {
    ["cookie", "set-cookie", "authorization", "referer", "origin", "accept-language", "accept-encoding"].iter().any(|h| name.eq_ignore_ascii_case(h))
}
fn listed(h: &[(String, String)], every: bool) -> Json {
    h.iter().filter(|(k, _)| every || !hidden(k)).map(|(k, v)| obj! {"name": k.as_str(), "value": v.as_str()}).collect::<Vec<_>>().into()
}
fn body(req: &Request) -> Option<Json> {
    if req.body.is_empty() {
        return None;
    }
    if req.body.on_disk() || req.body.len() > BODY {
        return Some(obj! {"error": "Unknown error."});
    }
    let mut b = vec![];
    for p in req.body.parts() {
        if let crate::given::Part::Bytes(x) = p {
            b.extend_from_slice(x);
        }
    }
    let form = req.headers.iter().any(|h| h.0.eq_ignore_ascii_case("content-type") && h.1.starts_with("application/x-www-form-urlencoded"));
    if form {
        let plain = |s: &str| String::from_utf8_lossy(&crate::net::url::percent_decode(&s.replace('+', " "))).into_owned();
        let mut l: Vec<(String, Json)> = vec![];
        for p in String::from_utf8_lossy(&b).split('&').filter(|p| !p.is_empty()) {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let (k, v) = (plain(k), Json::from(plain(v).as_str()));
            match l.iter_mut().find(|x| x.0 == k) {
                Some((_, Json::Arr(x))) => x.push(v),
                _ => l.push((k, Json::Arr(vec![v]))),
            }
        }
        return Some(obj! {"formData": Json::Obj(l)});
    }
    // `chrome.js` makes bytes of it.
    Some(obj! {"raw": vec![obj! {"base64": crate::page::js::base64(&b)}]})
}

impl Track {
    /// `None` if no extension cares, or if it is the browser itself that asks.
    pub fn new(req: &Request) -> Option<Arc<Track>> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        if !ON.load(Ordering::Relaxed) && *READING.0.lock().unwrap() == 0 || req.who == 0 || !plain(&req.url).is_http() {
            return None;
        }
        Some(Arc::new(Track { no: LAST.fetch_add(1, Ordering::Relaxed) + 1, tab: tab_of(req.who), now: Default::default() }))
    }
    /// Before a request goes to an address, for the first time or because something has led it there.
    pub fn begin(&self, req: &Request, hop: u8) -> Fate {
        if self.now.lock().unwrap().hop == Some(hop) {
            return Fate::Pass;
        }
        ready();
        let Some(all) = all() else { return Fate::Pass };
        let types = rules::type_of(req.kind, &req.url);
        let from = req.initiator.as_ref();
        let eyes: Vec<_> = all.eyes.iter().filter(|e| e.sees(&req.url, types, from, self.tab)).cloned().collect();
        let first = {
            let mut w = self.now.lock().unwrap();
            let first = w.hop.is_none();
            *w = Way { hop: Some(hop), url: Some(req.url.clone()), method: req.method.clone(), types, from: req.initiator.clone(), eyes, ..Default::default() };
            self.say(&w, "onBeforeRequest", |e| e.wants("requestBody").then(|| body(req)).flatten().map(|b| vec![("requestBody", b)]).unwrap_or_default());
            first
        };
        let Some(ask) = (!all.guards.is_empty()).then(|| Ask::new(&req.url, types, &req.method, from, self.tab)).flatten() else { return Fate::Pass };
        if types == rules::PAGE && first && all.guards.iter().any(|g| g.counts) {
            tell(News::Page(self.tab));
        }
        let (mut to, mut heads) = (None, vec![]);
        for g in &all.guards {
            let Some((fate, h, hits)) = g.judge(&ask) else { continue };
            if g.counts {
                for hit in hits {
                    let request = self.about(&self.now.lock().unwrap());
                    tell(News::Hit { id: g.live.id.clone(), tab: self.tab, hit, request });
                }
            }
            match fate {
                Fate::Block => return Fate::Block,
                Fate::To(u) => _ = to.get_or_insert(u),
                Fate::Pass => {}
            }
            heads.extend(h);
        }
        if let Some(u) = to {
            return Fate::To(u);
        }
        let mut w = self.now.lock().unwrap();
        (w.question, w.answer) = (heads.iter().flat_map(|h| h.0.clone()).collect(), heads.into_iter().flat_map(|h| h.1).collect());
        Fate::Pass
    }
    /// The headers that go to the server.
    pub fn sends(&self, h: &mut Vec<(String, String)>) {
        let mut w = self.now.lock().unwrap();
        self.say(&w, "onBeforeSendHeaders", |e| e.heads("requestHeaders", h));
        rules::change(h, &w.question);
        self.say(&w, "onSendHeaders", |e| e.heads("requestHeaders", h));
        w.sent = true;
    }
    /// The headers of an answer as the page gets them.
    pub fn over(&self, h: &[(String, String)]) -> Vec<(String, String)> {
        let mut h = h.to_vec();
        rules::change(&mut h, &self.now.lock().unwrap().answer);
        h
    }
    /// The head of the answer is there. `h`: as `over` has made it.
    pub fn head(&self, status: u16, text: &str, h: &[(String, String)]) {
        let mut w = self.now.lock().unwrap();
        if !std::mem::replace(&mut w.begun, true) {
            for what in ["onHeadersReceived", "onResponseStarted"] {
                self.say(&w, what, |e| [state(status, text, &w), e.heads("responseHeaders", h)].concat());
            }
        }
    }
    /// The server, or a rule, leads to another address.
    pub fn moved(&self, r: &Response, to: &Url) {
        let w = self.now.lock().unwrap();
        let more = |e: &Eye| [state(r.status, &r.status_text, &w), e.heads("responseHeaders", &r.headers)].concat();
        if w.sent {
            self.say(&w, "onHeadersReceived", more);
        }
        self.say(&w, "onBeforeRedirect", |e| [more(e), vec![("redirectUrl", to.to_string().as_str().into())]].concat());
    }
    pub fn end(&self, r: Result<Response, String>) -> Result<Response, String> {
        let r = r.map(|r| {
            let h = self.over(&r.headers);
            self.head(r.status, &r.status_text, &h);
            Response { headers: h, ..r }
        });
        let w = self.now.lock().unwrap();
        match &r {
            Ok(r) => self.say(&w, "onCompleted", |e| [state(r.status, &r.status_text, &w), e.heads("responseHeaders", &r.headers)].concat()),
            Err(e) => {
                let why = match &**e {
                    crate::net::BLOCKED => "net::ERR_BLOCKED_BY_CLIENT",
                    "aborted" | crate::apart::ELSEWHERE => "net::ERR_ABORTED",
                    _ => "net::ERR_FAILED",
                };
                self.say(&w, "onErrorOccurred", |_| vec![("error", why.into()), ("fromCache", false.into())]);
            }
        }
        drop(w);
        r
    }

    fn about(&self, w: &Way) -> Json {
        let page = w.types == rules::PAGE;
        let mut j = obj! {
            "requestId": self.no.to_string(), "url": w.url.as_ref().map_or(String::new(), Url::to_string), "method": w.method.as_str(), "type": rules::type_name(w.types), "tabId": self.tab as f64,
            "frameId": 0., "parentFrameId": -1., "timeStamp": now(), "documentLifecycle": "active", "frameType": if w.types == rules::FRAME { "sub_frame" } else { "outermost_frame" },
        };
        if let Some(f) = w.from.as_ref().filter(|f| !page || f.is_http()) {
            j.set("initiator", f.origin().as_str().into());
        }
        j
    }
    fn say(&self, w: &Way, what: &str, more: impl Fn(&Eye) -> Vec<(&'static str, Json)>) {
        for e in w.eyes.iter().filter(|e| e.what == what) {
            let mut j = self.about(w);
            more(e).into_iter().for_each(|(k, v)| j.set(k, v));
            tell(News::Event { id: e.live.id.clone(), name: e.name.clone(), args: format!("[{j}]") });
        }
    }
}
fn state(status: u16, text: &str, w: &Way) -> Vec<(&'static str, Json)> {
    vec![("statusCode", (status as f64).into()), ("statusLine", format!("HTTP/1.1 {status} {text}").trim_end().into()), ("fromCache", (!w.sent).into())]
}

impl Guard {
    fn judge(&self, a: &Ask) -> Option<(Fate, Vec<rules::Heads>, Vec<Hit>)> {
        let id = &self.live.id;
        // What an extension asks for itself is nobody else's concern.
        if a.from.is_some_and(|f| f.is_ext() && f.host != *id) {
            return None;
        }
        // Both ends have to be where it may be; whole pages have only one.
        let reaches = self.live.reaches(&plain(a.url)) && (a.types == rules::PAGE || a.from.is_none_or(|f| !f.is_http() || self.live.reaches(f)));
        (reaches || !self.bound).then(|| rules::judge(&self.books, a, id, reaches))
    }
}
impl Eye {
    /// `t`: the name of an event, and then its filter as `chrome.js` writes it.
    fn new(live: &Arc<Live>, t: &str) -> Option<Eye> {
        let (what, f) = t.strip_prefix("webRequest.")?.split_once('#')?;
        let f = json::parse(f)?;
        let types = f.get("types").map_or(!0, |l| l.as_arr().iter().filter_map(|t| rules::TYPES.iter().position(|x| Some(*x) == t.as_str())).fold(0, |m, i| m | 1 << i));
        Some(Eye {
            live: live.clone(), name: t.into(), what: what.into(), types,
            urls: f.get("urls").map_or(&[][..], Json::as_arr).iter().filter_map(|u| super::pattern::Pattern::parse(u.as_str()?).ok()).collect(),
            tab: f.get("tabId").and_then(Json::as_f64).map(|t| t as i32),
            extra: f.get("extra").map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(String::from)).collect(),
        })
    }
    fn wants(&self, t: &str) -> bool {
        self.extra.iter().any(|e| e == t)
    }
    fn heads(&self, k: &'static str, h: &[(String, String)]) -> Vec<(&'static str, Json)> {
        if self.wants(k) { vec![(k, listed(h, self.wants("extraHeaders")))] } else { vec![] }
    }
    fn sees(&self, u: &Url, types: u16, from: Option<&Url>, tab: i32) -> bool {
        let own = from.is_some_and(|f| f.is_ext() && f.host == self.live.id);
        self.types & types != 0 && self.tab.is_none_or(|t| t == tab) && self.live.reaches(&plain(u)) && self.urls.iter().any(|p| p.fits(u) || p.fits(&plain(u)))
            && (own || types == rules::PAGE || from.is_none_or(|f| !f.is_ext() && (!f.is_http() || self.live.reaches(f))))
    }
}

/// A socket is of the website that a page at the same place would be of.
fn plain(u: &Url) -> std::borrow::Cow<'_, Url> {
    if u.scheme.starts_with("ws") { std::borrow::Cow::Owned(Url { scheme: u.scheme.replacen("ws", "http", 1), ..u.clone() }) } else { std::borrow::Cow::Borrowed(u) }
}

/// Whether the rules of an extension forbid all that a page could want from there. For connections that are made
/// before anybody has asked for something.
pub fn shuns(u: &Url, page: &Url) -> bool {
    all().is_some_and(|a| a.guards.iter().any(|g| ["script", "image", "xmlhttprequest"].iter().any(|t| {
        let t = 1 << rules::TYPES.iter().position(|x| x == t).unwrap();
        Ask::new(u, t, "GET", Some(page), -1).and_then(|a| g.judge(&a)).is_some_and(|r| r.0 == Fate::Block)
    })))
}

// ---------------------------------------------------------------- the rules of an extension

/// What an extension has set about its rules.
#[derive(Default)]
pub(super) struct Ruled {
    dynamic: Vec<Json>,
    session: Vec<Json>,
    /// The files in use, if that is not as the manifest says.
    on: Option<Vec<String>>,
    /// The rules in there that are switched off.
    off: BTreeMap<String, Vec<u32>>,
    /// The button says how many have done something on a page.
    badge: bool,
    counts: HashMap<i32, u32>,
    hits: VecDeque<(f64, i32, Hit)>,
}
impl Ruled {
    pub(super) fn read(j: &Json) -> Ruled {
        let nos = |l: &Json| l.as_arr().iter().filter_map(|n| Some(n.as_f64()? as u32)).collect();
        Ruled {
            dynamic: j.get("dynamic").map_or(vec![], |l| l.as_arr().to_vec()),
            on: j.get("on").map(|l| l.as_arr().iter().filter_map(|t| t.as_str().map(String::from)).collect()),
            off: j.get("off").and_then(|o| if let Json::Obj(l) = o { Some(l.iter().map(|(k, v)| (k.clone(), nos(v))).collect()) } else { None }).unwrap_or_default(),
            badge: j.b("badge"), ..Default::default()
        }
    }
    fn write(&self) -> Json {
        let nos = |l: &Vec<u32>| Json::from(l.iter().map(|n| Json::from(*n as f64)).collect::<Vec<_>>());
        let mut j = obj! {"dynamic": self.dynamic.clone(), "off": Json::Obj(self.off.iter().map(|(k, v)| (k.clone(), nos(v))).collect()), "badge": self.badge};
        self.on.iter().for_each(|l| j.set("on", l.iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>().into()));
        j
    }
}
/// Books that have been read, by the extension, what is in them and which state of that.
type Shelf = HashMap<(String, String), (u64, Arc<Book>)>;
static BOOKS: Mutex<Option<Shelf>> = Mutex::new(None);
/// Which wish of an extension is the last one.
static LATEST: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());
/// Only one is read at a time: they are large, and there is only one disk.
static DESK: Mutex<()> = Mutex::new(());

enum From {
    File(String),
    Rules(Vec<Json>),
}
/// Has the rules of an extension read, on the side, and puts them to work. Requests wait for that.
fn study(live: Arc<Live>, l: Vec<(String, From, Vec<u32>)>, counts: bool) {
    let id = live.id.clone();
    let turn = {
        let mut m = LATEST.lock().unwrap();
        let n = m.entry(id.clone()).or_default();
        *n += 1;
        *n
    };
    let work = move || {
        let _desk = DESK.lock().unwrap_or_else(|e| e.into_inner());
        let mut books: Books = vec![];
        for (name, from, off) in l {
            let mark = match &from {
                From::File(p) => crate::shell::filters::hash(format!("{p}\n{}", live.stamp()).as_bytes()),
                From::Rules(l) => crate::shell::filters::hash(Json::from(l.clone()).to_string().as_bytes()),
            };
            let at = (id.clone(), name.clone());
            let had = BOOKS.lock().unwrap().as_ref().and_then(|b| b.get(&at)).filter(|b| b.0 == mark).map(|b| b.1.clone());
            let book = had.unwrap_or_else(|| {
                let (l, trouble) = match from {
                    From::Rules(l) => (l, None),
                    From::File(p) => match live.file(&p).and_then(|b| json::parse(&String::from_utf8_lossy(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)))) {
                        Some(Json::Arr(l)) => (l, None),
                        _ => (vec![], Some(format!("There are no rules in \"{p}\", or it is not JSON"))),
                    },
                };
                let (b, wrong) = Book::new(&name, &l);
                let n = wrong.len();
                let more = (n > 5).then(|| format!("{} more rules in \"{name}\" are left out", n - 5));
                trouble.into_iter().chain(wrong.into_iter().take(5).map(|(n, e)| format!("Rule {n} in \"{name}\" is left out. {e}"))).chain(more).for_each(|text| tell(News::Trouble { id: id.clone(), text }));
                let b = Arc::new(b);
                BOOKS.lock().unwrap().get_or_insert_default().insert(at, (mark, b.clone()));
                b
            });
            if book.len() > 0 {
                books.push((book, Arc::new(off.into_iter().collect())));
            }
        }
        // Another wish may have come meanwhile.
        if LATEST.lock().unwrap().get(&id) == Some(&turn) {
            let bound = !live.may("declarativeNetRequest");
            // Those that are not in use any more go, and come from the disk again if somebody wants them.
            BOOKS.lock().unwrap().iter_mut().for_each(|b| b.retain(|k, v| k.0 != id || books.iter().any(|x| Arc::ptr_eq(&x.0, &v.1))));
            set(|a| {
                let at = a.guards.iter().position(|g| g.live.id == id);
                let g = (!books.is_empty()).then(|| Arc::new(Guard { live, books, bound, counts }));
                match (at, g) {
                    (Some(i), Some(g)) => a.guards[i] = g,
                    (Some(i), None) => _ = a.guards.remove(i),
                    (None, Some(g)) => a.guards.insert(0, g),
                    _ => {}
                }
            });
        }
    };
    *READING.0.lock().unwrap() += 1;
    let work = move || {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        *READING.0.lock().unwrap() -= 1;
        READING.1.notify_all();
    };
    if cfg!(test) {
        return work();
    }
    // Without a thread the rules would never come, and requests would wait for them.
    if std::thread::Builder::new().name("rules".into()).spawn(work).is_err() {
        *READING.0.lock().unwrap() -= 1;
        READING.1.notify_all();
    }
}
/// An extension has gone, or is off.
pub(super) fn dismiss(id: &str) {
    *LATEST.lock().unwrap().entry(id.into()).or_default() += 1;
    BOOKS.lock().unwrap().iter_mut().for_each(|b| b.retain(|k, _| k.0 != id));
    if all().is_some_and(|a| a.guards.iter().any(|g| g.live.id == id)) {
        set(|a| a.guards.retain(|g| g.live.id != id));
    }
}
/// Whether an extension may have rules at all.
pub(super) fn rules_allowed(l: &Live) -> bool {
    l.may("declarativeNetRequest") || l.may("declarativeNetRequestWithHostAccess")
}

impl Hub {
    /// Puts the rules of an extension to work as they are now.
    pub(super) fn rule(&self, i: usize) {
        let x = &self.items[i];
        let Some(l) = x.live.as_ref().filter(|l| rules_allowed(l)) else { return dismiss(&x.e.id) };
        let on = self.sets_on(i);
        let mut v: Vec<(String, From, Vec<u32>)> = l.m.rulesets.iter().filter(|r| on.contains(&r.id)).map(|r| (r.id.clone(), From::File(r.path.clone()), x.ruled.off.get(&r.id).cloned().unwrap_or_default())).collect();
        for (name, r) in [("_dynamic", &x.ruled.dynamic), ("_session", &x.ruled.session)] {
            if !r.is_empty() {
                v.push((name.into(), From::Rules(r.clone()), vec![]));
            }
        }
        study(l.clone(), v, x.ruled.badge || l.may("declarativeNetRequestFeedback"));
    }
    fn sets_on(&self, i: usize) -> Vec<String> {
        let x = &self.items[i];
        let all = x.live.as_ref().map_or(&[][..], |l| &l.m.rulesets);
        x.ruled.on.clone().unwrap_or_else(|| all.iter().filter(|r| r.on).map(|r| r.id.clone()).collect()).into_iter().filter(|n| all.iter().any(|r| r.id == *n)).take(SETS).collect()
    }
    fn rules_place(&self, i: usize) -> std::path::PathBuf {
        self.shelf.place(&self.items[i].e.id, "rules.json")
    }
    pub(super) fn rules_read(&mut self, i: usize) {
        let j = std::fs::read_to_string(self.rules_place(i)).ok().and_then(|t| json::parse(&t)).unwrap_or(Json::Null);
        // What was only until the end stays if it is just the rights that have changed.
        let session = std::mem::take(&mut self.items[i].ruled.session);
        self.items[i].ruled = Ruled { session, ..Ruled::read(&j) };
    }
    /// A new version has the files with rules that its manifest says.
    pub(super) fn rules_new(&mut self, i: usize) {
        (self.items[i].ruled.on, self.items[i].ruled.session) = (None, vec![]);
        self.items[i].ruled.off.clear();
        if self.rules_place(i).is_file() {
            self.rules_keep(i);
        }
    }
    fn rules_keep(&self, i: usize) {
        crate::shell::settings::write(&self.rules_place(i), &self.items[i].ruled.write().to_string());
    }

    pub(super) fn net_rules(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let (l, o) = (self.live(i), first(a).clone());
        let nos = |k: &str| o.get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|n| Some(n.as_f64()? as u32)).collect::<Vec<_>>();
        let texts = |k: &str| o.get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(String::from)).collect::<Vec<_>>();
        let some = |l: &[Json]| {
            let only = o.get("ruleIds").map(|_| nos("ruleIds"));
            Ok(Now(l.iter().filter(|r| only.as_ref().is_none_or(|n| n.contains(&(r.n("id") as u32)))).cloned().collect::<Vec<_>>().into()))
        };
        let known = |n: &String| l.m.rulesets.iter().any(|r| r.id == *n);
        match name {
            "getDynamicRules" => some(&self.items[i].ruled.dynamic),
            "getSessionRules" => some(&self.items[i].ruled.session),
            "updateDynamicRules" | "updateSessionRules" => {
                let (dynamic, gone) = (name == "updateDynamicRules", nos("removeRuleIds"));
                let r = &mut self.items[i].ruled;
                let had = if dynamic { &mut r.dynamic } else { &mut r.session };
                let mut l: Vec<Json> = had.iter().filter(|r| !gone.contains(&(r.n("id") as u32))).cloned().collect();
                l.extend(o.get("addRules").map_or(&[][..], Json::as_arr).iter().cloned());
                if l.len() > if dynamic { DYNAMIC } else { SESSION } {
                    return Err("Dynamic rule count exceeded.".into());
                }
                // Either all of it can be done, or nothing is.
                if let Some((n, e)) = Book::new("", &l).1.pop() {
                    return Err(format!("Rule with id {n} cannot be added. {e}"));
                }
                *had = l;
                if dynamic {
                    self.rules_keep(i);
                }
                self.rule(i);
                DONE
            }
            "getEnabledRulesets" => Ok(Now(self.sets_on(i).iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>().into())),
            "updateEnabledRulesets" => {
                let (on, off) = (texts("enableRulesetIds"), texts("disableRulesetIds"));
                if let Some(n) = on.iter().chain(&off).find(|n| !known(n)) {
                    return Err(format!("Invalid ruleset id: {n}."));
                }
                let mut l: Vec<String> = self.sets_on(i).into_iter().filter(|n| !off.contains(n) && !on.contains(n)).collect();
                l.extend(on);
                if l.len() > SETS {
                    return Err(format!("The number of enabled static rulesets exceeds the enabled ruleset count limit of {SETS}."));
                }
                self.items[i].ruled.on = Some(l);
                self.rules_keep(i);
                self.rule(i);
                DONE
            }
            "updateStaticRules" | "getDisabledRuleIds" => {
                let n = o.s("rulesetId").to_string();
                if !known(&n) {
                    return Err(format!("Invalid ruleset id: {n}."));
                }
                let l = self.items[i].ruled.off.entry(n).or_default();
                if name == "getDisabledRuleIds" {
                    return Ok(Now(l.iter().map(|n| Json::from(*n as f64)).collect::<Vec<_>>().into()));
                }
                let on = nos("enableRuleIds");
                let mut all: HashSet<u32> = l.iter().copied().filter(|n| !on.contains(n)).collect();
                all.extend(nos("disableRuleIds"));
                if all.len() > 5000 {
                    return Err("The number of disabled static rules exceeds the disabled rule count limit.".into());
                }
                *l = all.into_iter().collect();
                l.sort_unstable();
                self.rules_keep(i);
                self.rule(i);
                DONE
            }
            "getAvailableStaticRuleCount" => {
                ready();
                let used: usize = all().map_or(0, |a| a.guards.iter().filter(|g| g.live.id == l.id).flat_map(|g| &g.books).filter(|b| !b.0.name.starts_with('_')).map(|b| b.0.len()).sum());
                Ok(Now((STATIC.saturating_sub(used) as f64).into()))
            }
            "isRegexSupported" => {
                let r = Regex::new(o.s("regex"), !o.b("isCaseSensitive"));
                Ok(Now(if r.is_some() { obj! {"isSupported": true} } else { obj! {"isSupported": false, "reason": "syntaxError"} }))
            }
            "testMatchOutcome" => {
                let u = Url::parse(o.s("url")).filter(Url::is_http).ok_or("Invalid test request URL.")?;
                let from = o.get("initiator").and_then(|f| Url::parse(f.as_str()?));
                let t = rules::TYPES.iter().position(|t| *t == o.s("type")).ok_or("\"type\" is not known")?;
                ready();
                let method = Some(o.s("method")).filter(|m| !m.is_empty()).unwrap_or("get");
                let ask = Ask::new(&u, 1 << t, method, from.as_ref(), o.get("tabId").and_then(Json::as_f64).unwrap_or(-1.) as i32).ok_or("Invalid test request URL.")?;
                let hits = all().and_then(|a| a.guards.iter().find(|g| g.live.id == l.id).and_then(|g| g.judge(&ask))).map_or(vec![], |r| r.2);
                Ok(Now(obj! {"matchedRules": hits.iter().map(hit).collect::<Vec<_>>()}))
            }
            "getMatchedRules" => {
                let tab = o.get("tabId").and_then(Json::as_f64).map(|t| t as i32);
                let lent = tab.is_some_and(|t| env.tabs().iter().any(|x| x.id as i32 == t && self.reaches(i, x)));
                if !l.may("declarativeNetRequestFeedback") && !lent {
                    return Err("The extension must have the declarativeNetRequestFeedback permission or have activeTab granted for the specified tab ID in order to call this function.".into());
                }
                let since = o.get("minTimeStamp").and_then(Json::as_f64).unwrap_or(0.);
                let l = self.items[i].ruled.hits.iter().filter(|h| h.0 >= since && tab.is_none_or(|t| t == h.1));
                Ok(Now(obj! {"rulesMatchedInfo": l.map(|h| obj! {"rule": hit(&h.2), "timeStamp": h.0, "tabId": h.1 as f64}).collect::<Vec<_>>()}))
            }
            "setExtensionActionOptions" => {
                if let Some(b) = o.get("displayActionCountAsBadgeText") {
                    self.items[i].ruled.badge = *b == Json::Bool(true);
                    self.items[i].ruled.counts.clear();
                    self.rules_keep(i);
                    self.rule(i);
                }
                if let Some(t) = o.get("tabUpdate") {
                    if !env.tabs().iter().any(|x| x.id as f64 == t.n("tabId")) {
                        return Err(format!("No tab with id: {}.", t.n("tabId")));
                    }
                    let n = self.items[i].ruled.counts.entry(t.n("tabId") as i32).or_default();
                    *n = n.saturating_add_signed(t.n("increment") as i32);
                    self.changed = true;
                }
                DONE
            }
            _ => Err(format!("chrome.declarativeNetRequest.{name} does not exist")),
        }
    }
    /// How many rules have done something on the page in a tab, if the button is to say that.
    pub(super) fn counted(&self, i: usize, tab: u32) -> Option<u32> {
        self.items[i].ruled.badge.then(|| self.items[i].ruled.counts.get(&(tab as i32)).copied()).flatten().filter(|n| *n > 0)
    }

    /// Looks after which extensions listen for requests. The background script hears of them also when it sleeps.
    pub(super) fn eyes(&mut self) {
        let mut l: Vec<(Arc<Live>, String)> = vec![];
        for x in &self.items {
            let Some(live) = x.live.as_ref().filter(|l| l.may("webRequest")) else { continue };
            let names = x.e.hears.iter().chain(self.ends.values().filter(|e| e.ext == x.e.id).flat_map(|e| &e.hears)).filter(|n| n.starts_with("webRequest."));
            l.extend(names.map(|n| (live.clone(), n.clone())));
        }
        l.sort_by(|a, b| (&a.0.id, &a.1).cmp(&(&b.0.id, &b.1)));
        l.dedup_by(|a, b| a.0.id == b.0.id && a.1 == b.1);
        let same = l.len() == self.watched.len() && l.iter().zip(&self.watched).all(|(a, b)| Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1);
        if !same {
            let eyes = l.iter().filter_map(|(l, n)| Eye::new(l, n)).map(Arc::new).collect();
            self.watched = l;
            set(|a| a.eyes = eyes);
        }
    }
    /// Passes on what has happened on the threads of the network.
    pub fn traffic(&mut self, env: &mut dyn Env) {
        for n in std::mem::take(&mut *HEARD.lock().unwrap()) {
            match n {
                News::Event { id, name, args } => {
                    if let Some(i) = self.find(&id).filter(|i| self.items[*i].live.is_some()) {
                        self.fire(i, &name, &args, env);
                    }
                }
                News::Page(tab) => self.items.iter_mut().for_each(|x| {
                    if x.ruled.counts.remove(&tab).is_some() {
                        self.changed = true;
                    }
                }),
                News::Trouble { id, text } => self.say(&id, "warn", &text),
                News::Hit { id, tab, hit: h, request } => {
                    let Some(i) = self.find(&id).filter(|i| self.items[*i].live.is_some()) else { continue };
                    let r = &mut self.items[i].ruled;
                    if h.act < Act::AllowAll {
                        *r.counts.entry(tab).or_default() += 1;
                        self.changed |= r.badge;
                    }
                    if r.hits.len() >= 1000 {
                        r.hits.pop_front();
                    }
                    r.hits.push_back((now(), tab, h.clone()));
                    if self.items[i].live.as_ref().is_some_and(|l| l.may("declarativeNetRequestFeedback")) {
                        self.fire(i, "declarativeNetRequest.onRuleMatchedDebug", &format!("[{}]", obj! {"request": request, "rule": hit(&h)}), env);
                    }
                }
            }
        }
    }
}
fn hit(h: &Hit) -> Json {
    obj! {"ruleId": h.rule as f64, "rulesetId": h.book.as_str()}
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::hub::tests::Set;
    use super::*;
    use crate::net::{net, Kind};
    use crate::page::ext::Kind as Part;
    use std::io::{Read, Write};

    const RULES: &str = r#"[{"id":1,"action":{"type":"block"},"condition":{"urlFilter":"/ads/"}},{"id":2,"action":{"type":"redirect","redirect":{"extensionPath":"/empty.js"}},"condition":{"urlFilter":"/track.js"}}, {"id":3}]"#;
    const M: &str = r#""background": {"service_worker": "bg.js"}, "permissions": ["declarativeNetRequest", "declarativeNetRequestFeedback", "webRequest"], "host_permissions": ["http://127.0.0.1/*"],
        "declarative_net_request": {"rule_resources": [{"id": "ads", "enabled": true, "path": "ads.json"}, {"id": "more", "enabled": false, "path": "more.json"}]},
        "web_accessible_resources": [{"resources": ["empty.js"], "matches": ["<all_urls>"]}]"#;
    /// Rules and listeners are the same for the whole process: nothing of the test before is to be there.
    pub fn anew() {
        set(|a| *a = All::default());
    }
    /// A server that sends back what it has been asked with, for as many times as somebody asks.
    fn server() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            std::thread::spawn(move || {
                let (mut b, mut n) = (vec![0; 8192], 0);
                while !b[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b[n..]) {
                        Ok(k) if k > 0 => n += k,
                        _ => return,
                    }
                }
                let t = String::from_utf8_lossy(&b[..n]).into_owned();
                let _ = if t.starts_with("GET /away") {
                    write!(s, "HTTP/1.1 302 Found\r\nLocation: /here\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                } else {
                    write!(s, "HTTP/1.1 200 OK\r\nX-Frame-Options: DENY\r\nSet-Cookie: a=1\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{t}", t.len())
                };
            });
        });
        at
    }
    fn get(url: &str, who: u32, kind: Kind) -> Result<Response, String> {
        let from = Url::parse("http://127.0.0.1/page").unwrap();
        net().fetch_blocking(Request { who, ..Request::get(Url::parse(url).unwrap(), kind, Some(from)) })
    }

    #[test]
    fn rules_at_work() {
        let mut s = Set::new(M, &[("bg.js", ""), ("empty.js", "0"), ("ads.json", RULES), ("more.json", r#"[{"id":1,"action":{"type":"block"},"condition":{"urlFilter":"/more/"}}]"#)]);
        let (w, at) = (s.back(&["declarativeNetRequest.onRuleMatchedDebug"]), server());
        // The one that cannot be used is told about.
        s.0.traffic(&mut s.1);
        assert!(s.0.lines(&s.2).to_string().contains("Rule 3 in \\\"ads\\\" is left out"));
        seat(77, 5);
        s.1.news();
        assert_eq!(get(&format!("{at}/ads/x"), 77, Kind::Image).unwrap_err(), crate::net::BLOCKED);
        // What the browser itself wants is nobody's business.
        assert!(get(&format!("{at}/ads/x"), 0, Kind::Image).is_ok());
        assert_eq!(*get(&format!("{at}/track.js"), 77, Kind::Script).unwrap().body, *b"0");
        s.0.traffic(&mut s.1);
        let l: Vec<_> = s.1.news().into_iter().filter(|n| n.0 == w).map(|n| n.1.get("args").unwrap().as_arr()[0].clone()).collect();
        assert_eq!(l.iter().map(|m| (m.get("rule").unwrap().n("ruleId"), m.get("request").unwrap().n("tabId"))).collect::<Vec<_>>(), [(1., 5.), (2., 5.)]);
        // Rules that it adds itself.
        let head = r#"{"id":7,"action":{"type":"modifyHeaders","requestHeaders":[{"header":"x-mine","operation":"set","value":"yes"}],"responseHeaders":[{"header":"x-frame-options","operation":"remove"},{"header":"set-cookie","operation":"remove"}]},"condition":{"urlFilter":"/here","resourceTypes":["xmlhttprequest"]}}"#;
        s.call(w, "declarativeNetRequest.updateDynamicRules", &format!(r#"[{{"addRules":[{head}]}}]"#)).unwrap();
        let r = get(&format!("{at}/here"), 77, Kind::Fetch).unwrap();
        assert!(String::from_utf8_lossy(&r.body).contains("x-mine: yes") && r.header("x-frame-options").is_none() && r.header("set-cookie").is_none());
        assert!(get(&format!("{at}/here"), 77, Kind::Image).unwrap().header("x-frame-options").is_some());
        assert!(s.call(w, "declarativeNetRequest.updateDynamicRules", &format!(r#"[{{"addRules":[{head}]}}]"#)).unwrap_err().contains("id 7"));
        assert_eq!(s.call(w, "declarativeNetRequest.getDynamicRules", "[]").unwrap().as_arr().len(), 1);
        // One file off, the other one on.
        s.call(w, "declarativeNetRequest.updateEnabledRulesets", r#"[{"enableRulesetIds":["more"],"disableRulesetIds":["ads"]}]"#).unwrap();
        assert!(get(&format!("{at}/ads/y"), 77, Kind::Image).is_ok() && get(&format!("{at}/more/y"), 77, Kind::Image).is_err());
        s.call(w, "declarativeNetRequest.updateStaticRules", r#"[{"rulesetId":"more","disableRuleIds":[1]}]"#).unwrap();
        assert!(get(&format!("{at}/more/y"), 77, Kind::Image).is_ok());
        assert!(s.call(w, "declarativeNetRequest.updateEnabledRulesets", r#"[{"enableRulesetIds":["none"]}]"#).is_err());
        let out = s.call(w, "declarativeNetRequest.testMatchOutcome", r#"[{"url":"http://127.0.0.1/here","type":"xmlhttprequest"}]"#).unwrap();
        assert_eq!(out.to_string(), r#"{"matchedRules":[{"ruleId":7,"rulesetId":"_dynamic"}]}"#);
        // The button counts.
        s.0.traffic(&mut s.1);
        s.call(w, "declarativeNetRequest.updateDynamicRules", r#"[{"removeRuleIds":[7],"addRules":[{"id":8,"action":{"type":"block"},"condition":{"urlFilter":"/count"}}]}]"#).unwrap();
        s.call(w, "declarativeNetRequest.setExtensionActionOptions", r#"[{"displayActionCountAsBadgeText":true}]"#).unwrap();
        (0..3).for_each(|i| _ = get(&format!("{at}/count{i}"), 77, Kind::Image));
        s.0.traffic(&mut s.1);
        assert_eq!((s.0.counted(0, 5), s.0.counted(0, 6)), (Some(3), None));
        _ = get(&format!("{at}/new"), 77, Kind::Document);
        s.0.traffic(&mut s.1);
        assert_eq!(s.0.counted(0, 5), None);
        // It starts anew also on a page that is asked for over `https` at once, see `Net::safely`.
        _ = get(&format!("{at}/count"), 77, Kind::Image);
        s.0.traffic(&mut s.1);
        assert_eq!(s.0.counted(0, 5), Some(1));
        let page = Request { who: 77, ..Request::get(Url::parse(&format!("{at}/new")).unwrap(), Kind::Document, None) };
        assert!(Track::new(&page).unwrap().begin(&page, 1) == Fate::Pass);
        s.0.traffic(&mut s.1);
        assert_eq!(s.0.counted(0, 5), None);
        // Everything ends with it.
        let id = s.2.clone();
        s.0.switch(&id, false, &mut s.1);
        assert!(get(&format!("{at}/count"), 77, Kind::Image).is_ok() && !ON.load(Ordering::Relaxed));
    }

    #[test]
    fn who_hears_of_requests() {
        let mut s = Set::new(M, &[("bg.js", ""), ("ads.json", "[]"), ("more.json", "[]")]);
        let all = |what: &str, extra: &str| format!(r#"webRequest.{what}#{{"urls":["<all_urls>"],"extra":[{extra}]}}"#);
        let names = [all("onBeforeRequest", r#""requestBody""#), all("onSendHeaders", r#""requestHeaders""#), all("onBeforeRedirect", ""), all("onCompleted", r#""responseHeaders""#), all("onErrorOccurred", ""), r#"webRequest.onBeforeRequest#{"urls":["*://other.test/*"]}"#.into()];
        let w = s.back(&names.iter().map(|n| &**n).collect::<Vec<_>>());
        let at = server();
        seat(78, 6);
        s.0.turn(&mut s.1);
        s.1.news();
        get(&format!("{at}/away?1"), 78, Kind::Fetch).unwrap();
        let mut q = Request { who: 78, method: "POST".into(), headers: vec![("Content-Type".into(), "application/x-www-form-urlencoded".into())], ..Request::get(Url::parse(&format!("{at}/form")).unwrap(), Kind::Fetch, None) };
        q.body = b"a=1&a=%C3%A5&b=".to_vec().into();
        net().fetch_blocking(q).unwrap();
        s.0.traffic(&mut s.1);
        let l: Vec<(String, Json)> = s.1.news().into_iter().filter(|n| n.0 == w).map(|n| (n.1.s("event")[11..].split('#').next().unwrap().to_string(), n.1.get("args").unwrap().as_arr()[0].clone())).collect();
        assert_eq!(l.iter().map(|m| &*m.0).collect::<Vec<_>>(), ["onBeforeRequest", "onSendHeaders", "onBeforeRedirect", "onBeforeRequest", "onSendHeaders", "onCompleted", "onBeforeRequest", "onSendHeaders", "onCompleted"]);
        assert!(l[..6].iter().all(|m| m.1.s("requestId") == l[0].1.s("requestId") && m.1.n("tabId") == 6. && m.1.s("type") == "xmlhttprequest" && m.1.s("initiator") == "http://127.0.0.1"));
        assert_eq!((l[2].1.s("redirectUrl"), l[2].1.n("statusCode"), l[5].1.s("statusLine")), (&*format!("{at}/here"), 302., "HTTP/1.1 200 OK"));
        // Cookies are only there for those that ask for them.
        let h = l[5].1.get("responseHeaders").unwrap().to_string().to_lowercase();
        assert!(h.contains("x-frame-options") && !h.contains("set-cookie"));
        assert_eq!(l[6].1.get("requestBody").unwrap().to_string(), r#"{"formData":{"a":["1","å"],"b":[""]}}"#);
        // Not of websites that it may not see, nor if somebody else's page asks there.
        let from = Url::parse("https://secret.test/").unwrap();
        net().fetch_blocking(Request { who: 78, ..Request::get(Url::parse(&format!("{at}/here")).unwrap(), Kind::Fetch, Some(from)) }).unwrap();
        s.0.traffic(&mut s.1);
        assert_eq!(s.1.news().len(), 0);
        // Scripts in web pages do not get to hear anything.
        s.page((10, 1), "http://127.0.0.1/", Part::Content);
        s.say((10, 1), &obj! {"on": names[0].as_str(), "yes": true}.to_string());
        assert_eq!(s.0.watched.len(), 6);
        assert!(s.0.ends[&(10, 1)].hears.is_empty());
    }
}
