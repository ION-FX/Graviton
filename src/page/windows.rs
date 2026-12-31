//! Windows that a page has opened, and the one that has opened it. They are tabs, mostly in other
//! processes, so all that a page has of one is a number and what the browser tells about it. Only
//! the browser knows which tabs belong together (`shell/links.rs`); it passes on what they say.
use super::host::{Host, Nav};
use super::js::{self, call};
use super::tab::Page;
use super::{frames, Cmd, Out, Sink};
use crate::net::csp::Csp;
use crate::net::url::Url;
use crate::net::Response;
use rquickjs::{ArrayBuffer, Ctx};
use std::cell::RefCell;
use std::time::Duration;

/// Numbers from here on are given by the browser: this and that of the tab. A page that opens a
/// window has to have one at once, so it takes the next one of its own.
pub const FAR: u32 = 1 << 30;
/// The largest message.
pub const MOST: usize = 64 << 20;

/// What a page may know about where another window is.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// The empty page that a new window begins with, which belongs to whoever has opened it.
    Blank,
    Foreign,
    /// At an address of the same site. Whether it is the same origin has still to be looked at.
    Here(String),
    Gone,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// This page has opened it.
    Opened,
    /// The other way round.
    Opener,
    /// The same, but the page there has set its `opener` to null.
    Former,
}
/// What one page wants with the window of another.
#[derive(Debug)]
pub enum Do {
    Go { nav: Box<Nav>, from: Option<Url> },
    /// `document.write()` into the empty page: the text, and what its links are relative to.
    /// The text, what its links are relative to, and the policies that the page there inherits.
    Write(String, Url, Csp),
    Close,
    Focus,
    Reload,
    Disown,
}

/// `Cross-Origin-Opener-Policy`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Coop {
    #[default]
    None,
    /// `same-origin-allow-popups`
    Popups,
    Same,
    /// `same-origin` together with `Cross-Origin-Embedder-Policy`.
    Alone,
    /// `noopener-allow-popups`
    NoOpener,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Policy {
    pub coop: Coop,
    pub origin: String,
    /// It is only that of the page that has opened this window, which has not had one of its own.
    pub first: bool,
}
impl Wind {
    /// What is gone stays gone, whatever is still on its way.
    fn now(&mut self, at: At) {
        if self.at != At::Gone {
            self.last = std::mem::replace(&mut self.at, at);
        }
    }
}
impl Policy {
    pub fn of(r: &Response, origin: String) -> Policy {
        // Only what nobody can have changed on the way counts.
        let safe = r.url.scheme == "https" || r.url.scheme == "http" && (r.url.host == "localhost" || r.url.host.ends_with(".localhost") || r.url.host.starts_with("127.") || r.url.host == "[::1]");
        let word = |k: &str| r.header(k).filter(|_| safe).map_or("", |v| v.split(';').next().unwrap_or("").trim());
        let coop = match word("cross-origin-opener-policy") {
            "same-origin" if matches!(word("cross-origin-embedder-policy"), "require-corp" | "credentialless") => Coop::Alone,
            "same-origin" => Coop::Same,
            "same-origin-allow-popups" => Coop::Popups,
            "noopener-allow-popups" => Coop::NoOpener,
            _ => Coop::None,
        };
        Policy { coop, origin, first: false }
    }
    /// Whether a window loses touch with all others when it goes from one page to the next.
    pub fn cuts(&self, new: &Policy) -> bool {
        let fits = if self.coop == Coop::None || new.coop == Coop::None { self.coop == new.coop } else { self.coop == new.coop && self.origin == new.origin };
        let may = matches!(self.coop, Coop::Popups | Coop::NoOpener) && new.coop == Coop::None;
        self.first && new.coop == Coop::NoOpener || !fits && !(self.first && may)
    }
}

