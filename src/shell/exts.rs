//! Extensions in the window: what `ext/hub.rs` wants of the browser, and the hidden pages that run their
//! background scripts. Each of those has a process of its own, like a tab.
use super::*;
use crate::gfx::Bitmap;
use crate::ext::desk::{Loaded, Notice, Save};
use crate::ext::folder::{self, Files};
use crate::ext::face::Spot;
use crate::ext::hub::{self, Env, Hub, TabDo, Who};
use crate::ext::more::Closed;
use crate::ext::store;
use crate::net::cookies::{Jar, News};
use crate::page::ext::Shot;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// So soon after something has become of a tab extensions hear of it. Most of the time more follows at once.
const SOON: Duration = Duration::from_millis(20);
/// So long after somebody has used an extension it may ask for more rights, once.
const ASKS: Duration = Duration::from_secs(10);
/// How often the interface hears what is new about them at most.
const NEWS: Duration = Duration::from_millis(150);
/// How long the clipboard may take.
const CLIP: Duration = Duration::from_secs(1);
/// So long after that it may still come.
pub(super) const LATE: Duration = Duration::from_secs(5);
/// So soon after a click something may open that has to do with it.
const CLICK: Duration = Duration::from_secs(2);

/// An extension from the command line: its folder, and what is in there.
pub type Guest = (String, Result<Files, String>);
/// They are read before this process is locked in.
pub fn guests(l: &[PathBuf]) -> Vec<Guest> {
    l.iter().map(|p| (unpacked::name(p), folder::read(p))).collect()
}
/// From the folder of an extension, where the helper looks.
pub enum Note {
    /// What is in there, and what it adds up to.
    Files { from: String, files: Result<Files, String>, sum: String, why: Why },
    /// Something has changed in there.
    Changed(String),
    /// Cookies have changed, and an extension wants to know.
    Crumbs,
    /// So has something with the requests of pages.
    Traffic,
    /// Something that took a while is the answer to a call.
    Late(Who, f64, Json),
    /// The clipboard has had long enough to answer.
    Clip,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Why {
    /// The user has chosen the folder.
    Add,
    /// The user wants the files read again.
    Again,
    Changed,
}

#[derive(Default)]
pub struct Exts {
    pub(super) hub: Hub,
    /// The hidden pages, and their instance.
    backs: Vec<(u32, Page)>,
    /// When the hub has something to do.
    due: Option<Instant>,
    /// When it looks what has become of the tabs.
    look: Option<Instant>,
    /// Who waits for the text in the clipboard, for which call, and since when.
    pub(super) clips: Vec<(Who, f64, Instant)>,
    /// Since when the text is missing that somebody has waited for in vain.
    pub(super) late: Option<Instant>,
    /// The page that a button has opened, and where that button is.
    pub(super) pop: Option<super::pop::Pop>,
    pub(super) at: Option<(f32, f32)>,
    /// Pressing its button closes that page, before the interface hears of the click.
    pub(super) shut: Option<String>,
    /// Where the menu of a page has been opened, and in which tab.
    spot: (u32, Spot),
    /// The extension that the user has done something with last: its button, its entry in a menu or a page of it.
    used: Option<(String, Instant)>,
    /// What the user has answered. The hub may not be there at that moment.
    said: Vec<Said>,
    /// When the interface has heard the latest news, whether there are more, and for which tab.
    told: Option<Instant>,
    news: bool,
    tab: u32,
    /// The buttons that it knows.
    buttons: String,
    /// The folders that are being watched, and the line that ends that.
    watched: Vec<String>,
    watch: Option<helper::HelperStream>,
    /// The folder that could not be used last, and why.
    failed: Option<(String, String)>,
    /// Tabs that have been closed since the start, the latest first.
    pub(super) closed: Vec<Closed>,
    /// When the user has pressed a key or a button here last.
    pub(super) input: Option<Instant>,
    /// That was a key, not a click.
    pub(super) typed: bool,
    /// What new tabs show, if an extension has something else for them.
    pub(super) new_tab: Option<String>,
}
/// So many closed tabs are remembered.
const CLOSED: usize = 25;
pub enum Said {
    Granted(u32, bool),
    /// Whether an extension may be used, if there has been an answer.
    Agreed(String, Option<bool>),
}
impl Exts {
    pub(super) fn said(&mut self, s: Said) {
        self.said.push(s);
    }
}

impl Browser {
    /// Does something with the hub. That may call the browser, but nothing in here may come back to this.
    pub(super) fn exts<T>(&mut self, f: impl FnOnce(&mut Hub, &mut Browser) -> T) -> T {
        let mut h = std::mem::take(&mut self.exts.hub);
        let r = f(&mut h, self);
        self.exts.hub = h;
        // Something may have to be done sooner than before.
        self.exts.due = Some(Instant::now());
        r
    }
    pub(super) fn exts_start(&mut self, guests: Vec<Guest>) {
        let (dir, tx) = (self.dir.join("extensions"), self.tx.clone());
        crate::ext::traffic::bell(Box::new(move || drop(tx.send(Ev::Exts(Note::Traffic)))));
        self.exts(|h, b| *h = Hub::open(dir, b));
        for (from, l) in guests {
            if let Err(e) = l.and_then(|l| self.exts(|h, b| h.add(&from, &l, true, b))) {
                eprintln!("graviton: the extension in {from} cannot be used: {e}");
                self.toast("toast", &format!("The extension in {from} cannot be used: {e}"));
            }
        }
        self.exts.new_tab = self.exts.hub.new_tab();
        outside::exts(!crate::ext::store::live().is_empty());
    }
    pub(super) fn exts_end(&mut self) {
        self.exts.hub.finish();
        (self.exts.backs, self.exts.pop) = (vec![], None);
        self.exts.watch.take().into_iter().for_each(|s| _ = s.shutdown(std::net::Shutdown::Both));
    }

