//! Workers: scripts of a page that run on a thread of their own. They have an engine and a global
//! object to themselves; the two sides send each other copies.
use super::doc::{env_for, Blobs, Doc, Want};
use super::host::{Due, Host};
use super::js::{self, call, Js};
use super::compile::Loaded;
use super::{fetch, Cmd, Msg, Out};
use crate::net::csp::{self, Csp, Dir, Guard, Live, Trust};
use crate::net::times::Note;
use crate::net::url::Url;
use crate::net::{Kind, Request, Response};
use rquickjs::function::Rest;
use rquickjs::{qjs, Ctx, Error, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Workers that one page may have.
const MAX: usize = 64;

/// What a worker has to say to the page or worker that started it.
pub enum Ev {
    Post(Vec<u8>),
    /// An error nobody handled: message, script, line and the whole story.
    Error(String, String, u32, String),
    /// The script could not be loaded.
    Missing(String),
    Log(String, String),
    Closed,
}

/// The place of a worker, seen from within.
pub struct Inside {
    tx: Sender<Msg>,
    gen: u32,
    id: u32,
    /// The page that all of this belongs to.
    pub site: Url,
    pub name: String,
    /// The script has run, so messages find somebody to listen.
    pub ready: Cell<bool>,
    pub module: bool,
}
impl Inside {
    pub fn say(&self, ev: Ev) {
        let _ = self.tx.send(Msg::Worker { gen: self.gen, id: self.id, ev });
    }
}

/// The side of the owner. Dropping it ends the worker.
pub struct Worker {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
}
impl Worker {
    pub fn post(&self, b: Vec<u8>) {
        let _ = self.tx.send(Msg::Post(b));
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Cmd(Cmd::Close));
    }
}

/// Passes on that the page went out of sight or came back, or that memory is short.
pub fn tell(h: &Host, c: &Cmd) {
    for w in h.workers.borrow().values() {
        let _ = w.tx.send(Msg::Cmd(c.clone()));
    }
}

/// A copy of a value for another thread. Script has replaced what only it can take apart.
pub fn pack(v: &Value) -> rquickjs::Result<Vec<u8>> {
    unsafe {
        let c = v.ctx().as_raw().as_ptr();
        let mut n = 0;
        let p = qjs::JS_WriteObject(c, &mut n, v.as_raw(), qjs::JS_WRITE_OBJ_REFERENCE as i32);
        if p.is_null() {
            return Err(Error::Exception);
        }
        let b = std::slice::from_raw_parts(p, n as usize).to_vec();
        qjs::js_free(c, p as _);
        Ok(b)
    }
}
pub fn unpack<'js>(cx: &Ctx<'js>, b: &[u8]) -> rquickjs::Result<Value<'js>> {
    unsafe {
        let v = qjs::JS_ReadObject(cx.as_raw().as_ptr(), b.as_ptr(), b.len() as _, qjs::JS_READ_OBJ_REFERENCE as i32);
        if qjs::JS_IsException(v) { Err(Error::Exception) } else { Ok(Value::from_raw(cx.clone(), v)) }
    }
}

struct Start {
    url: Url,
    module: bool,
    /// What a `blob:` address stood for when the worker was made: pages take it back right after.
    body: Option<Response>,
    blobs: Blobs,
    headless: bool,
    visible: bool,
    inside: Inside,
    /// Where the page says something.
    up: super::Sink,
    /// The policies of the page, for a script that no server has given any, and what they say about others.
    rules: Csp,
    guard: Option<Arc<Guard>>,
    /// The page hears of the script.
    note: Note,
}

/// `new Worker()`. An error here means that the page is not allowed to use the address.
pub fn start(h: &Host, id: u32, url: &str, name: String, module: bool) -> Result<(), String> {
    let site = h.site();
    let bad = || format!("Script at '{url:.200}' cannot be accessed from origin '{}'.", site.origin());
    let url = Url::parse(url).ok_or_else(bad)?;
    if !(url.scheme == "data" || url.scheme == "file" && site.scheme == "file" || url.origin() == site.origin() && (url.origin() != "null" || url.scheme == "blob")) {
        return Err(bad());
    }
    let mut d = h.doc.borrow_mut();
    let url = if d.csp.get().upgrades() { csp::safer(&url) } else { url };
    let inside = Inside { tx: d.tx.clone(), gen: d.gen, id, site: site.clone(), name, ready: Cell::new(false), module };
    let mut l = h.workers.borrow_mut();
    if l.len() >= MAX {
        inside.say(Ev::Missing("The page has too many workers".into()));
        return Ok(());
    }
    let t = Trust { free: super::bind::world() != 0, ..Default::default() };
    if !d.may_load(Dir::Worker, &url, &t) {
        inside.say(Ev::Missing("The Content Security Policy of the page does not allow it".into()));
        return Ok(());
    }
    let body = d.blob(&url);
    if url.scheme == "blob" && body.is_none() {
        inside.say(Ev::Missing("The address does not exist any more".into()));
        return Ok(());
    }
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let s = Start { url, module, body, blobs: d.blobs.clone(), headless: h.headless, visible: d.visible, inside, up: h.out.clone(), rules: if t.free { Csp::default() } else { d.csp.get() }, guard: d.guard(Dir::Worker, t), note: Note { to: d.tally.clone(), by: "other", held: false } };
    let (t, halt) = (tx.clone(), stop.clone());
    let made = std::thread::Builder::new().name("worker".into()).stack_size(8 << 20).spawn(move || {
        run(s, t, rx, halt);
        super::trim_heap();
    });
    if made.is_ok() {
        l.insert(id, Worker { tx, stop });
    }
    Ok(())
}