struct Wind {
    no: u32,
    name: String,
    role: Role,
    at: At,
    /// Where it was before it was gone.
    last: At,
}
/// The windows that the pages of a tab have to do with. They stay when it goes to another page.
#[derive(Default)]
pub struct Far {
    l: RefCell<Vec<Wind>>,
    /// That of the page that is there, or of the one before if this is a new process.
    policy: RefCell<Policy>,
    /// What this window is called.
    pub name: RefCell<String>,
}
impl Far {
    /// The tab gets a new page, which is not running yet. Returns whether that loses touch with other windows.
    pub fn turn(&self, new: Policy, url: &str, out: &Sink) -> bool {
        let (linked, mut cut) = (!self.l.borrow().is_empty(), false);
        // The empty page belongs to the one before.
        if url != "about:blank" {
            cut = self.policy.borrow().cuts(&new);
            if cut {
                self.l.borrow_mut().clear();
                self.name.borrow_mut().clear();
            }
            *self.policy.borrow_mut() = new;
        }
        self.l.borrow_mut().retain(|w| w.at != At::Gone);
        if linked {
            out(Out::Here { url: url.into(), coop: self.policy.borrow().coop, new: true });
        }
        cut
    }
    /// The page has another address.
    pub fn moved(&self, url: &str, out: &Sink) {
        if !self.l.borrow().is_empty() {
            out(Out::Here { url: url.into(), coop: self.policy.borrow().coop, new: false });
        }
    }
    fn with<R>(&self, no: u32, f: impl FnOnce(&mut Wind) -> R) -> Option<R> {
        self.l.borrow_mut().iter_mut().find(|w| w.no == no).map(f)
    }
    /// Whether there is a window that the page has opened, and may be waiting for.
    pub fn waits(&self) -> bool {
        self.l.borrow().iter().any(|w| w.role == Role::Opened && w.at != At::Gone)
    }
    fn has(&self, no: u32) -> bool {
        self.with(no, |w| w.at != At::Gone).unwrap_or(false)
    }
}

// ---------------------------------------------------------------- what the page wants

/// How a window is opened.
#[derive(Clone, Copy)]
pub struct Way {
    /// The two are to know each other.
    pub link: bool,
    /// The page there must not learn where it has been opened (`noreferrer`).
    pub quiet: bool,
    /// Somebody has clicked on a link for it.
    pub asked: bool,
}
/// Opens a window for `nav`, or sends the one with the name `nav.target` there. Returns the number of
/// the window, or 0 if the page gets to know nothing of it.
pub fn open(h: &Host, mut nav: Nav, way: Way) -> u32 {
    let name = std::mem::take(&mut nav.target);
    let name = if name.starts_with('_') || name.len() > 1000 { String::new() } else { name };
    if way.link && !name.is_empty() {
        let no = h.far.l.borrow().iter().find(|w| w.role == Role::Opened && w.name == name && w.at != At::Gone).map(|w| w.no);
        if let Some(no) = no {
            if !nav.url.is_empty() {
                go(h, no, nav);
            }
            act(h, no, Do::Focus);
            return no;
        }
    }
    if nav.url.is_empty() {
        nav.url = "about:blank".into();
    }
    if nav.url.starts_with("javascript:") || !way.asked && !h.may_open(&nav.url) {
        return 0;
    }
    // What a page has made itself is saved, see there.
    // A form goes on with the policy of the page, for all the places that servers may send it on to.
    let held = nav.form && !h.doc.borrow().csp.get().is_empty();
    if nav.url.starts_with("blob:") || !way.link && nav.post.is_none() && !held {
        h.open_tab(nav.url, false, way.quiet);
        return 0;
    }
    nav.rules = h.doc.borrow().csp.get();
    let no = if way.link { frames::number() } else { 0 };
    if way.link {
        h.far.l.borrow_mut().push(Wind { no, name: name.clone(), role: Role::Opened, at: At::Blank, last: At::Blank });
    }
    let win = if h.within.is_some() { h.win } else { 0 };
    let from = h.sender(&nav.url, way.quiet);
    h.send(Out::OpenWin { no, win, name, nav: Box::new(nav), from, policy: h.policy() });
    no
}
/// `location` of another window has been set.
pub fn go(h: &Host, no: u32, mut nav: Nav) {
    if nav.url.starts_with("javascript:") || !h.far.has(no) {
        return;
    }
    let empty = h.far.with(no, |w| w.at == At::Blank).unwrap_or(false);
    let saved = nav.url.starts_with("blob:");
    if saved {
        h.open_tab(nav.url.clone(), false, false);
    }
    if saved || h.advert(&nav.url) {
        // Nothing comes into the new window any more.
        return if empty { close(h, no) };
    }
    nav.rules = h.doc.borrow().csp.get();
    let from = h.sender(&nav.url, false);
    act(h, no, Do::Go { nav: Box::new(nav), from });
}
pub fn close(h: &Host, no: u32) {
    act(h, no, Do::Close);
    // Scripts look at once. Whether an opener may be closed, the browser decides.
    h.far.with(no, |w| if w.role == Role::Opened { w.now(At::Gone) });
}
pub fn act(h: &Host, no: u32, what: Do) {
    if h.far.has(no) {
        h.send(Out::WinDo { no, what });
    }
}
pub fn write(h: &Host, no: u32, text: String) {
    if text.len() < MOST {
        let (base, rules) = (h.doc.borrow().base.clone(), h.doc.borrow().csp.get());
        act(h, no, Do::Write(text, base, rules));
    }
}
/// `postMessage()`. False if it is too much.
pub fn say(h: &Host, no: u32, to: String, text: String, data: Vec<u8>) -> bool {
    if !h.part().is_empty() {
        // The browser could not tell whether it is true where that comes from: the process is one of the page around it.
        h.log("warn", "A frame from another site cannot send messages to other tabs.".into());
        return true;
    }
    if text.len() + data.len() > MOST {
        return false;
    }
    if h.far.has(no) {
        h.send(Out::WinSay { no, origin: h.origin(), to, text, data });
    }
    true
}

