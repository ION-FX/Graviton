//! State shared between the event loop and the script bindings of one document,
//! and the HTML script scheduling rules.
//! Borrows of `doc` and `s` are always short: nothing is borrowed while script runs.
use super::doc::{Doc, Pre, Want};
use super::js::{self, call, fire};
use super::compile::Loaded;
use super::early::Found;
use super::{modules, Msg, Out, Sink};
use crate::dom::*;
use crate::ext::manifest::At;
use crate::html::{Parser, Step};
use crate::given::Body;
use crate::net::csp::{self, Csp, Dir, Trust};
use crate::net::url::Url;
use crate::util::timed;
use crate::net::{Kind, Request};
use crate::serve::talk::By;
use rquickjs::{prelude::List, Ctx, Module, Object, Persistent, Promise, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long messages of a document wait for its end, at most.
const HELD: Duration = Duration::from_millis(100);

pub type Sessions = Arc<std::sync::Mutex<HashMap<String, super::storage::Map>>>;

#[derive(Clone, Debug, Default)]
pub struct Nav {
    pub url: String,
    pub replace: bool,
    /// Content type and body of a POST.
    pub post: Option<(String, Body)>,
    pub target: String,
    /// The policies of the page that wants it. What has no server of its own inherits them.
    pub rules: Csp,
    /// It is a form, for which they say where it may go.
    pub form: bool,
}

/// A new place in the history for the same page.
pub struct Push {
    pub url: String,
    pub replace: bool,
    pub state: String,
    /// How far the page was scrolled before.
    pub scroll: (f32, f32),
}

struct Timer {
    due: u64,
    every: Option<u64>,
    nest: u8,
    /// Not a timer in truth, but a message to the page itself.
    task: bool,
    world: u32,
}

/// Which timers may run in a page that nobody sees.
#[derive(Clone, Copy, PartialEq)]
pub enum Due {
    /// Only the messages among them.
    Tasks,
    /// Not those that repeat, or that have been started by each other again and again.
    Single,
    All,
}

/// Source of a script URL. The text is dropped once compiled.
enum Src {
    Loading,
    /// `json`: served as JSON, which a module graph sees as a default export and a classic script as it is.
    /// `open`: a module may read it. A classic script from another origin came without its leave.
    Ready { text: Arc<String>, deps: Vec<String>, json: bool, module: bool, open: bool },
    /// A classic script that no module may read, asked for once more for a module that imports it;
    /// `lost` if that came to nothing. The script itself still runs.
    Again { text: Arc<String>, lost: bool },
    /// Already compiled as a module.
    Declared { deps: Vec<String> },
    Failed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Order {
    /// The parser waits for it.
    Block,
    Defer,
    /// Script-inserted with `async = false`.
    Ordered,
    Async,
}
#[derive(Clone)]
enum What {
    Inline(Rc<str>),
    /// With what `integrity` says about it.
    File(String, Rc<str>),
    Module { url: String, inline: Option<Arc<String>> },
    /// Dynamic `import()` with its promise id.
    Import(u32, String),
}
struct Job {
    node: NodeId,
    order: Order,
    what: What,
}

pub struct State {
    timers: HashMap<u32, Timer>,
    due: BTreeSet<(u64, u32)>,
    next_timer: u32,
    nest: u8,
    pub raf: bool,
    /// Something three-dimensional has been drawn that the next frame shows.
    pub show: bool,
    pub nav: Option<Nav>,
    pub go: Vec<i32>,
    pub reload: bool,
    pub close: bool,
    /// From `pushState`, `replaceState` and going to another fragment.
    pub pushes: Vec<Push>,
    pub hist_len: usize,
    /// The page scrolls by itself when somebody goes back (`history.scrollRestoration`).
    pub manual: bool,
    pub parser: Option<Parser>,
    /// 0 loading, 1 interactive, 2 DOMContentLoaded done, 3 complete.
    pub ready: u8,
    /// It is an empty page, with nothing to wait for, see `Host::ready_state`.
    pub blank: bool,
    pub cur_script: NodeId,
    /// A module is being run. They cannot write.
    module: bool,
    /// `document.open()` has been called and `close()` has not.
    written: bool,
    /// It has been called at some time.
    pub opened: bool,
    pub started: HashSet<NodeId>,
    /// Dynamic scripts whose `async` was switched off.
    force_sync: HashSet<NodeId>,
    parser_scripts: HashSet<NodeId>,
    /// By which world, too: an extension may do more than the page.
    pub inserted: Vec<(NodeId, u32)>,
    jobs: Vec<Job>,
    src: HashMap<String, Src>,
    imports: super::importmap::ImportMap,
    /// What `integrity` has said about the files in `src` when they were asked for.
    sums: HashMap<String, String>,
    /// Links that wait for a script that they have asked for in advance.
    links: Vec<(NodeId, String)>,
    /// What imports of a script are relative to, if that is not its name.
    bases: HashMap<String, String>,
    /// Why scripts are trusted, by their names: what they import is for the same reason.
    trust: HashMap<String, Trust>,
    /// Those that a policy has stopped. Somebody else may still be allowed to have them.
    barred: HashSet<String>,
    inline_no: u32,
    /// Where scripts without a file begin in the page, until they run: line and column. Those of modules by their names.
    places: HashMap<NodeId, (i32, i32)>,
    module_places: HashMap<String, (i32, i32)>,
    /// Bumped by changes that did not come from script.
    pub epoch: u32,
    /// Roots of trees that may be garbage.
    pub orphans: Vec<NodeId>,
    /// A size or intersection observer has got something new to watch.
    pub watch: bool,
    pub canvases: HashMap<NodeId, super::canvas2d::Ctx2d>,
    pub players: HashMap<NodeId, super::media::Elem>,
    pub selectors: HashMap<String, Option<crate::css::select::Sels>>,
    pub capture: NodeId,
    pub listens: HashSet<String>,
    pub anim_id: u32,
    /// The address has a fragment that still has to be scrolled to.
    pub fragment: bool,
    /// The first element that wants the focus from the start.
    pub auto: NodeId,
}

impl State {
    /// The timer that is due first: when, and its number.
    fn next(&self, which: Due) -> Option<(u64, u32)> {
        let may = |t: &Timer| match which {
            Due::Tasks => t.task,
            Due::Single => t.every.is_none() && t.nest < 5,
            Due::All => true,
        };
        self.due.iter().find(|d| self.timers.get(&d.1).is_none_or(may)).copied()
    }
}

pub struct Host {
    pub doc: RefCell<Doc>,
    pub s: RefCell<State>,
    pub ui: RefCell<super::input::Ui>,
    pub out: Sink,
    pub aloud: super::wish::Aloud,
    /// Whose wishes to go elsewhere `out` passes on, if this is a frame.
    pub asker: Arc<Mutex<Option<Url>>>,
    pub entry: RefCell<Option<Persistent<Object<'static>>>>,
    /// The last errors and warnings, for reports.
    pub said: RefCell<std::collections::VecDeque<String>>,
    /// The world as well.
    pub rejections: RefCell<Vec<(u32, Persistent<Value<'static>>, Persistent<Value<'static>>)>>,
    /// Those of the extensions.
    pub worlds: super::worlds::Worlds,
    /// What extensions have in here.
    pub ext: super::ext::Cell,
    /// The nodes that a `MutationObserver` looks at: a bit each for children, attributes and
    /// texts, and three more if that is meant for everything below as well.
    observed: RefCell<crate::util::HashMap<NodeId, u8>>,
    pub fetches: RefCell<HashMap<u32, super::fetch::Info>>,
    /// The same for what links have asked for in advance, by its name in `Doc::ahead`.
    pub infos: RefCell<HashMap<String, super::fetch::Info>>,
    /// The script that is being asked for is one that a link wants to have in advance.
    by_link: Cell<bool>,
    pub sockets: RefCell<HashMap<u32, crate::net::ws::Ws>>,
    pub idb: super::idb::Idb,
    pub own: super::opfs::Own,
    pub secrets: super::secret::Secrets,
    /// Connections to other pages.
    pub peers: super::rtc::Peers,
    pub streams: super::stream::Streams,
    pub workers: RefCell<HashMap<u32, super::worker::Worker>>,
    /// Files that the user has given and script still has, and how often.
    pub given: RefCell<HashMap<u32, (Arc<crate::given::Given>, u32)>>,
    /// Set if this is no page but a worker.
    pub worker: Option<super::worker::Inside>,
    pub wasm: super::wasm::Wasm,
    /// The number of this window, and its place if it is a frame.
    pub win: u32,
    pub within: Option<Arc<super::frames::Within>>,
    /// Inbox for same-origin windows reaching this window's documents from another thread.
    pub bridge_rx: super::frame_doc::Inbox,
    pub bridge_tx: std::sync::mpsc::Sender<super::frame_doc::BridgeMsg>,
    /// Native bridge functions in this context by magic number: window, object id, constructor and instance.
    pub fn_handles: RefCell<std::collections::HashMap<i32, super::frame_doc::FnTarget>>,
    /// The same the other way round: a function has one number, however often a page asks for it.
    pub fn_numbers: RefCell<std::collections::HashMap<super::frame_doc::FnTarget, i32>>,
    pub fn_next: Cell<i32>,
    /// So many questions to other windows wait for an answer, so many of theirs are being answered, and whether what is waited
    /// for are promises of another window. Then which ones still have any to run, and who waits for those of this one.
    pub asking: Cell<u32>,
    pub serving: Cell<u32>,
    pub resting: Cell<bool>,
    pub left: RefCell<Vec<u32>>,
    pub owed: RefCell<Vec<super::frame_doc::BridgeMsg>>,
    /// Those in other tabs that it has to do with.
    pub far: Rc<super::windows::Far>,
    pub frames: RefCell<super::frames::Frames>,
    pub ports: super::ports::Mine,
    pub ears: super::ports::Ears,
    /// What `sandbox` allows, which is everything if it is not there.
    pub allow: Cell<Option<super::frames::Allow>>,
    pub scripts: RefCell<super::compile::Scripts>,
    pub sessions: Sessions,
    pub privileged: bool,
    pub headless: bool,
    pub screen: (f32, f32),
    /// The size of the whole window.
    pub outer: Cell<(f32, f32)>,
    /// When the page could be used, `DOMContentLoaded` began and ended, it was complete, and `load` began and ended:
    /// milliseconds after the start, 0 for what has not been yet.
    pub stages: Cell<[f64; 6]>,
    /// Messages for other windows since then, while the document is being read.
    pub post: RefCell<Option<(Instant, Vec<(u32, Msg)>)>>,
    pub clock: super::timing::Clock,
    /// What timers count from.
    start: Instant,
    /// Script called into native code that dispatches events.
    pub nested: Cell<bool>,
    /// A script was running already when the one that runs now was called from native code.
    pub below: Cell<bool>,
    /// The next text that becomes code is the browser's own doing.
    pub passes: Cell<bool>,
    /// The page has had the chance to be shown.
    shown: Cell<bool>,
    /// The click or key that already opened a tab, and whether the user was told about a blocked one.
    pub popped: Cell<(Option<Instant>, bool)>,
    pub stop: Arc<AtomicBool>,
    /// Goes with the page; work on other threads looks whether it is still there.
    pub alive: Arc<()>,
    pub deadline: Cell<Option<Instant>>,
    /// How long a script may run.
    pub limit: Cell<Duration>,
    pub asks: super::ask::Asks,
    /// The selection that scripts were last told about.
    chosen: Cell<(super::caret::Place, super::caret::Place)>,
    /// Those who were told have selected something else, which is news for after the next timer.
    chosen_again: Cell<bool>,
}

/// How a script file is asked for by a page at `site`.
/// `how`: see `Trust::cross`. Other origins have to allow a module in any case.
pub fn script_request(u: Url, module: bool, how: Option<bool>, site: &Url) -> Request {
    let cors = module || how.is_some();
    let credentials = !cors || how == Some(true) || super::fetch::same(site, &u);
    Request { cors, credentials, always: how == Some(true), late: module, ..Request::get(u, Kind::Script, Some(site.clone())) }
}

impl Host {
    pub fn observe(&self, n: NodeId, what: u8, world: u32) {
        // Pointer lock bridge: script uses bits above MutationObserver's (1..=63) for it.
        if what >= 128 {
            super::input::plock_signal(self, n, what == 128);
            return;
        }
        let put = |l: &mut crate::util::HashMap<NodeId, u8>| if what == 0 { l.remove(&n) } else { l.insert(n, what) };
        if world == 0 { put(&mut self.observed.borrow_mut()) } else { self.worlds.list().iter().find(|w| w.no == world).and_then(|w| put(&mut w.observed.borrow_mut())) };
    }
    /// The nodes where somebody asked about a change of `n`, for the change with that number.
    pub fn askers(&self, n: NodeId, what: u32) -> Option<Vec<NodeId>> {
        self.askers_in(&self.observed.borrow(), n, what)
    }
    pub fn askers_in(&self, l: &crate::util::HashMap<NodeId, u8>, n: NodeId, what: u32) -> Option<Vec<NodeId>> {
        if l.is_empty() || n == 0 {
            return None;
        }
        let d = &self.doc.borrow().d;
        let (mut out, mut c, mut bits) = (vec![], n, 9 << what);
        while c != 0 {
            if l.get(&c).is_some_and(|b| b & bits != 0) {
                out.push(c);
            }
            (c, bits) = (d.n(c).parent, 8 << what);
        }
        (!out.is_empty()).then_some(out)
    }

    pub fn new(doc: Doc, parser: Option<Parser>, out: Sink, sessions: Sessions, privileged: bool, headless: bool, screen: (f32, f32), stop: Arc<AtomicBool>) -> Host {
        let (bridge_tx, bridge_rx) = super::frame_doc::channels();
        let clock = super::timing::Clock::new(&doc.tally);
        Host {
            aloud: super::wish::Aloud::new(out.clone()),
            doc: RefCell::new(doc),
            s: RefCell::new(State {
                timers: HashMap::new(),
                due: BTreeSet::new(),
                next_timer: 1,
                nest: 0,
                raf: false,
                show: false,
                nav: None,
                go: vec![],
                reload: false,
                close: false,
                pushes: vec![],
                hist_len: 1,
                manual: false,
                parser,
                ready: 0,
                blank: false,
                cur_script: 0,
                module: false,
                written: false,
                opened: false,
                started: HashSet::new(),
                force_sync: HashSet::new(),
                parser_scripts: HashSet::new(),
                inserted: vec![],
                jobs: vec![],
                src: HashMap::new(),
                imports: Default::default(),
                sums: Default::default(),
                links: vec![],
                bases: HashMap::new(),
                trust: HashMap::new(),
                barred: HashSet::new(),
                inline_no: 0,
                places: HashMap::default(),
                module_places: HashMap::default(),
                epoch: 0,
                orphans: vec![],
                watch: false,
                canvases: HashMap::new(),
                players: HashMap::new(),
                selectors: HashMap::new(),
                capture: 0,
                listens: HashSet::new(),
                anim_id: 0,
                fragment: false,
                auto: 0,
            }),
            ui: Default::default(),
            out,
            asker: Default::default(),
            entry: RefCell::new(None),
            said: Default::default(),
            rejections: RefCell::new(vec![]),
            worlds: Default::default(),
            ext: Default::default(),
            observed: Default::default(),
            fetches: Default::default(),
            infos: Default::default(),
            by_link: Default::default(),
            sockets: Default::default(),
            idb: Default::default(),
            own: Default::default(),
            secrets: Default::default(),
            peers: Default::default(),
            streams: Default::default(),
            workers: Default::default(),
            given: Default::default(),
            worker: None,
            scripts: Default::default(),
            sessions,
            privileged,
            headless,
            screen,
            outer: Cell::new(screen),
            stages: Default::default(),
            post: Default::default(),
            start: Instant::now(),
            clock,
            shown: Cell::new(false),
            popped: Cell::new((None, false)),
            wasm: Default::default(),
            win: 0,
            within: None,
            bridge_rx,
            bridge_tx,
            fn_handles: Default::default(),
            fn_numbers: Default::default(),
            fn_next: Cell::new(1),
            asking: Cell::new(0),
            serving: Cell::new(0),
            resting: Cell::new(false),
            left: Default::default(),
            owed: Default::default(),
            far: Default::default(),
            frames: Default::default(),
            ports: Default::default(),
            ears: Default::default(),
            allow: Cell::new(None),
            nested: Cell::new(false),
            below: Cell::new(false),
            passes: Cell::new(false),
            stop,
            alive: Default::default(),
            deadline: Cell::new(None),
            limit: Cell::new(Duration::from_secs(60)),
            asks: Default::default(),
            chosen: Default::default(),
            chosen_again: Default::default(),
        }
    }

    /// For scripts and animations. Timers have a clock of their own, as this one is set back for a new page.
    pub fn now(&self) -> f64 {
        self.clock.now()
    }
    /// `quiet`: the page there must not learn where it has been opened (`noreferrer`).
    pub fn open_tab(&self, url: String, background: bool, quiet: bool) {
        if url.starts_with("blob:") {
            // Only this page knows what that is, which is mostly a document that it has made.
            let r = Url::parse(&url).and_then(|u| self.doc.borrow().blob(&u));
            return r.map_or((), |r| self.send(Out::Download { name: r.file_name(""), url, body: Some(r.body) }));
        }
        let from = self.sender(&url, quiet);
        self.send(Out::OpenTab { url, background, from });
    }
    /// Who a page in another tab hears has sent the user there.
    pub fn sender(&self, url: &str, quiet: bool) -> Option<Url> {
        let me = self.site();
        // For pages of the same site it is then as if the user had typed the address.
        let same = Url::parse(url).is_some_and(|u| u.site() == me.site());
        if !quiet { Some(me) } else if same { None } else { Url::parse("about:blank") }
    }
    /// Lets people save what is at an address, which may be a file that the page has made.
    pub fn save(&self, url: String, name: String) {
        let blob = self.doc.borrow().blobs.lock().unwrap().get(&url).cloned();
        let name = if let (Some(b), "") = (&blob, name.trim()) { format!("download{}", crate::net::ending(&b.1)) } else { name };
        self.send(Out::Download { url, name, body: blob.and_then(|b| b.0.whole().ok()) })
    }
    pub fn send(&self, o: Out) {
        match o {
            // No other tab can see it.
            Out::OpenTab { url, .. } if url.starts_with("blob:") => self.save(url, String::new()),
            o => (self.out)(o),
        }
    }

    /// Whether the page goes somewhere by itself before it is complete. That leaves no entry in the history.
    pub fn hasty(&self) -> bool {
        self.s.borrow().ready < 3 && self.ui.borrow().last_input.is_none()
    }
    pub fn add_place(&self, url: Url, replace: bool, state: String) {
        let (mut d, mut s) = (self.doc.borrow_mut(), self.s.borrow_mut());
        let (text, scroll) = (url.to_string(), if s.manual { (0., 0.) } else { d.scroll(0) });
        d.move_to(url);
        s.hist_len += !replace as usize;
        s.pushes.push(Push { url: text, replace, state, scroll });
    }
    /// Goes to an address. Another fragment of the page is there when this returns, as scripts expect.
    pub fn go_to(&self, cx: &Ctx, n: Nav) {
        let own = match n.target.to_ascii_lowercase().as_str() {
            "" | "_self" => true,
            "_top" | "_parent" => self.within.is_none(),
            _ => false,
        };
        let old = self.doc.borrow().url.clone();
        let n = Nav { rules: self.doc.borrow().csp.get(), ..n };
        let Some(u) = Url::parse(&n.url).filter(|u| own && n.post.is_none() && u.fragment.is_some() && u.without_fragment() == old.without_fragment()) else {
            self.s.borrow_mut().nav = Some(n);
            return;
        };
        let (from, to) = (old.to_string(), u.to_string());
        self.add_place(u.clone(), n.replace || from == to || self.hasty(), "null".into());
        {
            let mut d = self.doc.borrow_mut();
            d.st.now = self.now() / 1000.;
            super::tab::scroll_to_fragment(&mut d, &u, self.s.borrow().ready == 3);
        }
        {
            let s = &mut *self.s.borrow_mut();
            // What it is about may be still to come.
            s.fragment |= s.ready < 3;
        }
        call::<_, ()>(cx, self, "popstate", ("null",));
        if from != to {
            call::<_, ()>(cx, self, "hashchange", (from, to));
        }
        if !self.nested.get() {
            js::checkpoint(cx, self);
        }
    }
    pub fn log(&self, level: &str, text: String) {
        // Errors that the page caught itself are only of interest for reports.
        if matches!(level, "error" | "warn" | "caught") {
            let mut l = self.said.borrow_mut();
            if l.len() >= 40 {
                l.pop_front();
            }
            l.push_back(super::report::discreet(&format!("{:.0} s {level}: {:.600}", self.now() / 1000., text)).replace('\n', "\n    "));
        }
        if level != "caught" {
            self.send(Out::Console(level.into(), text));
        }
    }
    /// Who requests come from. The address of a worker may not tell.
    pub fn site(&self) -> Url {
        match &self.worker {
            Some(w) if self.doc.borrow().url.scheme == "blob" => w.site.clone(),
            _ => self.doc.borrow().site(),
        }
    }
    /// Whether nobody on the way can have changed this page or one around it. Some things are only for such pages.
    pub fn secure(&self) -> bool {
        self.site().is_secure() && self.within.iter().flat_map(|w| &w.above).all(|a| a.1.is_secure())
    }
    pub fn origin(&self) -> String {
        self.doc.borrow().site().origin()
    }
    /// The site around, if this is a frame that is foreign to it.
    pub fn part(&self) -> String {
        let u = self.doc.borrow().site();
        u.around.top.as_deref().filter(|t| **t != u.site()).unwrap_or_default().into()
    }
    /// How far the page's own cookies reach.
    pub fn reach(&self) -> crate::net::cookies::Reach {
        if self.part().is_empty() { crate::net::cookies::Reach::Same } else { crate::net::cookies::Reach::Any }
    }
    pub fn allowed(&self, f: impl Fn(&super::frames::Allow) -> bool) -> bool {
        self.allow.get().is_none_or(|a| f(&a))
    }

    // ---------------------------------------------------------------- timers

    fn us(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }
    /// A negative time makes a task, which goes ahead even where timers have to wait.
    pub fn add_timer(&self, ms: f64, rep: bool, world: u32) -> u32 {
        let mut s = self.s.borrow_mut();
        let id = s.next_timer;
        s.next_timer += 1;
        let task = ms < 0.;
        let nest = if task { 0 } else { s.nest.saturating_add(1) };
        let ms = if nest > 5 { ms.max(4.) } else { ms };
        let every = (ms.clamp(0., 2147483647.) * 1000.) as u64;
        let due = self.us() + every;
        s.timers.insert(id, Timer { due, every: rep.then_some(every.max(4000)), nest, task, world });
        s.due.insert((due, id));
        id
    }
    pub fn clear_timer(&self, id: u32) {
        let mut s = self.s.borrow_mut();
        if let Some(t) = s.timers.remove(&id) {
            s.due.remove(&(t.due, id));
        }
    }
    /// Time until the next timer.
    pub fn next_timer(&self, which: Due) -> Option<Duration> {
        let s = self.s.borrow();
        Some(Duration::from_micros(s.next(which)?.0.saturating_sub(self.us())))
    }
    /// Runs due timers for up to ~12 ms. Returns whether there was no time for some.
    pub fn run_timers(&self, cx: &Ctx, which: Due) -> bool {
        let (now, t0) = (self.us(), Instant::now());
        loop {
            let (id, world) = {
                let mut s = self.s.borrow_mut();
                let Some((due, id)) = s.next(which).filter(|d| d.0 <= now) else { return false };
                if t0.elapsed() > Duration::from_millis(12) {
                    return true;
                }
                s.due.remove(&(due, id));
                let us = self.us();
                let Some(t) = s.timers.get_mut(&id) else { continue };
                let (nest, world) = (t.nest, t.world);
                if let Some(e) = t.every {
                    t.due = us + e;
                    let d = t.due;
                    s.due.insert((d, id));
                } else {
                    s.timers.remove(&id);
                }
                s.nest = nest;
                (id, world)
            };
            self.arm();
            // What one timer has selected is told before the next one runs, as it is a task of its own.
            if !self.chosen_again.take() {
                self.tell_chosen(cx);
            }
            call::<_, ()>(&self.worlds.at(cx, world), self, "timer", (id,));
            js::checkpoint(cx, self);
            self.s.borrow_mut().nest = 0;
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
        }
    }
    /// Starts the clock that stops runaway scripts.
    pub fn arm(&self) {
        // Workers hold up nobody.
        if self.worker.is_some() {
            return;
        }
        self.deadline.set(Some(Instant::now() + self.limit.get()));
    }

    // ---------------------------------------------------------------- script sources

    fn resolve_module(&self, base: &str, spec: &str) -> Option<String> {
        self.s.borrow().imports.resolve(base, spec)
    }
    /// The files that a module at `base` with these imports needs.
    fn needs(&self, imports: &[String], base: &str) -> Vec<String> {
        imports.iter().map(|s| self.resolve_module(base, s).unwrap_or_else(|| format!("invalid:{s}"))).collect()
    }
    /// `script` is the name of the importing script; code from `eval` has none that means anything.
    pub fn module_name(&self, script: &str, spec: &str) -> Option<String> {
        let name = script.split("#inline").next().unwrap_or(script);
        let base = self.s.borrow().bases.get(name).cloned();
        let base = base.or_else(|| Url::parse(name).map(|_| name.into())).unwrap_or_else(|| self.doc.borrow().base.to_string());
        self.resolve_module(&base, spec)
    }

    /// Whether a script may be from there.
    pub fn trusts(&self, url: &str) -> bool {
        let site = self.site();
        !super::ext::at_home(self) || Url::parse(url).is_some_and(|u| u.is_ext() && u.host == site.host)
    }
    /// Asks for a script that another one needs, unless the policy of the page does not want it.
    fn want_src(&self, url: &str, module: bool, t: &Trust) {
        self.doc.borrow_mut().idle.remove(url);
        if self.s.borrow().src.get(url).is_none_or(|s| matches!(s, Src::Ready { module: false, open: false, .. })) && !self.may_run(url, t) {
            self.log("error", format!("The Content Security Policy of the page does not allow the script {url:.300}"));
            let s = &mut *self.s.borrow_mut();
            s.barred.insert(url.into());
            let old = s.src.remove(url);
            s.src.insert(url.into(), if let Some(Src::Ready { text, .. }) = old { Src::Again { text, lost: true } } else { Src::Failed });
            return;
        }
        self.get_src(url, module, t);
    }
    /// Whether a script may come from there. What has no address that means anything fails by itself.
    fn may_run(&self, url: &str, t: &Trust) -> bool {
        url.starts_with("invalid:") || Url::parse(url).is_none_or(|u| self.doc.borrow_mut().may_run(&u, t))
    }
    /// Why something is trusted that the script with this name imports.
    fn trust_in(&self, name: &str) -> Trust {
        let s = self.s.borrow();
        let t = s.trust.get(name).or_else(|| s.trust.get(name.split("#inline").next()?)).cloned().unwrap_or_default();
        // The sum was that of the script itself.
        Trust { sums: String::new(), ..t }
    }
    /// The same as `want_src` once it is known that the policy allows it.
    fn get_src(&self, url: &str, module: bool, t: &Trust) {
        {
            let s = &mut *self.s.borrow_mut();
            if s.barred.remove(url) {
                s.src.remove(url);
            }
            if !s.src.contains_key(url) {
                s.trust.insert(url.into(), t.clone());
            }
        }
        let sums = if t.sums.is_empty() && module { self.s.borrow().imports.sum(url).to_string() } else { t.sums.clone() };
        let (imported, shut) = match self.s.borrow().src.get(url) {
            None => (None, None),
            // It came without the leave of its origin, and maybe with cookies: a module needs an answer of its own.
            Some(Src::Ready { text, module: false, open: false, .. }) if module => (None, Some(text.clone())),
            // What a classic script would import is of no interest until it is used as a module.
            Some(Src::Ready { text, module: false, json: false, .. }) if module => (Some(text.clone()), None),
            // It was not what somebody else wanted it to be.
            Some(Src::Failed) if self.s.borrow().sums.get(url).is_some_and(|s| *s != sums) => (None, None),
            Some(_) => return,
        };
        if let Some(t) = imported {
            if !self.sound(url, &sums, &t) {
                self.s.borrow_mut().src.insert(url.into(), Src::Failed);
                return;
            }
            let new = self.needs(&modules::imports(&t), &self.base_of(url));
            if let Some(Src::Ready { deps, module, .. }) = self.s.borrow_mut().src.get_mut(url) {
                (*deps, *module) = (new.clone(), true);
            }
            let t = self.trust_in(url);
            return new.iter().for_each(|d| self.want_src(d, true, &t));
        }
        self.s.borrow_mut().sums.insert(url.into(), sums.clone());
        self.s.borrow_mut().src.insert(url.into(), shut.map_or(Src::Loading, |text| Src::Again { text, lost: false }));
        let (site, name, from) = (self.site(), url.to_string(), self.origin());
        let Some(u) = Url::parse(url).filter(|_| self.trusts(url)) else {
            self.s.borrow_mut().src.insert(url.into(), Src::Failed);
            return;
        };
        let how = t.cross;
        let r = Request { sums: sums.clone(), ..script_request(u.clone(), module, how, &site) };
        let by = self.script_by(&r);
        let mut d = self.doc.borrow_mut();
        // With a policy, the sum of a file can be the reason why it may run, so the file has to have it.
        let why = if d.csp.get().by_sum(Dir::ScriptElem, &u, t) { t.sums.clone() } else { String::new() };
        let guard = d.guard(Dir::ScriptElem, Trust { sums: why, ..t.clone() });
        let note = Some(crate::net::times::Note { to: d.tally.clone(), by: "link", held: false }).filter(|_| self.by_link.get());
        d.request_as(Request { guard, by, note, ..r }, Want::Module(url.into()), move |gen, id, r| {
            Msg::Script { gen, id, res: Loaded::new(r, &name, module, how, &sums, &from).map(Box::new) }
        });
    }
    /// Whether the text of a script is what `integrity` wants. It was looked at when it came, if that was the same then.
    fn sound(&self, url: &str, sums: &str, text: &str) -> bool {
        sums.is_empty() || self.s.borrow().sums.get(url).is_some_and(|s| s == sums) || csp::holds(sums, text.as_bytes())
    }
    /// What a service worker has to know about a request for a script. Those of a service worker are its own.
    pub fn script_by(&self, r: &Request) -> Option<Box<By>> {
        match self.worker.as_ref().and_then(|w| w.run()) {
            Some(client) => Some(Box::new(By { client, part: true, ..By::default() })),
            None => self.doc.borrow().by(r),
        }
    }
    /// What imports of a script are relative to.
    fn base_of(&self, url: &str) -> String {
        let name = url.split("#inline").next().unwrap_or(url);
        self.s.borrow().bases.get(name).cloned().unwrap_or_else(|| name.into())
    }

    /// A script file arrived.
    pub fn src_done(&self, url: String, r: Result<Box<Loaded>, String>) {
        let src = match r {
            Ok(mut l) => {
                if l.url != url {
                    self.s.borrow_mut().bases.insert(url.clone(), l.url.clone());
                }
                let deps = self.needs(&l.imports, &l.url);
                self.scripts.borrow_mut().add(&url, &mut l);
                Src::Ready { text: l.text, deps, json: l.json, module: l.module, open: l.open }
            }
            Err(why) => {
                // Who wanted it tells whether the address or the server is wrong.
                let by = self.s.borrow().src.iter().find(|(_, s)| matches!(s, Src::Ready { deps, .. } | Src::Declared { deps } if deps.contains(&url))).map_or(String::new(), |(k, _)| format!(" (needed by {k})"));
                self.log("error", format!("Failed to load script {url}: {why}{by}"));
                // Only the module went wrong: the classic script that it also is has arrived.
                let old = self.s.borrow_mut().src.remove(&url);
                if let Some(Src::Again { text, .. }) = old { Src::Again { text, lost: true } } else { Src::Failed }
            }
        };
        // Fetch dependencies right away instead of waiting for the graph walk.
        let deps = if let Src::Ready { deps, .. } = &src { deps.clone() } else { vec![] };
        let t = self.trust_in(&url);
        self.s.borrow_mut().src.insert(url, src);
        for d in deps {
            self.want_src(&d, true, &t);
        }
    }

    fn graph_ready(&self, url: &str) -> bool {
        self.graph(url).0
    }
    /// Whether a module and everything it imports statically has arrived, and whether some of it cannot be had.
    fn graph(&self, url: &str) -> (bool, bool) {
        let mut seen = HashSet::new();
        let mut stack = vec![(url.to_string(), url.to_string())];
        let (mut ok, mut lost) = (true, false);
        while let Some((u, by)) = stack.pop() {
            if !seen.insert(u.clone()) {
                continue;
            }
            if matches!(self.s.borrow().src.get(&u), Some(Src::Ready { module: false, json: false, .. } | Src::Ready { module: false, open: false, .. })) {
                self.want_src(&u, true, &self.trust_in(&by));
            }
            let next = match self.s.borrow().src.get(&u) {
                None => None,
                Some(Src::Loading | Src::Again { lost: false, .. }) => {
                    ok = false;
                    continue;
                }
                Some(Src::Ready { deps, .. } | Src::Declared { deps }) => Some(deps.clone()),
                Some(Src::Failed | Src::Again { .. }) => {
                    lost = true;
                    Some(vec![])
                }
            };
            match next {
                None => {
                    self.want_src(&u, true, &self.trust_in(&by));
                    ok = false;
                }
                Some(d) => stack.extend(d.into_iter().map(|d| (d, u.clone()))),
            }
        }
        (ok, lost)
    }
    /// Hands module text to the compiler.
    pub fn take_module(&self, url: &str) -> Option<Arc<String>> {
        let mut s = self.s.borrow_mut();
        let e = s.src.get_mut(url)?;
        // Never what came as a classic script without the leave of its origin.
        let Src::Ready { text, deps, json, open: true, .. } = e else { return None };
        let t = if *json { Arc::new(format!("export default {text}")) } else { text.clone() };
        let deps = std::mem::take(deps);
        *e = Src::Declared { deps };
        Some(t)
    }
    /// Synchronous fallback for `import()` in code that was not rewritten (such as `eval`), and for
    /// names that nobody asked for in time. It gets no more than `want_src` would: the same request
    /// and the same checks, and nothing of the browser or the disk for a page of the web.
    pub fn fetch_module(&self, url: &str) -> Option<Arc<String>> {
        if !self.s.borrow().src.contains_key(url) {
            let u = Url::parse(url).filter(|_| self.trusts(url))?;
            let (site, from, t) = (self.site(), self.origin(), self.trust_in(url));
            let (how, sums) = (t.cross, self.s.borrow().imports.sum(url).to_string());
            if !self.may_run(url, &t) {
                return None;
            }
            let guard = self.doc.borrow().guard(Dir::ScriptElem, t);
            let r = Request { sums: sums.clone(), ..script_request(u, true, how, &site) };
            let by = self.script_by(&r);
            let r = self.doc.borrow_mut().request_now(Request { late: false, guard, by, ..r });
            self.src_done(url.into(), Loaded::new(r, url, true, how, &sums, &from).map(Box::new));
        }
        self.take_module(url)
    }

    pub fn start_import(&self, id: u32, base: &str, spec: &str) -> Result<(), String> {
        let u = self.module_name(base, spec).ok_or_else(|| format!("Failed to resolve module specifier '{spec}'"))?;
        // It is no part of the text of the page, whatever wants it. What an extension imports is its own affair.
        let t = Trust { parsed: false, free: id / super::worlds::EACH != 0, ..self.trust_in(base) };
        {
            // Whether it may run is asked again each time.
            let s = &mut *self.s.borrow_mut();
            if s.barred.remove(&u) {
                s.src.remove(&u);
            }
        }
        if !self.s.borrow().src.contains_key(&u) {
            self.want_src(&u, true, &t);
        }
        self.s.borrow_mut().jobs.push(Job { node: 0, order: Order::Async, what: What::Import(id, u.clone()) });
        if self.graph_ready(&u) {
            // Nothing else may come that wakes up the loop, which runs the job.
            let d = self.doc.borrow();
            let _ = d.tx.send(Msg::More { gen: d.gen });
        }
        Ok(())
    }

    // ---------------------------------------------------------------- script elements

    pub fn mark_started(&self, root: NodeId) {
        let d = self.doc.borrow();
        let mut s = self.s.borrow_mut();
        let mut trees = vec![root];
        while let Some(root) = trees.pop() {
            let mut n = root;
            while n != 0 {
                if d.d.tag(n) == "script" {
                    s.started.insert(n);
                }
                trees.extend(d.d.el(n).into_iter().flat_map(|e| [e.shadow, e.content]).filter(|s| *s != 0));
                n = d.d.next_in(n, root);
            }
        }
    }
    pub fn is_started(&self, n: NodeId) -> bool {
        self.s.borrow().started.contains(&n)
    }
    pub fn copy_started(&self, from: NodeId, to: NodeId) {
        let d = self.doc.borrow();
        let mut s = self.s.borrow_mut();
        if s.started.is_empty() {
            return;
        }
        let mut trees = vec![(from, to)];
        while let Some((from, to)) = trees.pop() {
            let (mut a, mut b) = (from, to);
            while a != 0 && b != 0 {
                if s.started.contains(&a) {
                    s.started.insert(b);
                }
                let in_it = |n| d.d.el(n).map_or([0; 2], |e| [e.shadow, e.content]);
                trees.extend(in_it(a).into_iter().zip(in_it(b)).filter(|t| t.0 != 0 && t.1 != 0));
                (a, b) = (d.d.next_in(a, from), d.d.next_in(b, to));
            }
        }
    }
    pub fn dyn_script(&self, n: NodeId) -> bool {
        let s = self.s.borrow();
        !s.parser_scripts.contains(&n) && !s.force_sync.contains(&n)
    }
    pub fn set_async(&self, n: NodeId, on: bool) {
        let mut s = self.s.borrow_mut();
        if on {
            s.force_sync.remove(&n);
        } else {
            s.force_sync.insert(n);
        }
    }

    /// The same for one that the parser has come to the end of. A script may have changed its text in the meantime.
    /// Keeps where the script that the parser has just found is in the page.
    fn note_place(&self, n: NodeId) {
        let mut s = self.s.borrow_mut();
        if let Some(at) = s.parser.as_ref().and_then(|p| p.script_at()).filter(|_| self.doc.borrow().script_src(n).is_none()) {
            s.places.insert(n, at);
        }
    }
    /// Where the module `name` begins, if it is one without a file.
    pub fn module_place(&self, name: &str) -> Option<(i32, i32)> {
        self.s.borrow().module_places.get(name).copied()
    }
    fn prepare_parsed(&self, cx: &Ctx, n: NodeId) -> Option<Job> {
        let touched = self.doc.borrow_mut().touched.remove(&n);
        let text = if touched { self.trusted_text(&self.worlds.at(cx, 0), n, 0).ok()? } else { None };
        self.prepare(n, true, text)
    }
    /// Turns a script element into a job, or nothing if it must not run. `text` is what it says in place of what is in it.
    fn prepare(&self, n: NodeId, by_parser: bool, text: Option<String>) -> Option<Job> {
        if self.is_started(n) {
            return None;
        }
        let d = self.doc.borrow();
        let a = |k: &str| d.d.attr(n, k).map(str::to_string);
        let ty = a("type").or_else(|| a("language").filter(|l| !l.is_empty()).map(|l| format!("text/{l}"))).unwrap_or_default().trim().to_ascii_lowercase();
        let ty = ty.split(';').next().unwrap_or("").to_string();
        let (src, text) = (d.script_src(n).map(str::to_string), text.unwrap_or_else(|| d.d.text_content(n)));
        if src.is_none() && text.trim().is_empty() || !d.d.connected(n) {
            return None;
        }
        let module = ty == "module";
        let classic = ty.is_empty() || matches!(ty.as_str(), "text/javascript" | "application/javascript" | "application/x-javascript" | "text/ecmascript" | "application/ecmascript" | "text/jscript" | "text/javascript1.5" | "text/x-javascript");
        let (is_async, defer, nomodule) = (a("async").is_some(), a("defer").is_some(), a("nomodule").is_some());
        let full = src.as_ref().map(|s| d.resolve(s).map(|u| u.to_string()).filter(|_| !s.trim().is_empty()));
        let (base, page) = (d.base.to_string(), d.url.to_string());
        drop(d);
        {
            let mut s = self.s.borrow_mut();
            if src.is_none() && base != page {
                s.bases.insert(page.clone(), base.clone());
            }
        }
        // Not here, and not later either if it goes to a window with scripts.
        if !self.allowed(|a| a.scripts) {
            self.s.borrow_mut().started.insert(n);
            return None;
        }
        let map = ty == "importmap";
        // It can become one that runs later.
        if !map && !module && !classic {
            return None;
        }
        self.s.borrow_mut().started.insert(n);
        if classic && nomodule {
            return None;
        }
        // There are none in files, and the text next to an address would get past the policy.
        if map && src.is_some() {
            self.log("error", "An import map has to be in the page itself, not in a file".into());
            self.doc.borrow_mut().sheet_events.push((n, false));
            return None;
        }
        // Whoever has slipped something into the page has no nonce for it, and nobody has written down its sum.
        if src.is_none() && !self.doc.borrow_mut().may_inline(Dir::ScriptElem, n, by_parser, &text) {
            self.log("error", format!("The Content Security Policy of the page does not allow this script: {:.80}", text.trim()));
            return None;
        }
        if map {
            self.import_map(&text, &base);
            return None;
        }
        // Pages of extensions only run files of the extension, as Chrome's own rules for them say.
        if super::ext::at_home(self) && !matches!(&full, Some(Some(u)) if self.trusts(u)) {
            self.log("error", format!("Pages of extensions only run scripts that are files of the extension, not {}", if let Some(Some(u)) = &full { u } else { "scripts that are part of the page" }));
            return None;
        }
        if by_parser {
            self.s.borrow_mut().parser_scripts.insert(n);
        }
        let dynamic = !by_parser && self.dyn_script(n);
        let trust = self.doc.borrow().trust(n, by_parser);
        if let Some(Some(u)) = &full {
            if !self.may_run(u, &trust) {
                self.log("error", format!("The Content Security Policy of the page does not allow the script {u:.300}"));
                self.doc.borrow_mut().sheet_events.push((n, false));
                return None;
            }
        }
        let (what, file) = match (full, module) {
            (Some(None), _) => {
                self.log("error", "Invalid script URL".into());
                self.doc.borrow_mut().sheet_events.push((n, false));
                return None;
            }
            (Some(Some(u)), true) => (What::Module { url: u, inline: None }, true),
            (Some(Some(u)), false) => (What::File(u, trust.sums.as_str().into()), true),
            (None, true) => {
                let mut s = self.s.borrow_mut();
                s.inline_no += 1;
                let (name, at) = (format!("{page}#inline{}", s.inline_no), s.places.remove(&n));
                if let Some(at) = at {
                    s.module_places.insert(name.clone(), at);
                }
                (What::Module { url: name, inline: Some(Arc::new(text)) }, true)
            }
            (None, false) => (What::Inline(text.into()), false),
        };
        let order = if is_async && file || dynamic && file {
            Order::Async
        } else if !by_parser {
            Order::Ordered
        } else if module || defer && file {
            Order::Defer
        } else {
            Order::Block
        };
        match &what {
            What::File(u, _) => self.get_src(u, false, &trust),
            What::Module { url, inline: None } => {
                self.get_src(url, true, &trust);
                self.graph_ready(url);
            }
            What::Module { url, inline: Some(t) } => {
                let deps = self.needs(&modules::imports(t), &base);
                self.s.borrow_mut().trust.insert(url.clone(), trust);
                self.s.borrow_mut().src.insert(url.clone(), Src::Ready { text: t.clone(), deps, json: false, module: true, open: true });
                self.graph_ready(url);
            }
            // All of these have the name of the page. One without a nonce takes none from the others.
            What::Inline(_) => {
                let mut s = self.s.borrow_mut();
                if !trust.nonce.is_empty() || !s.trust.contains_key(&page) {
                    s.trust.insert(page, trust);
                }
            }
            _ => {}
        }
        Some(Job { node: n, order, what })
    }

    fn import_map(&self, text: &str, base: &str) {
        let Some(b) = Url::parse(base) else { return };
        if !self.s.borrow_mut().imports.add(text, &b) {
            return;
        }
        // Modules that arrived earlier may now need other files.
        let l: Vec<(String, Arc<String>)> = self.s.borrow().src.iter().filter_map(|(k, s)| match s {
            Src::Ready { text, deps, .. } if !deps.is_empty() => Some((k.clone(), text.clone())),
            _ => None,
        }).collect();
        for (k, t) in l {
            let new = self.needs(&modules::imports(&t), &self.base_of(&k));
            if let Some(Src::Ready { deps, .. }) = self.s.borrow_mut().src.get_mut(&k) {
                *deps = new;
            }
        }
    }
    /// How many rules import maps have given for names, addresses and parts of the site.
    pub fn import_rules(&self) -> (usize, usize, usize) {
        self.s.borrow().imports.count()
    }

    fn job_ready(&self, j: &What) -> bool {
        match j {
            What::Inline(_) => true,
            What::File(u, _) => !matches!(self.s.borrow().src.get(u), Some(Src::Loading)),
            What::Module { url, .. } | What::Import(_, url) => self.graph_ready(url),
        }
    }
    /// Whether the parser does not wait for a script or a style sheet.
    fn parses_on(&self) -> bool {
        let next = self.s.borrow().jobs.iter().find(|j| j.order == Order::Block).map(|j| j.what.clone());
        next.is_none_or(|j| self.job_ready(&j) && !self.doc.borrow().sheets_pending())
    }
    /// Takes the first ready job of the given order; `strict` only looks at the queue's head.
    fn take_job(&self, order: Order, strict: bool) -> Option<Job> {
        let l: Vec<(usize, What)> = self.s.borrow().jobs.iter().enumerate().filter(|(_, j)| j.order == order).map(|(i, j)| (i, j.what.clone())).collect();
        for (i, w) in l {
            if self.job_ready(&w) {
                return Some(self.s.borrow_mut().jobs.remove(i));
            }
            if strict {
                return None;
            }
        }
        None
    }
    /// Whether the next thing in the text of the page is a script that can run at once.
    pub fn goes_on(&self) -> bool {
        let next = self.s.borrow().jobs.iter().find(|j| j.order == Order::Block).map(|j| j.what.clone());
        self.s.borrow().ready == 0 && !self.doc.borrow().sheets_pending() && next.is_some_and(|w| self.job_ready(&w))
    }
    fn has_job(&self, order: Order) -> bool {
        self.s.borrow().jobs.iter().any(|j| j.order == order && !matches!(j.what, What::Import(..)))
    }

    /// Elements with an id are also global variables, and forms and pictures with a name.
    pub fn name_ids(&self, cx: &Ctx) {
        if self.doc.borrow().d.new_ids.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.doc.borrow_mut().d.new_ids);
        let ids: Vec<&str> = ids.iter().map(|a| a.as_str()).filter(|a| a.len() < 40 && a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')).collect();
        if !ids.is_empty() {
            call::<_, ()>(cx, self, "named", (ids,));
        }
    }

    fn run_job(&self, cx: &Ctx, j: Job) {
        let name = match &j.what {
            What::Inline(_) => "inline script".into(),
            What::File(u, _) | What::Module { url: u, .. } | What::Import(_, u) => u.clone(),
        };
        timed(name, || self.run_job_now(cx, j))
    }
    fn run_job_now(&self, cx: &Ctx, j: Job) {
        self.arm();
        if !matches!(j.what, What::Module { .. }) {
            self.name_ids(cx);
        }
        match j.what {
            What::Inline(t) => {
                self.eval_inline(cx, &t, j.node);
            }
            What::File(u, sums) => {
                let e = {
                    let s = &mut *self.s.borrow_mut();
                    // The page may have the same file twice.
                    let again = s.jobs.iter().any(|j| matches!(&j.what, What::File(f, _) if *f == u));
                    match s.src.get(&u) {
                        // It stays for the module that has asked for it once more.
                        Some(Src::Again { text, .. }) => Some(text.clone()),
                        Some(Src::Ready { text, .. }) if again => Some(text.clone()),
                        Some(_) if again => None,
                        _ => s.src.remove(&u).and_then(|e| if let Src::Ready { text, .. } = e { Some(text) } else { None }),
                    }
                };
                let sound = e.as_ref().is_none_or(|t| self.sound(&u, &sums, t));
                if !sound {
                    self.log("error", format!("Failed to load script {u}: the file is not the one that `integrity` stands for"));
                }
                match e.filter(|_| sound) {
                    Some(text) => {
                        self.eval(cx, &text, &u, j.node);
                        fire(cx, self, j.node as i64, "Event", "load", false, false, None);
                    }
                    _ => {
                        fire(cx, self, j.node as i64, "Event", "error", false, false, None);
                    }
                }
            }
            What::Module { url, inline } => {
                if self.graph(&url).1 {
                    fire(cx, self, j.node as i64, "Event", "error", false, false, None);
                } else {
                    let node = if inline.is_some() { 0 } else { j.node };
                    match self.import(cx, &url) {
                        Ok(p) => {
                            call::<_, ()>(cx, self, "moduleDone", (p, node));
                        }
                        Err(e) => self.log("error", e),
                    }
                }
            }
            What::Import(id, url) => {
                let cx = &self.worlds.whose(cx, id);
                // From here on a worker goes by its own policy.
                self.doc.borrow_mut().outside = None;
                let none = Value::new_null(cx.clone());
                if self.graph(&url).1 {
                    call::<_, ()>(cx, self, "imported", (id, none, format!("Failed to fetch dynamically imported module: {url}")));
                } else {
                    match self.import(cx, &url) {
                        Ok(p) => call::<_, ()>(cx, self, "imported", (id, p.into_value(), none)),
                        Err(e) => call::<_, ()>(cx, self, "imported", (id, none, e)),
                    };
                }
            }
        }
        js::checkpoint(cx, self);
    }
    fn import<'js>(&self, cx: &Ctx<'js>, url: &str) -> Result<Promise<'js>, String> {
        self.s.borrow_mut().module = true;
        let r = Module::import(cx, url).map_err(|e| js::error_text(cx, e));
        self.s.borrow_mut().module = false;
        r
    }

    /// A script without a file: it is in the page itself, or a script has made it.
    fn eval_inline(&self, cx: &Ctx, text: &str, node: NodeId) {
        let name = self.doc.borrow().url.to_string();
        let at = self.s.borrow_mut().places.remove(&node);
        js::starts_at(cx, None, at.unwrap_or((1, 1)), at.is_none());
        self.eval(cx, text, &name, node);
    }
    fn eval(&self, cx: &Ctx, text: &str, name: &str, node: NodeId) {
        let (old, left) = {
            let mut s = self.s.borrow_mut();
            // Where `document.write()` puts something is up to the scripts that the parser has come across.
            let left = if s.parser_scripts.contains(&node) { s.parser.as_mut().map(|p| p.script_starts()) } else { None };
            (std::mem::replace(&mut s.cur_script, node), left)
        };
        {
            // Whoever has put it there, what it does is the page's own doing.
            let _page = super::bind::acting(0);
            js::eval(cx, self, text, name);
        }
        let mut s = self.s.borrow_mut();
        s.cur_script = old;
        if let (Some(p), Some(n)) = (&mut s.parser, left) {
            p.script_ends(n);
        }
        drop(s);
        if !self.nested.get() {
            js::checkpoint(cx, self);
        }
    }

    /// `document.open()` when the page is there already empties it, for `write()` to make a new one.
    pub fn open(&self) -> bool {
        if self.s.borrow().parser.is_some() {
            return false;
        }
        self.empty();
        {
            let mut d = self.doc.borrow_mut();
            (d.early, d.d.quirks, d.d.thin) = (None, false, false);
        }
        let mut s = self.s.borrow_mut();
        (s.parser, s.ready, s.written, s.opened) = (Some(Parser::new(String::new()).with_shades().open()), 0, true, true);
        true
    }
    fn empty(&self) {
        let l: Vec<NodeId> = { let d = self.doc.borrow(); d.d.children(d.d.root).collect() };
        for c in l {
            js::before_remove(self, c);
            self.doc.borrow_mut().d.detach(c);
        }
        self.s.borrow_mut().jobs.retain(|j| matches!(j.what, What::Import(..)));
    }
    /// Another document comes in the place of this one, which has only been a stand-in. The nodes that scripts still have
    /// of it stay what they are, so the new one goes on with its tree.
    pub fn turn(&self, mut new: Doc) {
        self.empty();
        *self.asker.lock().unwrap() = Some(new.site());
        let mut d = self.doc.borrow_mut();
        std::mem::swap(&mut new.d, &mut d.d);
        let (t, was) = (&mut new.d, &d.d);
        (t.quirks, t.thin, t.relayout, t.full_restyle, t.no_scroll, t.aside) = (was.quirks, was.thin, true, true, was.no_scroll, was.aside);
        (t.focus, t.target, t.sel) = (0, 0, Default::default());
        t.hover.clear();
        t.active.clear();
        *d = new;
        let mut s = self.s.borrow_mut();
        (s.ready, s.written, s.opened, s.auto) = (0, false, false, 0);
        self.clock.turn(&d.tally);
        // Whom the policy of the page before has trusted does not matter to this one.
        (s.imports, s.bases, s.trust, s.barred, s.src, s.sums) = Default::default();
        s.jobs.clear();
        self.stages.set(Default::default());
        self.shown.set(false);
        *self.ui.borrow_mut() = Default::default();
    }
    /// An empty frame is there at once, as in other browsers. Its thread only comes to that a little later, and the page
    /// around it may ask before.
    pub fn ready_state(&self) -> &'static str {
        let s = self.s.borrow();
        if s.blank && !s.opened { "complete" } else { ["loading", "interactive", "interactive", "complete"][s.ready as usize] }
    }
    /// `document.close()`: nothing more is going to be written.
    pub fn close_text(&self) {
        let mut s = self.s.borrow_mut();
        if std::mem::take(&mut s.written) {
            if let Some(p) = &mut s.parser {
                p.push("", true);
            }
        }
    }
    /// The parser could go on although nothing has arrived.
    pub fn waits(&self) -> bool {
        self.s.borrow().parser.as_ref().is_some_and(|p| !p.is_open()) && !self.has_job(Order::Block)
    }

    /// Asks for the scripts and data that links want to have in advance.
    pub fn get_ahead(&self) {
        let l = std::mem::take(&mut self.doc.borrow_mut().pre);
        for p in l {
            match p {
                Pre::Script(n, u, module, t) if self.allowed(|a| a.scripts) => {
                    self.by_link.set(!module);
                    self.idly(&u, |h| h.want_src(&u, module, &t));
                    self.by_link.set(false);
                    self.s.borrow_mut().links.push((n, u));
                }
                Pre::Script(..) => {}
                Pre::Fetch(n, u, cross) => super::fetch::ahead(self, n, u, cross),
            }
        }
    }
    /// Asks for a script that the page does not have to wait for, unless something else wants it.
    fn idly(&self, url: &str, ask: impl FnOnce(&Host)) {
        let new = !self.s.borrow().src.contains_key(url) || self.doc.borrow().idle.contains(url);
        ask(self);
        if new {
            self.doc.borrow_mut().idle.insert(url.into());
        }
    }
    /// Tells links that the scripts are there.
    fn told_ahead(&self) {
        let State { links, src, .. } = &mut *self.s.borrow_mut();
        if links.is_empty() {
            return;
        }
        let mut told = vec![];
        links.retain(|(n, u)| {
            let ok = match src.get(u) {
                Some(Src::Loading | Src::Again { lost: false, .. }) => return true,
                s => matches!(s, Some(Src::Ready { .. } | Src::Declared { .. })),
            };
            told.push((*n, ok));
            false
        });
        self.doc.borrow_mut().sheet_events.extend(told);
    }

    /// `document.write()`: whatever is complete of it becomes part of the page at once. False if the page
    /// has to be opened first.
    pub fn write(&self, cx: &Ctx, text: &str) -> bool {
        // Whoever writes, the scripts in there are those of the page.
        let cx = &self.worlds.at(cx, 0);
        {
            let (mut s, d) = (self.s.borrow_mut(), self.doc.borrow());
            let has = |k: &str| d.d.attr(s.cur_script, k).is_some();
            // Files that the parser does not wait for could write anywhere, so they cannot.
            if s.module || has("src") && (has("async") || has("defer") || !s.parser_scripts.contains(&s.cur_script)) {
                return true;
            }
            s.epoch += 1;
            let Some(p) = &mut s.parser else { return false };
            p.write(text);
        }
        // The parser goes on when the script has arrived that it waits for.
        while !self.has_job(Order::Block) {
            let Some(mut p) = self.s.borrow_mut().parser.take() else { break };
            let (step, fresh, news) = {
                let mut d = self.doc.borrow_mut();
                d.d.fresh.clear();
                d.d.news = self.heard().then(Vec::new);
                (p.run_written(&mut d.d), std::mem::take(&mut d.d.fresh), d.d.news.take())
            };
            {
                let mut s = self.s.borrow_mut();
                s.epoch += 1;
                s.parser = Some(p);
            }
            self.adopt(cx, fresh);
            self.tell(cx, news);
            let Step::Script(n) = step else { break };
            self.note_place(n);
            let Some(j) = self.prepare_parsed(cx, n) else { continue };
            match &j.what {
                What::Inline(t) if j.order == Order::Block && !self.doc.borrow().sheets_pending() => {
                    self.name_ids(cx);
                    let was = self.nested.replace(true);
                    self.eval_inline(cx, t, n);
                    self.nested.set(was);
                }
                _ => self.s.borrow_mut().jobs.push(j),
            }
        }
        true
    }

    /// Scripts that were just inserted by script.
    /// What an inline script says that has just come into the page, if its policy wants to know who has written that.
    /// It is an error if nobody has that the page trusts.
    fn trusted_text(&self, cx: &Ctx, n: NodeId, by: u32) -> Result<Option<String>, ()> {
        let text = {
            let d = self.doc.borrow();
            if by != 0 || d.csp.strict() == 0 || !d.d.connected(n) || d.script_src(n).is_some() || self.is_started(n) {
                return Ok(None);
            }
            d.d.text_content(n)
        };
        js::call::<_, Option<String>>(cx, self, "scriptText", (n, text)).flatten().map(Some).ok_or(())
    }
    pub fn run_inserted(&self, cx: &Ctx) {
        let l = std::mem::take(&mut self.s.borrow_mut().inserted);
        // Whoever puts a script into the page, it is one of the page.
        let cx = &self.worlds.at(cx, 0);
        for (n, by) in l {
            if self.doc.borrow().d.tag(n) == "iframe" {
                if self.doc.borrow().d.connected(n) && super::frames::empty(&self.doc.borrow(), n) {
                    self.frames.borrow_mut().told.insert(n);
                    call::<_, ()>(cx, self, "framed", (n,));
                }
                continue;
            }
            let text = match self.trusted_text(cx, n, by) {
                Ok(t) => t,
                Err(()) => continue,
            };
            let j = {
                let _by = super::bind::acting(by);
                self.prepare(n, false, text)
            };
            let Some(j) = j else { continue };
            if let What::Inline(t) = &j.what {
                let was = self.nested.replace(true);
                self.eval_inline(cx, t, n);
                self.nested.set(was);
            } else {
                self.s.borrow_mut().jobs.push(j);
            }
        }
    }

    // ---------------------------------------------------------------- parsing and loading

    /// Looks ahead for files that will be needed while the parser waits.
    fn look_ahead(&self) {
        let Some(at) = self.s.borrow().parser.as_ref().map(|p| p.at()) else { return };
        let Some(l) = self.doc.borrow().early.as_ref().map(|e| e.scripts(at)) else { return };
        // The files may arrive before the parser gets to the map. Policies go for what comes after them.
        let first = self.doc.borrow().csp.get();
        let mut c = first.clone();
        for f in &l {
            match f {
                Found::Map(t, base, nonce) => {
                    if !c.stops(&c.inline(Dir::ScriptElem, Some(nonce.as_str()).filter(|k| !k.is_empty()), true, t)) {
                        self.import_map(t, &base.to_string());
                    }
                }
                Found::Rules(t, own) => c.meta(t, own),
                Found::Script(..) | Found::Ahead(..) => {}
            }
        }
        c = first;
        for f in l {
            match f {
                Found::Map(..) => {}
                Found::Rules(t, own) => c.meta(&t, &own),
                // Whether it may run is asked when it is its turn, and nobody hears of it before.
                Found::Script(..) | Found::Ahead(..) => {
                    let (u, module, t, idle) = match f {
                        Found::Script(u, module, t) => (u, module, t, false),
                        Found::Ahead(u, t) => (u, true, t, true),
                        _ => continue,
                    };
                    if Url::parse(&u).is_some_and(|u| !c.stops(&c.request(Dir::ScriptElem, &u, false, &t))) {
                        if idle { self.idly(&u, |h| h.get_src(&u, module, &t)) } else { self.get_src(&u, module, &t) }
                    }
                }
            }
        }
    }

    /// The page has been left: nothing of it goes on, even if it has not been taken apart yet.
    pub fn close(&self) {
        super::ext::close(self);
        self.workers.borrow_mut().clear();
        self.sockets.borrow_mut().clear();
        self.peers.close();
        self.streams.close();
        self.idb.close();
        self.own.close();
        self.frames.borrow_mut().kids.clear();
        self.s.borrow_mut().players.clear();
        crate::media::webaudio::close_host_key(self as *const Self as usize);
    }

    /// Whether the text that has arrived so far has nothing to show.
    pub fn blank(&self, d: &Doc) -> bool {
        if !self.s.borrow().parser.as_ref().is_some_and(|p| p.is_open()) {
            return false;
        }
        let (body, mut n) = (d.d.body(), d.d.body());
        while n != 0 {
            let skip = match &d.d.n(n).data {
                Data::Text(t) if !t.trim().is_empty() => return false,
                Data::Element(e) => match e.tag.as_str() {
                    "img" | "svg" | "canvas" | "video" | "input" | "iframe" => return false,
                    t => matches!(t, "script" | "style" | "noscript" | "template"),
                },
                _ => false,
            };
            n = if skip { d.d.next_skip(n, body) } else { d.d.next_in(n, body) };
        }
        true
    }

    /// More of the text of the page has arrived.
    pub fn more_text(&self) {
        let Some((t, last)) = self.doc.borrow().early.as_ref().map(|e| e.take()) else { return };
        if let Some(p) = self.s.borrow_mut().parser.as_mut().filter(|p| p.is_open()) {
            p.push(&t, last);
        }
    }
    /// The user does not want to wait for the rest of it.
    pub fn no_more_text(&self) {
        if let Some(p) = &mut self.s.borrow_mut().parser {
            p.push("", true);
        }
    }

    /// Runs the parser and ready scripts for a while. Returns true if there is more to do right away.
    pub fn progress(&self, cx: &Ctx) -> bool {
        // What the scripts of a document say while it is being read arrives after its `load` event, if nothing comes in
        // between that it has to wait for: whoever has made the frame may only begin to listen then, as in other browsers.
        let reading = |h: &Host| h.s.borrow().ready < 3;
        if reading(self) && self.post.borrow().is_none() {
            *self.post.borrow_mut() = Some((Instant::now(), vec![]));
        }
        let more = self.steps(cx);
        // The end of the text may still be on its way.
        let text = || self.s.borrow().parser.as_ref().is_some_and(|p| p.is_open()) && !self.has_job(Order::Block);
        let wait = (more || text()) && reading(self) && self.post.borrow().as_ref().is_some_and(|p| p.0.elapsed() < HELD);
        if let Some((_, l)) = self.post.borrow_mut().take_if(|_| !wait) {
            l.into_iter().for_each(|(id, m)| super::frames::post(id, m));
        }
        more
    }
    /// When messages have to go that wait for the end of the document.
    pub fn post_due(&self) -> Option<Duration> {
        self.post.borrow().as_ref().filter(|p| !p.1.is_empty()).map(|p| HELD.saturating_sub(p.0.elapsed()))
    }
    fn steps(&self, cx: &Ctx) -> bool {
        let t0 = Instant::now();
        // Whether all text that has arrived is read.
        let mut dry = false;
        loop {
            if self.stop.load(Ordering::Relaxed) || self.s.borrow().nav.is_some() && self.s.borrow().ready >= 2 {
                return false;
            }
            if t0.elapsed() > Duration::from_millis(25) {
                return true;
            }
            {
                // They have worlds of their own, so whoever has called this runs them.
                let mut e = self.ext.borrow_mut();
                e.look();
                if e.waits() {
                    return true;
                }
            }
            // Whatever can be seen without the remaining scripts is shown before they run.
            if !self.shown.get() && (self.s.borrow().ready > 0 || self.has_job(Order::Block)) {
                let d = self.doc.borrow();
                if d.d.body() != 0 && !d.sheets_pending() && !self.blank(&d) {
                    self.shown.set(true);
                    return true;
                }
            }
            let ready = self.s.borrow().ready;
            // Scripts that can run at any time often expect a `<body>`, so they let the parser come that far if nothing is in
            // its way.
            let first = ready == 0 && !dry && self.s.borrow().parser.is_some() && self.doc.borrow().d.body() == 0 && self.parses_on();
            if let Some(j) = if first { None } else { self.take_job(Order::Async, false).or_else(|| self.take_job(Order::Ordered, true)) } {
                self.run_job(cx, j);
                continue;
            }
            if ready == 0 {
                if self.has_job(Order::Block) {
                    self.look_ahead();
                    if self.doc.borrow().sheets_pending() {
                        return false;
                    }
                    let Some(j) = self.take_job(Order::Block, true) else { return false };
                    self.run_job(cx, j);
                    continue;
                }
                let parser = self.s.borrow_mut().parser.take();
                if let Some(mut p) = parser {
                    let mut d = self.doc.borrow_mut();
                    d.d.fresh.clear();
                    d.d.news = self.heard().then(Vec::new);
                    let step = timed("parse page", || p.run(&mut d.d));
                    let (fresh, news) = (std::mem::take(&mut d.d.fresh), d.d.news.take());
                    drop(d);
                    self.s.borrow_mut().epoch += 1;
                    let done = matches!(step, Step::Done);
                    if !done {
                        self.s.borrow_mut().parser = Some(p);
                    }
                    timed("adopt", || self.adopt(cx, fresh));
                    self.tell(cx, news);
                    if matches!(step, Step::More) {
                        if first {
                            dry = true;
                            continue;
                        }
                        return false;
                    }
                    if let Step::Script(n) = step {
                        self.note_place(n);
                        if let Some(j) = self.prepare_parsed(cx, n) {
                            self.s.borrow_mut().jobs.push(j);
                        }
                    }
                    if done || matches!(step, Step::Root) {
                        self.ext.borrow_mut().reach(At::Start);
                    }
                    if done {
                        self.s.borrow_mut().epoch += 1;
                        self.s.borrow_mut().ready = 1;
                        self.stage(0);
                        fire(cx, self, self.root(), "Event", "readystatechange", false, false, None);
                    }
                    continue;
                }
                return false;
            }
            if ready == 1 {
                if self.has_job(Order::Defer) {
                    if self.doc.borrow().sheets_pending() {
                        return false;
                    }
                    let Some(j) = self.take_job(Order::Defer, true) else { return false };
                    self.run_job(cx, j);
                    continue;
                }
                self.s.borrow_mut().ready = 2;
                self.arm();
                self.go_to_fragment();
                self.mark("DOMContentLoaded");
                self.stage(1);
                fire(cx, self, self.root(), "Event", "DOMContentLoaded", true, false, None);
                self.stage(2);
                self.ext.borrow_mut().reach(At::End);
                continue;
            }
            if ready == 2 && !self.doc.borrow().busy() && !self.has_job(Order::Async) && !self.has_job(Order::Ordered) && !super::frames::busy(self) {
                self.s.borrow_mut().ready = 3;
                self.mark("load");
                self.stage(3);
                self.doc.borrow().early.iter().for_each(|e| e.end());
                self.arm();
                fire(cx, self, self.root(), "Event", "readystatechange", false, false, None);
                self.stage(4);
                fire(cx, self, -1, "Event", "load", false, false, None);
                self.stage(5);
                if let Ok(o) = Object::new(cx.clone()) {
                    let _ = o.set("persisted", false);
                    fire(cx, self, -1, "PageTransitionEvent", "pageshow", false, false, Some(o));
                }
                self.go_to_fragment();
                self.s.borrow_mut().fragment = false;
                self.ext.borrow_mut().reach(At::Idle);
                if let Some(w) = self.within.as_ref().filter(|w| w.told.swap(false, Ordering::SeqCst)) {
                    w.known.store(!self.s.borrow().opened && self.doc.borrow().url.to_string() == "about:blank", Ordering::SeqCst);
                }
                self.send(Out::Loading(false));
                continue;
            }
            if ready == 3 && self.allowed(|a| a.scripts) {
                let new = self.doc.borrow_mut().refresh.as_mut().and_then(|r| (!std::mem::replace(&mut r.2, true)).then(|| (r.0 * 1000., r.1.clone())));
                if let Some(r) = new {
                    call::<_, ()>(cx, self, "refresh", r);
                }
            }
            return false;
        }
    }
    fn stage(&self, k: usize) {
        let mut l = self.stages.get();
        l[k] = self.now();
        self.stages.set(l);
    }
    fn mark(&self, what: &str) {
        if self.within.is_none() && !self.privileged {
            crate::util::mark(|| what.into());
        }
    }
    fn go_to_fragment(&self) {
        if self.s.borrow().fragment && self.ui.borrow().last_input.is_none() {
            let mut d = self.doc.borrow_mut();
            let u = d.url.clone();
            super::tab::scroll_to_fragment(&mut d, &u, false);
        }
    }
    fn root(&self) -> i64 {
        self.doc.borrow().d.root as i64
    }

    /// Whether script observes anything, in this world or another.
    fn heard(&self) -> bool {
        !self.observed.borrow().is_empty() || !self.worlds.askers(0).is_empty()
    }
    /// Tells those who observe the page what the parser has done to it. As in other browsers they hear
    /// of a script before it runs, and can still take it away.
    fn tell(&self, cx: &Ctx, news: Option<Vec<News>>) {
        let Some(l) = news.filter(|l| !l.is_empty()) else { return };
        let l: Vec<u32> = l.iter().flat_map(|n| [n.parent, n.node, n.came as u32, n.prev, n.next]).collect();
        if call::<_, bool>(cx, self, "news", (l,)) == Some(true) && !self.nested.get() {
            js::checkpoint(cx, self);
        }
    }

    /// Takes note of the shadow trees that no script has made, if there are new ones.
    pub fn shaded(&self) -> bool {
        let mut d = self.doc.borrow_mut();
        let l = std::mem::take(&mut d.d.new_shades);
        for s in &l {
            self.worlds.close(*s, d.d.shades.get(s).is_some_and(|h| h & crate::dom::shade::CLOSED != 0));
        }
        d.sheets_dirty |= !l.is_empty();
        !l.is_empty()
    }
    /// Resources, inline handlers and custom elements among freshly parsed nodes.
    pub fn adopt(&self, cx: &Ctx, fresh: Vec<NodeId>) {
        if self.shaded() {
            call::<_, ()>(cx, self, "shadowed", ());
        }
        let (mut on, mut up) = (vec![], vec![]);
        let late = {
            let mut d = self.doc.borrow_mut();
            d.parsing = true;
            let mut late = std::mem::take(&mut d.d.late);
            if !late.is_empty() {
                // All of an element that is new itself is looked at below.
                let new: Vec<NodeId> = fresh.iter().copied().filter(|&n| matches!(d.d.tag(n), "html" | "body")).collect();
                late.retain(|l| !new.contains(&l.0));
            }
            for n in fresh {
                let Some(e) = d.d.el(n) else { continue };
                if e.attrs.iter().any(|a| a.0.as_str().starts_with("on")) {
                    on.push(n);
                }
                if d.d.is_custom(e) {
                    up.push(n);
                }
                let has = |k: &str| e.attrs.iter().any(|a| a.0.as_str() == k);
                let (style, nonce) = (has("style"), has("nonce"));
                if e.attrs.iter().any(|a| a.0.as_str() == "autofocus") && self.s.borrow().auto == 0 {
                    self.s.borrow_mut().auto = n;
                }
                if style {
                    d.judge_style(n, true);
                }
                d.discover_one(n);
                if nonce && d.csp.get().hides() {
                    d.hide_nonce(n);
                }
            }
            for (n, k) in &late {
                match k.as_str() {
                    "style" => d.judge_style(*n, true),
                    "nonce" if d.csp.get().hides() => d.hide_nonce(*n),
                    _ => {}
                }
            }
            d.parsing = false;
            late.into_iter().filter(|l| l.1.as_str().starts_with("on")).collect::<Vec<_>>()
        };
        self.get_ahead();
        if self.allowed(|a| a.scripts) {
            if !on.is_empty() {
                call::<_, ()>(cx, self, "handlers", (on,));
            }
            if !late.is_empty() {
                call::<_, ()>(cx, self, "handlersIn", (late.into_iter().map(|(n, k)| List((n, k.as_str()))).collect::<Vec<_>>(), false));
            }
        } else {
            let mut d = self.doc.borrow_mut();
            on.into_iter().chain(late.into_iter().map(|l| l.0)).for_each(|n| d.judge_handlers(n, true));
        }
        if !up.is_empty() {
            call::<_, ()>(cx, self, "upgrade", (up,));
        }
    }

    /// Whether scripts have not heard yet that something else is selected.
    pub fn chose(&self) -> bool {
        self.chosen.get() != self.doc.borrow().d.sel
    }
    fn tell_chosen(&self, cx: &Ctx) {
        let sel = self.doc.borrow().d.sel;
        if self.chosen.replace(sel) != sel {
            fire(cx, self, self.root(), "Event", "selectionchange", false, false, None);
            self.chosen_again.set(self.chose());
        }
    }
    /// Image and stylesheet load events, animation and scroll events collected by the document.
    pub fn deliver(&self, cx: &Ctx) {
        self.tell_breaches(cx);
        self.get_ahead();
        self.told_ahead();
        let (i, s, m) = {
            let mut d = self.doc.borrow_mut();
            (std::mem::take(&mut d.img_events), std::mem::take(&mut d.sheet_events), std::mem::take(&mut d.media))
        };
        if !m.is_empty() {
            call::<_, ()>(cx, self, "mediaLoad", (m,));
            js::checkpoint(cx, self);
        }
        self.tell_chosen(cx);
        for (n, ok) in i.into_iter().chain(s) {
            if self.doc.borrow().d.el(n).is_some() {
                fire(cx, self, n as i64, "Event", if ok { "load" } else { "error" }, false, false, None);
            }
        }
    }

    /// Whether something has gone against the policy of the page that its scripts have not heard of.
    pub fn breached(&self) -> bool {
        !self.doc.borrow().breaches.is_empty()
    }
    /// `securitypolicyviolation`, at the element that it is about or else at the document.
    pub fn tell_breaches(&self, cx: &Ctx) {
        let (l, doc, status) = {
            let mut d = self.doc.borrow_mut();
            for (c, l, blocked) in d.csp.news() {
                d.broken(&c, &l, 0, &blocked, "");
            }
            (std::mem::take(&mut d.breaches), csp::told_as(&d.url), d.status)
        };
        for b in l {
            self.arm();
            let how = if b.quiet { "would not allow" } else { "does not allow" };
            self.log(if b.quiet { "warn" } else { "error" }, format!("The Content Security Policy of the page {how} {:.300} ({}): {:.300}", b.blocked, b.dir, b.policy));
            let n = if b.node != 0 && self.doc.borrow().d.connected(b.node) { b.node } else { 0 };
            call::<_, ()>(cx, self, "breach", (n, vec![doc.clone(), b.blocked, b.dir.into(), b.policy.to_string(), b.sample, b.at.0], b.quiet, status, b.at.1, b.at.2));
            js::checkpoint(cx, self);
        }
    }

    /// Those of the trees that nobody has any more, not in this world nor in one of those after it.
    fn loose(&self, cx: &Ctx, world: u32, l: &[NodeId]) -> Option<Vec<NodeId>> {
        let Some(h) = super::bind::home(cx.as_raw().as_ptr()).map(|x| x.h.clone()) else { return Some(vec![]) };
        let next = self.worlds.list().into_iter().map(|w| w.no).find(|w| *w > world);
        let (roots, others) = (l.to_vec(), Rc::new(RefCell::new(None)));
        let o = others.clone();
        // All worlds let go of their trees before one garbage collection for all of them.
        let gc = rquickjs::Function::new(cx.clone(), move |c: Ctx| match next {
            Some(w) => *o.borrow_mut() = Some(h.loose(&h.worlds.at(&c, w), w, &roots)),
            None => c.run_gc(),
        }).ok()?;
        let mut dead = call::<_, Vec<u32>>(cx, self, "sweep", (l.to_vec(), gc))?;
        if let Some(o) = others.take() {
            let o = o.unwrap_or_default();
            dead.retain(|n| o.contains(n));
        }
        Some(dead)
    }
    /// Frees detached trees that script can no longer reach. Returns whether that included a
    /// garbage collection.
    pub fn sweep(&self, cx: &Ctx) -> bool {
        // The parser still has elements open that script may have taken out of the page.
        if self.s.borrow().parser.is_some() || self.s.borrow().ready != 3 {
            return false;
        }
        let mut l = std::mem::take(&mut self.s.borrow_mut().orphans);
        l.sort_unstable();
        l.dedup();
        let mut later = vec![];
        {
            let d = self.doc.borrow();
            let s = self.s.borrow();
            // Pictures that are on their way still tell of it, and what plays is heard, whoever has them.
            let mut busy: Vec<NodeId> = d.imgs.coming().chain(d.img_events.iter().map(|e| e.0)).chain(s.players.iter().filter(|p| p.1.player.lock().playing()).map(|p| *p.0)).collect();
            busy.iter_mut().for_each(|n| *n = d.d.root_of(*n, true));
            let left: Vec<NodeId> = l.extract_if(.., |n| busy.contains(n)).collect();
            later.extend(left);
            l.retain(|&n| d.d.n(n).parent == 0 && n != d.d.root && matches!(d.d.n(n).data, Data::Element(_) | Data::Text(_) | Data::Comment(_) | Data::Doctype(_) | Data::Fragment | Data::Document) && !s.jobs.iter().any(|j| j.node != 0 && d.d.root_of(j.node, true) == n));
        }
        // A document of a script stays as long as there are nodes that belong to it.
        let homes: HashSet<u32> = self.doc.borrow().d.homes.values().copied().collect();
        let held = l.extract_if(.., |n| homes.contains(n)).collect::<Vec<_>>();
        self.s.borrow_mut().orphans.extend(held.into_iter().chain(later));
        if l.is_empty() {
            return false;
        }
        let Some(dead) = self.loose(cx, 0, &l) else { return true };
        let set: HashSet<u32> = dead.iter().copied().collect();
        let mut d = self.doc.borrow_mut();
        let mut s = self.s.borrow_mut();
        for r in dead {
            let mut st = vec![r];
            while let Some(n) = st.pop() {
                s.started.remove(&n);
                s.force_sync.remove(&n);
                s.parser_scripts.remove(&n);
                s.places.remove(&n);
                s.canvases.remove(&n);
                super::webgl::drop_node(n);
                s.players.remove(&n);
                st.extend(d.d.children(n));
                st.extend(d.d.el(n).into_iter().flat_map(|e| [e.shadow, e.content]).filter(|s| *s != 0));
            }
            d.free(r);
        }
        s.orphans.extend(l.into_iter().filter(|n| !set.contains(n)));
        d.gc_images();
        true
    }
}