fn load(u: &Url, site: &Url, guard: Option<Arc<Guard>>, stop: &Arc<AtomicBool>, note: Note) -> Result<Response, String> {
    let r = if u.scheme == "file" {
        super::local(u)?
    } else {
        let mut q = Request::get(u.clone(), Kind::Script, Some(site.clone()));
        (q.cancel, q.guard, q.note) = (Some(stop.clone()), guard, Some(note));
        // Not over an open line for a secure page.
        fetch::wait(q, site)?
    };
    if r.status >= 400 {
        return Err(format!("HTTP {}", r.status));
    }
    if r.url.scheme != u.scheme && !r.url.is_http() || r.url.is_http() && r.url.origin() != site.origin() {
        return Err("The server sent it to another site".into());
    }
    // As for the scripts of a page: not what the server gives away as something else.
    if r.url.is_http() {
        super::compile::is_script(&r, false, false)?;
    }
    Ok(r)
}

fn run(s: Start, tx: Sender<Msg>, rx: Receiver<Msg>, stop: Arc<AtomicBool>) {
    let Start { url, module, body, blobs, headless, visible, inside, up, rules, guard, note } = s;
    let r = match body.map_or_else(|| load(&url, &inside.site, guard, &stop, note), Ok) {
        Ok(r) => r,
        Err(e) => {
            inside.say(Ev::Missing(format!("{:.200}: {e}", url.to_string())));
            return inside.say(Ev::Closed);
        }
    };
    // Around it is what is around its page.
    let mut d = Doc::new(Url { around: inside.site.around.clone(), ..r.url.clone() }, env_for(0., 0., 1., false), tx, 1);
    (d.blobs, d.visible) = (blobs, visible);
    let own = if matches!(r.url.scheme.as_str(), "blob" | "data") { rules.clone() } else { Csp::of(&r) };
    (d.csp, d.status) = (Live::new(own.within(&rules)), r.status);
    d.outside = Some(rules).filter(|c| module && !c.is_empty());
    let (to, gen, id) = (inside.tx.clone(), inside.gen, inside.id);
    let out = Arc::new(move |o| match o {
        Out::Console(level, text) => drop(to.send(Msg::Worker { gen, id, ev: Ev::Log(level, text) })),
        Out::Ext(_) | Out::Wish { .. } => up(o),
        _ => {}
    });
    let mut h = Host::new(d, None, out, Default::default(), false, headless, (0., 0.), stop.clone());
    h.s.get_mut().ready = 3;
    h.worker = Some(inside);
    let h = Rc::new(h);
    let say = |ev| h.worker.as_ref().unwrap().say(ev);
    let js = match Js::new(h.clone()) {
        Ok(j) => j,
        Err(e) => {
            say(Ev::Missing(e));
            return say(Ev::Closed);
        }
    };
    js.cx.with(|cx| {
        let name = r.url.to_string();
        super::ext::own_worker(&cx, &h);
        if module {
            h.src_done(name.clone(), Loaded::new(Ok(r), &name, true, &h.origin()).map(Box::new));
            call::<_, ()>(&cx, &h, "workerModule", (name,));
        } else {
            let text = r.into_text();
            js::eval(&cx, &h, &text, &name);
            h.worker.as_ref().unwrap().ready.set(true);
            js::checkpoint(&cx, &h);
            super::ext::started(&cx, &h);
        }
        js::checkpoint(&cx, &h);
    });
    turn(&js, &h, &rx);
    super::ext::close(&h);
    say(Ev::Closed);
}

