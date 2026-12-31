//! What service workers do with what the user sees: notices that stay without a page, and windows that they open or
//! bring to the front, once the user has clicked on one of those.
use super::talk::number;
use super::{wrong, Bytes, Client, Hub, Who, Wrong, HUB};
use crate::json::Json;
use crate::net::url::Url;
use crate::obj;
use crate::page::wish::Notice;
use crate::shell::notice::{may, Deed, May};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the hub wants from the window of the browser.
pub enum Want {
    /// To show a notice of this origin. `noticed` is told what becomes of the number.
    Notice(u32, String, Box<Notice>),
    Hide(u32),
    /// A tab with this address, for a worker of the other one.
    Tab(Url, Url),
}
pub type Shell = Box<dyn Fn(Want) + Send>;

/// So many notices an origin can have. The oldest one goes for the next one.
const NOTES: usize = 50;
/// What can come along with one.
const WHAT: usize = 256 << 10;
const DATA: usize = 4 << 20;
/// So long after a click a worker can do one thing with windows.
const CLICK: Duration = Duration::from_secs(10);
/// A page that it wants has to come within this time.
const PATIENCE: Duration = Duration::from_secs(60);

pub(super) struct Note {
    no: u32,
    reg: u32,
    origin: String,
    tag: String,
    /// All that scripts can read of it, as they have said it.
    what: Json,
    data: Bytes,
    /// Who waits for it to be there.
    wait: Option<(Who, f64)>,
}
/// A worker that waits for a page.
pub(super) struct Hope {
    who: Who,
    ask: f64,
    origin: String,
    /// Any new tab at first, and then the document that comes there.
    of: Option<Who>,
    tab: bool,
    since: Instant,
}

pub fn set_shell(f: Shell) {
    HUB.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Hub::default).shell = Some(f);
}
/// The system tells what has become of a notice.
pub fn noticed(no: u32, what: Deed) {
    super::with(|h| h.noticed(no, what));
}
/// A document of this origin wants to be in front. Whether a worker has been allowed to say that.
pub fn front(origin: &str) -> bool {
    super::with(|h| {
        h.fronts.retain(|f| f.1.elapsed() < CLICK);
        h.fronts.iter().position(|f| f.0 == origin).map(|i| h.fronts.swap_remove(i)).is_some()
    })
}

impl Hub {
    fn want(&self, w: Want) {
        if let Some(s) = &self.shell {
            s(w);
        }
    }

    // ---------------------------------------------------------------- notices