// ---------------------------------------------------------------- what it can see

/// Where a window is: its address, `?` if that is none of this page's business, `-` if it is closed.
/// `None` if it is no window of another tab.
pub fn at(h: &Host, no: u32) -> Option<String> {
    let say = |a: &At| match a {
        At::Blank => "about:blank".into(),
        At::Here(u) if h.origin() != "null" && Url::parse(u).is_some_and(|u| u.origin() == h.origin()) => u.clone(),
        _ => "?".to_string(),
    };
    h.far.with(no, |w| if w.at == At::Gone { format!("-{}", say(&w.last)) } else { say(&w.at) })
}
pub fn name(h: &Host, no: u32) -> String {
    h.far.with(no, |w| if w.role == Role::Opened { w.name.clone() } else { String::new() }).unwrap_or_default()
}
/// The number of the window that has opened this one, or 0.
pub fn opener(h: &Host) -> u32 {
    h.far.l.borrow().iter().find(|w| w.role == Role::Opener && w.at != At::Gone).map_or(0, |w| w.no)
}
pub fn disown(h: &Host) {
    let no = opener(h);
    act(h, no, Do::Disown);
    h.far.with(no, |w| w.role = Role::Former);
}

// ---------------------------------------------------------------- what the browser says

/// Something about another window, or from it.
pub fn told(p: Option<&Page>, far: &Far, out: &Sink, c: Cmd) {
    match c {
        Cmd::Kin { no, name, role, at, was, .. } => {
            if role != Role::Opened && at != At::Gone {
                *far.name.borrow_mut() = name.clone();
            }
            // A page that is there knows better.
            if let Some(w) = was.filter(|_| p.is_none()) {
                *far.policy.borrow_mut() = w;
            }
            let old = far.with(no, |w| {
                w.now(at.clone());
                w.role = role;
            });
            if old.is_none() && at != At::Gone {
                far.l.borrow_mut().push(Wind { no, name, role, last: at.clone(), at });
            }
        }
        Cmd::Said { no, origin, to, text, data, .. } => {
            let n = text.len() + data.len();
            // A window that this page has lost touch with has nothing to say to it, whatever was on its way.
            if let Some(p) = p.filter(|_| far.has(no)) {
                p.js.cx.with(|cx| {
                    came(&cx, &p.host, no, origin, &to, text, data);
                    js::checkpoint(&cx, &p.host);
                });
            }
            out(Out::Heard { no, n });
        }
        _ => {}
    }
}
fn came(cx: &Ctx, h: &Host, no: u32, origin: String, to: &str, text: String, data: Vec<u8>) {
    if to != "*" && to != h.origin() {
        return h.log("warn", format!("A message for {to:.200} was not delivered: the page's origin is {}", h.origin()));
    }
    h.arm();
    if let Ok(b) = ArrayBuffer::new(cx.clone(), data) {
        call::<_, ()>(cx, h, "farMail", (no, origin, text, b));
    }
}