fn turn(js: &Js, h: &Host, rx: &Receiver<Msg>) {
    let ready = || h.worker.as_ref().is_some_and(|w| w.ready.get());
    let (mut more, mut held, mut frame) = (h.breached(), vec![], Instant::now());
    const FRAME: Duration = Duration::from_micros(16_667);
    while !h.stop.load(Ordering::Relaxed) && !h.s.borrow().close {
        let raf = h.s.borrow().raf && h.doc.borrow().visible;
        let mut wait = h.next_timer(Due::All).unwrap_or(Duration::from_secs(3600));
        if raf {
            wait = wait.min(FRAME.saturating_sub(frame.elapsed()));
        }
        if more || ready() && !held.is_empty() {
            wait = Duration::ZERO;
        }
        let m = match rx.recv_timeout(wait) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if let Some(Msg::Cmd(Cmd::Trim)) = &m {
            js.rt.run_gc();
            js.cx.with(|cx| {
                super::compile::pack_texts(&cx, usize::MAX);
                super::compile::trim(&cx);
            });
            tell(h, &Cmd::Trim);
            super::trim_heap();
        }
        js.cx.with(|cx| {
            match m {
                Some(Msg::Post(b)) => held.push(b),
                Some(Msg::Cmd(Cmd::Show(on))) => {
                    h.doc.borrow_mut().visible = on;
                    tell(h, &Cmd::Show(on));
                }
                Some(m) => arrived(&cx, h, m),
                None => {}
            }
            if ready() {
                for b in held.drain(..) {
                    if h.stop.load(Ordering::Relaxed) || h.s.borrow().close {
                        return;
                    }
                    if let Ok(v) = unpack(&cx, &b) {
                        call::<_, ()>(&cx, h, "worker", (0, "message", v));
                    }
                    js::checkpoint(&cx, h);
                }
            }
            more = h.progress(&cx);
            h.run_timers(&cx, Due::All);
            h.tell_breaches(&cx);
            if raf && frame.elapsed() >= FRAME {
                frame = Instant::now();
                h.s.borrow_mut().raf = false;
                if call::<_, bool>(&cx, h, "raf", (h.now(),)) == Some(true) {
                    h.s.borrow_mut().raf = true;
                }
                js::checkpoint(&cx, h);
            }
            more |= h.breached();
        });
    }
}

/// Answers from the network and news from sockets and workers: the same for pages and workers.
pub fn arrived(cx: &Ctx, h: &Host, m: Msg) {
    match m {
        Msg::Net { id, res, .. } => {
            let w = h.doc.borrow_mut().wants.remove(&id);
            let res = h.doc.borrow_mut().answered(id, res, |r| r.redirected.then(|| r.url.clone()));
            match w {
                Some((Want::Js(id), _)) => {
                    let d = fetch::finish(h, id, res);
                    let cx = &h.worlds.whose(cx, id);
                    h.arm();
                    if let Ok(v) = d.into_values(h, cx) {
                        call::<_, ()>(cx, h, "fetched", (id, Rest(v)));
                    }
                }
                _ => {}
            }
        }
        Msg::Part { id, part, .. } => {
            h.arm();
            fetch::part(cx, h, id, part);
        }
        Msg::Script { id, res, .. } => super::tab::script_came(h, id, res),
        Msg::Files { ev, .. } => {
            h.arm();
            super::files::news(cx, h, ev);
        }
        Msg::Socket { id, ev, .. } => {
            h.arm();
            fetch::socket(cx, h, id, ev);
        }
        Msg::Port { id, .. } => super::ports::came(cx, h, id),
        Msg::Sound { .. } => {
            h.arm();
            for no in std::iter::once(0).chain(h.worlds.list().iter().map(|w| w.no)) {
                call::<_, ()>(&h.worlds.at(cx, no), h, "sound", ());
            }
        }
        Msg::Timed { .. } => {
            h.arm();
            for no in std::iter::once(0).chain(h.worlds.list().iter().map(|w| w.no)) {
                call::<_, ()>(&h.worlds.at(cx, no), h, "timed", ());
            }
        }
        Msg::Ext { end, text, .. } => super::ext::came(cx, h, end, text),
        Msg::Crypto { id, res, .. } => {
            h.arm();
            let r = js::Nul(res.map(|r| r.into_iter().map(js::Buf).collect::<Vec<_>>()));
            call::<_, ()>(&h.worlds.whose(cx, id), h, "crypted", (id, r));
        }
        Msg::Stored { session, key, old, new, url, .. } => {
            h.arm();
            call::<_, ()>(cx, h, "stored", (session, js::Nul(key), js::Nul(old), js::Nul(new), url));
        }
        Msg::Cast { name, data, by, .. } => super::ports::said(cx, h, &name, &data, by),
        Msg::Idb { data, .. } => super::idb::came(cx, h, data),
        Msg::Own { id, data, file, .. } => super::opfs::came(cx, h, id, data, file),
        Msg::Wished { id, got, .. } => super::wish::came(cx, h, id, got),
        Msg::Worker { id, ev, .. } => {
            h.arm();
            news(cx, h, id, ev);
        }
        _ => {}
    }
    js::checkpoint(cx, h);
}

