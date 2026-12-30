//! What stays of a page that is put to sleep: enough to come back to the same place.
use crate::net::Kept;
use super::tab::{Entry, Tab};
use super::storage::Map;
use super::host::Host;
use crate::css::select::{control_value, is_text_input};
use crate::dom::{Dom, NodeId};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Rest {
    pub hist: Vec<Entry>,
    pub at: usize,
    pub sessions: HashMap<String, Map>,
    /// Where a video or sound was, as `rest` in `media.js` writes it.
    pub film: String,
    /// Somebody goes back to it: what the cache has will do, even if it is not fresh.
    pub back: bool,
}
impl Rest {
    pub fn new(url: &str, title: &str, scroll: (f32, f32), film: &str) -> Rest {
        Rest { hist: vec![Entry { url: url.into(), title: title.into(), state: "null".into(), doc: 0, scroll, post: None, rules: Default::default() }], film: film.into(), ..Default::default() }
    }
    fn entry(&self) -> Option<&Entry> {
        self.hist.get(self.at)
    }
    pub fn url(&self) -> &str {
        self.entry().map_or("", |e| &e.url)
    }
    pub fn scroll(&self) -> (f32, f32) {
        self.entry().map_or((0., 0.), |e| e.scroll)
    }
}

/// Bits of `Out::Media`: something can be heard, something plays, there is something to play.
pub const HEARD: u8 = 1;
pub const PLAYS: u8 = 2;
pub const FILM: u8 = 4;
/// Something was typed that would be missed.
pub const TYPED: u8 = 8;
/// The page may object when somebody wants to leave it.
pub const GUARDS: u8 = 16;

/// `GUARDS` or nothing. Nobody asks frames, or pages that have not been used.
pub fn guards(h: &Host) -> u8 {
    if h.within.is_none() && h.ui.borrow().last_input.is_some() && h.s.borrow().listens.contains("beforeunload") { GUARDS } else { 0 }
}

/// Whether text in this control, or in what can be edited, would be missed. What people search for has been used already.
fn missed(d: &Dom, n: NodeId, old: &str) -> bool {
    let search = super::forms::searches(d, n);
    let v = if is_text_input(d, n) { control_value(d, n) } else { d.text_content(n) };
    // Editors keep letters without a width in empty lines.
    let blank = |c: char| c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}');
    d.connected(n) && !search && !v.chars().all(blank) && v != old
}
/// `TYPED` or nothing, for this page without its frames.
pub fn typed(h: &Host) -> u8 {
    let (d, u) = (h.doc.borrow(), h.ui.borrow());
    if u.typed.iter().any(|(n, old)| old.as_ref().map_or(d.d.connected(*n), |o| missed(&d.d, *n, o))) { TYPED } else { 0 }
}

impl Tab {
    /// Describes the page for later, unless somebody needs it as it is.
    pub fn rest(&mut self, force: bool) -> Option<Rest> {
        self.save_scroll();
        let p = self.page.as_ref()?;
        if !force && (self.load.is_some() || p.host.idb.is_busy() || (super::media::kinds(&p.host) | typed(&p.host)) & (HEARD | TYPED) != 0) {
            return None;
        }
        if self.warn() && !force {
            return None;
        }
        let p = self.page.as_ref()?;
        let film = p.js.cx.with(|cx| super::js::call::<_, String>(&cx, &p.host, "rest", ())).unwrap_or_default();
        // Only which places belong together matters later, and these are not numbers of new documents.
        let docs: Vec<u32> = self.hist.iter().map(|e| e.doc).collect();
        let no = |d: u32| docs.iter().position(|x| *x == d).unwrap_or(0) as u32 | 1 << 31;
        let mut hist: Vec<Entry> = self.hist.iter().map(|e| Entry { doc: no(e.doc), post: None, ..e.clone() }).collect();
        if let (false, Some(e)) = (force, hist.get_mut(self.at)) {
            // Nobody has left: the page has to look as before, even if it scrolls by itself.
            e.scroll = p.host.doc.borrow().scroll(0);
        }
        Some(Rest { hist, at: self.at, sessions: self.sessions.lock().unwrap().clone(), film, back: false })
    }

    /// Loads the page that was described.
    pub fn restore(&mut self, r: Rest) {
        let Some(u) = r.entry().and_then(|e| crate::net::url::Url::parse(&e.url)) else { return };
        let kept = if r.back { Kept::Recent } else { Kept::Fresh };
        *self.sessions.lock().unwrap() = r.sessions;
        (self.hist, self.at, self.film) = (r.hist, r.at, r.film);
        self.start(u, super::tab::How::To(self.at), None, String::new(), None, kept, (self.hist[self.at].rules.clone(), false));
    }
}
