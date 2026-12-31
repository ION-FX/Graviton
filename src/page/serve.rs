//! The pages' and workers' side of service workers. The browser looks after those (`crate::serve`); here is which
//! document has which number there, what it asks its worker instead of the network, and what service workers themselves
//! say and hear.
use super::bind;
use super::host::Host;
use super::js::{call, prims, Buf, Nul, S};
use super::{ports, worker, Msg};
use crate::apart::inside::me;
use crate::json::Json;
use crate::net::csp::{Dir, Trust};
use crate::net::url::Url;
use crate::net::{Kept, Kind as Of, Request, Response, Use};
use crate::serve::talk::{By, Kind, Reply, Say, Tell};
use rquickjs::{qjs, Ctx, Object, Result, Value};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, Once};

type Bytes = Arc<Vec<u8>>;
/// What is known here of a document or worker.
#[derive(Default)]
struct Place {
    /// Who controls it, as JSON, or nothing.
    held: String,
    on: Arc<AtomicBool>,
    to: Option<(Sender<Msg>, u32)>,
}
static PLACES: Mutex<Option<HashMap<u32, Place>>> = Mutex::new(None);
/// Service workers that run here.
static RUNS: Mutex<Vec<(u32, Sender<Msg>, Arc<AtomicBool>)>> = Mutex::new(vec![]);

fn places() -> MutexGuard<'static, Option<HashMap<u32, Place>>> {
    PLACES.lock().unwrap_or_else(|e| e.into_inner())
}
fn runs() -> MutexGuard<'static, Vec<(u32, Sender<Msg>, Arc<AtomicBool>)>> {
    RUNS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn say(m: Say, data: Option<Bytes>) {
    static HERE: Once = Once::new();
    match me() {
        Some(t) => t.serve(m, data),
        None => {
            HERE.call_once(|| crate::serve::join_here(Box::new(told)));
            crate::serve::hear(0, m, data.map(Arc::unwrap_or_clone).unwrap_or_default());
        }
    }
}
/// What the browser says about them.
pub fn told(m: Tell, data: Option<Bytes>) {
    match m {
        Tell::Seat { id, held } => {
            if let Some(p) = places().as_mut().and_then(|l| l.get_mut(&id)) {
                p.on.store(!held.is_empty(), Ordering::Release);
                p.held = held;
            }
        }
        Tell::News { id, what } => {
            let run = runs().iter().find(|r| r.0 == id).map(|r| (r.1.clone(), 1));
            let to = run.or_else(|| places().as_ref()?.get(&id)?.to.clone());
            if let Some((tx, gen)) = to {
                let _ = tx.send(Msg::Served { gen, what, data });
            }
        }
        Tell::Run(r) => {
            let (tx, rx) = std::sync::mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            runs().push((r.no, tx.clone(), stop.clone()));
            worker::serve(*r, tx, rx, stop);
        }
        Tell::PortFar { ticket, key } => ports::moved(ticket, key),
        Tell::PortNew { ticket, key } => ports::arrived(ticket, key),
        Tell::Port(key) => ports::told(key, (data.unwrap_or_default(), vec![])),
        Tell::PortEnd(key) => ports::ended(key),
        Tell::Stop(no) => {
            let mut l = runs();
            if let Some(i) = l.iter().position(|r| r.0 == no) {
                let (_, tx, stop) = l.swap_remove(i);
                stop.store(true, Ordering::Relaxed);
                let _ = tx.send(Msg::Cmd(super::Cmd::Close));
            }
        }
    }
}

