//! Extensions in a page: puts their scripts into its document, each into a world of its own, and carries what
//! they say to the browser and back. Who may do what is not decided here: a page may have taken this process
//! over.
use super::compile;
use super::host::Host;
use super::js::{self, call, Js, S};
use super::worlds;
use super::{Msg, Out};
use crate::ext::manifest::At;
use crate::ext::pattern::Pattern;
use crate::ext::store::{self, Piece, Put};
use crate::json::{self, Json};
use crate::obj;
use crate::net::cache::Code;
use crate::net::url::Url;
use rquickjs::{Ctx, Function, Object, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const CHROME_JS: &str = include_str!("js/chrome.js");
pub static CHROME: OnceLock<Option<Code>> = OnceLock::new();

/// What something of an extension in a page, in a frame or in a worker says. Each has a number, its end of
/// the line to the browser.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub end: u32,
    pub ext: String,
    pub what: Do,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Comes first. `frame`: the number of the frame, or 0 for the page itself.
    Open { url: String, frame: u32, kind: Kind },
    /// JSON, see `chrome.js`.
    Say(String),
    Log(String, String),
    Shut,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Content,
    Page,
    Worker,
    /// A script of the user.
    User,
    /// A page that may send messages to the extension.
    Outer,
}
impl Kind {
    /// Whether it is in a web page, where it may do much less.
    pub fn web(self) -> bool {
        !matches!(self, Kind::Page | Kind::Worker)
    }
}

/// Something that an extension wants to have done in a page that is there already, `chrome.scripting`.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub no: u32,
    pub ext: String,
    pub about: Arc<str>,
    /// Where it may do anything at all. Every document looks at that itself: the page may be another one by now.
    pub hosts: Vec<String>,
    /// Only these, by their numbers.
    pub frames: Option<Vec<u32>>,
    pub all: bool,
    /// Does not wait until the document is there.
    pub now: bool,
    /// In the page's own world.
    pub main: bool,
    /// As in a `Piece`.
    pub user: Option<(String, bool)>,
    pub js: Vec<(String, Arc<str>)>,
    pub css: Vec<Arc<str>>,
    /// Takes the style sheets away again.
    pub off: bool,
}
/// The number of a shot, and how many frames have been told about it.
type Shots = (u32, u32);

/// Whether there is any extension that is on. Without one nobody has to be asked.
pub static ON: AtomicBool = AtomicBool::new(false);
/// Where the ends in this process are.
static ENDS: Mutex<Option<HashMap<u32, (Sender<Msg>, u32)>>> = Mutex::new(None);
/// Scripts that want to run when the document is idle do so this long after it is there, even if pictures
/// are still to come.
const IDLE: Duration = Duration::from_millis(200);

/// What extensions have in a document.
#[derive(Default)]
pub struct Here {
    /// What is still to run, in the order in which it does.
    left: Vec<(String, Piece, Option<Shots>)>,
    /// Shots whose scripts have run, but have promised to say more.
    open: Vec<Shots>,
    about: HashMap<String, Arc<str>>,
    /// How far the document is.
    at: Option<At>,
    idle: Option<Instant>,
    ends: Vec<End>,
    /// The extensions that the page itself may talk to.
    outer: Vec<String>,
    /// A page of an extension that is in a sandbox.
    boxed: bool,
    /// The websites that a page of an extension may read, which the browser looks at as well.
    pub free: Arc<Vec<Pattern>>,
    /// Whether such a page may copy something without a click.
    pub copies: bool,
}
#[derive(Clone)]
struct End {
    no: u32,
    ext: String,
    world: u32,
    kind: Kind,
}
impl End {
    /// What its entry point is called. There can be several in the world of a page.
    fn name(&self) -> String {
        if self.kind == Kind::Outer { format!("ext{}", self.no) } else { "ext".into() }
    }
}

/// What extensions put into a document with this address.
pub fn puts(u: &Url, framed: bool, blank: bool) -> Vec<Put> {
    match crate::apart::inside::me() {
        Some(t) if ON.load(Ordering::Relaxed) => t.puts(u, framed, blank),
        Some(_) => vec![],
        None => store::puts(u, framed, blank),
    }
}

