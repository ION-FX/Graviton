//! The page that the button of an extension opens. It lies above the page of the tab, is as large as it wants to be,
//! and goes away as soon as somebody does something elsewhere. Or it stands at the side, and stays there.
use super::*;
use crate::ext::store::SCHEME;

/// How large it may be, in the units of pages.
const LEAST: f32 = 25.;
const MOST: (f32, f32) = (800., 600.);
/// Its distance from the edges of the page.
const GAP: f32 = 8.;
/// How wide the page at the side is.
const SIDE: f32 = 360.;
/// The card around it in the interface has a line of 1 and these corners, see `#ext-pop`.
const ROUND: f32 = 10.;
/// Between a page at the side and that of the tab.
const LINE: f32 = 1.;

pub struct Pop {
    /// Of which extension.
    pub id: String,
    pub inst: u32,
    /// It stands at the side, next to the page of the tab.
    pub panel: bool,
    pub path: String,
    page: Page,
    /// Where the button is, in the units of the interface.
    at: Option<(f32, f32)>,
    /// How much room it needs, once it has said that.
    needs: Option<(f32, f32)>,
    /// Its size in pixels, and where it can be seen.
    size: (i32, i32),
    place: Option<IRect>,
    /// The latest frames have been of this size.
    drawn: (i32, i32),
}

fn side(w: i32, k: f32) -> i32 {
    ((SIDE * k).ceil() as i32).min(w / 2).max(1)
}

impl Browser {
    /// Opens the page of an extension. It can be seen when its size is known.
    pub(super) fn pop_open(&mut self, id: &str, path: &str, panel: bool) {
        self.pop_close();
        let (_, _, w, h) = self.room();
        let least = (LEAST * self.scale).ceil() as i32;
        let size = if panel { (side(w, self.scale), h.max(1)) } else { (least, least) };
        let (w, h) = (size.0 as f32 / self.scale, size.1 as f32 / self.scale);
        let Some((inst, page)) = self.start_sized((w, h, self.scale), (w, h), true, false, Some(HashMap::new())) else { return };
        if !panel {
            page.send(Cmd::Fit);
        }
        page.send(Cmd::Navigate(format!("{SCHEME}://{id}/{path}")));
        self.exts.pop = Some(Pop { id: id.into(), inst, panel, path: path.into(), page, at: self.exts.at.take(), needs: panel.then_some((0., 0.)), size, place: None, drawn: (0, 0) });
        if panel {
            self.place();
            self.damage_all();
        }
        // It must be possible to see it.
        self.full.tab = None;
        self.focus_side(Side::Pop);
    }
    pub(super) fn pop_close(&mut self) {
        let Some(p) = self.exts.pop.take() else { return };
        if p.panel {
            self.place();
            self.damage_all();
        }
        let v = self.scr.pop(&mut *self.win, None);
        v.into_iter().for_each(|r| self.damage(r));
        self.emit("ui:pop", Json::Null);
        self.cursors[Side::Pop as usize] = Cursor::Auto;
        self.grab.take_if(|g| *g == Side::Pop);
        if self.over == Side::Pop {
            self.over = Side::Ui;
            self.show_cursor();
        }
        if self.focus == Side::Pop {
            self.focus_side(Side::Page);
        }
    }
    pub(super) fn pop_page(&self) -> Option<&Page> {
        self.exts.pop.as_ref().map(|p| &p.page)
    }
    /// How much room it takes from the page of the tab, which has `w` without it.
    pub(super) fn pop_takes(&self, w: i32) -> i32 {
        self.exts.pop.as_ref().filter(|p| p.panel).map_or(0, |_| side(w, self.scale) + (LINE * self.scale).ceil() as i32)
    }
    /// Where it can be seen in the window.
    pub(super) fn pop_rect(&self) -> Option<IRect> {
        self.exts.pop.as_ref()?.place
    }