/// The number of a document or worker that can have a service worker. It has one as soon as it is asked for.
#[derive(Debug)]
pub struct Seat {
    pub no: u32,
    on: Arc<AtomicBool>,
    /// The user has asked for the page without any service worker.
    pub bare: bool,
    left: AtomicBool,
}
impl Seat {
    pub fn new(bare: bool) -> Arc<Seat> {
        static LAST: AtomicU32 = AtomicU32::new(1);
        let no = LAST.fetch_add(1, Ordering::Relaxed) & 0x7fff_ffff;
        let on = Arc::new(AtomicBool::new(false));
        places().get_or_insert_with(HashMap::new).insert(no, Place { on: on.clone(), ..Place::default() });
        Arc::new(Seat { no, on, bare, left: AtomicBool::new(false) })
    }
    /// Whether a page of this address can have one: not if another site is around it.
    pub fn fits(u: &Url) -> bool {
        u.is_http() && u.is_secure() && u.around.top.as_deref().is_none_or(|t| t == u.site()) && u.around.origin.as_deref() != Some("null")
    }
    /// The document is there. `from`: the one that has made it.
    pub fn open(&self, tx: Sender<Msg>, gen: u32, url: &Url, kind: Kind, from: u32) {
        if let Some(l) = places().as_mut() {
            // The one that has made it says what it begins with.
            let held = l.get(&from).filter(|_| !url.is_http()).map(|p| p.held.clone());
            if let Some(p) = l.get_mut(&self.no) {
                p.to = Some((tx, gen));
                held.into_iter().for_each(|h| {
                    p.on.store(!h.is_empty(), Ordering::Release);
                    p.held = h;
                });
            }
        }
        say(Say::Client { id: self.no, url: Url { around: Default::default(), ..url.clone() }, kind, from, bare: self.bare }, None);
    }
    pub fn seen(&self, visible: bool, focused: bool) {
        say(Say::State { id: self.no, visible, focused }, None);
    }
    /// The document has gone.
    pub fn leave(&self) {
        if !self.left.swap(true, Ordering::Relaxed) {
            self.on.store(false, Ordering::Release);
            places().as_mut().and_then(|l| l.remove(&self.no));
            say(Say::Gone(self.no), None);
        }
    }
    /// What the service worker has to know about a request, if there is one that could answer it.
    pub fn by(&self, r: &Request) -> Option<Box<By>> {
        (self.on.load(Ordering::Acquire) && r.url.is_http()).then(|| Box::new(By { client: self.no, ..about(r) }))
    }
    /// The same for a request that brings a new document or worker, which this is for.
    pub fn first(&self, r: &Request, from: u32) -> Option<Box<By>> {
        (!self.bare && r.url.is_http()).then(|| Box::new(By { client: self.no, from, new: true, ..about(r) }))
    }
}
impl Drop for Seat {
    fn drop(&mut self) {
        self.leave();
    }
}
/// A request in the words of the Fetch standard.
fn about(r: &Request) -> By {
    let page = matches!(r.kind, Of::Document | Of::Frame);
    let dest = match r.kind {
        Of::Document => "document",
        Of::Frame => "iframe",
        Of::Script => "script",
        Of::Style => "style",
        Of::Image => "image",
        Of::Media if r.role == Use::Audio => "audio",
        Of::Font => "font",
        Of::Media => "video",
        Of::Fetch => "",
    };
    let cors = r.cors || r.kind == Of::Font;
    let near = r.initiator.as_ref().is_some_and(|i| i.origin() == r.url.origin());
    By {
        dest: dest.into(),
        mode: if page { "navigate" } else if cors { "cors" } else { "no-cors" }.into(),
        credentials: if !cors || r.always || r.credentials && !near { "include" } else { "same-origin" }.into(),
        cache: match r.kept {
            Kept::Fresh => "default",
            Kept::Recent => "force-cache",
            Kept::Checked => "no-cache",
            Kept::Never => "reload",
        }.into(),
        redirect: if page { "manual" } else { "follow" }.into(),
        referrer: r.initiator.as_ref().filter(|i| i.is_http()).map_or(String::new(), |i| if near { i.without_fragment().to_string() } else { format!("{}/", i.origin()) }),
        integrity: r.sums.clone(),
        reload: page && matches!(r.kept, Kept::Checked | Kept::Never),
        history: page && r.kept == Kept::Recent,
        ..By::default()
    }
}

/// Where an answer has come from in the end, if that is not where the page has asked.
pub fn led(r: &Response) -> Option<Url> {
    (r.redirected || r.times.sw > crate::serve::talk::OWN).then(|| r.url.clone())
}
/// Whose answer it is, if a service worker has given it: 1 its own, 2 of the page's origin, 3 of another one that allows
/// it, 4 of one that does not, 5 a redirect that nobody has followed.
pub fn open(r: &Response) -> Option<bool> {
    (r.times.sw > 0).then_some(r.times.sw < 4)
}

/// The number that this document or worker has.
fn id(h: &Host) -> Option<u32> {
    // The worlds of extensions have none.
    if bind::world() != 0 {
        return None;
    }
    h.worker.as_ref().and_then(|w| w.run()).or_else(|| h.doc.borrow().seat.as_ref().map(|s| s.no))
}