    // ---- folders that somebody works in

    /// Has the files in a folder read, on the side.
    pub(super) fn exts_fetch(&self, from: String, why: Why) {
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("extension".into()).spawn(move || {
            let files = unpacked::read(&from);
            let sum = files.as_ref().map_or(String::new(), folder::sum);
            let _ = tx.send(Ev::Exts(Note::Files { from, files, sum, why }));
        });
    }
    /// Sees to it that somebody looks into the folders of the extensions that are there now.
    fn exts_watch(&mut self) {
        let l: Vec<String> = self.exts.hub.folders().into_iter().map(|f| f.1).collect();
        if l == self.exts.watched {
            return;
        }
        self.exts.watch.take().into_iter().for_each(|s| _ = s.shutdown(std::net::Shutdown::Both));
        self.exts.watched = l;
        let words: Vec<&str> = ["extension", "watch"].into_iter().chain(self.exts.watched.iter().map(String::as_str)).collect();
        let Some(s) = (words.len() > 2).then(|| helper::ask(&words).ok()).flatten() else { return };
        self.exts.watch = s.try_clone().ok();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("extensions".into()).stack_size(256 << 10).spawn(move || {
            BufReader::new(s).lines().map_while(Result::ok).for_each(|p| _ = tx.send(Ev::Exts(Note::Changed(p))));
        });
    }
    /// The text of the clipboard has come, for an extension that has asked first. An empty one never comes.
    pub(super) fn clip(&mut self, text: Option<&str>) {
        let l = &mut self.exts.clips;
        let ready: Vec<_> = if text.is_some() { l.drain(..1).collect() } else { l.extract_if(.., |c| c.2.elapsed() >= CLIP).collect() };
        if text.is_none() && !ready.is_empty() {
            self.exts.late = Some(Instant::now());
        }
        for (who, id, _) in ready {
            self.exts(|h, b| h.late(who, id, text.unwrap_or("").into(), b));
        }
    }
    fn ext_from(&self, from: &str) -> Option<String> {
        self.exts.hub.folders().into_iter().find(|f| f.1 == from).map(|f| f.0)
    }
    fn ext_item(&self, id: &str) -> Option<Json> {
        self.exts.hub.list().as_arr().iter().find(|x| x.s("id") == id).cloned()
    }
    pub(super) fn exts_note(&mut self, n: Note) {
        let (from, files, sum, why) = match n {
            Note::Crumbs => return self.exts(|h, b| h.crumbs(b)),
            Note::Traffic => return self.exts(|h, b| h.traffic(b)),
            Note::Clip => return self.clip(None),
            Note::Late(who, id, j) => return self.exts(|h, b| h.late(who, id, j, b)),
            Note::Changed(p) => return if self.ext_from(&p).is_some() { self.exts_fetch(p, Why::Changed) },
            Note::Files { from, files, sum, why } => (from, files, sum, why),
        };
        let old = self.ext_from(&from);
        if why != Why::Add && old.is_none() || why == Why::Changed && old.as_ref().is_some_and(|id| self.exts.hub.has(id, &sum)) {
            return;
        }
        self.exts.failed.take_if(|f| f.0 == from);
        match files.and_then(|l| self.exts(|h, b| h.add(&from, &l, false, b))) {
            Ok(id) => {
                let Some(x) = self.ext_item(&id) else { return };
                if old.is_some() {
                    self.exts.hub.say(&id, "info", &format!("Version {} is loaded from its folder", x.s("version")));
                }
                match why {
                    Why::Changed if x.b("asks") => self.toast("toast", &format!("{} wants more than before. It is off until you allow that in the settings.", x.s("name"))),
                    Why::Changed => {}
                    _ if x.b("asks") => self.ask_extension(&x),
                    Why::Add => self.exts(|h, b| h.switch(&id, true, b)),
                    Why::Again => self.toast("toast", &format!("{} is loaded again.", x.s("name"))),
                }
            }
            Err(e) => {
                // One that was there goes on with the files that it had.
                if let Some(id) = old {
                    self.exts.hub.say(&id, "error", &format!("The files in its folder cannot be used, so it goes on with those from before. {e}"));
                }
                if why != Why::Changed {
                    self.toast("error", &e);
                }
                (self.exts.failed, self.exts.hub.changed) = (Some((from, e)), true);
            }
        }
    }

