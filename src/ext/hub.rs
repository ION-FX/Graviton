//! What extensions may ask the browser for, and how their parts reach each other. This is on the thread of
//! the window. Whatever comes from the process of a tab is checked here, as a page may have taken that over:
//! scripts in web pages can store something and send messages, and everything else is for the extension's own
//! pages and its background script.
use crate::gfx::Bitmap;
use super::area::{self, Area};
use super::face::{Face, Menu};
use super::desk::{Desk, Loaded, Notice, Save};
use super::folder::{self, Files};
use super::manifest::{Manifest, Script};
use super::more::{Aside, Closed, Flow, Idle, Panel};
use super::pattern::Pattern;
use super::store::{self, Agreed, Entry, Live, Shelf, SCHEME};
use super::traffic::{self, Ruled};
use super::user::Users;
use crate::json::{self, Json};
use crate::net::cookies::Jar;
use crate::net::url::Url;
use crate::obj;
use crate::page::ext::{Do as Say, Kind, Shot, Word};
use crate::shell::settings::History;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One end of the line to something of an extension: the number of the page's instance, and its own.
pub type Who = (u32, u32);

/// What extensions can know of a tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    pub id: u32,
    pub inst: u32,
    pub url: String,
    /// The address of what is there now, while `url` may still be on its way. Rights are about this one. It is empty for the
    /// moment in which nobody knows.
    pub here: String,
    pub title: String,
    pub icon: String,
    pub active: bool,
    pub loading: bool,
    pub awake: bool,
    pub heard: bool,
    pub by: Option<u32>,
    pub zoom: f32,
    /// How many documents it has had.
    pub docs: u32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Win {
    pub w: i32,
    pub h: i32,
    pub focused: bool,
    pub state: &'static str,
}
#[derive(Clone, Debug, PartialEq)]
pub enum TabDo {
    Go(String),
    Show,
    Close,
    Reload(bool),
    Step(i32),
    Zoom(f32),
    Sleep,
    Move(usize),
}
/// What the window does for extensions.
pub trait Env {
    fn tabs(&self) -> Vec<Tab>;
    fn window(&self) -> Win;
    fn tell(&mut self, who: Who, text: String);
    /// Runs something in the page of an instance, which answers with `ran`.
    fn inject(&mut self, inst: u32, s: Shot);
    fn open(&mut self, url: &str, show: bool, at: Option<usize>, by: Option<u32>) -> Option<u32>;
    fn act(&mut self, tab: u32, what: TabDo);
    /// Starts a page of an extension that nobody sees, at this address. Returns its instance.
    fn wake(&mut self, url: &str) -> Option<u32>;
    /// Ends it.
    fn rest(&mut self, inst: u32);
    /// `false`: not now, as nobody has asked for it.
    fn pop(&mut self, id: &str, path: &str) -> bool;
    fn note(&mut self, n: Notice);
    fn unnote(&mut self, id: &str, no: &str);
    /// Asks the user whether the extension with this name may do more than before. The answer goes to `granted`.
    fn ask(&mut self, id: &str, name: &str, ticket: u32, wants: Vec<String>);
    fn raise(&mut self);
    fn jar(&mut self, f: &mut dyn FnMut(&mut Jar));
    /// Whether the jar notes what changes, for `Hub::crumbs`.
    fn listen(&mut self, on: bool);
    fn past(&mut self) -> &mut History;
    /// Tabs that have been closed, the latest first.
    fn closed(&mut self) -> &mut Vec<Closed>;
    fn reopen(&mut self, c: Closed);
    /// The address of the search engine, with `%s` for the words.
    fn engine(&self) -> String;
    fn clear(&mut self, cache: bool, cookies: bool, history: bool);
    /// For how long nobody has done anything.
    fn idle(&self) -> Duration;
    /// Opens a page of an extension at the side, or closes what is there.
    fn panel(&mut self, id: &str, path: &str) -> bool;
    /// All that is being saved, or has been since the start.
    fn loads(&self) -> Vec<Loaded>;
    /// Saves something, and returns its number.
    fn save(&mut self, s: Save) -> Option<u32>;
    fn load_do(&mut self, what: &str, no: u32);
    /// The page in front as it is on the screen.
    fn picture(&mut self) -> Option<Arc<Bitmap>>;
    /// Does something that takes a while on the side. What comes of it is the answer to a call.
    fn later(&mut self, who: Who, id: f64, f: Box<dyn FnOnce() -> Json + Send>);
    /// Answers a call with the text in the clipboard.
    fn clip(&mut self, who: Who, id: f64);
    /// Suggestions for the address bar, for the question with this number.
    fn suggest(&mut self, no: u32, l: Json);
    /// The size of the screen in CSS pixels, and how many real ones each of them has.
    fn screen(&self) -> (f64, f64, f64);
}

pub(super) type Res<T> = Result<T, String>;
/// What comes of a call.
pub(super) enum Got {
    Now(Json),
    /// JSON.
    Text(String),
    Later,
}
pub(super) use Got::{Later, Now};
/// For calls that have no answer.
pub(super) const DONE: Res<Got> = Ok(Now(Json::Null));

const DEAD: &str = r#"{"dead":true}"#;
const NOBODY: &str = "Could not establish connection. Receiving end does not exist.";
/// A background script that nobody has needed for so long is ended, as in Chrome.
const IDLE: Duration = Duration::from_secs(30);
/// For so long it is waited for, if it has something to do.
const BUSY: Duration = Duration::from_secs(300);
const LINES: usize = 300;
/// So much of something can wait or be there at once, for a process that a page has taken over could make more and more.
const ENDS: usize = 1000;
const WAITING: usize = 5000;
/// The same in bytes, and what can be in one message. `chrome.js` says so to whoever sends more.
const HEAVY: usize = 64 << 20;
/// Of values in one message: each takes much more memory than the byte that it can be written with.
const VALUES: usize = 4_000_000;
/// The page that the browser itself writes to run the background script in.
pub const BACK: &str = "_graviton_background.html";