pub fn came(cx: &Ctx, h: &Host, what: String, data: Option<Bytes>) {
    h.arm();
    let j = crate::json::parse(&what).unwrap_or(Json::Null);
    let message = j.s("is") == "msg" || j.s("type") == "message" || j.b("raw") || j.get("note").is_some();
    let data = data.map(Arc::unwrap_or_clone);
    let ev: Option<Option<u32>> = if message {
        // What cannot be read is told as such.
        let v = data.and_then(|b| worker::unpack(cx, &b).ok());
        if v.is_none() {
            cx.catch();
        }
        call(cx, h, "served", (what, Nul(v)))
    } else {
        call(cx, h, "served", (what, Nul(data.map(Buf))))
    };
    if let Some(Some(ev)) = ev {
        // The promises that the event has settled come first.
        super::js::checkpoint(cx, h);
        call::<_, ()>(cx, h, "servedEnd", (ev,));
    }
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        // Whether there can be a service worker here at all.
        srvMay | | id(&h).is_some();
        // Whether the policy of the page allows such a script.
        srvMayRun |u: S| Url::parse(&u.0).is_some_and(|u| h.doc.borrow_mut().may_load(Dir::Worker, &u, &Trust::default()));
        srvRun | | h.worker.as_ref().and_then(|w| w.run()).is_some();
        srvSeat | | id(&h).and_then(|n| places().as_ref()?.get(&n).map(|p| p.held.clone())).unwrap_or_default();
        // What a service worker begins with.
        srvAbout | | h.worker.as_ref().map(|w| w.about.clone()).unwrap_or_default();
        srvAsk |what: S| if let Some(id) = id(&h) { say(Say::Ask { id, what: what.0, ports: vec![] }, None) };
        srvPost |what: S, v: Value<'js>| (|| {
            let b = worker::pack(&v)?;
            if let Some(id) = id(&h) {
                say(Say::Ask { id, what: what.0, ports: ports::tickets(&v) }, Some(Arc::new(b)));
            }
            Ok::<_, rquickjs::Error>(())
        })();
        // `icon`: the number of a canvas.
        srvNote |what: S, icon: u32, v: Value<'js>| (|| {
            let k = super::wish::SIDE as i32;
            let icon = h.s.borrow().canvases.get(&icon).map_or(vec![], |c| c.get(0, 0, k, k));
            let b = worker::pack(&v)?;
            if let Some(id) = id(&h) {
                say(Say::Note { id, what: what.0, icon }, Some(Arc::new(b)));
            }
            Ok::<_, rquickjs::Error>(())
        })();
        srvPass |ev: u32| answer(&h, ev, Reply::Pass);
        srvFail |ev: u32, text: S| answer(&h, ev, Reply::Fail(text.0));
        // `sort`: see `open`.
        srvHead |ev: u32, status: u32, text: S, headers: Vec<String>, url: S, sort: u32, redirected: bool| {
            let url = Url::parse(&url.0).unwrap_or_else(|| h.site());
            let headers = headers.chunks_exact(2).map(|h| (h[0].clone(), h[1].clone())).collect();
            let mut r = Response { url, status: status as u16, status_text: text.0, headers, body: Default::default(), redirected, times: Default::default() };
            r.times.sw = sort as u8;
            answer(&h, ev, Reply::With(r));
        };
        // An answer that scripts must not see goes there as it is.
        srvSecret |ev: u32, no: u32, sort: u32| match h.secrets.get(no) {
            Some(r) => {
                let mut head = Response { body: Default::default(), ..(*r).clone() };
                head.times.sw = sort as u8;
                answer(&h, ev, Reply::With(head));
                part(&h, ev, r.body.clone(), true);
            }
            None => answer(&h, ev, Reply::Fail("the answer is not there any more".into())),
        };
        srvPart |ev: u32, b: Buf, last: bool| part(&h, ev, Arc::new(b.0), last);
    }
    Ok(())
}
fn answer(h: &Host, ev: u32, res: Reply) {
    if let Some(run) = h.worker.as_ref().and_then(|w| w.run()) {
        say(Say::Answer { run, ev, res }, None);
    }
}
fn part(h: &Host, ev: u32, b: Bytes, last: bool) {
    if let Some(run) = h.worker.as_ref().and_then(|w| w.run()) {
        // Not more at once than fits on the line.
        const MOST: usize = 4 << 20;
        let n = b.len().div_ceil(MOST).max(1);
        for i in 0..n {
            let b = if n == 1 { b.clone() } else { Arc::new(b[i * MOST..((i + 1) * MOST).min(b.len())].to_vec()) };
            say(Say::Part { run, ev, last: last && i + 1 == n }, Some(b));
        }
    }
}
/// The script of a service worker has run through, or not.
pub fn up(run: u32, bad: Option<&str>) {
    let what = match bad {
        Some(e) => crate::obj! { "do": "up", "ok": false, "text": e },
        None => return,
    };
    say(Say::Ask { id: run, what: what.to_string(), ports: vec![] }, None);
}
