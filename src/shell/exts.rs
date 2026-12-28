//! Extensions in the window: what `ext/hub.rs` wants of the browser, and the hidden pages that run their
//! background scripts. Each of those has a process of its own, like a tab.
use super::*;
use crate::ext::folder::{self, Files};
use crate::ext::face::Spot;
use crate::ext::hub::{self, Env, Hub, TabDo, Who};
use crate::ext::store::SCHEME;
use crate::page::ext::Shot;
use std::path::Path;

/// So soon after something has become of a tab extensions hear of it. Most of the time more follows at once.
const SOON: Duration = Duration::from_millis(20);
/// So long after somebody has done something an extension may ask for more rights.
const ASKS: Duration = Duration::from_secs(10);
/// How often the interface hears what is new about them at most.
const NEWS: Duration = Duration::from_millis(150);

/// An extension from the command line: its folder, and what is in there.
pub type Guest = (String, Result<Files, String>);
/// They are read before this process is locked in.
pub fn guests(l: &[PathBuf]) -> Vec<Guest> {
    l.iter().map(|p| (p.to_string_lossy().into_owned(), folder::read(p))).collect()
}

#[derive(Default)]
pub struct Exts {
    pub(super) hub: Hub,
    /// The hidden pages: of which extension, and their instance.
    backs: Vec<(String, u32, Page)>,
    /// When the hub has something to do.
    due: Option<Instant>,
    /// When it looks what has become of the tabs.
    look: Option<Instant>,
    /// The page that a button has opened, and where that button is.
    pub(super) pop: Option<super::pop::Pop>,
    pub(super) at: Option<(f32, f32)>,
    /// Pressing its button closes that page, before the interface hears of the click.
    pub(super) shut: Option<String>,
    /// Where the menu of a page has been opened, and in which tab.
    spot: (u32, Spot),
    /// What the user has answered. The hub may not be there at that moment.
    said: Vec<Said>,
    /// When the interface has heard the latest news, whether there are more, and for which tab.
    told: Option<Instant>,
    news: bool,
    tab: u32,
    /// The buttons that it knows.
    buttons: String,
}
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
        let dir = self.dir.join("extensions");
        self.exts(|h, b| *h = Hub::open(dir, b));
        for (from, l) in guests {
            if let Err(e) = l.and_then(|l| self.exts(|h, b| h.add(&from, &l, true, b))) {
                eprintln!("graviton: the extension in {from} cannot be used: {e}");
                self.toast("toast", &format!("The extension in {from} cannot be used: {e}"));
            }
        }
        outside::exts(!crate::ext::store::live().is_empty());
    }
    pub(super) fn exts_end(&mut self) {
        self.exts.hub.finish();
        (self.exts.backs, self.exts.pop) = (vec![], None);
    }

    /// The page of an instance, whatever it is in.
    fn page_of(&self, inst: u32) -> Option<&Page> {
        let tabs = self.tabs.iter().filter(|t| t.inst == inst).find_map(|t| t.live.as_ref());
        tabs.or_else(|| self.exts.backs.iter().find(|b| b.1 == inst).map(|b| &b.2)).or_else(|| self.exts.pop.as_ref().filter(|p| p.inst == inst).and(self.pop_page()))
    }
    /// Something that a page says, if that is for the extensions or comes from a page that only they have.
    /// Gives it back otherwise.
    pub(super) fn exts_out(&mut self, inst: u32, o: Out) -> Option<Out> {
        match o {
            Out::Ext(_) | Out::Ran { .. } => {}
            _ if self.exts.backs.iter().any(|b| b.1 == inst) => {}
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
            // Nobody sees who asks.
            Out::Ask { ticket, .. } => self.page_of(inst).into_iter().for_each(|p| p.send(Cmd::Answer { ticket, ok: false, text: String::new(), hush: false })),
            Out::Login(l) => l.answer(None),
            Out::Console(l, t) if self.headless && l == "eval" => println!("{t}"),
            _ => {}
        }
        None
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
        if self.exts.hub.is_empty() {
            (self.exts.due, self.exts.look) = (None, None);
            return self.exts_news();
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
            outside::exts(!crate::ext::store::live().is_empty());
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
            "list" => return Ok(self.exts.hub.list()),
            "log" => return Ok(self.exts.hub.lines(&id)),
            "clear" => self.exts.hub.forget_lines(&id),
            "click" => {
                if self.exts.shut.take().is_none_or(|s| s != id) {
                    self.exts.at = p.get("x").and_then(Json::as_f64).map(|x| (x as f32, p.n("y") as f32));
                    self.exts(|h, b| h.click(&id, b));
                }
            }
            "menu" => {
                let (tab, at) = self.exts.spot.clone();
                let item = p.get("item").cloned().unwrap_or(Json::Null);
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
                let l = self.exts.hub.list();
                let x = l.as_arr().iter().find(|x| x.s("id") == id).ok_or("There is no such extension")?;
                if p.b("on") && x.b("asks") {
                    self.ask_extension(x);
                } else {
                    self.exts(|h, b| h.switch(&id, p.b("on"), b));
                }
            }
            "remove" => self.exts(|h, b| h.remove(&id, b)),
            _ => return Err(format!("Unknown channel ext:{what}")),
        }
        Ok(true.into())
    }
}

impl Env for Browser {
    fn tabs(&self) -> Vec<hub::Tab> {
        self.tabs.iter().map(|t| hub::Tab {
            id: t.id, inst: if t.live.is_some() { t.inst } else { 0 }, url: t.url.clone(), title: t.title.clone(), icon: t.icon.clone(), active: t.id == self.active,
            loading: t.loading, awake: t.live.is_some(), heard: t.media & rest::HEARD != 0, by: t.by.map(|b| b.0), zoom: t.zoom,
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
    fn wake(&mut self, id: &str) -> Option<u32> {
        let (inst, page) = self.start_sized((800., 600., 1.), false, false, Some(HashMap::new()))?;
        page.send(Cmd::Navigate(format!("{SCHEME}://{id}/{}", hub::BACK)));
        self.exts.backs.push((id.into(), inst, page));
        Some(inst)
    }
    fn rest(&mut self, inst: u32) {
        self.exts.backs.retain(|b| b.1 != inst);
    }
    fn pop(&mut self, id: &str, path: &str) {
        self.pop_open(id, path);
    }
    fn note(&mut self, title: &str, text: &str) {
        self.toast("toast", &if text.is_empty() { title.to_string() } else { format!("{title}: {text}") });
    }
    fn ask(&mut self, name: &str, ticket: u32, wants: Vec<String>) {
        // Not out of the blue.
        if self.touched.elapsed() > ASKS {
            return self.exts.said(Said::Granted(ticket, false));
        }
        self.pop_close();
        self.ask_grant(name, ticket, wants);
    }
    fn raise(&mut self) {
        self.win.raise();
    }
}

/// Folders that the command line names.
pub fn folders(l: Vec<String>) -> Vec<PathBuf> {
    l.iter().map(|d| Path::new(d).canonicalize().unwrap_or(d.into())).collect()
}