    /// A script wants a notice for a registration.
    pub(super) fn note(&mut self, who: Who, j: Json, icon: Vec<u8>, data: Vec<u8>) {
        let r = self.new_note(who, &j, icon, data);
        r.err().into_iter().for_each(|e| self.did(who, j.n("ask"), Err(e)));
    }
    fn new_note(&mut self, who: Who, j: &Json, icon: Vec<u8>, data: Vec<u8>) -> Result<(), Wrong> {
        let bad = |t: &str| Err(wrong("TypeError", format!("Failed to execute 'showNotification' on 'ServiceWorkerRegistration': {t}")));
        let from = match self.runs.get(&who.1).filter(|r| r.who == who) {
            Some(r) => self.vers.get(&r.ver).map(|v| v.url.origin()),
            None => self.clients.get(&who).map(|c| c.url.origin()),
        };
        let reg = number(j, "reg");
        let Some(origin) = self.regs.get(&reg).filter(|r| r.active.is_some() && !r.gone).map(|r| r.scope.origin()).filter(|o| Some(o) == from.as_ref()) else {
            return bad("The registration has no active service worker.");
        };
        if may(&origin) != May::Yes {
            return bad("The user has not allowed this origin to show notifications.");
        }
        let what = j.get("what").cloned().unwrap_or(Json::Null);
        if what.to_string().len() > WHAT || data.len() > DATA {
            return bad("There is too much in it.");
        }
        let tag = what.s("tag").to_string();
        let old = self.notes.iter().find(|n| !tag.is_empty() && n.tag == tag && n.origin == origin).map(|n| n.no);
        let mut own = self.notes.iter().filter(|n| n.origin == origin);
        let old = old.or_else(|| own.clone().nth(NOTES - 1).and_then(|_| own.next()).map(|n| n.no));
        old.into_iter().for_each(|n| self.end_note(n));
        let no = self.number();
        let notice = Notice { title: what.s("title").into(), body: what.s("body").into(), tag: String::new(), icon, silent: what.b("silent"), stays: what.b("requireInteraction") };
        self.notes.push(Note { no, reg, origin: origin.clone(), tag, what, data: Arc::new(data), wait: Some((who, j.n("ask"))) });
        self.want(Want::Notice(no, origin, Box::new(notice.bound())));
        Ok(())
    }
    /// Nobody hears of that: the site itself does not want it any more.
    fn end_note(&mut self, no: u32) {
        if let Some(i) = self.notes.iter().position(|n| n.no == no) {
            let n = self.notes.remove(i);
            n.wait.into_iter().for_each(|(who, ask)| self.did(who, ask, Ok(Json::Null)));
            self.want(Want::Hide(no));
        }
    }
    pub(super) fn end_notes(&mut self, reg: u32) {
        let l: Vec<u32> = self.notes.iter().filter(|n| n.reg == reg).map(|n| n.no).collect();
        l.into_iter().for_each(|n| self.end_note(n));
    }
    pub(super) fn noticed(&mut self, no: u32, deed: Deed) {
        let Some(i) = self.notes.iter().position(|n| n.no == no) else { return };
        if let Some((who, ask)) = self.notes[i].wait.take() {
            self.did(who, ask, if deed == Deed::Failed { Err(wrong("TypeError", "The system cannot show the notification.")) } else { Ok(Json::Null) });
        }
        let name = match deed {
            Deed::Shown => return,
            Deed::Failed => return drop(self.notes.remove(i)),
            Deed::Clicked => "notificationclick",
            Deed::Closed => "notificationclose",
        };
        let n = &self.notes[i];
        let (reg, about, data) = (n.reg, n.about(), n.data.clone());
        if deed == Deed::Closed {
            self.notes.remove(i);
        }
        let Some(ver) = self.regs.get(&reg).and_then(|r| r.active) else { return };
        if deed == Deed::Clicked {
            self.clicks.insert(reg, Instant::now());
        }
        self.fire(ver, obj! { "type": name, "note": about }, Some(data), Box::new(|_, _| {}));
    }
    /// What a script wants to know about the notices of a registration, or do with them. `reg`: one that it may speak of.
    pub(super) fn noted(&mut self, who: Who, reg: u32, j: &Json) -> Result<Json, Wrong> {
        let no = number(j, "no");
        let mine = |n: &&Note| n.reg == reg && n.no == no;
        match j.s("do") {
            "notes" => {
                let fit = |n: &&Note| n.reg == reg && (j.s("tag").is_empty() || n.tag == j.s("tag"));
                Ok(Json::Arr(self.notes.iter().filter(fit).map(Note::about).collect()))
            }
            "noteData" => match self.notes.iter().find(mine).map(|n| n.data.clone()) {
                Some(d) => {
                    self.news(who, obj! { "is": "did", "ask": j.n("ask"), "raw": true }, Some(d));
                    // That was the answer.
                    Err((String::new(), String::new()))
                }
                None => Ok(Json::Null),
            },
            _ => {
                if self.notes.iter().any(|n| mine(&n)) {
                    self.end_note(no);
                }
                Ok(Json::Null)
            }
        }
    }

    // ---------------------------------------------------------------- windows