    /// The page of an instance, whatever it is in.
    fn page_of(&self, inst: u32) -> Option<&Page> {
        let tabs = self.tabs.iter().filter(|t| t.inst == inst).find_map(|t| t.live.as_ref());
        tabs.or_else(|| self.exts.backs.iter().find(|b| b.0 == inst).map(|b| &b.1)).or_else(|| self.exts.pop.as_ref().filter(|p| p.inst == inst).and(self.pop_page()))
    }
    /// Something that a page says, if that is for the extensions or comes from a page that only they have.
    /// Gives it back otherwise.
    pub(super) fn exts_out(&mut self, inst: u32, o: Out) -> Option<Out> {
        match o {
            Out::Ext(_) | Out::Ran { .. } => {}
            _ if self.exts.backs.iter().any(|b| b.0 == inst) => {}
            o if self.exts.pop.as_ref().is_some_and(|p| p.inst == inst) => {
                self.pop_page()?.heard();
                self.pop_out(o);
                return None;
            }
            o => return Some(o),
        }
        // One that is not there yet, or not any more, has nothing to say.
        self.page_of(inst)?.heard();
        match o {
            Out::Ext(w) => self.exts(|h, b| h.hear(inst, w, b)),
            Out::Ran { no, frame, kids, what } => self.exts(|h, b| h.ran(inst, no, frame, kids, what, b)),
            Out::Crashed(e) => {
                eprintln!("graviton: a background script crashed: {e}");
                self.exts(|h, b| h.gone(inst, b));
            }
            Out::Copy(t) if self.exts.hub.copies(inst) => self.win.copy(&t),
            Out::Loading(false) => self.exts(|h, b| h.loaded(inst, b)),
            Out::Wish { ticket, .. } => self.page_of(inst).into_iter().for_each(|p| p.send(Cmd::Wished { ticket, got: "no".into() })),
            // Nobody sees who asks.
            Out::Ask { ticket, .. } => self.page_of(inst).into_iter().for_each(|p| p.send(Cmd::Answer { ticket, ok: false, text: String::new(), hush: false })),
            Out::Login(l) => l.answer(None),
            Out::Console(l, t) if self.headless && l == "eval" => println!("{t}"),
            _ => {}
        }
        None
    }
    /// Whether the page in a tab is one of an extension that may put something into the clipboard at any time.
    pub(super) fn copies(&self, id: u32) -> bool {
        self.get(id).is_some_and(|t| match &t.live {
            Some(Page::Process(p)) => p.site().is_some_and(store::copies),
            _ => store::copies(&t.here),
        })
    }
    /// A tab has got another page.
    pub(super) fn exts_moved(&mut self, inst: u32) {
        if !self.exts.hub.is_empty() {
            self.exts(|h, b| h.moved(inst, b));
        }
    }