impl Here {
    /// Returns the style sheets, which are there from the start.
    pub fn new(l: Vec<Put>) -> (Here, Vec<Arc<str>>) {
        let (mut h, mut css) = (Here::default(), vec![]);
        for p in l {
            if p.boxed {
                h.boxed = true;
                continue;
            }
            if p.outer {
                h.outer.push(p.id.clone());
            }
            h.about.insert(p.id.clone(), p.about);
            for mut x in p.parts {
                css.append(&mut x.css);
                if !x.js.is_empty() {
                    h.left.push((p.id.clone(), x, None));
                }
            }
        }
        h.left.sort_by_key(|l| l.1.at);
        (h, css)
    }
    /// Whether something wants to run before anything else is in the document.
    pub fn early(&self) -> bool {
        self.left.first().is_some_and(|l| l.1.at == At::Start)
    }
    pub fn reach(&mut self, at: At) {
        self.at = self.at.max(Some(at));
        if at == At::End && !self.left.is_empty() {
            self.idle = Some(Instant::now() + IDLE);
        }
    }
    /// Whether there is something to run now. Everything else in the document waits for that.
    pub fn waits(&self) -> bool {
        self.left.first().is_some_and(|l| Some(l.1.at) <= self.at)
    }
    /// How long until something is to run.
    pub fn due(&self) -> Option<Duration> {
        self.idle.filter(|_| !self.left.is_empty()).map(|t| t.saturating_duration_since(Instant::now()))
    }
    /// Looks whether the time for the last ones has come.
    pub fn look(&mut self) {
        if self.idle.take_if(|t| Instant::now() >= *t).is_some() {
            self.reach(At::Idle);
        }
    }
}

/// Runs what is waiting for this moment. Nobody may be in a context.
pub fn run(js: &Js) {
    let h = &js.host;
    loop {
        let next = {
            let mut e = h.ext.borrow_mut();
            e.waits().then(|| e.left.remove(0))
        };
        let Some((id, p, shot)) = next else { return };
        if h.stop.load(Ordering::Relaxed) {
            return;
        }
        h.ext.borrow_mut().open.extend(shot);
        let go = |cx: &Ctx| {
            let mut last = None;
            for (name, text) in &p.js {
                h.arm();
                last = js::eval_value(cx, h, text, name);
                js::checkpoint(cx, h);
            }
            if let Some(s) = shot {
                result(cx, h, s.0, last);
                js::checkpoint(cx, h);
            }
        };
        if p.main {
            js.cx.with(|cx| go(&cx));
        } else {
            let w = match &p.user {
                Some(u) => user_world(js, &id, u),
                None => {
                    let about = h.ext.borrow().about.get(&id).cloned().unwrap_or_default();
                    world(js, &id, &about)
                }
            };
            match w {
                Ok(w) => w.with(go),
                Err(e) => {
                    let e = format!("An extension cannot be in this page: {e}");
                    h.log("error", e.clone());
                    shot.iter().for_each(|s| ran(h, s.0, Some(Err(e.clone()))));
                }
            }
        }
    }
}