    /// Whether a worker may do something with windows now. It can once for each click.
    fn click(&mut self, reg: u32, what: &str) -> Result<(), Wrong> {
        let ok = self.clicks.remove(&reg).is_some_and(|t| t.elapsed() < CLICK);
        if ok { Ok(()) } else { Err(wrong("InvalidAccessError", format!("Not allowed to {what} a window: the user has not just clicked on a notification."))) }
    }
    /// A worker wants a window to do something. Without an answer that comes later.
    pub(super) fn windows(&mut self, who: Who, (reg, ver): (u32, u32), at: &Url, j: &Json) -> Option<Result<Json, Wrong>> {
        let origin = at.origin();
        let url = || Url::parse(j.s("url")).filter(|u| u.is_http());
        let to = self.clients.iter().find(|c| c.1.uid == j.s("id") && c.1.url.origin() == origin && c.1.here).map(|c| *c.0);
        let gone = || Some(Err(wrong("TypeError", "The client is not there any more.")));
        match j.s("do") {
            "open" => {
                let Some(url) = url() else { return Some(Err(wrong("TypeError", "The URL cannot be opened."))) };
                if let Err(e) = self.click(reg, "open") {
                    return Some(Err(e));
                }
                let own = url.origin() == origin;
                self.want(Want::Tab(url, at.clone()));
                if !own {
                    return Some(Ok(Json::Null));
                }
                self.hope(Hope { who, ask: j.n("ask"), origin, of: None, tab: true, since: Instant::now() });
            }
            "focus" => {
                let Some(to) = to else { return gone() };
                if let Err(e) = self.click(reg, "focus") {
                    return Some(Err(e));
                }
                self.fronts.push((origin, Instant::now()));
                self.news(to, obj! { "is": "front" }, None);
                let mut c = self.about_client(to);
                ["visible", "focused"].into_iter().for_each(|k| c.set(k, true.into()));
                return Some(Ok(c));
            }
            _ => {
                let Some(to) = to else { return gone() };
                let Some(url) = url() else { return Some(Err(wrong("TypeError", "The client cannot go to this URL."))) };
                if self.clients[&to].held != Some(reg) || self.regs.get(&reg).and_then(|r| r.active) != Some(ver) {
                    return Some(Err(wrong("TypeError", "This service worker is not the client's active service worker.")));
                }
                let stays = url.fragment.is_some() && url.without_fragment() == self.clients[&to].url.without_fragment();
                self.news(to, obj! { "is": "go", "url": url.to_string() }, None);
                if stays {
                    return Some(Ok(self.about_client(to)));
                }
                self.hope(Hope { who, ask: j.n("ask"), origin, of: Some(to), tab: false, since: Instant::now() });
            }
        }
        None
    }
    fn hope(&mut self, h: Hope) {
        if self.hopes.len() >= 1000 {
            let old = self.hopes.remove(0);
            self.despair(old);
        }
        self.hopes.push(h);
        self.tick();
    }
    fn despair(&mut self, h: Hope) {
        self.did(h.who, h.ask, if h.tab { Ok(Json::Null) } else { Err(wrong("TypeError", "The client could not go to the URL.")) });
    }
    /// A document is on its way: in a new tab, or where the document `from` is.
    pub(super) fn comes(&mut self, who: Who, from: u32) {
        let old = (who.0, from);
        let i = self.hopes.iter().position(|h| if from == 0 { h.tab && h.of.is_none() } else { h.of == Some(old) });
        i.into_iter().for_each(|i| self.hopes[i].of = Some(who));
    }
    /// It is there, or in another process, which nobody is told.
    pub(super) fn has_come(&mut self, who: Who, there: bool) {
        while let Some(i) = self.hopes.iter().position(|h| h.of == Some(who)) {
            let h = self.hopes.remove(i);
            let own = there && self.clients.get(&who).is_some_and(|c: &Client| c.url.origin() == h.origin);
            let j = if own { self.about_client(who) } else { Json::Null };
            self.did(h.who, h.ask, Ok(j));
        }
    }
    /// It has gone, and nothing has come of it.
    pub(super) fn has_gone(&mut self, who: Who) {
        while let Some(i) = self.hopes.iter().position(|h| h.of == Some(who)) {
            let h = self.hopes.remove(i);
            self.despair(h);
        }
    }
    /// Those that have waited for too long. Whether there are others.
    pub(super) fn hopeless(&mut self) -> bool {
        let (late, l): (Vec<_>, Vec<_>) = std::mem::take(&mut self.hopes).into_iter().partition(|h| h.since.elapsed() > PATIENCE);
        self.hopes = l;
        late.into_iter().for_each(|h| self.despair(h));
        !self.hopes.is_empty()
    }
}
impl Note {
    fn about(&self) -> Json {
        obj! { "no": self.no as usize, "reg": self.reg as usize, "what": self.what.clone() }
    }
}