    pub(super) fn exts_due(&self) -> Option<Instant> {
        let news = self.exts.news.then(|| self.exts.told.map_or_else(Instant::now, |t| t + NEWS));
        let said = (!self.exts.said.is_empty()).then(Instant::now);
        [self.exts.due, self.exts.look, news, said].into_iter().flatten().min()
    }
    pub(super) fn exts_turn(&mut self) {
        for s in std::mem::take(&mut self.exts.said) {
            match s {
                Said::Granted(no, yes) => self.exts(|h, b| h.granted(no, yes, b)),
                Said::Agreed(id, Some(true)) => self.exts(|h, b| h.agree(&id, b)),
                // One that has never been used is not wanted.
                Said::Agreed(id, Some(false)) if self.exts.hub.is_strange(&id) => self.exts(|h, b| h.remove(&id, b)),
                Said::Agreed(..) => {}
            }
        }
        let past = self.hist.news();
        if self.exts.hub.is_empty() {
            (self.exts.due, self.exts.look) = (None, None);
            return self.exts_news();
        }
        if !past.is_empty() {
            self.exts(|h, b| h.been(past, b));
        }
        let now = Instant::now();
        if self.tabs_dirty || self.nav_dirty {
            self.exts.look.get_or_insert(now + SOON);
        }
        // Pages that have gone, for whatever reason.
        let lost: Vec<u32> = self.exts.hub.insts().into_iter().filter(|i| self.page_of(*i).is_none()).collect();
        lost.into_iter().for_each(|i| self.exts(|h, b| h.gone(i, b)));
        if self.exts.look.take_if(|t| *t <= now).is_some() {
            self.exts(|h, b| h.look(b));
        }
        if self.exts.due.take_if(|t| *t <= now).is_some() {
            let next = self.exts(|h, b| h.turn(b));
            self.exts.due = next;
        }
        self.exts_news();
    }
    fn exts_news(&mut self) {
        if std::mem::take(&mut self.exts.hub.changed) {
            self.exts.new_tab = self.exts.hub.new_tab();
            outside::exts(!crate::ext::store::live().is_empty());
            self.exts_watch();
            self.exts.news = true;
        }
        self.exts.news |= std::mem::replace(&mut self.exts.tab, self.active) != self.active;
        if self.scr.ui.0 == 0 || !self.exts.news || self.exts.told.is_some_and(|t| t.elapsed() < NEWS) {
            return;
        }
        (self.exts.news, self.exts.told) = (false, Some(Instant::now()));
        let v = self.exts.hub.buttons(self.active);
        let t = v.to_string();
        let same = std::mem::replace(&mut self.exts.buttons, t) == self.exts.buttons;
        // Whoever shows more than the buttons asks for the rest.
        self.emit("ui:exts", if same { Json::Null } else { v });
    }

    /// A tab is closed. Only where it was is kept, and only until Graviton ends.
    pub(super) fn exts_closed(&mut self, t: &Tab) {
        if t.url.starts_with("http") {
            self.exts.closed.insert(0, Closed { no: t.id, url: t.url.clone(), title: t.title.clone(), icon: t.icon.clone(), category: t.category.clone(), at: settings::now_ms() });
            self.exts.closed.truncate(CLOSED);
        }
    }
    /// Whether a key means something to an extension. Pages do not see it then.
    pub(super) fn exts_key(&mut self, k: &Key) -> bool {
        let Some((id, name)) = self.exts.hub.key(k) else { return false };
        if !k.repeat {
            self.exts_used(id.clone());
            self.exts(|h, b| h.command(&id, &name, b));
        }
        true
    }
    /// Whether the user has done something with it a moment ago.
    fn exts_meant(&self, id: &str) -> bool {
        self.exts.used.as_ref().is_some_and(|u| u.0 == id && u.1.elapsed() < ASKS)
    }
    pub(super) fn exts_used(&mut self, id: String) {
        self.exts.used = Some((id, Instant::now()));
    }