    /// Makes it as large as it needs to be, and shows it as soon as it is.
    pub(super) fn pop_place(&mut self) {
        let ((hx, hy, hw, hh), k) = (self.room(), self.scale);
        let gap = (GAP * k).ceil() as i32;
        let right = self.set.v.s("sidebarSide") == "right";
        let Some(p) = &mut self.exts.pop else { return };
        let Some(needs) = p.needs else { return };
        // Something fills the whole screen, and what stands at the side comes back after that.
        if p.panel && self.full.bare {
            if p.place.take().is_some() {
                let v = self.scr.pop(&mut *self.win, Some((IRect::default(), 0., true)));
                v.into_iter().for_each(|r| self.damage(r));
            }
            return;
        }
        let fit = |v: f32, most: f32, room: i32| ((v.clamp(LEAST, most) * k).ceil() as i32).min(room - 2 * gap).max(1);
        let size = if p.panel { (side(hw, k), hh.max(1)) } else { (fit(needs.0, MOST.0, hw), fit(needs.1, MOST.1, hh)) };
        if size != p.size {
            p.size = size;
            let (w, h) = (size.0 as f32 / k, size.1 as f32 / k);
            p.page.send(Cmd::Resize { w, h, scale: k, outer: (w, h) });
        }
        if p.drawn != size {
            return;
        }
        // Below the button, as far as that is above the page.
        let (x, y) = p.at.map_or((if right { hx + hw } else { hx }, hy), |(x, y)| ((x * k) as i32 - size.0 / 2, (y * k) as i32));
        let (x, y) = (x.min(hx + hw - gap - size.0).max(hx + gap), y.min(hy + hh - gap - size.1).max(hy + gap));
        // At the side where the tabs are not.
        let (x, y) = if p.panel { (if right { hx } else { hx + hw - size.0 }, hy) } else { (x, y) };
        let r = IRect { x0: x, y0: y, x1: x + size.0, y1: y + size.1 };
        if p.place == Some(r) {
            return;
        }
        p.place = Some(r);
        let panel = p.panel;
        self.sync();
        let v = self.scr.pop(&mut *self.win, Some((r, if panel { 0. } else { (ROUND - 1.) * k }, panel)));
        v.into_iter().for_each(|r| self.damage(r));
        if panel {
            return;
        }
        let u = |v: i32| (v as f32 / k) as f64;
        self.emit("ui:pop", obj! {"x": u(x), "y": u(y), "w": u(size.0), "h": u(size.1)});
    }

    /// What it says, except for what is for the extensions.
    pub(super) fn pop_out(&mut self, o: Out) {
        let Some(p) = &mut self.exts.pop else { return };
        match o {
            Out::Size(..) if p.panel => {}
            Out::Size(w, h) => {
                p.needs = Some((w, h));
                self.pop_place();
            }
            Out::Frame(f) => {
                // Nothing of an old size is shown. The first one of a new size is always a whole one.
                if p.needs.is_some() && f.size == p.size {
                    p.drawn = f.size;
                    self.pop_place();
                    let v = self.scr.popped(f);
                    v.into_iter().for_each(|r| self.damage(r));
                }
            }
            Out::Cursor(c) => {
                self.cursors[Side::Pop as usize] = c;
                self.show_cursor();
            }
            Out::OpenTab { url, background, .. } => self.pop_leads(&url, !background),
            Out::OpenWin { nav, .. } => self.pop_leads(&nav.url, true),
            Out::Beyond(b) => self.pop_leads(&b.nav.url, true),
            Out::OpenExternal(url) => self.pop_leads(&url, true),
            Out::Closed => self.pop_close(),
            Out::Crashed(e) => {
                eprintln!("graviton: the page of an extension crashed: {e}");
                self.pop_close();
            }
            Out::Copy(s) => self.win.copy(&s),
            Out::Notify(s) => self.toast("toast", &s),
            Out::Download { url, name, body } => self.download(0, url, name, body),
            Out::Load(l) => self.saving(0, l),
            Out::Ask { ticket, .. } => {
                p.page.send(Cmd::Answer { ticket, ok: false, text: String::new(), hush: false });
                self.pop_lacks("alert, confirm and prompt do not work in pages that a button opens. Use elements of the page instead.");
            }
            Out::Wish { ticket, .. } => p.page.send(Cmd::Wished { ticket, got: "no".into() }),
            Out::Choose { ticket, .. } => {
                p.page.send(Cmd::Chosen { ticket, files: None });
                self.pop_lacks("Files cannot be chosen in pages that a button opens. Open a page of the extension in a tab for that.");
            }
            Out::Login(l) => l.answer(None),
            Out::Console(l, t) if self.headless && l == "eval" => println!("{t}"),
            _ => {}
        }
    }
    /// It wants to open another page, which then gets a tab.
    fn pop_leads(&mut self, url: &str, show: bool) {
        let Some(id) = self.exts.pop.as_ref().map(|p| p.id.clone()) else { return };
        if crate::page::tab::external_url_ok(url) {
            self.pop_close();
            let who = self.exts.hub.name_of(&id);
            return self.ask_external(self.active, url, Some(who));
        }
        if self.may_open(url, Url::parse(&format!("{SCHEME}://{id}/")).as_ref()) {
            self.create(url, None, Some(self.active), show);
        }
    }
    fn pop_lacks(&mut self, what: &str) {
        if let Some(id) = self.exts.pop.as_ref().map(|p| p.id.clone()) {
            self.exts.hub.warn(&id, what);
        }
    }
}