fn news(cx: &Ctx, h: &Host, id: u32, ev: Ev) {
    if let Ev::Log(level, text) = ev {
        return h.log(&level, format!("[worker] {text}"));
    }
    let cx = &h.worlds.whose(cx, id);
    match ev {
        Ev::Missing(e) => call::<_, ()>(cx, h, "worker", (id, "missing", e)),
        Ev::Post(_) if !h.workers.borrow().contains_key(&id) => None,
        Ev::Post(b) => unpack(cx, &b).ok().and_then(|v| call::<_, ()>(cx, h, "worker", (id, "message", v))),
        Ev::Error(text, file, line, all) => call::<_, ()>(cx, h, "worker", (id, "error", text, file, line, all)),
        Ev::Closed | Ev::Log(..) => {
            h.workers.borrow_mut().remove(&id);
            call::<_, ()>(cx, h, "worker", (id, "closed"))
        }
    };
}

/// `importScripts()` for one address. Errors of the script itself are thrown.
pub fn import(cx: &Ctx, h: &Host, url: &str) -> rquickjs::Result<Option<String>> {
    let Some(u) = Url::parse(url) else { return Ok(Some(format!("The URL '{url:.200}' is invalid."))) };
    if !h.trusts(url) {
        return Ok(Some(format!("Extensions only run their own files, not '{url:.200}'.")));
    }
    let u = if h.doc.borrow().csp.get().upgrades() { csp::safer(&u) } else { u };
    let t = Trust { free: super::bind::world() != 0, ..Default::default() };
    if !h.doc.borrow_mut().may_load(Dir::ScriptElem, &u, &t) {
        return Ok(Some(format!("The script at '{url:.200}' failed to load: the Content Security Policy does not allow it.")));
    }
    let guard = h.doc.borrow().guard(Dir::ScriptElem, t);
    let known = h.doc.borrow().blob(&u);
    let (asked, wants) = (u.clone(), guard.clone());
    let site = h.site();
    // Of the script of another origin the worker only learns whether it ran: how the server answered,
    // where it sent on to and what went wrong in the script would all tell what is in the answer.
    let away = |u: &Url| u.is_http() && !fetch::same(&site, u);
    let mut far = away(&u);
    let r = match (known, u.scheme.as_str()) {
        (Some(r), _) => Ok(r),
        (_, "http" | "https" | "data" | crate::ext::store::SCHEME) => {
            let mut q = Request::get(u, Kind::Script, Some(site.clone()));
            (q.cancel, q.guard) = (Some(h.stop.clone()), guard);
            q.note = Some(Note { to: h.doc.borrow().tally.clone(), by: "other", held: true });
            // Not over an open line for a secure page, also not in the end.
            fetch::wait(q, &site)
        }
        _ => Err("The address does not exist".into()),
    };
    let r = match wants {
        Some(g) => h.doc.borrow_mut().judged(&g, &asked, r, |r| r.redirected.then(|| r.url.clone())),
        None => r,
    };
    far |= r.as_ref().is_ok_and(|r| away(&r.url));
    match r {
        // From another origin only what is called a script, as in other browsers: anything else there is not meant for this.
        Ok(r) if r.status < 400 && (!r.url.is_http() || super::compile::is_script(&r, far, false).is_ok()) => {
            let mut o = rquickjs::context::EvalOptions::default();
            o.strict = false;
            o.filename = Some(if far { url.to_string() } else { r.url.to_string() });
            let done = cx.eval_with_options::<Value, _>(r.text(), o).map(|_| None::<String>);
            if far && done.is_err() {
                cx.catch();
                return Ok(Some(format!("The script at '{url:.200}' failed.")));
            }
            done
        }
        Ok(_) | Err(_) if far => Ok(Some(format!("The script at '{url:.200}' failed to load."))),
        Ok(r) if r.status < 400 => Ok(Some(format!("The script at '{url:.200}' failed to load: the server says that it is not a script but {:?}", r.mime()))),
        Ok(r) => Ok(Some(format!("The script at '{url:.200}' failed to load: HTTP {}", r.status))),
        Err(e) => Ok(Some(format!("The script at '{url:.200}' failed to load: {e}"))),
    }
}