/// Does what an extension wants in this document, and passes it on to the frames.
pub fn inject(js: &Js, s: Shot) {
    let h = &js.host;
    let kids = if s.all || s.frames.is_some() {
        super::frames::tell(h, super::Cmd::Inject(Box::new(s.clone())));
        h.frames.borrow().kids.len() as u32
    } else {
        0
    };
    let say = |what| h.send(Out::Ran { no: s.no, frame: frame(h), kids, what });
    if !s.frames.as_ref().map_or(s.all || h.within.is_none(), |l| l.contains(&frame(h))) {
        return say(None);
    }
    let site = h.site();
    if !s.hosts.iter().filter_map(|p| Pattern::parse(p).ok()).any(|p| p.reaches(&site)) {
        return say((!s.all).then(|| Err("Cannot access contents of the page. Extension manifest must request permission to access the respective host.".into())));
    }
    if !s.css.is_empty() {
        let mut d = h.doc.borrow_mut();
        for c in &s.css {
            let name = format!("{}\n{c}", s.ext);
            if s.off { d.st.take_away(&name); } else { d.st.add(&name, c); }
        }
        (d.sheets_dirty, d.need_paint) = (true, true);
        drop(d);
        return say(Some(Ok("null".into())));
    }
    let mut e = h.ext.borrow_mut();
    let at = if s.now { At::Start } else { At::Idle };
    e.about.insert(s.ext.clone(), s.about);
    let i = e.left.partition_point(|l| l.1.at <= at);
    e.left.insert(i, (s.ext, Piece { at, main: s.main, user: s.user, js: s.js, css: vec![] }, Some((s.no, kids))));
    if e.at == Some(At::End) {
        e.idle.get_or_insert(Instant::now() + IDLE);
    }
}
/// Waits for what a script has promised, and says it.
fn result<'js>(cx: &Ctx<'js>, h: &Rc<Host>, no: u32, v: Option<Value<'js>>) {
    static CODE: OnceLock<Option<Code>> = OnceLock::new();
    // The page may have changed what this world has. `await` does not go through anything of that.
    const TEXT: &str = "(async (v, say) => { try { v = await v; } catch (e) { return say(false, '' + (e && e.message || e)); } say(true, v); })";
    // An error has been told about already.
    let Some(v) = v else { return ran(h, no, Some(Ok("null".into()))) };
    let me = Rc::downgrade(h);
    let go = || {
        let say = Function::new(cx.clone(), move |cx: Ctx<'js>, ok: bool, v: Value<'js>| {
            let Some(h) = me.upgrade() else { return };
            let t = if ok { cx.json_stringify(v) } else { Ok(v.into_string()) };
            let t = t.unwrap_or_else(|_| {
                cx.catch();
                None
            }).and_then(|t| t.to_string().ok());
            ran(&h, no, Some(if ok { Ok(t.unwrap_or("null".into())) } else { Err(t.unwrap_or_default()) }));
        })?;
        compile::builtin(cx, &CODE, || TEXT.into(), "graviton:result")?.call::<_, ()>((v, say))
    };
    if go().is_err() {
        cx.catch();
        ran(h, no, Some(Ok("null".into())));
    }
}
fn ran(h: &Host, no: u32, what: Option<Result<String, String>>) {
    let mut e = h.ext.borrow_mut();
    let Some(i) = e.open.iter().position(|s| s.0 == no) else { return };
    let (no, kids) = e.open.swap_remove(i);
    drop(e);
    h.send(Out::Ran { no, frame: frame(h), kids, what });
}
/// Whether a document is one of an extension, with everything that this allows and forbids.
pub fn at_home(h: &Host) -> bool {
    h.site().is_ext() && !h.ext.borrow().boxed
}
/// A page of an extension gets its `chrome`. In a frame of a web page it is no more than a script in there, as
/// that shares its process with the page around it.
pub fn own_page(js: &Js) {
    let h = &js.host;
    let site = h.site();
    let outer = std::mem::take(&mut h.ext.borrow_mut().outer);
    for id in outer {
        // The page learns no more than what it has to know to talk to it.
        if let Err(e) = js.cx.with(|cx| chrome(&cx, h, &id, &slight(&id, true), Kind::Outer)) {
            h.log("error", e);
        }
    }
    let about = h.ext.borrow().about.get(&site.host).cloned().filter(|_| site.is_ext());
    let Some(about) = about else { return };
    let own = h.within.as_ref().is_none_or(|w| w.above.iter().all(|a| a.1.origin() == site.origin()));
    if let Err(e) = js.cx.with(|cx| chrome(&cx, h, &site.host, &about, if own { Kind::Page } else { Kind::Content })) {
        h.log("error", e);
    }
}
/// The background script gets its `chrome` before it runs.
pub fn own_worker(cx: &Ctx, h: &Rc<Host>) {
    let page = h.worker.as_ref().map(|w| w.site.clone()).filter(|u| u.is_ext() && u.path.trim_start_matches('/') == crate::ext::hub::BACK);
    let Some(l) = page.and_then(|u| puts(&u, false, false).pop()) else { return };
    if let Err(e) = chrome(cx, h, &l.id, &l.about, Kind::Worker) {
        h.log("error", e);
    }
}
/// It has run, and now hears what it has asked for.
pub fn started(cx: &Ctx, h: &Host) {
    if !h.ext.borrow().ends.is_empty() {
        call::<_, ()>(cx, h, "ext", (r#"{"started":true}"#,));
    }
}
/// The world of an extension, with what it needs in there.
pub fn world(js: &Js, id: &str, about: &str) -> Result<Rc<worlds::World>, String> {
    let h = &js.host;
    if let Some(w) = h.worlds.of(id) {
        return Ok(w);
    }
    let w = worlds::world(js, id)?;
    w.with(|cx| chrome(cx, h, id, about, Kind::Content))?;
    Ok(w)
}

/// All that somebody learns about an extension who can only talk to it.
fn slight(id: &str, messages: bool) -> String {
    obj! {"id": id, "manifest": Json::Obj(vec![]), "texts": Json::Obj(vec![]), "language": "", "rights": Json::Arr(vec![]), "messages": messages}.to_string()
}
/// The world of scripts of the user. They learn nothing about the extension but its name.
fn user_world(js: &Js, id: &str, u: &(String, bool)) -> Result<Rc<worlds::World>, String> {
    let (h, name) = (&js.host, format!("{id}\n{}", u.0));
    if let Some(w) = h.worlds.of(&name) {
        return Ok(w);
    }
    let w = worlds::world(js, &name)?;
    let about = slight(id, u.1);
    w.with(|cx| chrome(cx, h, id, &about, Kind::User))?;
    Ok(w)
}

/// Puts `chrome` into a context.
pub fn chrome(cx: &Ctx, h: &Rc<Host>, id: &str, about: &str, kind: Kind) -> Result<(), String> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let no = NEXT.fetch_add(1, Ordering::Relaxed);
    let end = End { no, ext: id.into(), world: worlds::number(cx), kind };
    let make = || {
        let n = Object::new(cx.clone())?;
        let (a, b) = (Rc::downgrade(h), Rc::downgrade(h));
        n.set("say", Function::new(cx.clone(), move |t: S| {
            if let Some(h) = a.upgrade() {
                say(&h, no, t.0);
            }
        })?)?;
        n.set("log", Function::new(cx.clone(), move |cx: Ctx, l: S, t: S| {
            if let Some(h) = b.upgrade() {
                log(&cx, &h, &l.0, t.0);
            }
        })?)?;
        let own = h.worlds.entry(h, cx, "shade").ok_or(rquickjs::Error::Unknown)?;
        n.set("shade", own.get::<_, Function>("shade")?)?;
        n.set("noTexts", own.get::<_, Function>("noTexts")?)?;
        let k = match kind {
            Kind::Content => "content",
            Kind::Page => "page",
            Kind::Worker => "worker",
            Kind::User => "user",
            Kind::Outer => "outer",
        };
        let f = compile::builtin(cx, &CHROME, || CHROME_JS.into(), "graviton:chrome")?;
        let news: Function = f.call((n, cx.globals(), about, k))?;
        h.worlds.entry(h, cx, "ext").ok_or(rquickjs::Error::Unknown)?.set(end.name(), news)
    };
    h.ext.borrow_mut().ends.push(end.clone());
    if !kind.web() {
        free(h, about);
    }
    {
        let d = h.doc.borrow();
        ENDS.lock().unwrap().get_or_insert_default().insert(no, (d.tx.clone(), d.gen));
    }
    let url = h.site().without_fragment().to_string();
    h.send(Out::Ext(Word { end: no, ext: id.into(), what: Do::Open { url, frame: frame(h), kind } }));
    make().map_err(|e| js::error_text(cx, e))
}

/// What extensions call the frame of a document. The page itself is 0, whatever its window is.
fn frame(h: &Host) -> u32 {
    if h.within.is_some() { h.win } else { 0 }
}
/// Takes in what a page of an extension may do, out of something that says so.
fn free(h: &Host, t: &str) {
    let Some(j) = json::parse(t) else { return };
    if let Some(l) = j.get("rights") {
        h.ext.borrow_mut().copies = l.as_arr().iter().any(|r| r.as_str() == Some("clipboardWrite"));
    }
    if let Some(l) = j.get("hosts") {
        h.ext.borrow_mut().free = Arc::new(l.as_arr().iter().filter_map(|p| Pattern::parse(p.as_str()?).ok()).collect());
    }
}
fn say(h: &Host, no: u32, text: String) {
    let ext = h.ext.borrow().ends.iter().find(|e| e.no == no).map(|e| e.ext.clone());
    if let Some(ext) = ext {
        h.send(Out::Ext(Word { end: no, ext, what: Do::Say(text) }));
    }
}
/// What scripts write into the console. That of an extension is not the page's business.
pub fn log(cx: &Ctx, h: &Host, level: &str, text: String) {
    let w = worlds::number(cx);
    let end = h.ext.borrow().ends.iter().find(|e| e.world == w && e.kind != Kind::Outer).map(|e| (e.no, e.ext.clone()));
    match end {
        Some((end, ext)) => h.send(Out::Ext(Word { end, ext, what: Do::Log(level.into(), text) })),
        None => h.log(level, text),
    }
}
/// The browser has something for one of the ends in this process.
pub fn pass(end: u32, text: String) {
    if let Some((tx, gen)) = ENDS.lock().unwrap().as_ref().and_then(|l| l.get(&end)) {
        let _ = tx.send(Msg::Ext { gen: *gen, end, text });
    }
}
pub fn came(cx: &Ctx, h: &Host, end: u32, text: String) {
    let to = h.ext.borrow().ends.iter().find(|e| e.no == end).map(|e| (e.world, e.name()));
    if let Some((w, name)) = to {
        // Only its own pages have been given any before.
        if text.starts_with(r#"{"rights":"#) && h.site().is_ext() {
            free(h, &text);
        }
        let cx = &h.worlds.at(cx, w);
        h.arm();
        call::<_, ()>(cx, h, &name, (text,));
        js::checkpoint(cx, h);
    }
}
/// The document goes.
pub fn close(h: &Host) {
    let l = std::mem::take(&mut *h.ext.borrow_mut());
    for (no, kids) in l.left.iter().filter_map(|l| l.2).chain(l.open) {
        h.send(Out::Ran { no, frame: frame(h), kids, what: None });
    }
    for e in l.ends {
        if let Some(m) = ENDS.lock().unwrap().as_mut() {
            m.remove(&e.no);
        }
        h.send(Out::Ext(Word { end: e.no, ext: e.ext, what: Do::Shut }));
    }
}

pub type Cell = RefCell<Here>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::store::Live;
    use crate::page::doc::{env_for, Doc};
    use crate::page::worlds::tests::eval;

    const ID: &str = "aaaaaaaaaaaaaaaabbbbbbbbbbbbbbbb";
    /// An extension with this manifest and these files.
    fn live(m: &str, files: &[(&str, &str)]) -> Live {
        let dir = crate::ext::folder::tests::place(&format!("page-{:?}", std::thread::current().id()).replace(['(', ')'], ""));
        let mut l: crate::ext::folder::Files = files.iter().map(|f| (f.0.to_string(), f.1.as_bytes().to_vec())).collect();
        l.push(("manifest.json".into(), format!(r#"{{"manifest_version": 3, "name": "T", "version": "1", {m}}}"#).into_bytes()));
        for (f, t) in &l {
            std::fs::write(dir.join(f), t).unwrap();
        }
        let m = crate::ext::folder::check(&l, ID).unwrap();
        let (hosts, rights) = (m.hosts.clone(), m.rights.clone());
        let mut texts = crate::ext::locale::Texts::default();
        texts.0.insert("hi".into(), "Hi $1".into());
        Live::new(ID, m, texts, dir, hosts, rights, vec![])
    }
    /// Loads a document that an extension is in, up to `load`, and hands over what everybody has said.
    pub fn page(live: &Live, html: &str, f: impl FnOnce(&Js, &mut dyn FnMut() -> Vec<Out>)) {
        let u = Url::parse("https://a.example/x").unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let said = Arc::new(Mutex::new(vec![]));
        let s = said.clone();
        let out = Arc::new(move |o: Out| if let Out::Ext(_) | Out::Console(..) = o { s.lock().unwrap().push(o) });
        let mut d = Doc::new(u, env_for(800., 600., 1., false), tx, 1);
        let (here, css) = Here::new(live.at(&d.site()).into_iter().collect());
        css.iter().for_each(|c| d.st.add("", c));
        let p = crate::html::Parser::new(html.into());
        let p = if here.early() { p.root_first() } else { p };
        let h = Rc::new(Host::new(d, Some(p), out, Default::default(), false, true, (800., 600.), Default::default()));
        *h.ext.borrow_mut() = here;
        let js = Js::new(h.clone()).unwrap();
        for _ in 0..200 {
            run(&js);
            js.cx.with(|cx| h.progress(&cx));
            if h.s.borrow().ready == 3 && !h.ext.borrow().waits() {
                break;
            }
        }
        f(&js, &mut || std::mem::take(&mut *said.lock().unwrap()));
        close(&h);
    }
    fn logs(l: Vec<Out>) -> Vec<String> {
        l.into_iter().filter_map(|o| match o {
            Out::Console(l, t) => Some(format!("page {l}: {t}")),
            Out::Ext(Word { what: Do::Log(l, t), .. }) => Some(format!("{l}: {t}")),
            _ => None,
        }).collect()
    }

    #[test]
    fn scripts_run_when_they_want_to() {
        let look = |n: &str| format!("console.log('{n}', document.readyState, !!document.body, !!document.getElementById('end'), typeof mine, typeof theirs); globalThis.theirs = 1;");
        let l = live(r#""content_scripts": [
            {"matches": ["https://a.example/*"], "js": ["idle.js"]},
            {"matches": ["https://a.example/*"], "js": ["end.js"], "run_at": "document_end"},
            {"matches": ["https://a.example/*"], "js": ["start.js", "more.js"], "run_at": "document_start"},
            {"matches": ["https://a.example/*"], "js": ["main.js"], "run_at": "document_start", "world": "MAIN"},
            {"matches": ["https://b.example/*"], "js": ["bad.js"]}]"#,
            &[("idle.js", &look("idle")), ("end.js", &look("end")), ("start.js", &look("start")), ("more.js", "console.log('more', theirs)"), ("main.js", "window.mine = 5; console.log('main', !!document.documentElement, typeof chrome)"), ("bad.js", "console.log('bad')")]);
        page(&l, "<!doctype html><title>x</title><script>console.log('own', mine, typeof chrome, typeof theirs); window.mine = 6</script><p id=end>", |js, said| {
            assert_eq!(logs(said()), ["log: start loading false false undefined undefined", "log: more 1", "page log: main true undefined", "page log: own 5 undefined undefined", "log: end interactive true true undefined number", "log: idle complete true true undefined number"]);
            assert_eq!(eval(js, "", "mine"), "6");
        });
    }

    #[test]
    fn what_content_scripts_know() {
        let l = live(r#""permissions": ["storage"], "content_scripts": [{"matches": ["https://a.example/*"], "js": ["a.js"], "css": ["a.css"]}]"#, &[("a.js", ""), ("a.css", "p { color: rgb(1, 2, 3) } p.x { color: rgb(7, 7, 7) }")]);
        page(&l, "<style>.x { color: rgb(4, 5, 6) }</style><p id=a>a</p><p id=b class=x>b</p>", |js, said| {
            let e = |t: &str| eval(js, ID, t);
            assert_eq!(e("[chrome.runtime.id, chrome.runtime.getURL('/a/b.png'), chrome.runtime.getManifest().name].join()"), format!("{ID},chrome-extension://{ID}/a/b.png,T"));
            assert_eq!(e("[chrome.i18n.getMessage('Hi', 'Bo'), chrome.i18n.getMessage('Hi'), chrome.i18n.getMessage('no'), chrome.i18n.getMessage('@@extension_id').length, chrome.i18n.getUILanguage()].join()"), "Hi Bo,Hi ,,32,en-US");
            // The page has the last word unless a selector says more.
            assert_eq!(e("[...document.querySelectorAll('p')].map(p => getComputedStyle(p).color).join(' ')"), "rgb(1, 2, 3) rgb(7, 7, 7)");
            said();
            assert_eq!(e("[typeof chrome.tabs, typeof chrome.tabs, typeof chrome.proxy, 'proxy' in chrome, typeof chrome.storage.local.get].join()"), "undefined,undefined,undefined,true,function");
            let l = logs(said());
            assert!(l.len() == 2 && l[0].starts_with("warn: chrome.tabs is not there for content") && l[1] == "warn: chrome.proxy does not exist in Graviton.", "{l:?}");
            for t in ["eval('1')", "Function('return 1')()", "(function () { }).constructor('return 1')()", "new (async function () { }).constructor('1')"] {
                assert_eq!(e(&format!("try {{ {t}; 'ran' }} catch (e) {{ e.name }}")), "EvalError", "{t}");
            }
            assert_eq!(e("(() => { }) instanceof Function"), "true");
            // Nothing of that is there for the page.
            assert_eq!(eval(js, "", "typeof chrome + eval('1 + 1')"), "undefined2");
        });
    }

    #[test]
    fn messages_go_there_and_back() {
        let l = live(r#""content_scripts": [{"matches": ["https://a.example/*"], "js": ["a.js"]}]"#, &[("a.js", "var l = [];")]);
        page(&l, "<p>", |js, said| {
            let first = said();
            let Some(Out::Ext(Word { end, ext, what: Do::Open { url, frame: 0, kind: Kind::Content } })) = first.first() else { panic!("{}", first.len()) };
            assert_eq!((ext.as_str(), url.as_str()), (ID, "https://a.example/x"));
            let e = |t: &str| eval(js, ID, t);
            let mut said = || said().into_iter().filter_map(|o| if let Out::Ext(Word { what: Do::Say(t), .. }) = o { Some(t) } else { None }).collect::<Vec<_>>();
            let tell = |t: &str| js.cx.with(|cx| came(&cx, &js.host, *end, t.into()));
            e("chrome.runtime.sendMessage({a: [1, undefined], b: undefined}).then(v => l.push('got ' + JSON.stringify(v)), e => l.push(e.message)); chrome.runtime.sendMessage('x', v => l.push(chrome.runtime.lastError.message, v)); 0");
            assert_eq!(said(), [r#"{"id":1,"do":"runtime.sendMessage","args":[null,{"a":[1,null]},null]}"#, r#"{"id":2,"do":"runtime.sendMessage","args":[null,"x",null]}"#]);
            tell(r#"{"id": 1, "ok": {"c": 1}}"#);
            tell(r#"{"id": 2, "err": "no"}"#);
            assert_eq!(e("l.splice(0).join()"), "got {\"c\":1},no,");
            // Of several listeners, the one that answers later may do so if it says that.
            e("var go; chrome.runtime.onMessage.addListener((m, s, answer) => { l.push(m, s.id); if (m === 'later') { go = answer; return true; } if (m === 'now') answer([m]); if (m === 'promise') return Promise.resolve(7); }); 0");
            assert_eq!(said(), [r#"{"on":"runtime.onMessage","yes":true}"#]);
            for (m, n) in [("now", 5), ("later", 6), ("none", 7), ("promise", 8)] {
                tell(&format!(r#"{{"event": "runtime.onMessage", "args": ["{m}", {{"id": "s"}}], "ask": {n}}}"#));
            }
            assert_eq!(said(), [r#"{"answer":5,"ok":["now"]}"#, r#"{"answer":7,"none":true}"#, r#"{"answer":8,"ok":7}"#]);
            e("go(1); go(2); 0");
            assert_eq!(said(), [r#"{"answer":6,"ok":1}"#]);
            // Ports.
            e("l = []; var p = chrome.runtime.connect({name: 'n'}); p.onMessage.addListener(m => l.push(m)); p.onDisconnect.addListener(() => l.push('shut')); p.postMessage(3); 0");
            assert_eq!(said(), [r#"{"port":1,"do":"runtime.connect","args":[null,{"name":"n"}]}"#, r#"{"port":1,"msg":3}"#]);
            tell(r#"{"port": 1, "msg": "m"}"#);
            tell(r#"{"port": 1, "shut": true}"#);
            tell(r#"{"port": 1, "msg": "late"}"#);
            assert_eq!(e("try { p.postMessage(1) } catch (e) { l.push('closed') } l.join()"), "m,shut,closed");
            // The extension goes, and what is left of it in the page cannot do anything any more.
            e("l = []; chrome.runtime.sendMessage(1).catch(e => l.push(e.message)); 0");
            tell(r#"{"dead": true}"#);
            assert_eq!(e("chrome.runtime.sendMessage(1).catch(e => l.push(e.message)); 0"), "0");
            assert_eq!(e("l.join() + chrome.runtime.id"), "Extension context invalidated.,Extension context invalidated.undefined");
        });
    }
}