/// Something of an extension that is there: a script in a page, a page or the background script.
pub(super) struct End {
    pub ext: String,
    pub url: String,
    pub frame: u32,
    pub kind: Kind,
    /// Of whom the browser knows that it is there. A page that the extension lends to a website is in the process of that.
    origin: String,
    /// It does not get what is stored.
    shy: bool,
    pub hears: BTreeSet<String>,
}
/// The background script of an extension, as far as it runs.
#[derive(Default)]
struct Back {
    inst: Option<u32>,
    end: Option<Who>,
    /// Its script has run, so it has said what it listens for.
    ready: bool,
    since: Option<Instant>,
    used: Option<Instant>,
}
enum Held {
    Event(String, String),
    Ask(u32, String, String),
    Port(u32, String, String),
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Alarm {
    pub name: String,
    /// Milliseconds since 1970.
    pub at: f64,
    /// Minutes.
    pub every: Option<f64>,
}
impl Alarm {
    fn read(j: &Json) -> Option<Alarm> {
        Some(Alarm { name: j.s("name").into(), at: j.get("at")?.as_f64()?, every: j.get("every").and_then(Json::as_f64) })
    }
    fn write(&self) -> Json {
        obj! {"name": self.name.as_str(), "at": self.at, "every": self.every.map_or(Json::Null, Json::from)}
    }
}
pub struct Line {
    pub at: f64,
    pub level: String,
    pub text: String,
    pub from: String,
}
pub(super) struct Item {
    pub e: Entry,
    pub live: Option<Arc<Live>>,
    /// The copy that is here, also if it is off.
    pub m: Option<Manifest>,
    /// Why it does not run.
    pub trouble: String,
    back: Back,
    queue: Vec<Held>,
    /// How long the texts in there are.
    held: usize,
    areas: HashMap<String, Area>,
    /// `chrome.storage.session` is there for its scripts in web pages, too.
    wide: bool,
    pub alarms: Vec<Alarm>,
    pub menus: Vec<Menu>,
    pub face: Face,
    /// The same for single tabs.
    pub faces: HashMap<u32, Face>,
    /// Scripts that it has added, as it has described them.
    pub extra: Vec<Json>,
    pub notes: Vec<String>,
    pub log: VecDeque<Line>,
    pub aside: Option<Aside>,
    pub panel: Panel,
    pub idle: Idle,
    pub ruled: Ruled,
    pub users: Users,
    pub desk: Desk,
}
struct Ask {
    from: Who,
    id: f64,
    left: Vec<Who>,
    held: bool,
    since: Instant,
}
struct Port {
    from: Who,
    no: f64,
    to: Vec<Who>,
    held: bool,
    /// What was said before the background script was there.
    wait: Vec<String>,
}
struct Running {
    from: Who,
    id: f64,
    left: usize,
    inst: u32,
    got: Vec<(u32, String)>,
    err: Option<String>,
    since: Instant,
}
struct Wish {
    ext: String,
    from: Who,
    id: f64,
    rights: Vec<String>,
    hosts: Vec<String>,
}

pub struct Hub {
    pub(super) shelf: Shelf,
    pub(super) items: Vec<Item>,
    pub(super) ends: BTreeMap<Who, End>,
    asks: BTreeMap<u32, Ask>,
    ports: BTreeMap<u32, Port>,
    shots: BTreeMap<u32, Running>,
    wishes: BTreeMap<u32, Wish>,
    /// Which tabs an extension may get at because the user has clicked its button there, and on which site.
    pub(super) lent: Vec<(String, u32, String)>,
    seen: Vec<Tab>,
    /// Tabs that load, see `nav.rs`.
    pub(super) began: HashMap<u32, u32>,
    pub(super) flows: Vec<Flow>,
    /// The jar notes what changes.
    pub(super) tasting: bool,
    /// Who listens for requests, and for what.
    pub(super) watched: Vec<(Arc<Live>, String)>,
    /// The downloads as they were the last time, if an extension wants to hear of them.
    pub(super) loads: Option<Vec<Loaded>>,
    /// Those that keep the computer on, and whether the screen as well.
    pub(super) awake: BTreeMap<String, bool>,
    next: u32,
    /// Pictures that have been read, by extension and file.
    icons: std::cell::RefCell<BTreeMap<(String, String), String>>,
    /// The interface does not show how it is any more.
    pub changed: bool,
}
impl Default for Hub {
    fn default() -> Hub {
        Hub { shelf: Shelf(PathBuf::new()), items: vec![], ends: BTreeMap::new(), asks: BTreeMap::new(), ports: BTreeMap::new(), shots: BTreeMap::new(), wishes: BTreeMap::new(), lent: vec![], seen: vec![], began: HashMap::new(), flows: vec![], tasting: false, watched: vec![], loads: None, awake: BTreeMap::new(), next: 1, icons: Default::default(), changed: false }
    }
}

pub fn now() -> f64 {
    crate::shell::settings::now_ms().floor()
}
pub fn origin(u: &str) -> String {
    Url::parse(u).map_or(String::new(), |u| u.origin())
}
pub(super) fn quoted(t: &str) -> String {
    Json::from(t).to_string()
}
/// How many values are in a text of JSON, about.
fn values(t: &str) -> usize {
    let (mut n, mut text, mut skip) = (0, false, false);
    for b in t.bytes() {
        match b {
            _ if skip => skip = false,
            b'\\' if text => skip = true,
            b'"' => text = !text,
            b',' | b'[' | b'{' if !text => n += 1,
            _ => {}
        }
    }
    n
}
pub(super) fn event(name: &str, args: &str) -> String {
    format!(r#"{{"event":{},"args":{args}}}"#, quoted(name))
}

// ---------------------------------------------------------------- which there are

impl Hub {
    /// Starts what the user has added earlier.
    pub fn open(dir: PathBuf, env: &mut dyn Env) -> Hub {
        let mut h = Hub { shelf: Shelf(dir), ..Default::default() };
        for e in h.shelf.load() {
            h.items.push(Item::new(e));
        }
        (0..h.items.len()).for_each(|i| h.renew(i));
        h.publish();
        h.seen = env.tabs();
        for i in 0..h.items.len() {
            h.first(i, true, env);
        }
        h
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub(super) fn find(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|x| x.e.id == id)
    }
    pub(super) fn number(&mut self) -> u32 {
        self.next += 1;
        self.next
    }
    fn save(&self) {
        let l: Vec<Entry> = self.items.iter().map(|x| x.e.clone()).collect();
        self.shelf.save(&l);
    }
    fn publish(&mut self) {
        store::set_live(self.items.iter().filter_map(|x| x.live.clone()).collect());
        (0..self.items.len()).for_each(|i| self.rule(i));
        self.changed = true;
    }
    /// Reads an extension again and makes it run if it is on.
    fn renew(&mut self, i: usize) {
        let kept = std::fs::read_to_string(self.shelf.place(&self.items[i].e.id, "kept.json")).ok().and_then(|t| json::parse(&t)).unwrap_or(Json::Null);
        self.icons.borrow_mut().retain(|k, _| k.0 != self.items[i].e.id);
        let x = &mut self.items[i];
        (x.live, x.m, x.trouble) = (None, None, String::new());
        x.menus = kept.get("menus").map_or(&[][..], Json::as_arr).iter().filter_map(Menu::read).collect();
        x.extra = kept.get("scripts").map_or(vec![], |l| l.as_arr().to_vec());
        x.alarms = kept.get("alarms").map_or(&[][..], Json::as_arr).iter().filter_map(Alarm::read).collect();
        x.panel.click = kept.b("panel");
        x.desk = Desk::kept(kept.get("pages"));
        self.users_read(i);
        let x = &mut self.items[i];
        match self.shelf.manifest(&x.e.id) {
            Err(e) => x.trouble = e,
            Ok((m, _)) => {
                x.m = Some(m);
                if x.e.on {
                    let extra = scripts(x);
                    match self.shelf.start(&x.e, extra) {
                        Ok(l) => x.live = Some(Arc::new(l)),
                        Err(e) => x.trouble = e,
                    }
                }
            }
        }
        x.areas.clear();
        self.rules_read(i);
    }
    /// Menus, scripts and alarms have to be there again after the next start, without the background script.
    pub(super) fn keep(&self, i: usize) {
        let x = &self.items[i];
        let scripts: Vec<Json> = x.extra.iter().filter(|s| s.get("persistAcrossSessions").is_none_or(|p| *p != Json::Bool(false))).cloned().collect();
        let j = obj! {"menus": x.menus.iter().map(Menu::write).collect::<Vec<_>>(), "scripts": scripts, "alarms": x.alarms.iter().map(Alarm::write).collect::<Vec<_>>(), "panel": x.panel.click, "pages": x.desk.pages.clone()};
        crate::shell::settings::write(&self.shelf.place(&x.e.id, "kept.json"), &j.to_string());
    }
    /// The first thing that a new version of an extension, or of the browser's session, hears.
    fn first(&mut self, i: usize, start: bool, env: &mut dyn Env) {
        let x = &mut self.items[i];
        let Some(l) = x.live.clone() else { return };
        let was = std::mem::replace(&mut x.e.ran, l.m.version.clone());
        let new = was != l.m.version || !start;
        if was != l.m.version && !was.is_empty() {
            self.rules_new(i);
            self.users_new(i);
            if let Err(e) = self.regrant(i) {
                self.items[i].trouble = e;
            }
            self.rule(i);
        }
        let x = &mut self.items[i];
        if new {
            // Nobody knows yet what it listens for.
            x.e.hears.clear();
            self.save();
        }
        if l.m.worker.is_none() {
            return;
        }
        if new {
            let why = if was.is_empty() { obj! {"reason": "install"} } else { obj! {"reason": "update", "previousVersion": was} };
            self.items[i].queue.push(Held::Event("runtime.onInstalled".into(), event("runtime.onInstalled", &format!("[{why}]"))));
            self.wake(i, env);
        }
        if start {
            self.fire(i, "runtime.onStartup", "[]", env);
        }
    }
    /// Takes in the files of an extension. It is on right away if the user has agreed to what it wants before;
    /// otherwise the interface asks. Returns its name.
    pub fn add(&mut self, from: &str, l: &Files, guest: bool, env: &mut dyn Env) -> Res<String> {
        let id = folder::id(l, from);
        let m = folder::check(l, &id)?;
        self.shelf.keep(&id, l)?;
        // What counts is what is there now, as that is what runs.
        let m = self.shelf.manifest(&id).map_or(m, |x| x.0);
        let i = match self.find(&id) {
            Some(i) => i,
            None => {
                self.items.push(Item::new(Entry { id: id.clone(), on: false, guest, ..Default::default() }));
                self.items.len() - 1
            }
        };
        let x = &mut self.items[i];
        let first = x.e.agreed.is_none();
        (x.e.from, x.e.sum) = (from.into(), folder::sum(l));
        // Whoever has named it on the command line is still working on it.
        if guest && first || x.e.guest && !x.e.agreed.as_ref().is_some_and(|a| a.covers(&m)) {
            let old = x.e.agreed.take().unwrap_or_default();
            x.e.agreed = Some(Agreed { more_rights: old.more_rights, more_hosts: old.more_hosts, ..Agreed::to(&m) });
            x.e.on |= first;
        }
        if x.e.agreed.as_ref().is_some_and(|a| !a.covers(&m)) {
            x.e.on = false;
            x.trouble.clear();
        }
        self.leave(i, env);
        // Those of the old version. The new one makes its own when it hears that it is there.
        let _ = std::fs::remove_file(self.shelf.place(&id, "kept.json"));
        self.renew(i);
        self.publish();
        self.save();
        self.first(i, false, env);
        // With a `key` in the manifest the extension in this folder has got another name.
        let old: Vec<String> = self.items.iter().filter(|x| x.e.from == from && x.e.id != id).map(|x| x.e.id.clone()).collect();
        old.iter().for_each(|o| self.remove(o, env));
        self.pages(&id, TabDo::Reload(false), env);
        Ok(id)
    }
    /// Whether it wants something that the user has not agreed to.
    pub fn asks(&self, i: usize) -> bool {
        let x = &self.items[i];
        x.m.as_ref().is_some_and(|m| x.e.agreed.as_ref().is_none_or(|a| !a.covers(m)))
    }
    /// Whether the user has never let it do anything.
    pub fn is_strange(&self, id: &str) -> bool {
        self.find(id).is_some_and(|i| self.items[i].e.agreed.is_none())
    }
    /// The user has read what it wants, and lets it.
    pub fn agree(&mut self, id: &str, env: &mut dyn Env) {
        let Some(i) = self.find(id) else { return };
        let x = &mut self.items[i];
        if let Some(m) = &x.m {
            let old = x.e.agreed.take().unwrap_or_default();
            x.e.agreed = Some(Agreed { more_rights: old.more_rights, more_hosts: old.more_hosts, ..Agreed::to(m) });
            self.switch(id, true, env);
        }
    }
    pub fn switch(&mut self, id: &str, on: bool, env: &mut dyn Env) {
        let Some(i) = self.find(id) else { return };
        if on && self.asks(i) {
            return;
        }
        self.items[i].e.on = on;
        self.leave(i, env);
        self.renew(i);
        self.publish();
        self.save();
        self.first(i, on, env);
        self.pages(id, TabDo::Close, env);
    }
    /// The tabs that have a page of an extension. They are of no use without it.
    fn pages(&self, id: &str, what: TabDo, env: &mut dyn Env) {
        let what = if self.find(id).is_some_and(|i| self.items[i].live.is_some()) { what } else { TabDo::Close };
        let at = format!("{SCHEME}://{id}/");
        env.tabs().iter().filter(|t| t.url.starts_with(&at)).for_each(|t| env.act(t.id, what.clone()));
    }
    pub fn remove(&mut self, id: &str, env: &mut dyn Env) {
        let Some(i) = self.find(id) else { return };
        self.leave(i, env);
        self.items.remove(i);
        self.shelf.remove(id);
        traffic::dismiss(id);
        self.publish();
        self.save();
        self.pages(id, TabDo::Close, env);
    }
    /// Everything of it that is there is over.
    fn leave(&mut self, i: usize, env: &mut dyn Env) {
        let id = self.items[i].e.id.clone();
        self.items[i].areas.values_mut().for_each(|a| _ = a.save(true));
        let l: Vec<Who> = self.ends.iter().filter(|e| e.1.ext == id).map(|e| *e.0).collect();
        l.iter().for_each(|w| env.tell(*w, DEAD.into()));
        l.into_iter().for_each(|w| self.shut(w, env));
        self.lent.retain(|l| l.0 != id);
        self.wishes.retain(|_, w| w.ext != id);
        let x = &mut self.items[i];
        x.live = None;
        if let Some(b) = std::mem::take(&mut x.back).inst {
            env.rest(b);
        }
        self.fail_queue(i, env);
        self.items[i].aside.take().into_iter().for_each(|a| env.rest(a.inst));
        self.flows.retain(|f| f.ext != id);
        let x = &mut self.items[i];
        (x.panel, x.idle) = (Panel::default(), Idle::default());
        (x.face, x.wide) = (Face::default(), false);
        (x.faces.clear(), x.alarms.clear(), x.notes.clear());
    }
    /// What the interface shows of them.
    pub fn list(&self) -> Json {
        let l = |l: Vec<String>| Json::from(l.into_iter().map(Json::from).collect::<Vec<_>>());
        self.items.iter().enumerate().map(|(i, x)| {
            let Some(m) = &x.m else { return obj! {"id": x.e.id.as_str(), "name": x.e.id.as_str(), "from": x.e.from.as_str(), "trouble": x.trouble.as_str(), "on": false} };
            obj! {
                "id": x.e.id.as_str(), "name": m.name.as_str(), "version": m.version.as_str(), "about": m.about.as_str(), "from": x.e.from.as_str(), "on": x.live.is_some(), "asks": self.asks(i),
                "trouble": x.trouble.as_str(), "wants": l(m.wants()), "missing": l(m.missing.clone()), "options": !m.options.is_empty() && x.live.is_some(), "guest": x.e.guest,
                "icon": self.icon_of(&x.e.id, &m.icon), "errors": x.log.iter().filter(|l| l.level == "error").count(), "lines": x.log.len(), "runs": x.back.ready,
            }
        }).collect::<Vec<_>>().into()
    }
    pub(super) fn icon_of(&self, id: &str, file: &str) -> String {
        let key = (id.to_string(), file.to_string());
        if let Some(t) = self.icons.borrow().get(&key) {
            return t.clone();
        }
        let f = super::manifest::path(file).filter(|f| !f.is_empty()).map(|f| self.shelf.dir(id).join("files").join(f));
        let b = f.and_then(|f| std::fs::read(f).ok()).and_then(|b| crate::gfx::image::icon_png(&b, 48));
        let t = b.map_or(String::new(), |b| format!("data:image/png;base64,{}", crate::page::js::base64(&b)));
        self.icons.borrow_mut().insert(key, t.clone());
        t
    }
    pub fn lines(&self, id: &str) -> Json {
        let l = self.find(id).map_or(vec![], |i| self.items[i].log.iter().map(|l| obj! {"at": l.at, "level": l.level.as_str(), "text": l.text.as_str(), "from": l.from.as_str()}).collect());
        l.into()
    }
    pub fn forget_lines(&mut self, id: &str) {
        if let Some(i) = self.find(id) {
            self.items[i].log.clear();
            self.changed = true;
        }
    }
    /// The folders that extensions come from, to notice when something changes there.
    pub fn folders(&self) -> Vec<(String, String)> {
        self.items.iter().filter(|x| store::is_folder(&x.e.from)).map(|x| (x.e.id.clone(), x.e.from.clone())).collect()
    }
    /// Whether an extension has these files already.
    pub fn has(&self, id: &str, sum: &str) -> bool {
        self.find(id).is_some_and(|i| self.items[i].e.sum == sum)
    }
    pub fn options(&self, id: &str) -> Option<String> {
        let l = self.items[self.find(id)?].live.as_ref()?;
        (!l.m.options.is_empty()).then(|| l.url(&l.m.options))
    }
    pub(super) fn note_line(&mut self, i: usize, level: &str, text: String, from: &str) {
        let l = &mut self.items[i].log;
        if l.len() >= LINES {
            l.pop_front();
        }
        let short = |t: &str, n: usize| t.char_indices().nth(n).map_or(t.to_string(), |c| format!("{}…", &t[..c.0]));
        l.push_back(Line { at: now(), level: short(level, 10), text: short(&text, 5000), from: short(from, 300) });
        self.changed = true;
    }
    /// Something that whoever has made the extension has to know.
    pub fn warn(&mut self, id: &str, text: &str) {
        self.say(id, "warn", text);
    }
    pub fn say(&mut self, id: &str, level: &str, text: &str) {
        if let Some(i) = self.find(id) {
            self.note_line(i, level, text.into(), "");
        }
    }
    pub fn name_of(&self, id: &str) -> String {
        self.find(id).and_then(|i| self.items[i].m.as_ref()).map_or(id.to_string(), |m| m.name.clone())
    }
    /// The browser ends.
    pub fn finish(&mut self) {
        self.items.iter_mut().for_each(|x| x.areas.values_mut().for_each(|a| _ = a.save(true)));
        self.save();
    }
}
impl Item {
    fn new(e: Entry) -> Item {
        Item { e, live: None, m: None, trouble: String::new(), back: Back::default(), queue: vec![], held: 0, areas: HashMap::new(), wide: false, alarms: vec![], menus: vec![], face: Face::default(), faces: HashMap::new(), extra: vec![], notes: vec![], log: VecDeque::new(), aside: None, panel: Panel::default(), idle: Idle::default(), ruled: Ruled::default(), users: Users::default(), desk: Desk::default() }
    }
    /// Something is for the background script, and that is not there to hear it.
    fn sleeps(&self, name: &str) -> bool {
        // As long as it has not run nobody knows what it listens for.
        self.live.as_ref().is_some_and(|l| l.m.worker.is_some()) && !self.back.ready && (self.back.inst.is_some() || self.e.hears.iter().any(|h| h == name))
    }
}

// ---------------------------------------------------------------- the line to them

impl Hub {
    /// Something of an extension says something. `inst`: the instance of the page that it is in.
    pub fn hear(&mut self, inst: u32, w: Word, env: &mut dyn Env) {
        let who = (inst, w.end);
        let Some(i) = self.find(&w.ext).filter(|i| self.items[*i].live.is_some()) else {
            // It was still there when the page was loaded.
            if let Say::Open { .. } = w.what {
                env.tell(who, DEAD.into());
            }
            return;
        };
        if let Say::Open { url, frame, kind } = w.what {
            return self.opened(i, who, End { ext: w.ext, origin: origin(&url), url, frame, kind, shy: false, hears: BTreeSet::new() }, env);
        }
        let Some(e) = self.ends.get(&who).filter(|e| e.ext == w.ext) else { return };
        let url = e.url.clone();
        if self.items[i].back.end == Some(who) {
            self.items[i].back.used = Some(Instant::now());
        }
        match w.what {
            Say::Open { .. } => {}
            Say::Shut => self.shut(who, env),
            Say::Log(level, text) => self.note_line(i, &level, text, &url),
            Say::Say(t) if t.len() > HEAVY || values(&t) > VALUES => self.note_line(i, "error", "A message was too large, so nobody has heard it.".into(), &url),
            Say::Say(t) => if let Some(m) = json::parse(&t) {
                self.said(i, who, &m, env)
            }
        }
    }
    fn opened(&mut self, i: usize, who: Who, mut e: End, env: &mut dyn Env) {
        let file = e.url.strip_prefix(&format!("{SCHEME}://{}/", e.ext)).map(String::from);
        if !e.kind.web() && file.is_none() || self.ends.range((who.0, 0)..=(who.0, u32::MAX)).count() >= ENDS {
            return;
        }
        if e.url.len() > 100_000 {
            e.url = e.origin.clone();
        }
        if e.kind == Kind::Worker {
            if self.items[i].back.inst != Some(who.0) || self.items[i].back.end.is_some() {
                return;
            }
            self.items[i].back.end = Some(who);
        }
        let tab = env.tabs().into_iter().find(|t| t.inst == who.0);
        if let (true, Some(f)) = (e.kind.web(), file) {
            // A page of the extension in a frame of a website, or something in there that says so. It can only be a page that is
            // lent to that site, and gets what is stored only where scripts of the extension would get it, too.
            let (l, at) = (self.live(i), tab.as_ref().and_then(|t| Url::parse(&t.here)));
            let f = f.split(['?', '#']).next().and_then(|f| super::manifest::path(&String::from_utf8_lossy(&crate::net::url::percent_decode(f))));
            let lent = f.zip(at.as_ref()).is_some_and(|(f, at)| l.lends(&f, at));
            e.shy = !(at.is_some_and(|u| l.writes(&u)) || tab.as_ref().is_some_and(|t| self.reaches(i, t)));
            e.origin = tab.as_ref().map_or(String::new(), |t| origin(&t.here));
            if !lent {
                e.url = tab.map_or(String::new(), |t| t.here);
            }
        } else if let (true, 0, Some(t)) = (e.kind.web(), e.frame, tab) {
            // A frame can be of any site, but where the page itself is the window knows better.
            if origin(&t.here) != e.origin {
                (e.origin, e.url) = (origin(&t.here), t.here);
            }
        }
        self.ends.insert(who, e);
    }
    fn said(&mut self, i: usize, who: Who, m: &Json, env: &mut dyn Env) {
        if let Some(n) = m.get("on").and_then(Json::as_str) {
            let e = self.ends.get_mut(&who).unwrap();
            // Scripts in web pages do not hear what else the extension hears of.
            let may = !e.kind.web() || e.kind == Kind::Content && matches!(n, "runtime.onMessage" | "runtime.onConnect") || e.kind == Kind::Content && n.starts_with("storage.") && !e.shy;
            if !m.b("yes") {
                e.hears.remove(n);
            } else if may && n.len() <= if n.starts_with("webRequest.") { 20_000 } else { 100 } && e.hears.len() < 200 {
                e.hears.insert(n.into());
                // What it does next may be what it wants to hear of.
                if n == "cookies.onChanged" || n.starts_with("webRequest.") {
                    self.attend(env);
                }
            }
            if self.items[i].back.end == Some(who) && self.items[i].back.ready {
                self.learn(i, who);
            }
        } else if m.b("ready") {
            if self.items[i].back.end == Some(who) {
                self.ready(i, who, env);
            }
        } else if let Some(n) = m.get("answer").and_then(Json::as_f64) {
            self.answered(who, n as u32, m, env);
        } else if let Some(no) = m.get("port").and_then(Json::as_f64) {
            if let Some(what) = m.get("do").and_then(Json::as_str) {
                if let Err(e) = self.connect(i, who, no, what, m.get("args").map_or(&[][..], Json::as_arr), env) {
                    env.tell(who, format!(r#"{{"port":{no},"shut":true,"err":{}}}"#, quoted(&e)));
                }
            } else {
                self.port(who, no, m.get("msg"), env);
            }
        } else if let Some(what) = m.get("do").and_then(Json::as_str) {
            let args = m.get("args").map_or(&[][..], Json::as_arr);
            let r = self.call(i, who, what, args, m.n("id"), env);
            let Some(id) = m.get("id").and_then(Json::as_f64) else { return };
            match r {
                Ok(Later) => {}
                r => self.reply(who, id, r, env),
            }
        }
    }
    /// What `Env::later` has brought.
    pub fn late(&mut self, who: Who, id: f64, j: Json, env: &mut dyn Env) {
        self.reply(who, id, Ok(Now(j)), env);
    }
    pub(super) fn reply(&self, who: Who, id: f64, r: Res<Got>, env: &mut dyn Env) {
        let id = Json::from(id);
        env.tell(who, match r {
            Ok(Now(Json::Null)) => format!(r#"{{"id":{id}}}"#),
            Ok(Now(j)) => format!(r#"{{"id":{id},"ok":{j}}}"#),
            Ok(Got::Text(t)) => format!(r#"{{"id":{id},"ok":{t}}}"#),
            Ok(Later) => return,
            Err(e) => format!(r#"{{"id":{id},"err":{}}}"#, quoted(&e)),
        });
    }
    /// Notes for which events the background script has to be woken up.
    fn learn(&mut self, i: usize, who: Who) {
        let l: Vec<String> = self.ends[&who].hears.iter().cloned().collect();
        if self.items[i].e.hears != l {
            self.items[i].e.hears = l;
            self.save();
        }
    }

    /// Tells everything of an extension that listens for this event. `args` is a list as JSON.
    pub(super) fn fire(&mut self, i: usize, name: &str, args: &str, env: &mut dyn Env) {
        self.fire_to(i, name, event(name, args), &|_, _| true, env);
    }
    pub(super) fn fire_to(&mut self, i: usize, name: &str, text: String, to: &dyn Fn(&Who, &End) -> bool, env: &mut dyn Env) {
        for w in self.those(i, name, to) {
            self.tell(i, w, text.clone(), env);
        }
        if self.items[i].sleeps(name) {
            if self.hold(i, text.len()).is_ok() {
                self.items[i].queue.push(Held::Event(name.into(), text));
            }
            self.wake(i, env);
        }
    }
    /// Whether something more can wait for the background script.
    fn hold(&mut self, i: usize, long: usize) -> Res<()> {
        let x = &mut self.items[i];
        if x.queue.is_empty() {
            x.held = 0;
        }
        if x.queue.len() >= WAITING || x.held + long > HEAVY {
            return Err("Too much waits for the background script already".into());
        }
        x.held += long;
        Ok(())
    }
    /// Who listens now. The background script does so only once it has run.
    fn those(&self, i: usize, name: &str, to: &dyn Fn(&Who, &End) -> bool) -> Vec<Who> {
        let x = &self.items[i];
        self.ends.iter().filter(|(w, e)| e.ext == x.e.id && e.hears.contains(name) && to(w, e) && (x.back.ready || x.back.end != Some(**w))).map(|e| *e.0).collect()
    }
    fn tell(&mut self, i: usize, who: Who, text: String, env: &mut dyn Env) {
        let b = &mut self.items[i].back;
        if b.end == Some(who) {
            b.used = Some(Instant::now());
        }
        env.tell(who, text);
    }

    fn wake(&mut self, i: usize, env: &mut dyn Env) {
        let x = &mut self.items[i];
        if x.back.inst.is_some() || x.live.is_none() {
            return;
        }
        match env.wake(&format!("{SCHEME}://{}/{BACK}", x.e.id)) {
            Some(n) => x.back = Back { inst: Some(n), since: Some(Instant::now()), ..Default::default() },
            None => self.fail_queue(i, env),
        }
    }
    /// The background script has run: it hears what has waited for it.
    fn ready(&mut self, i: usize, who: Who, env: &mut dyn Env) {
        let b = &mut self.items[i].back;
        (b.ready, b.used) = (true, Some(Instant::now()));
        self.learn(i, who);
        for h in std::mem::take(&mut self.items[i].queue) {
            let hears = |n: &str| self.ends.get(&who).is_some_and(|e| e.hears.contains(n));
            match h {
                Held::Event(n, t) => if hears(&n) {
                    env.tell(who, t)
                },
                Held::Ask(no, n, t) => {
                    let yes = hears(&n);
                    let Some(a) = self.asks.get_mut(&no) else { continue };
                    a.held = false;
                    if yes {
                        a.left.push(who);
                        env.tell(who, t);
                    } else if a.left.is_empty() {
                        let a = self.asks.remove(&no).unwrap();
                        self.reply(a.from, a.id, Err(NOBODY.into()), env);
                    }
                }
                Held::Port(no, n, t) => {
                    let yes = hears(&n);
                    let Some(p) = self.ports.get_mut(&no) else { continue };
                    p.held = false;
                    let wait = std::mem::take(&mut p.wait);
                    if yes {
                        p.to.push(who);
                        env.tell(who, t);
                        wait.into_iter().for_each(|t| env.tell(who, t));
                    } else if p.to.is_empty() {
                        let p = self.ports.remove(&no).unwrap();
                        env.tell(p.from, format!(r#"{{"port":{},"shut":true,"err":{}}}"#, p.no, quoted(NOBODY)));
                    }
                }
            }
        }
        self.changed = true;
    }
    /// It does not come.
    fn fail_queue(&mut self, i: usize, env: &mut dyn Env) {
        for h in std::mem::take(&mut self.items[i].queue) {
            match h {
                Held::Event(..) => {}
                Held::Ask(no, ..) => if let Some(a) = self.asks.get_mut(&no) {
                    a.held = false;
                    if a.left.is_empty() {
                        let a = self.asks.remove(&no).unwrap();
                        self.reply(a.from, a.id, Err(NOBODY.into()), env);
                    }
                }
                Held::Port(no, ..) => if let Some(p) = self.ports.get_mut(&no) {
                    p.held = false;
                    if p.to.is_empty() {
                        let p = self.ports.remove(&no).unwrap();
                        env.tell(p.from, format!(r#"{{"port":{},"shut":true,"err":{}}}"#, p.no, quoted(NOBODY)));
                    }
                }
            }
        }
    }
    /// Whether a page that nobody sees may put something into the clipboard.
    pub fn copies(&self, inst: u32) -> bool {
        self.items.iter().filter(|x| x.back.inst == Some(inst) || x.aside.as_ref().is_some_and(|a| a.inst == inst)).any(|x| x.live.as_ref().is_some_and(|l| l.may("clipboardWrite")))
    }
    /// The page of an instance is gone, with everything that was in there.
    pub fn gone(&mut self, inst: u32, env: &mut dyn Env) {
        let l: Vec<Who> = self.ends.range((inst, 0)..=(inst, u32::MAX)).map(|e| *e.0).collect();
        l.into_iter().for_each(|w| self.shut(w, env));
        self.moved(inst, env);
        self.aside_gone(inst, env);
        if let Some(i) = self.items.iter().position(|x| x.back.inst == Some(inst)) {
            self.items[i].back = Back::default();
            env.rest(inst);
            self.fail_queue(i, env);
            self.changed = true;
        }
    }
    /// It has got another page. What was to run in the one before does not come back.
    pub fn moved(&mut self, inst: u32, env: &mut dyn Env) {
        let l: Vec<u32> = self.shots.iter().filter(|s| s.1.inst == inst).map(|s| *s.0).collect();
        l.into_iter().for_each(|n| self.shot_done(n, env));
    }
    fn shut(&mut self, who: Who, env: &mut dyn Env) {
        if self.ends.remove(&who).is_none() {
            return;
        }
        self.asks.retain(|_, a| a.from != who);
        self.shots.retain(|_, s| s.from != who);
        self.flows.retain(|f| f.from != who);
        let mut left = vec![];
        for (n, a) in &mut self.asks {
            let had = a.left.len();
            a.left.retain(|w| *w != who);
            if had > 0 && a.left.is_empty() && !a.held {
                left.push(*n);
            }
        }
        left.into_iter().for_each(|n| self.unanswered(n, env));
        let mut over = vec![];
        for (n, p) in &mut self.ports {
            let had = p.to.len();
            p.to.retain(|w| *w != who);
            if p.from == who || had > 0 && p.to.is_empty() && !p.held {
                over.push(*n);
            }
        }
        for n in over {
            let p = self.ports.remove(&n).unwrap();
            p.to.iter().for_each(|w| env.tell(*w, format!(r#"{{"port":-{n},"shut":true}}"#)));
            if p.from != who {
                env.tell(p.from, format!(r#"{{"port":{},"shut":true}}"#, p.no));
            }
        }
        if let Some(x) = self.items.iter_mut().find(|x| x.back.end == Some(who)) {
            if let Some(n) = std::mem::take(&mut x.back).inst {
                env.rest(n);
            }
            self.changed = true;
        }
    }
    /// Ends background scripts that have nothing to do, sets off alarms and writes what is stored.
    /// Returns when to come back.
    pub fn turn(&mut self, env: &mut dyn Env) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        let mut at = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        self.attend(env).into_iter().for_each(&mut at);
        for i in 0..self.items.len() {
            self.items[i].areas.values_mut().filter_map(|a| a.save(false)).for_each(&mut at);
            self.ring(i, env).into_iter().for_each(&mut at);
            let b = &self.items[i].back;
            let Some((inst, end)) = b.inst.map(|n| (n, b.end)) else { continue };
            let busy = b.ready && self.asks.values().any(|a| (Some(a.from) == end || a.left.iter().any(|w| Some(*w) == end)) && a.since.elapsed() < BUSY) || self.shots.values().any(|s| Some(s.from) == end) || self.flows.iter().any(|f| Some(f.from) == end);
            let due = if b.ready { b.used } else { b.since }.map_or_else(Instant::now, |t| t + IDLE);
            if due > Instant::now() {
                at(due);
            } else if busy {
                at(Instant::now() + Duration::from_secs(5));
            } else {
                if !b.ready {
                    self.note_line(i, "error", "The background script did not start in time.".into(), "");
                }
                self.gone(inst, env);
            }
        }
        let slow: Vec<u32> = self.shots.iter().filter(|s| s.1.since.elapsed() > IDLE).map(|s| *s.0).collect();
        slow.into_iter().for_each(|n| self.shot_done(n, env));
        next
    }
    /// The instances that have something of an extension.
    pub fn insts(&self) -> BTreeSet<u32> {
        self.ends.keys().map(|w| w.0).chain(self.items.iter().filter_map(|x| x.back.inst)).chain(self.items.iter().filter_map(|x| Some(x.aside.as_ref()?.inst))).chain(self.shots.values().map(|s| s.inst)).collect()
    }
}

// ---------------------------------------------------------------- messages

impl Hub {
    fn sender(&self, who: Who, env: &mut dyn Env) -> Json {
        let e = &self.ends[&who];
        let mut j = obj! {"url": e.url.as_str(), "origin": e.origin.as_str()};
        // A page is not the extension.
        if e.kind != Kind::Outer {
            j.set("id", e.ext.as_str().into());
        }
        let i = self.find(&e.ext).unwrap();
        let tabs = env.tabs();
        if let Some(k) = tabs.iter().position(|t| t.inst == who.0) {
            j.set("tab", self.tab(i, &tabs, k));
            j.set("frameId", (e.frame as f64).into());
            j.set("documentLifecycle", "active".into());
        }
        j
    }
    /// Whether it is a script of the user that wants to say something. Only if the extension wants to hear that.
    fn user(&self, i: usize, who: Who) -> Res<bool> {
        let yes = self.ends[&who].kind == Kind::User;
        if yes && !self.items[i].users.speak() { Err(NOBODY.into()) } else { Ok(yes) }
    }
    /// The extension that something is for, and whether that is another one than it comes from.
    fn whom(&self, i: usize, who: Who, to: &Json) -> Res<(usize, &'static str)> {
        let e = &self.ends[&who];
        // The window knows where the page is, and the manifest whether that one may.
        let outer = (e.kind == Kind::Outer).then(|| Url::parse(&e.url).is_some_and(|u| super::pattern::any(&self.live(i).m.outer, &u)));
        // Where the page itself may do this it is for one extension, and that is never the page.
        if let Some(outer) = outer {
            return if to.as_str() == Some(&self.items[i].e.id) && outer { Ok((i, "External")) } else { Err(NOBODY.into()) };
        }
        let Some(id) = to.as_str().filter(|t| *t != self.items[i].e.id) else { return Ok((i, "")) };
        let t = self.find(id).filter(|t| self.items[*t].live.is_some()).ok_or(NOBODY)?;
        let c = self.items[t].live.as_ref().and_then(|l| l.m.json.get("externally_connectable").cloned());
        let ok = c.is_none_or(|c| c.get("ids").is_some_and(|l| l.as_arr().iter().any(|x| x.as_str().is_some_and(|x| x == "*" || x == self.items[i].e.id))));
        if ok { Ok((t, "External")) } else { Err(NOBODY.into()) }
    }
    fn send(&mut self, t: usize, name: &str, who: Who, id: f64, m: &Json, to: &dyn Fn(&Who, &End) -> bool, back: bool, env: &mut dyn Env) -> Res<Got> {
        let args = format!("[{m},{}]", self.sender(who, env));
        let left = self.those(t, name, &|w, e| *w != who && to(w, e));
        let held = back && self.items[t].sleeps(name);
        if left.is_empty() && !held {
            return Err(NOBODY.into());
        }
        if self.asks.values().filter(|a| a.from == who).count() >= WAITING {
            return Err("There are too many messages without an answer".into());
        }
        if held {
            self.hold(t, args.len())?;
        }
        let no = self.number();
        let text = format!(r#"{{"event":{},"args":{args},"ask":{no}}}"#, quoted(name));
        self.asks.insert(no, Ask { from: who, id, left: left.clone(), held, since: Instant::now() });
        left.into_iter().for_each(|w| self.tell(t, w, text.clone(), env));
        if held {
            self.items[t].queue.push(Held::Ask(no, name.into(), text));
            self.wake(t, env);
        }
        Ok(Later)
    }
    pub(super) fn message(&mut self, i: usize, who: Who, id: f64, to: &Json, m: &Json, env: &mut dyn Env) -> Res<Got> {
        if self.user(i, who)? {
            return self.send(i, "runtime.onUserScriptMessage", who, id, m, &|_, e| !e.kind.web(), true, env);
        }
        let (t, far) = self.whom(i, who, to)?;
        self.send(t, &format!("runtime.onMessage{far}"), who, id, m, &|_, e| !e.kind.web(), true, env)
    }
    pub(super) fn message_tab(&mut self, i: usize, who: Who, id: f64, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let inst = env.tabs().iter().find(|t| Some(t.id as f64) == a.first().and_then(Json::as_f64)).map(|t| t.inst).ok_or(NOBODY)?;
        let frame = a.get(2).and_then(|h| h.get("frameId")).and_then(Json::as_f64);
        self.send(i, "runtime.onMessage", who, id, a.get(1).unwrap_or(&Json::Null), &|w, e| w.0 == inst && frame.is_none_or(|f| f == e.frame as f64), false, env)
    }
    fn answered(&mut self, who: Who, no: u32, m: &Json, env: &mut dyn Env) {
        let Some(a) = self.asks.get_mut(&no).filter(|a| a.left.contains(&who)) else { return };
        a.left.retain(|w| *w != who);
        if m.get("none").is_some() {
            if a.left.is_empty() && !a.held {
                self.unanswered(no, env);
            }
            return;
        }
        let a = self.asks.remove(&no).unwrap();
        let r = match m.get("err") {
            Some(e) => Err(e.as_str().unwrap_or("").into()),
            None => Ok(Got::Text(m.get("ok").unwrap_or(&Json::Null).to_string())),
        };
        self.reply(a.from, a.id, r, env);
    }
    fn unanswered(&mut self, no: u32, env: &mut dyn Env) {
        if let Some(a) = self.asks.remove(&no) {
            env.tell(a.from, format!(r#"{{"id":{},"none":true}}"#, a.id));
        }
    }
    fn connect(&mut self, i: usize, who: Who, no: f64, what: &str, a: &[Json], env: &mut dyn Env) -> Res<()> {
        if self.ports.values().filter(|p| p.from == who).count() > 200 {
            return Err("There are too many ports".into());
        }
        let (first, how) = (a.first().unwrap_or(&Json::Null), a.get(1).unwrap_or(&Json::Null));
        let (t, name, inst) = match what {
            "runtime.connect" if self.user(i, who)? => (i, "runtime.onUserScriptConnect".to_string(), None),
            "runtime.connect" => {
                let (t, far) = self.whom(i, who, first)?;
                (t, format!("runtime.onConnect{far}"), None)
            }
            "tabs.connect" if !self.ends[&who].kind.web() => {
                let t = env.tabs().iter().find(|t| Some(t.id as f64) == first.as_f64()).map(|t| t.inst).ok_or(NOBODY)?;
                (i, "runtime.onConnect".to_string(), Some(t))
            }
            _ => return Err("Only the extension itself can do this".into()),
        };
        let frame = how.get("frameId").and_then(Json::as_f64);
        let to = self.those(t, &name, &|w, e| *w != who && match inst {
            Some(n) => w.0 == n && frame.is_none_or(|f| f == e.frame as f64),
            None => !e.kind.web(),
        });
        let held = inst.is_none() && self.items[t].sleeps(&name);
        if to.is_empty() && !held {
            return Err(NOBODY.into());
        }
        if held {
            self.hold(t, how.s("name").len())?;
        }
        let key = self.number();
        let text = format!(r#"{{"event":{},"port":-{key},"name":{},"sender":{}}}"#, quoted(&name), quoted(how.s("name")), self.sender(who, env));
        self.ports.insert(key, Port { from: who, no, to: to.clone(), held, wait: vec![] });
        to.into_iter().for_each(|w| self.tell(t, w, text.clone(), env));
        if held {
            self.items[t].queue.push(Held::Port(key, name, text));
            self.wake(t, env);
        }
        Ok(())
    }
    /// Something for the other side of a port, or `None` if it is closed. Those that were opened from there have
    /// numbers below zero.
    fn port(&mut self, who: Who, no: f64, m: Option<&Json>, env: &mut dyn Env) {
        let key = if no < 0. { Some(-no as u32) } else { self.ports.iter().find(|p| p.1.from == who && p.1.no == no).map(|p| *p.0) };
        let Some((key, p)) = key.and_then(|k| Some((k, self.ports.get_mut(&k)?))) else { return };
        let to: Vec<(Who, f64)> = if no >= 0. { p.to.iter().map(|w| (*w, -(key as f64))).collect() } else if p.to.contains(&who) { vec![(p.from, p.no)] } else { return };
        let text = |no: f64| m.map_or_else(|| format!(r#"{{"port":{no},"shut":true}}"#), |m| format!(r#"{{"port":{no},"msg":{m}}}"#));
        if m.is_some() {
            if no >= 0. && p.held {
                let t = text(-(key as f64));
                if p.wait.len() < 1000 && p.wait.iter().map(String::len).sum::<usize>() + t.len() <= HEAVY {
                    p.wait.push(t);
                }
            }
            for (w, n) in to {
                let t = text(n);
                match self.items.iter().position(|x| x.back.end == Some(w)) {
                    Some(i) => self.tell(i, w, t, env),
                    None => env.tell(w, t),
                }
            }
        } else if no >= 0. {
            to.into_iter().for_each(|(w, n)| env.tell(w, text(n)));
            self.ports.remove(&key);
        } else {
            p.to.retain(|w| *w != who);
            if p.to.is_empty() && !p.held {
                self.ports.remove(&key);
                to.into_iter().for_each(|(w, n)| env.tell(w, text(n)));
            }
        }
    }
}

// ---------------------------------------------------------------- calls

/// What an extension has added itself to be put into pages.
fn scripts(x: &Item) -> Vec<Script> {
    x.extra.iter().filter_map(|s| Script::from_json(s).ok()).chain(x.users.made()).collect()
}
pub(super) fn first(a: &[Json]) -> &Json {
    a.first().unwrap_or(&Json::Null)
}
impl Hub {
    pub(super) fn live(&self, i: usize) -> &Arc<Live> {
        self.items[i].live.as_ref().unwrap()
    }
    fn call(&mut self, i: usize, who: Who, what: &str, a: &[Json], id: f64, env: &mut dyn Env) -> Res<Got> {
        let (group, name) = what.split_once('.').unwrap_or((what, ""));
        if matches!(self.ends[&who].kind, Kind::User | Kind::Outer) && what != "runtime.sendMessage" {
            return Err("Only messages can be sent from here".into());
        }
        let right = matches!(group, "storage" | "alarms" | "contextMenus" | "notifications" | "scripting" | "webNavigation"
            | "cookies" | "history" | "topSites" | "sessions" | "search" | "bookmarks" | "idle" | "browsingData" | "identity" | "offscreen" | "sidePanel" | "userScripts" | "downloads" | "declarativeContent" | "power");
        if let Some(n) = name.split('.').next().filter(|n| group == "system" && !self.live(i).may(&format!("system.{n}"))) {
            return Err(format!("This needs \"system.{n}\" in \"permissions\" of manifest.json"));
        }
        if group == "declarativeNetRequest" && !traffic::rules_allowed(&self.live(i)) {
            return Err("This needs \"declarativeNetRequest\" in \"permissions\" of manifest.json".into());
        }
        if right && !self.live(i).may(group) {
            return Err(format!("This needs \"{group}\" in \"permissions\" of manifest.json"));
        }
        if group == "clipboard" && !self.live(i).may("clipboardRead") {
            return Err("This needs \"clipboardRead\" in \"permissions\" of manifest.json".into());
        }
        if group == "storage" {
            let (n, what) = name.split_once('.').unwrap_or((name, ""));
            return self.storage(i, who, n, what, a, env);
        }
        if what == "runtime.sendMessage" {
            return self.message(i, who, id, first(a), a.get(1).unwrap_or(&Json::Null), env);
        }
        if self.ends[&who].kind.web() {
            return Err("Only the extension itself can do this, not its scripts in web pages".into());
        }
        match group {
            "runtime" => self.runtime(i, name, a, env),
            "tabs" if name == "sendMessage" => self.message_tab(i, who, id, a, env),
            "tabs" if name != "captureVisibleTab" => self.tabs(i, who, name, a, env),
            "windows" => self.windows(i, name, a, env),
            "alarms" => {
                let r = self.alarms(i, name, a);
                if matches!(name, "create" | "clear" | "clearAll") {
                    self.keep(i);
                }
                r
            }
            "contextMenus" => self.menu_call(i, name, a),
            "action" => self.action(i, name, a, env),
            "tabs" if name == "captureVisibleTab" => self.picture(i, who, id, env),
            "downloads" | "notifications" | "omnibox" | "declarativeContent" | "system" | "power" => self.desk(i, group, name, a, env),
            "scripting" => self.scripting(i, who, id, name, a, env),
            "clipboard" => {
                env.clip(who, id);
                Ok(Later)
            }
            "userScripts" => self.user_scripts(i, who, id, name, a, env),
            "webNavigation" => self.navigation(i, name, a, env),
            "declarativeNetRequest" => self.net_rules(i, name, a, env),
            "permissions" => self.rights(i, who, id, name, a, env),
            "cookies" => self.cookies(i, name, a, env),
            "history" => Hub::history(name, a, env),
            "topSites" | "sessions" | "search" | "bookmarks" | "management" | "commands" | "idle" | "browsingData" | "identity" | "offscreen" | "sidePanel" => self.little(i, who, id, group, name, a, env),
            _ => Err(format!("chrome.{what} does not exist in Graviton")),
        }
    }

    fn storage(&mut self, i: usize, who: Who, n: &str, what: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        if !area::NAMES.contains(&n) {
            return Err(format!("chrome.storage.{n} does not exist"));
        }
        let content = self.ends[&who].kind.web();
        if self.ends[&who].shy || n == "session" && content && !self.items[i].wide {
            return Err("Access to storage is not allowed from this context.".into());
        }
        if what == "setAccessLevel" {
            if content || n != "session" {
                return Err("Only the extension itself can do this, and only for chrome.storage.session".into());
            }
            self.items[i].wide = first(a).s("accessLevel") == "TRUSTED_AND_UNTRUSTED_CONTEXTS";
            return DONE;
        }
        let (dir, many) = (self.shelf.dir(&self.items[i].e.id), self.live(i).may("unlimitedStorage"));
        let s = self.items[i].areas.entry(n.into()).or_insert_with(|| Area::open(n, dir, many));
        let diff = match what {
            "get" => return s.get(first(a)).map(Got::Text),
            "getKeys" => return Ok(Now(s.keys())),
            "getBytesInUse" => return Ok(Now(s.used(first(a))?.into())),
            "set" => s.set(first(a))?,
            "remove" => s.remove(first(a))?,
            "clear" => s.clear()?,
            _ => return Err(format!("chrome.storage.{n}.{what} does not exist")),
        };
        if let Some(d) = diff {
            let wide = n != "session" || self.items[i].wide;
            let to = move |_: &Who, e: &End| wide || !e.kind.web();
            for (name, args) in [("storage.onChanged".to_string(), format!("[{d},{}]", quoted(n))), (format!("storage.{n}.onChanged"), format!("[{d},{}]", quoted(n)))] {
                self.fire_to(i, &name, event(&name, &args), &to, env);
            }
        }
        DONE
    }
    fn runtime(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        match name {
            "getPlatformInfo" => {
                let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86-64" };
                Ok(Now(obj! {"os": if cfg!(windows) { "win" } else if cfg!(target_os = "macos") { "mac" } else { "linux" }, "arch": arch, "nacl_arch": arch}))
            }
            "openOptionsPage" => {
                let l = self.live(i);
                if l.m.options.is_empty() {
                    return Err("Could not create an options page.".into());
                }
                let u = l.url(&l.m.options);
                match env.tabs().iter().find(|t| t.url.split('#').next() == Some(&u)) {
                    Some(t) => env.act(t.id, TabDo::Show),
                    None => _ = env.open(&u, true, None, None),
                }
                DONE
            }
            "setUninstallURL" => DONE,
            "requestUpdateCheck" => Ok(Now(obj! {"status": "no_update"})),
            "reload" => {
                let id = self.items[i].e.id.clone();
                self.switch(&id, true, env);
                Ok(Later)
            }
            "getContexts" => {
                let (id, tabs, f) = (&self.items[i].e.id, env.tabs(), first(a));
                let l = self.ends.iter().filter(|(_, e)| e.ext == *id && !e.kind.web() && !e.url.ends_with(BACK)).map(|(w, e)| {
                    let tab = tabs.iter().find(|t| t.inst == w.0);
                    let what = self.kind_of(i, w, e.kind, tab.is_some());
                    let mut j = obj! {
                        "contextType": what, "contextId": format!("{}-{}", w.0, w.1), "tabId": tab.map_or(-1., |t| t.id as f64), "windowId": if what == "BACKGROUND" { -1. } else { 1. },
                        "frameId": if what == "BACKGROUND" { -1. } else { e.frame as f64 }, "incognito": false,
                    };
                    if what != "BACKGROUND" {
                        j.set("documentUrl", e.url.as_str().into());
                        j.set("documentOrigin", origin(&e.url).into());
                    }
                    j
                });
                let fits = |j: &Json| [("contextTypes", "contextType"), ("documentUrls", "documentUrl"), ("tabIds", "tabId"), ("contextIds", "contextId")].iter().all(|(k, of)| f.get(k).is_none_or(|l| l.as_arr().iter().any(|v| j.get(of) == Some(v))));
                Ok(Now(l.filter(|j| fits(j)).collect::<Vec<_>>().into()))
            }
            _ => Err(format!("chrome.runtime.{name} does not exist in Graviton")),
        }
    }

    // ---- alarms

    fn alarms(&mut self, i: usize, name: &str, a: &[Json]) -> Res<Got> {
        let show = |l: &Alarm| {
            let mut j = obj! {"name": l.name.as_str(), "scheduledTime": l.at};
            l.every.into_iter().for_each(|e| j.set("periodInMinutes", e.into()));
            j
        };
        let l = &mut self.items[i].alarms;
        let which = first(a).as_str().unwrap_or("").to_string();
        Ok(Now(match name {
            "create" => {
                let how = a.iter().find(|j| matches!(j, Json::Obj(_))).ok_or("When to go off is missing: { delayInMinutes: 1 }")?;
                let n = |k: &str| how.get(k).and_then(Json::as_f64).filter(|n| n.is_finite());
                // Chrome does not go below that either.
                let (after, every) = (n("delayInMinutes").map(|d| d.max(0.5)), n("periodInMinutes").map(|p| p.max(0.5)));
                let at = n("when").or(after.or(every).map(|d| now() + d * 60000.)).ok_or("When to go off is missing: { delayInMinutes: 1 }")?;
                l.retain(|x| x.name != which);
                if l.len() >= 500 {
                    return Err("There are too many alarms".into());
                }
                l.push(Alarm { name: which, at, every });
                Json::Null
            }
            "get" => l.iter().find(|x| x.name == which).map_or(Json::Null, show),
            "getAll" => l.iter().map(show).collect::<Vec<_>>().into(),
            "clear" => {
                let n = l.len();
                l.retain(|x| x.name != which);
                (l.len() < n).into()
            }
            "clearAll" => (!std::mem::take(l).is_empty()).into(),
            _ => return Err(format!("chrome.alarms.{name} does not exist")),
        }))
    }
    /// Sets off alarms, and says when the next one is due.
    fn ring(&mut self, i: usize, env: &mut dyn Env) -> Option<Instant> {
        let t = now();
        let (mut due, had) = (vec![], self.items[i].alarms.len());
        self.items[i].alarms.retain_mut(|a| {
            if a.at > t {
                return true;
            }
            let mut j = obj! {"name": a.name.as_str(), "scheduledTime": a.at};
            a.every.into_iter().for_each(|e| j.set("periodInMinutes", e.into()));
            due.push(j);
            // Those that were missed while the computer slept are not made up for.
            a.at = a.every.map_or(a.at, |e| t + e * 60000.);
            a.every.is_some()
        });
        if self.items[i].alarms.len() != had {
            self.keep(i);
        }
        due.into_iter().for_each(|j| self.fire(i, "alarms.onAlarm", &format!("[{j}]"), env));
        self.items[i].alarms.iter().map(|a| Instant::now() + Duration::from_millis((a.at - t).clamp(0., 86_400_000.) as u64)).min()
    }

    // ---- scripts

    /// Whether an extension may read and change a page.
    /// Whether it may get at the page that is in a tab.
    pub(super) fn reaches(&self, i: usize, t: &Tab) -> bool {
        self.reaches_at(i, t.id, &t.here)
    }
    fn reaches_at(&self, i: usize, tab: u32, u: &str) -> bool {
        let x = &self.items[i];
        Url::parse(u).is_some_and(|u| u.is_http() && self.live(i).reaches(&u)) || self.lent.iter().any(|l| l.0 == x.e.id && l.1 == tab && l.2 == origin(u))
    }
    fn scripting(&mut self, i: usize, who: Who, id: f64, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let o = first(a);
        match name {
            "executeScript" | "insertCSS" | "removeCSS" => {
                let l = self.live(i).clone();
                let files = |what: &str| -> Res<Vec<(String, Arc<str>)>> {
                    o.get("files").map_or(&[][..], Json::as_arr).iter().map(|f| {
                        let f = f.as_str().and_then(super::manifest::path).ok_or("files has to be a list of names")?;
                        Ok((l.url(&f), l.source(&f).ok_or(format!("Could not load {what} '{f}'."))?))
                    }).collect()
                };
                let (mut js, mut css) = (vec![], vec![]);
                if name == "executeScript" {
                    js = files("file")?;
                    js.extend(o.get("code").and_then(Json::as_str).map(|c| (l.url("injected function"), c.into())));
                    if js.is_empty() {
                        return Err("Exactly one of 'func' and 'files' must be specified.".into());
                    }
                } else {
                    css.extend(files("css")?.into_iter().map(|f| f.1));
                    css.extend(o.get("css").and_then(Json::as_str).map(Arc::from));
                    if css.is_empty() {
                        return Err("Exactly one of 'css' and 'files' must be specified.".into());
                    }
                }
                let main = o.s("world") == "MAIN";
                self.shoot(i, (who, id), o, |s| (s.main, s.js, s.css, s.off) = (main, js, css, name == "removeCSS"), env)
            }
            "registerContentScripts" | "updateContentScripts" => {
                let mut l = self.items[i].extra.clone();
                for s in o.as_arr() {
                    let at = l.iter().position(|x| x.s("id") == s.s("id"));
                    let new = match (name, at) {
                        ("registerContentScripts", None) => s.clone(),
                        ("updateContentScripts", Some(k)) => {
                            let (mut old, Json::Obj(new)) = (l.remove(k), s) else { return Err("A script has to be an object".into()) };
                            new.iter().for_each(|(k, v)| old.set(k, v.clone()));
                            old
                        }
                        (_, None) => return Err(format!("Content script with ID '{}' does not exist or is not fully registered", s.s("id"))),
                        _ => return Err(format!("Duplicate script ID '{}'", s.s("id"))),
                    };
                    if new.s("id").is_empty() || new.s("id").starts_with('_') {
                        return Err("Script's ID must not be empty, and must not start with '_'".into());
                    }
                    let read = Script::from_json(&new)?;
                    let live = self.live(i);
                    if let Some(f) = read.js.iter().chain(&read.css).find(|f| live.file(f).is_none()) {
                        return Err(format!("Could not load file '{f}'."));
                    }
                    l.push(new);
                }
                self.scripts(i, l)
            }
            "unregisterContentScripts" => {
                let l = match o.get("ids") {
                    Some(ids) => self.items[i].extra.iter().filter(|s| !ids.as_arr().iter().any(|x| x.as_str() == Some(s.s("id")))).cloned().collect(),
                    None => vec![],
                };
                self.scripts(i, l)
            }
            "getRegisteredContentScripts" => Ok(Now(self.items[i].extra.iter().filter(|s| o.get("ids").is_none_or(|l| l.as_arr().iter().any(|x| x.as_str() == Some(s.s("id"))))).cloned().collect::<Vec<_>>().into())),
            _ => Err(format!("chrome.scripting.{name} does not exist")),
        }
    }
    /// Has something done in the page that `o` names. `f` says what.
    pub(super) fn shoot(&mut self, i: usize, (who, id): (Who, f64), o: &Json, f: impl FnOnce(&mut Shot), env: &mut dyn Env) -> Res<Got> {
        let to = o.get("target").ok_or("target is missing: { tabId: … }")?;
        let tab = to.get("tabId").and_then(Json::as_f64).ok_or("target.tabId is missing")?;
        let t = env.tabs().into_iter().find(|t| t.id as f64 == tab).ok_or(format!("No tab with id: {tab}."))?;
        if !self.reaches(i, &t) {
            return Err("Cannot access contents of the page. Extension manifest must request permission to access the respective host.".into());
        }
        if !t.awake {
            return Err("The tab is asleep.".into());
        }
        let (l, no) = (self.live(i).clone(), self.number());
        let mut hosts: Vec<String> = l.hosts.iter().map(|h| h.text.clone()).collect();
        hosts.extend(self.lent.iter().filter(|x| x.0 == l.id && x.1 == t.id).map(|x| format!("{}/*", x.2)));
        let frames = to.get("frameIds").map(|l| l.as_arr().iter().filter_map(|f| f.as_f64().map(|f| f as u32)).collect());
        let mut s = Shot { no, ext: l.id.clone(), about: l.about.clone(), hosts, frames, all: to.b("allFrames"), now: o.b("injectImmediately"), main: false, user: None, js: vec![], css: vec![], off: false };
        f(&mut s);
        env.inject(t.inst, s);
        self.shots.insert(no, Running { from: who, id, left: 1, inst: t.inst, got: vec![], err: None, since: Instant::now() });
        Ok(Later)
    }
    fn scripts(&mut self, i: usize, l: Vec<Json>) -> Res<Got> {
        self.items[i].extra = l;
        self.keep(i);
        self.regrant(i)?;
        DONE
    }
    /// What has come of a script in one document. `kids`: how many frames in there were told as well.
    pub fn ran(&mut self, inst: u32, no: u32, frame: u32, kids: u32, what: Option<Result<String, String>>, env: &mut dyn Env) {
        let Some(s) = self.shots.get_mut(&no).filter(|s| s.inst == inst) else { return };
        match what {
            Some(Ok(t)) => s.got.push((frame, if json::parse(&t).is_some() { t } else { "null".into() })),
            Some(Err(e)) => {
                s.got.push((frame, "null".into()));
                s.err.get_or_insert(e);
            }
            None => {}
        }
        s.left = s.left - 1 + kids.min(1000) as usize;
        if s.left == 0 {
            self.shot_done(no, env);
        }
    }
    fn shot_done(&mut self, no: u32, env: &mut dyn Env) {
        let Some(mut s) = self.shots.remove(&no) else { return };
        s.got.sort_by_key(|g| g.0);
        let r = match (s.err, s.got.len()) {
            (Some(e), 0 | 1) => Err(e),
            _ => {
                let l: Vec<String> = s.got.iter().map(|(f, t)| format!(r#"{{"frameId":{f},"documentId":"{}-{f}","result":{t}}}"#, s.inst)).collect();
                Ok(Got::Text(format!("[{}]", l.join(","))))
            }
        };
        self.reply(s.from, s.id, r, env);
    }

    // ---- rights

    fn rights(&mut self, i: usize, who: Who, id: f64, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let l = self.live(i).clone();
        let texts = |k: &str| -> Vec<String> { first(a).get(k).map_or(&[][..], Json::as_arr).iter().filter_map(|t| t.as_str().map(String::from)).collect() };
        let (rights, hosts) = (texts("permissions"), texts("origins"));
        let pats = hosts.iter().map(|h| Pattern::parse(h)).collect::<Result<Vec<_>, _>>()?;
        // Those of its content scripts count as well.
        let has = |p: &Pattern| l.hosts.iter().chain(l.m.scripts.iter().flat_map(|s| &s.matches)).any(|h| h.covers(p));
        match name {
            "contains" => Ok(Now((rights.iter().all(|r| l.may(r)) && pats.iter().all(has)).into())),
            "getAll" => {
                let texts = |l: Vec<String>| Json::from(l.into_iter().map(Json::from).collect::<Vec<_>>());
                Ok(Now(obj! {"permissions": texts(l.rights.iter().filter(|r| super::manifest::RIGHTS.contains(&&***r)).cloned().collect()), "origins": texts(l.hosts.iter().map(|h| h.text.clone()).collect())}))
            }
            "request" => {
                if let Some(r) = rights.iter().find(|r| !l.may(r) && !l.m.more_rights.contains(r)) {
                    return Err(if super::manifest::RIGHTS.contains(&&**r) { format!("Only permissions specified in the manifest may be requested: \"{r}\" is not in \"optional_permissions\".") } else { format!("Graviton does not have \"{r}\", so nobody can be allowed to use it.") });
                }
                if let Some(h) = pats.iter().find(|p| !has(p) && !l.m.more_hosts.iter().any(|m| m.covers(p))) {
                    return Err(format!("Only permissions specified in the manifest may be requested: \"{}\" is not in \"optional_host_permissions\".", h.text));
                }
                let (rights, hosts): (Vec<String>, Vec<&Pattern>) = (rights.into_iter().filter(|r| !l.may(r)).collect(), pats.iter().filter(|p| !has(p)).collect());
                let mut wants: Vec<String> = vec![];
                if hosts.iter().any(|h| h.all()) {
                    wants.push("Read and change everything on all websites, also what you type there".into());
                } else if !hosts.is_empty() {
                    wants.push(format!("Read and change everything on {}", hosts.iter().map(|h| h.site()).collect::<Vec<_>>().join(", ")));
                }
                wants.extend(rights.iter().filter_map(|r| super::manifest::words(r)));
                let w = Wish { ext: l.id.clone(), from: who, id, rights, hosts: hosts.iter().map(|h| h.text.clone()).collect() };
                if w.rights.is_empty() && w.hosts.is_empty() {
                    return Ok(Now(true.into()));
                }
                if self.wishes.values().any(|o| o.ext == w.ext) {
                    return Err("There is a question already".into());
                }
                let no = self.number();
                self.wishes.insert(no, w);
                if wants.is_empty() {
                    self.granted(no, true, env);
                } else {
                    env.ask(&l.id, &l.m.name, no, wants);
                }
                Ok(Later)
            }
            "remove" => {
                if rights.iter().any(|r| l.m.rights.contains(r)) || pats.iter().any(|p| l.m.hosts.iter().any(|h| h.covers(p))) {
                    return Err("You cannot remove required permissions.".into());
                }
                let Some(g) = self.items[i].e.agreed.as_mut() else { return Ok(Now(false.into())) };
                g.more_rights.retain(|r| !rights.contains(r));
                g.more_hosts.retain(|h| !hosts.contains(h));
                self.regrant(i)?;
                self.spread(i, env);
                self.fire(i, "permissions.onRemoved", &format!("[{}]", first(a)), env);
                Ok(Now(true.into()))
            }
            _ => Err(format!("chrome.permissions.{name} does not exist")),
        }
    }
    /// What the user says to that.
    pub fn granted(&mut self, ticket: u32, yes: bool, env: &mut dyn Env) {
        let Some(w) = self.wishes.remove(&ticket) else { return };
        let Some(i) = self.find(&w.ext).filter(|i| self.items[*i].live.is_some()) else { return };
        if yes {
            let texts = |l: &[String]| Json::from(l.iter().map(|t| Json::from(t.as_str())).collect::<Vec<_>>());
            let what = obj! {"permissions": texts(&w.rights), "origins": texts(&w.hosts)};
            if let Some(a) = self.items[i].e.agreed.as_mut() {
                a.more_rights.extend(w.rights);
                a.more_hosts.extend(w.hosts);
            }
            if let Err(e) = self.regrant(i) {
                return self.reply(w.from, w.id, Err(e), env);
            }
            self.spread(i, env);
            self.fire(i, "permissions.onAdded", &format!("[{what}]"), env);
        }
        self.reply(w.from, w.id, Ok(Now(yes.into())), env);
    }
    /// Those that are there hear what they may do now, and get the new parts of `chrome` as well.
    fn spread(&self, i: usize, env: &mut dyn Env) {
        let texts = |l: Vec<&str>| Json::from(l.into_iter().map(Json::from).collect::<Vec<_>>());
        let l = self.live(i);
        let t = format!(r#"{{"rights":{},"hosts":{}}}"#, texts(l.rights.iter().map(|r| r.as_str()).collect()), texts(l.hosts.iter().map(|h| h.text.as_str()).collect()));
        self.ends.iter().filter(|e| e.1.ext == l.id).for_each(|e| env.tell(*e.0, t.clone()));
    }
    /// Its rights or its scripts are not the same any more.
    pub(super) fn regrant(&mut self, i: usize) -> Res<()> {
        let extra = scripts(&self.items[i]);
        self.items[i].live = Some(Arc::new(self.shelf.start(&self.items[i].e, extra)?));
        self.publish();
        self.save();
        Ok(())
    }
}

// ---------------------------------------------------------------- tabs

impl Hub {
    /// A tab as this extension may see it.
    pub(super) fn tab(&self, i: usize, l: &[Tab], k: usize) -> Json {
        let t = &l[k];
        let mut j = obj! {
            "id": t.id as f64, "index": k, "windowId": 1., "groupId": -1., "active": t.active, "highlighted": t.active, "selected": t.active, "pinned": false, "incognito": false,
            "audible": t.heard, "mutedInfo": obj! {"muted": false}, "discarded": !t.awake, "autoDiscardable": true, "frozen": false, "status": if t.loading { "loading" } else if t.awake { "complete" } else { "unloaded" },
        };
        t.by.into_iter().for_each(|b| j.set("openerTabId", (b as f64).into()));
        // The title and the icon are still those of the page before while the next one is on its way.
        let (to, here) = (self.sees(i, t, &t.url), self.sees(i, t, &t.here));
        if to {
            j.set("url", t.url.as_str().into());
        }
        if here && !t.title.is_empty() {
            j.set("title", t.title.as_str().into());
        } else if to {
            j.set("title", t.url.as_str().into());
        }
        if here && !t.icon.is_empty() {
            j.set("favIconUrl", t.icon.as_str().into());
        }
        j
    }
    /// Whether it may know what a tab has at `u`, one of its two addresses.
    fn sees(&self, i: usize, t: &Tab, u: &str) -> bool {
        self.live(i).may("tabs") || self.reaches_at(i, t.id, u) || u.starts_with(&format!("{SCHEME}://{}/", self.items[i].e.id))
    }
    /// The addresses that an extension may open: web pages, and its own.
    fn address(&self, i: usize, u: &str) -> Res<String> {
        if u == "about:blank" || matches!(u.trim_end_matches('/'), "chrome://newtab" | "chrome://new-tab-page") {
            return Ok(if u == "about:blank" { u.into() } else { "graviton://newtab/".into() });
        }
        let base = Url::parse(&self.live(i).url("")).unwrap();
        base.join(u).filter(|u| u.is_http() || u.scheme == SCHEME && u.host == base.host).map(|u| u.to_string()).ok_or(format!("Graviton does not open this address for extensions: {u:.200}"))
    }
    fn tabs(&mut self, i: usize, who: Who, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        let l = env.tabs();
        let at = |id: f64| l.iter().position(|t| t.id as f64 == id).ok_or(format!("No tab with id: {id}."));
        // Without a number the active tab is meant.
        let own = || l.iter().position(|t| t.active).ok_or("There is no tab".to_string());
        let which = || first(a).as_f64().map_or_else(own, at);
        let rest = if first(a).as_f64().is_some() { a.get(1).unwrap_or(&Json::Null) } else { first(a) };
        let ids = |j: &Json| -> Vec<f64> { if let Json::Arr(l) = j { l.iter().filter_map(Json::as_f64).collect() } else { j.as_f64().into_iter().collect() } };
        let after = |me: &Hub, env: &mut dyn Env, id: u32| {
            let l = env.tabs();
            l.iter().position(|t| t.id == id).map_or(Json::Null, |k| me.tab(i, &l, k))
        };
        match name {
            "query" => {
                let f = first(a);
                let pats = match f.get("url") {
                    None | Some(Json::Null) => None,
                    Some(u) => Some(u.as_str().into_iter().chain(u.as_arr().iter().filter_map(Json::as_str)).map(Pattern::parse).collect::<Result<Vec<_>, _>>()?),
                };
                let fits = |k: usize, t: &Tab| {
                    let j = self.tab(i, &l, k);
                    ["active", "highlighted", "pinned", "audible", "discarded", "autoDiscardable", "status", "index", "groupId"].iter().all(|k| f.get(k).is_none_or(|v| *v == Json::Null || j.get(k) == Some(v)))
                        && f.get("windowId").and_then(Json::as_f64).is_none_or(|w| w == 1. || w == -2.) && f.get("currentWindow") != Some(&Json::Bool(false)) && f.get("lastFocusedWindow") != Some(&Json::Bool(false)) && f.get("muted") != Some(&Json::Bool(true))
                        && f.get("windowType").is_none_or(|w| w.as_str() == Some("normal"))
                        && pats.as_ref().is_none_or(|p| self.sees(i, t, &t.url) && Url::parse(&t.url).is_some_and(|u| super::pattern::any(p, &u)))
                        && f.get("title").and_then(Json::as_str).is_none_or(|g| self.sees(i, t, &t.here) && super::pattern::glob(g, &t.title, false))
                };
                Ok(Now((0..l.len()).filter(|k| fits(*k, &l[*k])).map(|k| self.tab(i, &l, k)).collect::<Vec<_>>().into()))
            }
            "get" => Ok(Now(self.tab(i, &l, at(first(a).as_f64().ok_or("The number of the tab is missing")?)?))),
            "getCurrent" => Ok(Now(l.iter().position(|t| t.inst == who.0).map_or(Json::Null, |k| self.tab(i, &l, k)))),
            "create" => {
                let u = first(a).get("url").and_then(Json::as_str).map_or(Ok("graviton://newtab/".into()), |u| self.address(i, u))?;
                let show = first(a).get("active").or(first(a).get("selected")).and_then(Json::as_bool).unwrap_or(true);
                let by = first(a).get("openerTabId").and_then(Json::as_f64).map(|o| o as u32).filter(|o| l.iter().any(|t| t.id == *o));
                let id = env.open(&u, show, first(a).get("index").and_then(Json::as_f64).map(|n| n.max(0.) as usize), by).ok_or("The tab could not be opened")?;
                Ok(Now(after(self, env, id)))
            }
            "update" => {
                let t = &l[which()?];
                if let Some(u) = rest.get("url").and_then(Json::as_str) {
                    env.act(t.id, TabDo::Go(self.address(i, u)?));
                }
                if rest.b("active") || rest.b("selected") || rest.b("highlighted") {
                    env.act(t.id, TabDo::Show);
                }
                Ok(Now(after(self, env, t.id)))
            }
            "remove" => {
                let l = ids(first(a)).into_iter().map(|n| at(n).map(|k| l[k].id)).collect::<Res<Vec<_>>>()?;
                l.into_iter().for_each(|t| env.act(t, TabDo::Close));
                DONE
            }
            "reload" => {
                env.act(l[which()?].id, TabDo::Reload(rest.b("bypassCache")));
                DONE
            }
            "goBack" | "goForward" => {
                env.act(l[which()?].id, TabDo::Step(if name == "goBack" { -1 } else { 1 }));
                DONE
            }
            "duplicate" => {
                let k = which()?;
                let id = env.open(&l[k].url, true, Some(k + 1), None).ok_or("The tab could not be opened")?;
                Ok(Now(after(self, env, id)))
            }
            "highlight" => {
                let k = *ids(first(a).get("tabs").unwrap_or(&Json::Null)).first().ok_or("tabs is missing")? as usize;
                env.act(l.get(k).ok_or(format!("No tab at index: {k}."))?.id, TabDo::Show);
                self.windows(i, "getCurrent", &[], env)
            }
            "move" => {
                let to = a.get(1).and_then(|p| p.get("index")).and_then(Json::as_f64).ok_or("index is missing")?;
                let moved = ids(first(a)).into_iter().map(|n| at(n).map(|k| l[k].id)).collect::<Res<Vec<_>>>()?;
                for (n, t) in moved.iter().enumerate() {
                    env.act(*t, TabDo::Move(if to < 0. { usize::MAX } else { to as usize + n }));
                }
                let mut r: Vec<Json> = moved.iter().map(|t| after(self, env, *t)).collect();
                Ok(Now(if let Json::Arr(_) = first(a) { r.into() } else { r.pop().unwrap_or(Json::Null) }))
            }
            "getZoom" => Ok(Now((l[which()?].zoom as f64).into())),
            "setZoom" => {
                let z = a.iter().rev().find_map(Json::as_f64).ok_or("How large is missing")?;
                let t = if a.iter().filter(|j| j.as_f64().is_some()).count() > 1 { which()? } else { own()? };
                env.act(l[t].id, TabDo::Zoom(if z == 0. { 1. } else { z.clamp(0.3, 3.) as f32 }));
                DONE
            }
            "discard" => {
                let t = &l[which()?];
                env.act(t.id, TabDo::Sleep);
                Ok(Now(after(self, env, t.id)))
            }
            _ => Err(format!("chrome.tabs.{name} does not exist in Graviton")),
        }
    }
    fn windows(&mut self, i: usize, name: &str, a: &[Json], env: &mut dyn Env) -> Res<Got> {
        // There is only this one.
        let one = |me: &Hub, env: &mut dyn Env, full: bool| {
            let w = env.window();
            let mut j = obj! {"id": 1., "focused": w.focused, "incognito": false, "alwaysOnTop": false, "type": "normal", "state": w.state, "left": 0., "top": 0., "width": w.w as f64, "height": w.h as f64};
            if full {
                let l = env.tabs();
                j.set("tabs", (0..l.len()).map(|k| me.tab(i, &l, k)).collect::<Vec<_>>().into());
            }
            j
        };
        let full = a.iter().any(|o| o.b("populate"));
        if let Some(n) = first(a).as_f64().filter(|n| *n != 1. && *n != -2.) {
            return Err(format!("No window with id: {n}."));
        }
        Ok(Now(match name {
            "get" | "getCurrent" | "getLastFocused" => one(self, env, full),
            "getAll" => vec![one(self, env, full)].into(),
            // A new window is a new tab here.
            "create" => {
                let u = first(a).get("url").cloned().unwrap_or("chrome://newtab".into());
                let l = u.as_str().into_iter().chain(u.as_arr().iter().filter_map(Json::as_str)).map(|u| self.address(i, u)).collect::<Res<Vec<_>>>()?;
                let l: Vec<u32> = l.iter().filter_map(|u| env.open(u, true, None, None)).collect();
                let (all, mut j) = (env.tabs(), one(self, env, false));
                j.set("tabs", (0..all.len()).filter(|k| l.contains(&all[*k].id)).map(|k| self.tab(i, &all, k)).collect::<Vec<_>>().into());
                j
            }
            "update" => {
                if a.iter().any(|o| o.b("focused")) {
                    env.raise();
                }
                one(self, env, false)
            }
            "remove" => return Err("Extensions cannot close the window of Graviton".into()),
            _ => return Err(format!("chrome.windows.{name} does not exist")),
        }))
    }

    /// Looks what has become of the tabs since the last time, and tells those who want to know.
    pub fn look(&mut self, env: &mut dyn Env) {
        if self.items.iter().all(|x| x.live.is_none()) {
            return;
        }
        let new = env.tabs();
        if new == self.seen {
            return;
        }
        let old = std::mem::replace(&mut self.seen, new.clone());
        self.lent.retain(|l| new.iter().any(|t| t.id == l.1 && (t.here.is_empty() || origin(&t.here) == l.2)));
        self.desks(&new);
        let was: HashMap<u32, &Tab> = old.iter().map(|t| (t.id, t)).collect();
        for x in &mut self.items {
            x.faces.retain(|t, _| new.iter().any(|n| n.id == *t));
        }
        self.went(&old, &new, env);
        self.flow(&new, env);
        if old.iter().any(|t| !new.iter().any(|n| n.id == t.id)) {
            self.fire_may("sessions", "sessions.onChanged", "[]", env);
        }
        for i in (0..self.items.len()).filter(|i| self.items[*i].live.is_some()).collect::<Vec<_>>() {
            for t in old.iter().filter(|t| !new.iter().any(|n| n.id == t.id)) {
                self.fire(i, "tabs.onRemoved", &format!(r#"[{},{{"windowId":1,"isWindowClosing":false}}]"#, t.id), env);
            }
            for (k, t) in new.iter().enumerate() {
                let Some(o) = was.get(&t.id) else {
                    let j = self.tab(i, &new, k);
                    self.fire(i, "tabs.onCreated", &format!("[{j}]"), env);
                    if t.awake && !t.loading {
                        // Its page was there faster than this looks.
                        self.updated(i, t.id, vec![("status".into(), "complete".into())], &j, env);
                    }
                    continue;
                };
                let (a, b) = (self.tab(i, &old, old.iter().position(|x| x.id == t.id).unwrap()), self.tab(i, &new, k));
                let mut diff: Vec<(String, Json)> = ["status", "url", "title", "favIconUrl", "audible", "discarded"].iter().filter(|f| a.get(f) != b.get(f)).filter_map(|f| Some((f.to_string(), b.get(f)?.clone()))).collect();
                // The address belongs to the news that something is loading.
                if t.loading && !o.loading && self.sees(i, t, &t.url) && !diff.iter().any(|d| d.0 == "url") {
                    diff.push(("url".into(), t.url.as_str().into()));
                }
                if t.url != o.url && !t.loading && !o.loading && t.awake {
                    diff.push(("status".into(), "complete".into()));
                }
                if !diff.is_empty() {
                    self.updated(i, t.id, diff, &b, env);
                }
                if t.active && !o.active {
                    self.shown(i, t.id, env);
                }
            }
            if let Some(t) = new.iter().find(|t| t.active && !was.contains_key(&t.id)) {
                self.shown(i, t.id, env);
            }
            // One that has another place among those that are still there.
            let both = |l: &[Tab], o: &[Tab]| l.iter().filter(|t| o.iter().any(|x| x.id == t.id)).map(|t| t.id).collect::<Vec<_>>();
            let (a, b) = (both(&old, &new), both(&new, &old));
            if a != b {
                let without = |l: &[u32], t: u32| l.iter().copied().filter(|x| *x != t).collect::<Vec<_>>();
                if let Some(t) = a.iter().find(|t| without(&a, **t) == without(&b, **t)) {
                    let place = |l: &[Tab]| l.iter().position(|x| x.id == *t).unwrap();
                    self.fire(i, "tabs.onMoved", &format!(r#"[{t},{{"windowId":1,"fromIndex":{},"toIndex":{}}}]"#, place(&old), place(&new)), env);
                }
            }
        }
        self.changed = true;
    }
    fn updated(&mut self, i: usize, id: u32, diff: Vec<(String, Json)>, tab: &Json, env: &mut dyn Env) {
        let text = format!(r#"{{"event":"tabs.onUpdated","filter":true,"args":[{id},{},{tab}]}}"#, Json::Obj(diff));
        self.fire_to(i, "tabs.onUpdated", text, &|_, _| true, env);
    }
    fn shown(&mut self, i: usize, id: u32, env: &mut dyn Env) {
        self.fire(i, "tabs.onActivated", &format!(r#"[{{"tabId":{id},"windowId":1}}]"#), env);
        self.fire(i, "tabs.onHighlighted", &format!(r#"[{{"tabIds":[{id}],"windowId":1}}]"#), env);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::MutexGuard;

    /// A window without anything in it, which notes what it is told to do.
    #[derive(Default)]
    pub struct Fake {
        pub tabs: Vec<Tab>,
        pub said: Vec<(Who, String)>,
        shots: Vec<(u32, Shot)>,
        did: Vec<(u32, TabDo)>,
        wakes: u32,
        pub rests: Vec<u32>,
        pub pops: Vec<String>,
        pub notes: Vec<Notice>,
        pub files: Vec<Loaded>,
        pub saves: Vec<Save>,
        pub words: Vec<(u32, String)>,
        asks: Vec<(u32, Vec<String>)>,
        pub jar: Jar,
        pub past: History,
        pub closed: Vec<Closed>,
        pub cleared: Vec<(bool, bool, bool)>,
        pub panels: Vec<String>,
        /// Nobody has done anything.
        pub calm: bool,
        pub still: u64,
    }
    impl Env for Fake {
        fn tabs(&self) -> Vec<Tab> {
            // Without another address the page is there.
            self.tabs.iter().map(|t| Tab { here: if t.here.is_empty() { t.url.clone() } else { t.here.clone() }, ..t.clone() }).collect()
        }
        fn window(&self) -> Win {
            Win { w: 800, h: 600, focused: true, state: "normal" }
        }
        fn tell(&mut self, who: Who, text: String) {
            self.said.push((who, text));
        }
        fn inject(&mut self, inst: u32, s: Shot) {
            self.shots.push((inst, s));
        }
        fn open(&mut self, url: &str, show: bool, _: Option<usize>, by: Option<u32>) -> Option<u32> {
            let id = self.tabs.len() as u32 + 1;
            self.tabs.push(Tab { id, inst: id * 10, url: url.into(), awake: true, active: show, by, zoom: 1., ..Default::default() });
            Some(id)
        }
        fn act(&mut self, tab: u32, what: TabDo) {
            self.did.push((tab, what));
        }
        fn wake(&mut self, _: &str) -> Option<u32> {
            self.wakes += 1;
            Some(900 + self.wakes)
        }
        fn rest(&mut self, inst: u32) {
            self.rests.push(inst);
        }
        fn pop(&mut self, _: &str, path: &str) -> bool {
            self.pops.push(path.into());
            true
        }
        fn note(&mut self, n: Notice) {
            self.notes.push(n);
        }
        fn unnote(&mut self, _: &str, _: &str) {}
        fn loads(&self) -> Vec<Loaded> {
            self.files.clone()
        }
        fn save(&mut self, s: Save) -> Option<u32> {
            let no = self.files.len() as u32 + 1;
            self.files.push(Loaded { no, url: s.url.clone(), path: s.name.clone(), state: "in_progress", by: Some(s.by.clone()), ..Default::default() });
            self.saves.push(s);
            Some(no)
        }
        fn load_do(&mut self, what: &str, no: u32) {
            self.files.retain(|f| what != "forget" || f.no != no);
        }
        fn picture(&mut self) -> Option<Arc<Bitmap>> {
            Some(Arc::new(Bitmap::new(2, 2)))
        }
        fn later(&mut self, who: Who, id: f64, f: Box<dyn FnOnce() -> Json + Send>) {
            let text = format!(r#"{{"id":{id},"ok":{}}}"#, f());
            self.said.push((who, text));
        }
        fn clip(&mut self, who: Who, id: f64) {
            self.said.push((who, format!(r#"{{"id":{id},"ok":"copied"}}"#)));
        }
        fn suggest(&mut self, no: u32, l: Json) {
            self.words.push((no, l.to_string()));
        }
        fn screen(&self) -> (f64, f64, f64) {
            (1920., 1080., 1.)
        }
        fn ask(&mut self, _: &str, _: &str, ticket: u32, wants: Vec<String>) {
            self.asks.push((ticket, wants));
        }
        fn raise(&mut self) {}
        fn jar(&mut self, f: &mut dyn FnMut(&mut Jar)) {
            f(&mut self.jar);
        }
        fn listen(&mut self, on: bool) {
            self.jar.news = on.then(|| crate::net::cookies::News { list: vec![], tell: Box::new(|| {}) });
        }
        fn past(&mut self) -> &mut History {
            &mut self.past
        }
        fn closed(&mut self) -> &mut Vec<Closed> {
            &mut self.closed
        }
        fn reopen(&mut self, c: Closed) {
            self.open(&c.url, true, None, None);
        }
        fn engine(&self) -> String {
            "https://find.test/?q=%s".into()
        }
        fn clear(&mut self, cache: bool, cookies: bool, history: bool) {
            self.cleared.push((cache, cookies, history));
        }
        fn idle(&self) -> Duration {
            Duration::from_secs(self.still)
        }
        fn panel(&mut self, _: &str, path: &str) -> bool {
            self.panels.push(path.into());
            !self.calm
        }
    }
    impl Fake {
        /// What has been said since the last time.
        pub fn news(&mut self) -> Vec<(Who, Json)> {
            std::mem::take(&mut self.said).into_iter().map(|(w, t)| (w, json::parse(&t).unwrap_or_else(|| panic!("{t}")))).collect()
        }
    }
    /// A hub with one extension that is on, whose name comes along.
    pub struct Set(pub Hub, pub Fake, pub String, #[allow(dead_code)] MutexGuard<'static, ()>);
    impl Set {
        pub fn new(m: &str, files: &[(&str, &str)]) -> Set {
            let alone = store::tests::alone();
            traffic::tests::anew();
            let dir = folder::tests::place(&format!("hub-{:?}", std::thread::current().id()).replace(['(', ')'], ""));
            let mut l: Files = files.iter().map(|f| (f.0.to_string(), f.1.as_bytes().to_vec())).collect();
            l.push(("manifest.json".into(), format!(r#"{{"manifest_version": 3, "name": "T", "version": "1", {m}}}"#).into_bytes()));
            let mut env = Fake::default();
            env.open("https://a.hub.test/x", true, None, None);
            env.open("https://b.hub.test/y", false, None, None);
            env.tabs[0].title = "A".into();
            let mut h = Hub::open(dir, &mut env);
            let id = h.add("somewhere", &l, true, &mut env).unwrap();
            Set(h, env, id, alone)
        }
        /// Of which site an end is, and its address.
        pub fn end(&self, who: Who) -> (String, String) {
            let e = &self.0.ends[&who];
            (e.origin.clone(), e.url.clone())
        }
        fn word(&mut self, who: Who, what: Say) {
            self.0.hear(who.0, Word { end: who.1, ext: self.2.clone(), what }, &mut self.1);
        }
        pub fn say(&mut self, who: Who, t: &str) {
            self.word(who, Say::Say(t.into()));
        }
        pub fn page(&mut self, who: Who, url: &str, kind: Kind) {
            let url = if kind == Kind::Content { url.into() } else { format!("{SCHEME}://{}/{url}", self.2) };
            self.word(who, Say::Open { url, frame: 0, kind });
        }
        /// The background script starts and listens for this.
        pub fn back(&mut self, hears: &[&str]) -> Who {
            let who = (900 + self.1.wakes, 7);
            self.page(who, "bg.js", Kind::Worker);
            hears.iter().for_each(|h| self.say(who, &format!(r#"{{"on":{},"yes":true}}"#, quoted(h))));
            self.say(who, r#"{"ready":true}"#);
            who
        }
        /// The answer to a call.
        pub fn call(&mut self, who: Who, what: &str, args: &str) -> Result<Json, String> {
            self.1.said.clear();
            self.say(who, &format!(r#"{{"id":5,"do":"{what}","args":{args}}}"#));
            let l = self.1.news();
            let a = l.into_iter().find(|n| n.0 == who && n.1.n("id") == 5.).unwrap_or_else(|| panic!("no answer to {what}")).1;
            a.get("err").map_or(Ok(a.get("ok").cloned().unwrap_or(Json::Null)), |e| Err(e.as_str().unwrap().into()))
        }
    }
    fn j(t: &str) -> Json {
        json::parse(t).unwrap()
    }
    const WORKER: &str = r#""background": {"service_worker": "bg.js"}"#;
    const PAGE: Who = (50, 1);
    const TAB: Who = (10, 1);

    #[test]
    fn a_background_script_is_there_when_somebody_needs_it() {
        let mut s = Set::new(&format!(r#"{WORKER}, "permissions": ["alarms"]"#), &[("bg.js", "")]);
        // The first time it always starts, and hears why.
        assert_eq!(s.1.wakes, 1);
        let w = s.back(&["runtime.onMessage", "runtime.onInstalled", "alarms.onAlarm"]);
        assert_eq!(s.1.news(), [(w, j(r#"{"event":"runtime.onInstalled","args":[{"reason":"install"}]}"#))]);
        // Nobody needs it.
        s.0.items[0].back.used = Some(Instant::now() - IDLE);
        assert!(s.0.turn(&mut s.1).is_none());
        assert_eq!((s.1.rests.as_slice(), s.0.ends.len()), (&[901][..], 0));
        // A message waits until it has run.
        s.page(TAB, "https://a.hub.test/x", Kind::Content);
        s.say(TAB, r#"{"id":1,"do":"runtime.sendMessage","args":[null,{"a":[1,"é"]},null]}"#);
        assert_eq!((s.1.wakes, s.1.said.len()), (2, 0));
        let w = s.back(&["runtime.onMessage", "alarms.onAlarm"]);
        let l = s.1.news();
        let (to, m) = &l[0];
        let sender = m.get("args").unwrap().as_arr()[1].clone();
        assert_eq!((*to, m.s("event"), &m.get("args").unwrap().as_arr()[0]), (w, "runtime.onMessage", &j(r#"{"a":[1,"é"]}"#)));
        assert_eq!((sender.s("url"), sender.s("id") == s.2, sender.n("frameId"), sender.get("tab").unwrap().n("id")), ("https://a.hub.test/x", true, 0., 1.));
        // Its address is a secret for one that may not see it.
        assert!(sender.get("tab").unwrap().get("url").is_none());
        let n = m.n("ask");
        s.say(w, &format!(r#"{{"answer":{n},"ok":{{"b":1}}}}"#));
        s.say(w, &format!(r#"{{"answer":{n},"ok":2}}"#));
        assert_eq!(s.1.news(), [(TAB, j(r#"{"id":1,"ok":{"b":1}}"#))]);
        // An answer that never comes.
        s.say(TAB, r#"{"id":2,"do":"runtime.sendMessage","args":[null,1,null]}"#);
        let n = s.1.news()[0].1.n("ask");
        s.say(w, &format!(r#"{{"answer":{n},"none":true}}"#));
        assert_eq!(s.1.news(), [(TAB, j(r#"{"id":2,"none":true}"#))]);
        s.say(TAB, r#"{"id":3,"do":"runtime.sendMessage","args":[null,1,null]}"#);
        s.0.gone(w.0, &mut s.1);
        assert_eq!(s.1.news().last().unwrap(), &(TAB, j(r#"{"id":3,"none":true}"#)));
        // An alarm wakes it as well.
        s.0.items[0].alarms.push(Alarm { name: "x".into(), at: now() - 5., every: None });
        s.0.turn(&mut s.1);
        assert_eq!((s.1.wakes, s.0.items[0].alarms.len()), (3, 0));
        let w = s.back(&["alarms.onAlarm"]);
        let l = s.1.news();
        assert_eq!((l[0].0, l[0].1.s("event"), l[0].1.get("args").unwrap().as_arr()[0].s("name")), (w, "alarms.onAlarm", "x"));
        // Nobody listens for messages any more.
        assert_eq!(s.call(TAB, "runtime.sendMessage", "[null,1,null]").unwrap_err(), NOBODY);
    }

    #[test]
    fn ports_lead_there_and_back() {
        let mut s = Set::new(WORKER, &[("bg.js", "")]);
        let w = s.back(&["runtime.onConnect"]);
        s.0.gone(w.0, &mut s.1);
        s.page(TAB, "https://a.hub.test/x", Kind::Content);
        s.1.said.clear();
        s.say(TAB, r#"{"port":4,"do":"runtime.connect","args":[null,{"name":"p"}]}"#);
        s.say(TAB, r#"{"port":4,"msg":"early"}"#);
        let w = s.back(&["runtime.onConnect"]);
        let l = s.1.news();
        let no = l[0].1.n("port");
        assert!(no < 0. && l[0].1.s("name") == "p" && l[0].0 == w);
        assert_eq!(l[1], (w, j(&format!(r#"{{"port":{no},"msg":"early"}}"#))));
        s.say(w, &format!(r#"{{"port":{no},"msg":[1]}}"#));
        assert_eq!(s.1.news(), [(TAB, j(r#"{"port":4,"msg":[1]}"#))]);
        // Nobody else can speak in there.
        s.page((20, 1), "https://b.hub.test/y", Kind::Content);
        s.say((20, 1), &format!(r#"{{"port":{no},"msg":"x"}}"#));
        assert!(s.1.news().is_empty());
        s.word(TAB, Say::Shut);
        assert_eq!(s.1.news(), [(w, j(&format!(r#"{{"port":{no},"shut":true}}"#)))]);
        // To a tab, and nobody is there.
        s.say(w, r#"{"port":1,"do":"tabs.connect","args":[2,{"name":""}]}"#);
        assert_eq!(s.1.news()[0].1.s("err"), NOBODY);
    }

    #[test]
    fn scripts_in_web_pages_can_do_little() {
        let mut s = Set::new(&format!(r#"{WORKER}, "permissions": ["storage", "tabs", "scripting", "alarms", "contextMenus"], "host_permissions": ["https://a.hub.test/*"], "action": {{}}"#), &[("bg.js", "")]);
        s.page(TAB, "https://a.hub.test/x", Kind::Content);
        for what in ["tabs.query", "scripting.executeScript", "alarms.create", "action.setTitle", "permissions.request", "contextMenus.create", "windows.getAll", "runtime.reload", "nonsense.x"] {
            assert!(s.call(TAB, what, "[{}]").unwrap_err().contains("Only the extension itself"), "{what}");
        }
        assert_eq!(s.call(TAB, "storage.local.set", r#"[{"k":1}]"#), Ok(Json::Null));
        assert_eq!(s.call(TAB, "storage.local.get", "[null]"), Ok(j(r#"{"k":1}"#)));
        assert!(s.call(TAB, "storage.session.get", "[null]").is_err());
        // Whoever has taken over the process of a page cannot be the extension itself there.
        let id = s.2.clone();
        s.word((10, 2), Say::Open { url: "https://a.hub.test/x".into(), frame: 0, kind: Kind::Page });
        s.word((10, 3), Say::Open { url: format!("{SCHEME}://{id}/bg.js"), frame: 0, kind: Kind::Worker });
        s.1.said.clear();
        s.say((10, 2), r#"{"id":1,"do":"tabs.query","args":[{}]}"#);
        s.say((10, 3), r#"{"id":1,"do":"tabs.query","args":[{}]}"#);
        assert!(s.1.said.is_empty());
        // Its scripts hear of what is stored, but only the extension's own pages of what is only for them.
        let w = s.back(&["storage.onChanged"]);
        s.say(TAB, r#"{"on":"storage.onChanged","yes":true}"#);
        s.1.said.clear();
        s.say(w, r#"{"id":1,"do":"storage.session.set","args":[{"s":1}]}"#);
        assert_eq!(s.1.news().iter().map(|n| n.0).collect::<Vec<_>>(), [w, w]);
        assert!(s.call(w, "storage.session.setAccessLevel", r#"[{"accessLevel":"TRUSTED_AND_UNTRUSTED_CONTEXTS"}]"#).is_ok());
        assert_eq!(s.call(TAB, "storage.session.get", r#"["s"]"#), Ok(j(r#"{"s":1}"#)));
    }

    /// A website can have a page of an extension in a frame, and its process can say that it does.
    #[test]
    fn lent_pages_are_guests() {
        let web = r#""web_accessible_resources": [{"resources": ["in/*"], "matches": ["https://a.hub.test/*", "https://b.hub.test/*"]}]"#;
        let mut s = Set::new(&format!(r#"{WORKER}, {web}, "permissions": ["storage"], "content_scripts": [{{"matches": ["https://b.hub.test/*"], "js": ["bg.js"]}}]"#), &[("bg.js", ""), ("in/x.html", "")]);
        let w = s.back(&["runtime.onMessage"]);
        let own = |s: &Set, f: &str| format!("{SCHEME}://{}/{f}", s.2);
        let from = |s: &mut Set, who: Who| -> (String, String) {
            s.1.said.clear();
            s.say(who, r#"{"id":1,"do":"runtime.sendMessage","args":[null,"hi",null]}"#);
            let l = s.1.news();
            let m = &l.iter().find(|n| n.0 == w).unwrap().1.get("args").unwrap().as_arr()[1];
            (m.s("url").into(), m.s("origin").into())
        };
        let lent = own(&s, "in/x.html?a#b");
        for (n, frame, url, want) in [(1, 3, lent.clone(), lent.clone()), (2, 0, own(&s, "bg.js"), "https://a.hub.test/x".into()), (3, 4, own(&s, "in/../bg.js"), "https://a.hub.test/x".into()), (4, 4, own(&s, "%62g.js"), "https://a.hub.test/x".into())] {
            s.word((10, n), Say::Open { url, frame, kind: Kind::Content });
            // The background script must be able to believe where it comes from.
            assert_eq!(from(&mut s, (10, n)), (want, "https://a.hub.test".into()));
            assert!(s.call((10, n), "storage.local.get", "[null]").unwrap_err().contains("not allowed"));
            s.say((10, n), r#"{"on":"storage.onChanged","yes":true}"#);
        }
        // On the other site its scripts could read all that anyway.
        s.word((20, 1), Say::Open { url: lent.clone(), frame: 3, kind: Kind::Content });
        assert_eq!(from(&mut s, (20, 1)), (lent, "https://b.hub.test".into()));
        s.say((20, 1), r#"{"on":"storage.onChanged","yes":true}"#);
        s.1.said.clear();
        assert!(s.call((20, 1), "storage.local.set", r#"[{"k":1}]"#).is_ok());
        s.say(w, r#"{"id":1,"do":"storage.local.set","args":[{"k":2}]}"#);
        assert_eq!(s.1.news().iter().filter(|n| n.1.s("event") == "storage.onChanged").map(|n| n.0).collect::<Vec<_>>(), [(20, 1)]);
    }

    #[test]
    fn nobody_can_flood_the_hub() {
        let mut s = Set::new(&format!(r#"{WORKER}, "permissions": ["storage", "tabs"]"#), &[("bg.js", "")]);
        s.page(TAB, "https://a.hub.test/x", Kind::Content);
        // Scripts in pages hear of nothing but messages and what is stored.
        for n in ["tabs.onUpdated", "permissions.onAdded", "alarms.onAlarm", "runtime.onMessage", "storage.onChanged", &format!("storage.{}", "x".repeat(200))] {
            s.say(TAB, &format!(r#"{{"on":"{n}","yes":true}}"#));
        }
        assert_eq!(s.0.ends[&TAB].hears.iter().collect::<Vec<_>>(), ["runtime.onMessage", "storage.onChanged"]);
        // There can only be so many of them.
        for n in 2..3 * ENDS as u32 {
            s.page((10, n), "https://a.hub.test/x", Kind::Content);
        }
        assert_eq!(s.0.ends.len(), ENDS);
        // Of messages that nobody answers, too, and of those that wait for the background script.
        let long = format!(r#"{{"id":1,"do":"runtime.sendMessage","args":[null,"{}",null]}}"#, "x".repeat(HEAVY / 50));
        s.back(&["runtime.onMessage"]);
        s.0.items[0].back = Back::default();
        for _ in 0..100 {
            s.say(TAB, &long);
        }
        assert!(s.0.items[0].queue.len() < 51 && s.1.said.last().unwrap().1.contains("Too much waits"));
        for n in 2..4 {
            for _ in 0..2 * WAITING {
                s.say((10, n), r#"{"id":1,"do":"runtime.sendMessage","args":[null,1,null]}"#);
            }
        }
        assert!(s.0.items[0].queue.len() <= WAITING && s.0.asks.len() <= WAITING);
        // What is hard to read is not read at all.
        let had = s.0.items[0].log.len();
        s.say(TAB, &format!(r#"{{"id":1,"do":"storage.local.set","args":[[{}0]]}}"#, "0,".repeat(VALUES + 1)));
        assert_eq!(s.0.items[0].log.len(), had + 1);
        assert_eq!((values(r#"{"a":[1,2,"x,[\"{"]}"#), values("")), (4, 0));
    }

    #[test]
    fn tabs_are_seen_as_far_as_allowed() {
        let mut s = Set::new(r#""host_permissions": ["https://a.hub.test/*"]"#, &[]);
        s.page(PAGE, "popup.html", Kind::Page);
        let l = s.call(PAGE, "tabs.query", "[{}]").unwrap();
        let l = l.as_arr();
        assert_eq!((l.len(), l[0].s("url"), l[0].s("title"), l[1].get("url")), (2, "https://a.hub.test/x", "A", None));
        let ids = |r: Json| r.as_arr().iter().map(|t| t.n("id")).collect::<Vec<_>>();
        assert_eq!(ids(s.call(PAGE, "tabs.query", r#"[{"active":true,"currentWindow":true}]"#).unwrap()), [1.]);
        assert_eq!(ids(s.call(PAGE, "tabs.query", r#"[{"url":"*://*.hub.test/*"}]"#).unwrap()), [1.]);
        assert!(s.call(PAGE, "tabs.get", "[77]").unwrap_err().contains("No tab"));
        // It opens web pages and its own, and nothing else.
        for bad in ["file:///C:/x", "graviton://settings/", "javascript:alert(1)", "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/x", "data:text/html,x"] {
            assert!(s.call(PAGE, "tabs.create", &format!(r#"[{{"url":"{bad}"}}]"#)).is_err(), "{bad}");
        }
        assert!(s.call(PAGE, "tabs.create", r#"[{"url":"options.html","active":false}]"#).unwrap().s("url").ends_with("/options.html"));
        assert!(s.call(PAGE, "tabs.update", r#"[2,{"url":"https://c.hub.test/"}]"#).is_ok());
        assert_eq!(s.1.did, [(2, TabDo::Go("https://c.hub.test/".into()))]);
        // What changes is told.
        s.0.look(&mut s.1);
        for e in ["onUpdated", "onActivated", "onRemoved"] {
            s.say(PAGE, &format!(r#"{{"on":"tabs.{e}","yes":true}}"#));
        }
        s.1.said.clear();
        (s.1.tabs[0].loading, s.1.tabs[1].title) = (true, "secret".into());
        s.0.look(&mut s.1);
        let l = s.1.news();
        assert_eq!((l.len(), &l[0].1.get("args").unwrap().as_arr()[..2]), (1, &[j("1"), j(r#"{"status":"loading","url":"https://a.hub.test/x"}"#)][..]));
        (s.1.tabs[0].active, s.1.tabs[2].active) = (false, true);
        s.1.tabs.remove(1);
        s.0.look(&mut s.1);
        assert_eq!(s.1.news().iter().map(|n| n.1.s("event").to_string()).collect::<Vec<_>>(), ["tabs.onRemoved", "tabs.onActivated"]);
    }

    #[test]
    fn scripts_run_only_where_the_extension_may() {
        let m = r#""permissions": ["scripting", "activeTab"], "host_permissions": ["https://b.hub.test/*"], "action": {"default_title": "Press"}"#;
        let mut s = Set::new(m, &[("a.js", "1"), ("a.css", "b{}")]);
        s.page(PAGE, "popup.html", Kind::Page);
        let run = |tab: u32| format!(r#"[{{"target":{{"tabId":{tab}}},"files":["a.js"]}}]"#);
        assert!(s.call(PAGE, "scripting.executeScript", &run(1)).unwrap_err().contains("Cannot access"));
        assert!(s.call(PAGE, "scripting.executeScript", r#"[{"target":{"tabId":2},"files":["none.js"]}]"#).unwrap_err().contains("none.js"));
        s.1.said.clear();
        s.say(PAGE, &format!(r#"{{"id":1,"do":"scripting.executeScript","args":{}}}"#, run(2)));
        let (inst, shot) = s.1.shots.pop().unwrap();
        assert_eq!((inst, &*shot.js[0].1, shot.main, shot.hosts.as_slice()), (20, "1", false, &["https://b.hub.test/*".to_string()][..]));
        // Frames answer for themselves, and nobody else for them.
        s.0.ran(10, shot.no, 0, 0, Some(Ok("666".into())), &mut s.1);
        s.0.ran(20, shot.no, 0, 1, Some(Ok("1".into())), &mut s.1);
        assert!(s.1.said.is_empty());
        s.0.ran(20, shot.no, 3, 0, Some(Ok("no json".into())), &mut s.1);
        let l = s.1.news();
        assert_eq!(l[0].1.get("ok").unwrap().as_arr().iter().map(|r| (r.n("frameId"), r.get("result").unwrap().clone())).collect::<Vec<_>>(), [(0., 1.into()), (3., Json::Null)]);
        // The page has gone before it could answer.
        s.say(PAGE, &format!(r#"{{"id":2,"do":"scripting.executeScript","args":{}}}"#, run(2)));
        s.0.moved(20, &mut s.1);
        assert_eq!(s.1.news(), [(PAGE, j(r#"{"id":2,"ok":[]}"#))]);
        // Where the user presses the button it may do so as well, until the tab goes somewhere else.
        let id = s.2.clone();
        s.0.click(&id, &mut s.1);
        s.say(PAGE, &format!(r#"{{"id":3,"do":"scripting.insertCSS","args":[{{"target":{{"tabId":1}},"files":["a.css"]}}]}}"#));
        let (inst, shot) = s.1.shots.pop().unwrap();
        assert_eq!((inst, shot.css.len(), shot.hosts.last().unwrap().as_str()), (10, 1, "https://a.hub.test/*"));
        assert!(Pattern::parse(shot.hosts.last().unwrap()).unwrap().reaches(&Url::parse("https://a.hub.test/x").unwrap()));
        s.1.tabs[0].url = "https://c.hub.test/".into();
        s.0.look(&mut s.1);
        assert!(s.call(PAGE, "scripting.executeScript", &run(1)).is_err());
        // Scripts that it adds stay.
        let add = r#"[[{"id":"x","js":["a.js"],"matches":["https://b.hub.test/*"]}]]"#;
        assert_eq!(s.call(PAGE, "scripting.registerContentScripts", add), Ok(Json::Null));
        assert!(s.call(PAGE, "scripting.registerContentScripts", add).unwrap_err().contains("Duplicate"));
        assert_eq!(s.0.live(0).at(&Url::parse("https://b.hub.test/y").unwrap()).unwrap().parts.len(), 1);
        assert_eq!(s.call(PAGE, "scripting.getRegisteredContentScripts", "[]").unwrap().as_arr()[0].s("id"), "x");
    }

    #[test]
    fn more_rights_need_a_yes() {
        let mut s = Set::new(r#""optional_permissions": ["tabs"], "optional_host_permissions": ["https://*.hub.test/*"]"#, &[]);
        s.page(PAGE, "popup.html", Kind::Page);
        assert_eq!(s.call(PAGE, "permissions.contains", r#"[{"permissions":["tabs"]}]"#), Ok(false.into()));
        assert!(s.call(PAGE, "permissions.request", r#"[{"permissions":["storage"]}]"#).is_err());
        assert!(s.call(PAGE, "permissions.request", r#"[{"origins":["https://other.test/*"]}]"#).is_err());
        let ask = r#"{"id":1,"do":"permissions.request","args":[{"permissions":["tabs"],"origins":["https://b.hub.test/*"]}]}"#;
        s.1.said.clear();
        s.say(PAGE, ask);
        let (no, wants) = s.1.asks.pop().unwrap();
        assert!(s.1.said.is_empty() && wants[0].contains("b.hub.test") && wants.len() == 2, "{wants:?}");
        s.0.granted(no, false, &mut s.1);
        assert_eq!(s.1.news(), [(PAGE, j(r#"{"id":1,"ok":false}"#))]);
        s.say(PAGE, ask);
        let no = s.1.asks.pop().unwrap().0;
        s.0.granted(no, true, &mut s.1);
        let l = s.1.news();
        assert_eq!((l[0].1.get("hosts").unwrap().as_arr().len(), &l[1].1), (1, &j(r#"{"id":1,"ok":true}"#)));
        assert_eq!(s.call(PAGE, "permissions.contains", r#"[{"permissions":["tabs"],"origins":["https://b.hub.test/*"]}]"#), Ok(true.into()));
        assert_eq!(s.call(PAGE, "tabs.get", "[1]").unwrap().s("url"), "https://a.hub.test/x");
        assert_eq!(s.call(PAGE, "permissions.remove", r#"[{"permissions":["tabs"]}]"#), Ok(true.into()));
        assert!(s.call(PAGE, "tabs.get", "[1]").unwrap().get("url").is_none());
    }

    #[test]
    fn an_extension_that_wants_more_has_to_ask_again() {
        let mut s = Set::new(r#""permissions": ["storage"]"#, &[]);
        let id = s.2.clone();
        let files = |m: &str| -> Files { vec![("manifest.json".into(), format!(r#"{{"manifest_version": 3, "name": "T", "version": "2", {m}}}"#).into_bytes())] };
        let on = |s: &Set| s.0.items[0].live.is_some();
        let more = files(r#""permissions": ["storage"], "host_permissions": ["<all_urls>"]"#);
        // Whoever named it on the command line has agreed to whatever they write into it.
        s.0.add("somewhere", &more, false, &mut s.1).unwrap();
        assert!(on(&s) && !s.0.asks(0));
        s.0.remove(&id, &mut s.1);
        s.0.add("somewhere", &files(r#""permissions": ["storage"]"#), false, &mut s.1).unwrap();
        assert!(!on(&s) && s.0.asks(0) && s.0.is_strange(&id));
        s.0.agree(&id, &mut s.1);
        // Its menus and the tabs with its pages belong to the old files.
        s.0.items[0].extra = vec![Json::Null];
        s.0.keep(0);
        let mine = s.1.open(&format!("{SCHEME}://{id}/a.html"), true, None, None).unwrap();
        s.0.add("somewhere", &files(r#""permissions": ["storage"]"#), false, &mut s.1).unwrap();
        assert!(on(&s) && !s.0.asks(0) && s.0.items[0].extra.is_empty());
        assert_eq!(std::mem::take(&mut s.1.did), [(mine, TabDo::Reload(false))]);
        s.0.add("somewhere", &more, false, &mut s.1).unwrap();
        assert!(!on(&s) && s.0.asks(0) && !s.0.is_strange(&id));
        assert_eq!(std::mem::take(&mut s.1.did), [(mine, TabDo::Close)]);
        s.0.switch(&id, true, &mut s.1);
        assert!(!on(&s), "it cannot be turned on without an answer");
        // Nor by a list that says so.
        s.0.items[0].e.on = true;
        assert!(s.0.shelf.start(&s.0.items[0].e, vec![]).is_err());
        s.0.items[0].e.on = false;
        s.0.agree(&id, &mut s.1);
        assert!(on(&s));
        // What it was stays, and so does that it is off.
        s.0.switch(&id, false, &mut s.1);
        s.0.finish();
        let h = Hub::open(s.0.shelf.0.clone(), &mut s.1);
        assert!(h.items.len() == 1 && h.items[0].live.is_none() && !h.asks(0));
        s.0.remove(&id, &mut s.1);
        assert!(s.0.is_empty() && !s.0.shelf.dir(&id).exists());
    }

    #[test]
    fn buttons_and_menus() {
        use super::super::face::Spot;
        let m = r#""permissions": ["contextMenus"], "action": {"default_title": "Press", "default_popup": "p.html"}"#;
        let mut s = Set::new(&format!("{WORKER}, {m}"), &[("bg.js", ""), ("p.html", "")]);
        let w = s.back(&["action.onClicked", "contextMenus.onClicked"]);
        let id = s.2.clone();
        assert!(s.call(w, "action.setBadgeText", r#"[{"text":"12"}]"#).is_ok());
        assert!(s.call(w, "action.setBadgeText", r#"[{"text":"tab","tabId":2}]"#).is_ok());
        assert!(s.call(w, "action.setBadgeBackgroundColor", r##"[{"color":"#0000ff"}]"##).is_ok());
        assert!(s.call(w, "action.setBadgeText", r#"[{"text":"x","tabId":9}]"#).is_err());
        let b = |s: &Set, tab| { let l = s.0.buttons(tab); let b = &l.as_arr()[0]; (b.s("title").to_string(), b.s("badge").to_string(), b.s("color").to_string()) };
        assert_eq!(b(&s, 1), ("Press".into(), "12".into(), "rgba(0, 0, 255, 1.000)".into()));
        assert_eq!(b(&s, 2).1, "tab");
        // One picture out of what a canvas has: red, half to be seen through.
        assert!(s.call(w, "action.setIcon", r#"[{"imageData":{"1":{"width":1,"height":1,"data":"/wAAgA=="}}}]"#).is_ok());
        assert!(s.0.buttons(1).as_arr()[0].s("icon").starts_with("data:image/png;base64,"));
        assert!(s.call(w, "action.setIcon", r#"[{"imageData":{"1":{"width":9,"height":1,"data":"/wAAgA=="}}}]"#).is_err());
        s.0.click(&id, &mut s.1);
        assert_eq!(s.1.pops, ["p.html"]);
        assert!(s.call(w, "action.setPopup", r#"[{"popup":""}]"#).is_ok());
        assert!(s.call(w, "action.setPopup", r#"[{"popup":"https://evil.test/"}]"#).is_err());
        s.1.said.clear();
        s.0.click(&id, &mut s.1);
        assert_eq!(s.1.news()[0].1.s("event"), "action.onClicked");

        assert!(s.call(w, "contextMenus.create", r#"[{"id":"a","title":"Look up %s","contexts":["selection"]}]"#).is_ok());
        assert!(s.call(w, "contextMenus.create", r#"[{"id":"c","title":"On && off","type":"checkbox","contexts":["all"]}]"#).is_ok());
        assert!(s.call(w, "contextMenus.create", r#"[{"id":"d","parentId":"c","title":"Below"}]"#).is_ok());
        assert!(s.call(w, "contextMenus.create", r#"[{"id":"a","title":"again"}]"#).unwrap_err().contains("duplicate"));
        let at = Spot { page: "https://a.hub.test/x".into(), text: "word".into(), ..Default::default() };
        let l = s.0.menus(&at);
        let l = l.as_arr()[0].get("items").unwrap().as_arr().iter().map(|m| m.s("title").to_string()).collect::<Vec<_>>();
        assert_eq!(l, ["Look up word", "On & off"]);
        s.1.said.clear();
        s.0.chosen(&id, &"c".into(), 1, &at, &mut s.1);
        let l = s.1.news();
        let i = &l[0].1.get("args").unwrap().as_arr()[0];
        assert_eq!((i.s("menuItemId"), i.b("checked"), i.b("wasChecked"), i.s("selectionText")), ("c", true, false, "word"));
        assert!(s.call(w, "contextMenus.remove", r#"["c"]"#).is_ok());
        assert_eq!(s.0.items[0].menus.len(), 1);
    }
}