impl Host {
    /// The policy of the page. Frames do not know that of the whole tab, see `frames::news`.
    pub fn policy(&self) -> Policy {
        self.far.policy.borrow().clone()
    }
    fn advert(&self, url: &str) -> bool {
        let d = self.doc.borrow();
        !self.privileged && super::POPUP.lock().unwrap().is_some_and(|f| f(url, &Url { around: d.site().around, ..d.url.clone() }))
    }
    /// Whether script may open a window now. It gets one for each click or key, and not for ads.
    pub fn may_open(&self, url: &str) -> bool {
        let input = self.ui.borrow().last_input.filter(|t| t.elapsed() < Duration::from_secs(5));
        let (used, told) = self.popped.get();
        if !self.allowed(|a| a.popups) {
            self.log("warn", format!("A frame without permission tried to open a tab: {url}"));
            return false;
        }
        if self.privileged {
            return true;
        }
        let ad = self.advert(url);
        if ad || input.is_none() || input == used {
            self.log("warn", format!("Blocked a pop-up: {url}"));
            if !ad && !told {
                self.popped.set((used, true));
                self.send(Out::Notify("This page tried to open a new tab by itself. Graviton blocked it.".into()));
            }
            return false;
        }
        self.popped.set((input, told));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policies_cut() {
        use Coop::*;
        let p = |coop, origin: &str, first| Policy { coop, origin: origin.into(), first };
        let cuts = |a: (Coop, &str, bool), b: (Coop, &str)| p(a.0, a.1, a.2).cuts(&p(b.0, b.1, false));
        // From page to page.
        assert!(!cuts((None, "a", false), (None, "b")));
        assert!(!cuts((Same, "a", false), (Same, "a")) && !cuts((Popups, "a", false), (Popups, "a")));
        assert!(cuts((Same, "a", false), (Same, "b")) && cuts((Same, "a", false), (Alone, "a")));
        assert!(cuts((None, "a", false), (Same, "a")) && cuts((Same, "a", false), (None, "a")) && cuts((Popups, "a", false), (None, "a")));
        // From the empty page of a new window, which has the policy of its opener.
        assert!(!cuts((None, "a", true), (None, "b")) && !cuts((Popups, "a", true), (None, "b")));
        assert!(cuts((Same, "a", true), (None, "b")) && cuts((None, "a", true), (Same, "b")) && cuts((Popups, "a", true), (Same, "b")));
        assert!(cuts((None, "a", true), (Popups, "b")) && cuts((NoOpener, "a", true), (NoOpener, "a")));
    }
    #[test]
    fn policies_are_read() {
        let of = |url: &str, h: &[(&str, &str)]| {
            let r = Response { url: Url::parse(url).unwrap(), status: 200, status_text: String::new(), headers: h.iter().map(|h| (h.0.to_string(), h.1.to_string())).collect(), body: Default::default(), redirected: false, times: Default::default() };
            Policy::of(&r, String::new()).coop
        };
        let same = ("Cross-Origin-Opener-Policy", "same-origin; report-to=\"x\"");
        assert_eq!(of("https://a.b/", &[same]), Coop::Same);
        assert_eq!(of("https://a.b/", &[same, ("cross-origin-embedder-policy", "require-corp")]), Coop::Alone);
        assert_eq!(of("http://127.0.0.1:81/", &[("cross-origin-opener-policy", "same-origin-allow-popups")]), Coop::Popups);
        assert_eq!(of("http://a.b/", &[same]), Coop::None);
        assert_eq!(of("https://a.b/", &[("cross-origin-opener-policy", "unsafe-none")]), Coop::None);
    }
}
