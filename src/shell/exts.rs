//! Extensions in the window: what `ext/hub.rs` wants of the browser, and the hidden pages that run their
//! background scripts. Each of those has a process of its own, like a tab.
use super::*;
use crate::ext::folder::{self, Files};
use crate::ext::hub::{self, Env, Hub, TabDo, Who};
use crate::ext::store::SCHEME;
use crate::page::ext::Shot;
use std::path::Path;

/// So soon after something has become of a tab extensions hear of it. Most of the time more follows at once.
const SOON: Duration = Duration::from_millis(20);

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
        self.exts.backs.clear();
    }

    /// The page of an instance, whatever it is in.
    fn page_of(&self, inst: u32) -> Option<&Page> {
        let tabs = self.tabs.iter().filter(|t| t.inst == inst).find_map(|t| t.live.as_ref());
        tabs.or_else(|| self.exts.backs.iter().find(|b| b.1 == inst).map(|b| &b.2))
    }
    /// Something that a page says, if that is for the extensions or comes from one of their hidden pages.
    /// Gives it back otherwise.
    pub(super) fn exts_out(&mut self, inst: u32, o: Out) -> Option<Out> {
        match o {
            Out::Ext(_) | Out::Ran { .. } => {}
            _ if self.exts.backs.iter().any(|b| b.1 == inst) => {}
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
        [self.exts.due, self.exts.look].into_iter().flatten().min()
    }
    pub(super) fn exts_turn(&mut self) {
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
        }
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
    fn pop(&mut self, _: &str, _: &str) {}
    fn note(&mut self, title: &str, text: &str) {
        self.toast("toast", &if text.is_empty() { title.to_string() } else { format!("{title}: {text}") });
    }
    fn ask(&mut self, _: &str, _: u32, _: Vec<String>) {}
    fn raise(&mut self) {
        self.win.raise();
    }
}

/// Folders that the command line names.
pub fn folders(l: Vec<String>) -> Vec<PathBuf> {
    l.iter().map(|d| Path::new(d).canonicalize().unwrap_or(d.into())).collect()
}