    // ---- what the interface wants

    /// What extensions add to the menu of the page in a tab.
    pub(super) fn exts_menu(&mut self, tab: u32, at: Spot) -> Json {
        let v = self.exts.hub.menus(&at);
        self.exts.spot = (tab, at);
        v
    }
    pub(super) fn exts_do(&mut self, what: &str, p: &Json) -> Result<Json, String> {
        let id = p.s("id").to_string();
        match what {
            "buttons" => return Ok(self.exts.hub.buttons(self.active)),
            "list" => {
                let failed = self.exts.failed.as_ref().map_or(Json::Null, |f| obj! {"from": f.0.as_str(), "why": f.1.as_str()});
                return Ok(obj! {"list": self.exts.hub.list(), "failed": failed});
            }
            "load" => self.choose_ext("load"),
            "zip" => self.choose_ext("zip"),
            "example" => self.choose_ext("example"),
            "reload" => {
                let from = self.exts.hub.folders().into_iter().find(|f| f.0 == id).ok_or("It has no folder")?.1;
                self.exts_fetch(from, Why::Again);
            }
            "folder" => {
                let from = self.exts.hub.folders().into_iter().find(|f| f.0 == id).ok_or("It has no folder")?.1;
                let _ = helper::ask(&["extension", "show", &from]);
            }
            "words" => return Ok(self.exts.hub.words()),
            "typed" => {
                let (t, no) = (p.s("text").to_string(), p.n("no") as u32);
                self.exts(|h, b| h.typed(&t, no, b));
            }
            "note" => {
                if matches!(p.s("what"), "click" | "button") {
                    self.exts_used(id.clone());
                }
                self.exts(|h, b| h.noted(&id, p.s("no"), p.s("what"), p.n("button") as usize, b));
            }
            "log" => return Ok(self.exts.hub.lines(&id)),
            "clear" => self.exts.hub.forget_lines(&id),
            "click" => {
                if self.exts.shut.take().is_none_or(|s| s != id) {
                    self.exts_used(id.clone());
                    self.exts.at = p.get("x").and_then(Json::as_f64).map(|x| (x as f32, p.n("y") as f32));
                    self.exts(|h, b| h.click(&id, b));
                } else if self.exts.pop.as_ref().is_some_and(|p| p.panel) {
                    self.pop_close();
                }
            }
            "menu" => {
                let (tab, at) = self.exts.spot.clone();
                let item = p.get("item").cloned().unwrap_or(Json::Null);
                self.exts_used(id.clone());
                self.exts(|h, b| h.chosen(&id, &item, tab, &at, b));
            }
            "options" => {
                let u = self.exts.hub.options(&id).ok_or("It has no page with options")?;
                match self.tabs.iter().find(|t| t.url == u).map(|t| t.id) {
                    Some(t) => self.activate(t),
                    None => _ = self.create(&u, None, Some(self.active), true),
                }
            }
            "on" => {
                let x = self.ext_item(&id).ok_or("There is no such extension")?;
                if p.b("on") && x.b("asks") {
                    self.ask_extension(&x);
                } else {
                    self.exts(|h, b| h.switch(&id, p.b("on"), b));
                }
            }
            "remove" => {
                let from = self.exts.hub.folders().into_iter().find(|f| f.0 == id);
                self.exts(|h, b| h.remove(&id, b));
                from.into_iter().for_each(|f| _ = helper::ask(&["extension", "forget", &f.1]));
            }
            _ => return Err(format!("Unknown channel ext:{what}")),
        }
        Ok(true.into())
    }
}

impl Env for Browser {
    fn tabs(&self) -> Vec<hub::Tab> {
        self.tabs.iter().map(|t| hub::Tab {
            id: t.id, inst: if t.live.is_some() { t.inst } else { 0 }, url: t.url.clone(), here: t.here.clone(), title: t.title.clone(), icon: t.icon.clone(), active: t.id == self.active,
            loading: t.loading, awake: t.live.is_some(), heard: t.media & rest::HEARD != 0, by: t.by.map(|b| b.0), zoom: t.zoom, docs: t.docs,
        }).collect()
    }
    fn window(&self) -> hub::Win {
        let k = self.scale;
        let state = if self.full.is { "fullscreen" } else if !self.visible { "minimized" } else if self.maximized { "maximized" } else { "normal" };
        hub::Win { w: (self.size.0 as f32 / k) as i32, h: (self.size.1 as f32 / k) as i32, focused: self.focused, state }
    }
    fn tell(&mut self, (inst, end): Who, text: String) {
        self.page_of(inst).into_iter().for_each(|p| p.send(Cmd::Ext { end, text: text.clone() }));
    }
    fn inject(&mut self, inst: u32, s: Shot) {
        self.page_of(inst).into_iter().for_each(|p| p.send(Cmd::Inject(Box::new(s.clone()))));
    }
    fn open(&mut self, url: &str, show: bool, at: Option<usize>, by: Option<u32>) -> Option<u32> {
        let cat = by.and_then(|b| self.get(b)).map(|t| t.category.clone());
        let id = self.create(url, cat.as_deref(), by, show);
        if let Some(at) = at {
            self.act(id, TabDo::Move(at));
        }
        by.zip(self.get_mut(id)).into_iter().for_each(|(b, t)| t.by = Some((b, false)));
        Some(id)
    }
    fn act(&mut self, id: u32, what: TabDo) {
        if self.get(id).is_none() {
            return;
        }
        match what {
            TabDo::Go(u) => self.goto_in(id, &u),
            TabDo::Show => self.activate(id),
            TabDo::Close => self.close_asking(id),
            TabDo::Reload(hard) => self.reload(id, hard),
            TabDo::Step(n) => {
                self.unask(id);
                self.get(id).and_then(|t| t.live.as_ref()).into_iter().for_each(|h| h.send(Cmd::Go(n)));
            }
            TabDo::Zoom(z) => {
                self.get_mut(id).into_iter().for_each(|t| t.zoom = z);
                if id == self.active {
                    self.place();
                }
                self.changed();
            }
            TabDo::Sleep => {
                if id != self.active {
                    self.suspend(id, false);
                }
            }
            TabDo::Move(at) => {
                let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
                let t = self.tabs.remove(i);
                self.tabs.insert(at.min(self.tabs.len()), t);
                self.changed();
            }
        }
    }
    fn wake(&mut self, url: &str) -> Option<u32> {
        let (inst, page) = self.start_sized((800., 600., 1.), (800., 600.), false, false, Some(HashMap::new()))?;
        page.send(Cmd::Navigate(url.into()));
        self.exts.backs.push((inst, page));
        Some(inst)
    }
    fn rest(&mut self, inst: u32) {
        self.exts.backs.retain(|b| b.0 != inst);
    }
    fn pop(&mut self, id: &str, path: &str) -> bool {
        // It gets the keys, so it must not come while somebody types something for another page.
        let ok = self.exts_meant(id) || !(self.exts.typed && self.exts.input.is_some_and(|t| t.elapsed() < CLICK));
        if ok {
            self.pop_open(id, path, false);
        }
        ok
    }
    fn panel(&mut self, id: &str, path: &str) -> bool {
        // Somebody has done something with the extension, or has just clicked on something that it has put into a page.
        let meant = self.exts_meant(id);
        if !(path.is_empty() || meant || !self.exts.typed && self.exts.input.is_some_and(|t| t.elapsed() < CLICK)) {
            return false;
        }
        let (is, was) = (self.exts.pop.as_ref().is_some_and(|p| p.panel && p.id == id), self.focus);
        if path.is_empty() && is {
            self.pop_close();
        } else if !path.is_empty() && !(is && self.exts.pop.as_ref().is_some_and(|p| p.path == path)) {
            self.pop_open(id, path, true);
            if !meant {
                self.focus_side(was);
            }
        }
        true
    }
    fn note(&mut self, n: Notice) {
        let l = n.buttons.iter().map(|b| Json::from(b.as_str())).collect::<Vec<_>>();
        self.emit("ui:notice", obj! {"kind": "ext", "ext": n.ext.as_str(), "no": n.no.as_str(), "msg": n.text.as_str(), "buttons": l, "stays": n.stays});
    }
    fn unnote(&mut self, id: &str, no: &str) {
        self.emit("ui:notice", obj! {"kind": "ext-gone", "ext": id, "no": no});
    }
    fn loads(&self) -> Vec<Loaded> {
        self.loaded()
    }
    fn save(&mut self, s: Save) -> Option<u32> {
        self.save_for(s)
    }
    fn load_do(&mut self, what: &str, no: u32) {
        match what {
            "show" => drop(helper::ask(&["show", "downloads"])),
            w => Browser::load_do(self, w, no),
        }
    }
    fn picture(&mut self) -> Option<Arc<Bitmap>> {
        // Not that of the page before.
        let drawn = self.tab().is_some_and(|t| t.drawn == Some(t.docs));
        if self.page == Some(self.active) && drawn { self.scr.picture(&mut *self.win) } else { None }
    }
    fn later(&mut self, who: Who, id: f64, f: Box<dyn FnOnce() -> Json + Send>) {
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("extension".into()).spawn(move || tx.send(Ev::Exts(Note::Late(who, id, f()))));
    }
    fn clip(&mut self, who: Who, id: f64) {
        self.exts.clips.push((who, id, Instant::now()));
        self.win.paste();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("clipboard".into()).stack_size(256 << 10).spawn(move || {
            std::thread::sleep(CLIP);
            tx.send(Ev::Exts(Note::Clip))
        });
    }
    fn suggest(&mut self, no: u32, l: Json) {
        self.emit("ui:omni", obj! {"no": no as f64, "items": l});
    }
    fn screen(&self) -> (f64, f64, f64) {
        let k = self.scale as f64;
        (self.screen.0 as f64 / k, self.screen.1 as f64 / k, k)
    }
    fn ask(&mut self, id: &str, name: &str, ticket: u32, wants: Vec<String>) {
        // Not out of the blue, and not again and again until somebody gives in.
        if self.exts.used.take_if(|u| u.0 == id).is_none_or(|u| u.1.elapsed() > ASKS) {
            return self.exts.said(Said::Granted(ticket, false));
        }
        self.pop_close();
        self.ask_grant(name, ticket, wants);
    }
    fn raise(&mut self) {
        self.win.raise();
    }
    fn jar(&mut self, f: &mut dyn FnMut(&mut Jar)) {
        f(&mut net().jar.lock().unwrap());
    }
    fn listen(&mut self, on: bool) {
        let tx = self.tx.clone();
        net().jar.lock().unwrap().news = on.then(|| News { list: vec![], tell: Box::new(move || drop(tx.send(Ev::Exts(Note::Crumbs)))) });
    }
    fn past(&mut self) -> &mut settings::History {
        &mut self.hist
    }
    fn closed(&mut self) -> &mut Vec<Closed> {
        &mut self.exts.closed
    }
    fn reopen(&mut self, c: Closed) {
        self.create(&c.url, Some(&c.category), None, true);
    }
    fn engine(&self) -> String {
        self.set.engine()
    }
    fn clear(&mut self, cache: bool, cookies: bool, history: bool) {
        Browser::clear(self, cache, cookies, history);
    }
    fn idle(&self) -> Duration {
        // Without a window nobody is at this computer for the browser, whatever its owner does.
        let own = self.exts.input.map_or(Duration::ZERO, |t| t.elapsed());
        if self.headless { own } else { crate::system::idle().unwrap_or(own) }
    }
}

/// Folders that the command line names.
pub fn folders(l: Vec<String>) -> Vec<PathBuf> {
    l.iter().map(|d| Path::new(d).canonicalize().unwrap_or(d.into())).collect()
}
