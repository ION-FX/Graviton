//! Frames: pages within a page. Each is a tab of its own, with its own thread and engine, whose
//! picture and messages go to the page around it instead of the window. The two never touch each
//! other's documents; what they have to say to each other goes through `postMessage()`.
use super::drag::Drag;
use super::doc::{Blobs, Doc};
use super::host::{Host, Nav, Sessions};
use super::input::{self, Mouse, MouseKind};
use super::js::{call, fire};
use super::tab::{self, Config, Handle};
use super::{windows as far, worker, Cmd, Look, Msg, Out};
use crate::css::style::Cursor;
use crate::dom::{Atom, Name, NodeId, BUILD};
use crate::gfx::{Bitmap, Rect};
use super::images::Held;
use crate::net::csp::{self, Dir, Live};
use crate::net::times::Note;
use crate::net::url::Url;
use crate::net::{net, Kind, Response, Verdict};
use rquickjs::{Ctx, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Frames that one page may have, and how deep they may be within each other.
const MAX: usize = 60;
/// Frames that have left the page but not its scripts: that many at most, and from how many on it is worth
/// looking whether the scripts still have them.
const MAX_RETIRED: usize = 64;
const FEW_RETIRED: usize = 8;
const DEEP: usize = 8;

/// What `sandbox` leaves a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Allow {
    pub scripts: bool,
    pub origin: bool,
    pub popups: bool,
    pub forms: bool,
    /// May send the whole tab elsewhere: at any time, or after a click.
    pub top: bool,
    pub top_click: bool,
    pub modals: bool,
    /// May keep the pointer to itself.
    pub lock: bool,
}
impl Allow {
    fn read(t: &str) -> Allow {
        let has = |w: &str| t.split_ascii_whitespace().any(|x| x.eq_ignore_ascii_case(w));
        Allow { scripts: has("allow-scripts"), origin: has("allow-same-origin"), popups: has("allow-popups"), forms: has("allow-forms"), top: has("allow-top-navigation"), top_click: has("allow-top-navigation-by-user-activation"), modals: has("allow-modals"), lock: has("allow-pointer-lock") }
    }
    /// What two of them leave together: what is not allowed around a frame is not allowed in it.
    fn and(self, b: Option<Allow>) -> Allow {
        let (a, b) = (self, b.unwrap_or(self));
        Allow { scripts: a.scripts && b.scripts, origin: a.origin && b.origin, popups: a.popups && b.popups, forms: a.forms && b.forms, top: a.top && b.top, top_click: a.top_click && b.top_click, modals: a.modals && b.modals, lock: a.lock && b.lock }
    }
    /// The same for a page whose server puts it into a sandbox, as those do that keep files of strangers.
    pub fn of(r: &Response, outer: Option<Allow>) -> Option<Allow> {
        let own = r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("content-security-policy")).flat_map(|h| h.1.split([',', ';']));
        let own = own.filter_map(|d| d.trim().split_once([' ', '\t']).or(Some((d.trim(), ""))).filter(|d| d.0.eq_ignore_ascii_case("sandbox")));
        own.fold(outer, |a, d| Some(Allow::read(d.1).and(a)))
    }
}

/// The place of a frame, seen from within.
#[derive(Debug)]
pub struct Within {
    /// The number of its window.
    pub win: u32,
    /// The windows around it with the addresses of their pages, the closest first.
    pub above: Vec<(u32, Url)>,
    pub name: String,
    pub allow: Option<Allow>,
    pub sessions: Sessions,
    pub blobs: Blobs,
    /// `scrolling="no"`
    pub no_scroll: bool,
    /// The page around it is dark where the frame is.
    pub dark: AtomicBool,
    /// What the page around it has ruled out, which goes for where the frame is sent as well.
    pub csp: Arc<Live>,
    /// Which of its rules that is: an `<object>` has one of its own.
    pub dir: Dir,
    /// The place of that page among those that can have a service worker, or 0.
    pub seat: u32,
    /// Its element has said already that the empty page is there, as it does so at once when a script puts it
    /// into a page.
    pub told: AtomicBool,
    /// What the frame says of that page next is no news then.
    pub known: AtomicBool,
}
impl Within {
    /// The site that a page of `site` in this frame is part of: the top one, or one in between
    /// that is foreign to it.
    pub fn top_for(&self, site: &str) -> Arc<str> {
        let l: Vec<String> = self.above.iter().rev().map(|a| a.1.site()).collect();
        l.iter().find(|s| *s != site).or(l.first()).map_or("", |s| s).into()
    }
    /// Tells an address in this frame where it is.
    pub fn around(&self, u: &mut Url) {
        u.around.top = Some(self.top_for(&u.site()));
        u.around.page = self.above.last().map(|a| a.1.host.as_str().into());
        if self.allow.is_some_and(|a| !a.origin) {
            u.around.origin = Some("null".into());
        }
    }
}

/// Where a frame should go.
#[derive(Clone, Debug)]
pub struct Open {
    pub nav: Nav,
    /// The page that wants it.
    pub from: Url,
    /// The text of the page, for `srcdoc`, and what its links are relative to.
    pub text: Option<(String, Url)>,
    /// The document of the frame's element hears of it, if that has a new address.
    pub note: Option<Note>,
}

pub struct Kid {
    handle: Handle,
    pub win: u32,
    referenced: bool,
    size: (f32, f32, f32),
    seen: bool,
    /// It has not been told yet that its page can come.
    fresh: bool,
    /// The same as in its `Within`.
    dark: bool,
    loading: bool,
    cursor: Cursor,
    status: String,
    pub media: u8,
    /// The ticket of the last field for a login.
    ticket: u64,
    /// The same of the last question for files.
    choice: u32,
    full: bool,
    /// What `sandbox` left it when it was made. Its pages are held to that for as long as it lives.
    allow: Option<Allow>,
    within: Arc<Within>,
}

impl Drop for Kid {
    fn drop(&mut self) {
        end_window(self.win);
    }
}

/// The frames of a page.
#[derive(Default)]
pub struct Frames {
    pub kids: HashMap<NodeId, Kid>,
    /// Windows of frames that left the page, kept alive briefly so a script still holding their
    /// `contentWindow` can read their globals. They are closed (`closed` is true, not in `WINDOWS`).
    retired: Vec<Kid>,
    /// So many of them were in use when scripts were asked last, and when that was.
    in_use: usize,
    asked: Option<Instant>,
    /// Those that have no window yet, but have told that they are there, see `Within::told`.
    pub told: HashSet<NodeId>,
    pub look: Look,
    /// The numbers that the windows of empty frames get once they have one.
    empty: HashMap<NodeId, u32>,
    /// The page is a frame that is out of sight itself.
    pub hidden: bool,
    /// The frame that a button was pressed in, and the one below the pointer.
    held: NodeId,
    inside: NodeId,
    /// Nobody takes their pictures now (1), and there have been some (2).
    held_up: Arc<AtomicU8>,
}

// ---------------------------------------------------------------- windows

/// Every page and frame has a window with a number, by which others can write to it.
static WINDOWS: Mutex<Option<HashMap<u32, Sender<Msg>>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn windows<R>(f: impl FnOnce(&mut HashMap<u32, Sender<Msg>>) -> R) -> R {
    f(WINDOWS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}
pub fn new_window(tx: &Sender<Msg>) -> u32 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    windows(|w| w.insert(id, tx.clone()));
    id
}
/// The number for a window that is not here, see `windows.rs`.
pub fn number() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}
/// Passes on what the browser has to say to the window of a frame.
pub fn tell_window(id: u32, c: Cmd) {
    windows(|w| w.get(&id).map(|t| t.send(Msg::Cmd(c))));
}
pub fn end_window(id: u32) {
    windows(|w| w.remove(&id));
    super::frame_doc::forget(id);
}
/// One whose element has left the page is closed at once.
pub fn alive(h: &Host, id: u32) -> bool {
    if far::at(h, id).is_some() {
        return true;
    }
    let out = h.frames.borrow().kids.iter().any(|(n, k)| k.win == id && !h.doc.borrow().d.connected(*n));
    !out && windows(|w| w.contains_key(&id))
}

/// `postMessage()` to another window. `to` is the origin its page must have.
pub fn mail(h: &Host, id: u32, to: String, v: &Value) -> rquickjs::Result<()> {
    let data = worker::pack(v)?;
    let m = Msg::Mail { from: h.win, origin: h.origin(), to, data };
    match &mut *h.post.borrow_mut() {
        Some(p) if id != h.win => p.1.push((id, m)),
        _ => post(id, m),
    }
    Ok(())
}
pub fn post(id: u32, m: Msg) {
    windows(|w| w.get(&id).map(|t| t.send(m)));
}
pub fn mail_came(cx: &Ctx, h: &Host, from: u32, origin: String, to: &str, data: &[u8]) {
    if to != "*" && to != h.origin() {
        return h.log("warn", format!("A message for {to} was not delivered: the page's origin is {}", h.origin()));
    }
    h.arm();
    if let Ok(v) = worker::unpack(cx, data) {
        call::<_, ()>(cx, h, "mail", (from, origin, v));
    }
}

/// Protocol links for another program (such as `roblox-player:`) are offered to the desktop of the page,
/// only within `EXTERNAL_WINDOW` after the user did something here. Never made into a frame or a tab.
fn external_protocol(h: &Host, url: &str) {
    if h.ui.borrow().last_input.is_some_and(|t| t.elapsed() < crate::page::tab::EXTERNAL_WINDOW) {
        h.send(Out::OpenExternal(url.to_string()));
    }
}

/// Sends a window to another address. Script may do that with its own frames and what is around it.
pub fn go(h: &Host, id: u32, url: String) {
    if crate::page::tab::external_url_ok(&url) {
        return external_protocol(h, &url);
    }
    let nav = Nav { url, ..Default::default() };
    // A frame of this page goes there like one that is sent by its element, which looks at `sandbox` again.
    let kid = node_of_win(h, id);
    if kid != 0 {
        return send(h, kid, nav);
    }
    if let Some(i) = h.within.as_ref().and_then(|w| w.above.iter().position(|a| a.0 == id)) {
        let top = h.within.as_ref().is_some_and(|w| i + 1 == w.above.len());
        leave_to(h, nav, top);
    }
}
/// A frame wants the page around it, or the whole tab, to go somewhere.
pub fn leave_to(h: &Host, nav: Nav, top: bool) {
    let Some(w) = &h.within else { return };
    let used = h.ui.borrow().last_input.is_some();
    let own = w.above.last().is_some_and(|a| a.1.origin() == h.origin()) && h.origin() != "null";
    let may = match h.allow.get() {
        Some(a) => a.top || a.top_click && used,
        None => own || used,
    };
    let local = Url::parse(&nav.url).is_some_and(|u| u.scheme == "file") && h.site().scheme != "file";
    if !may || local {
        return h.log("error", format!("A frame may not send the whole page to {:.200} by itself", nav.url));
    }
    let rules = h.doc.borrow().csp.get();
    h.send(Out::Leave { nav: Box::new(Nav { rules, ..nav }), top });
}

// ---------------------------------------------------------------- coming and going

#[derive(Debug, PartialEq)]
enum Source {
    Blank,
    Text(String),
    At(Url),
}
fn source(d: &Doc, n: NodeId) -> Option<Source> {
    if d.imgs.held.get(&n) == Some(&Held::Page) {
        let u = d.resolve(&super::images::held(&d.d, n)?.1)?;
        return has_page(d, &u).then_some(Source::At(u));
    }
    if d.d.tag(n) != "iframe" {
        return None;
    }
    if let Some(t) = d.d.attr(n, "srcdoc") {
        return Some(Source::Text(t.into()));
    }
    let raw = d.d.attr(n, "src").map(str::trim).unwrap_or("");
    if raw.is_empty() || raw.eq_ignore_ascii_case("about:blank") {
        return Some(Source::Blank);
    }
    let u = d.resolve(raw)?;
    if u.scheme == "about" {
        return (u.path == "blank").then_some(Source::Blank);
    }
    has_page(d, &u).then_some(Source::At(u))
}
/// Whether an element has a frame without a page of its own.
pub fn empty(d: &Doc, n: NodeId) -> bool {
    source(d, n) == Some(Source::Blank)
}
fn has_page(d: &Doc, u: &Url) -> bool {
    matches!(u.scheme.as_str(), "http" | "https" | "data" | "blob") || u.is_ext() || u.scheme == "file" && d.url.scheme == "file"
}

/// Makes the frame of an element, unless there is one or it stays empty. Returns its window.
pub fn window(h: &Host, n: NodeId) -> u32 {
    if let Some(k) = h.frames.borrow().kids.get(&n) {
        return k.win;
    }
    let src = source(&h.doc.borrow(), n);
    let Some(src) = src else {
        shut(&mut h.doc.borrow_mut(), n, false);
        return 0;
    };
    make(h, n, src, None)
}
/// Whether the blocker keeps a frame away. Then it takes no room.
fn shut(d: &mut Doc, n: NodeId, on: bool) {
    if on != d.imgs.shut.contains(&n) {
        d.imgs.shut.retain(|s| *s != n);
        d.imgs.shut.extend(on.then_some(n));
        d.d.lay(n, BUILD);
    }
}
/// `by` has the content type and body of a form that goes there.
fn make(h: &Host, n: NodeId, src: Source, by: Option<Nav>) -> u32 {
    let mut d = h.doc.borrow_mut();
    if !d.d.connected(n) || h.privileged || h.worker.is_some() {
        return 0;
    }
    d.frame_news.retain(|f| f.0 != n);
    let from = d.site();
    let v = match &src {
        Source::At(u) if u.is_http() => net().verdict(u, Kind::Frame, Some(&from)),
        _ => Verdict::Pass,
    };
    shut(&mut d, n, matches!(v, Verdict::Block));
    let above: Vec<(u32, Url)> = std::iter::once((h.win, from.clone())).chain(h.within.iter().flat_map(|w| w.above.iter().cloned())).collect();
    let mut fr = h.frames.borrow_mut();
    let told = fr.told.remove(&n) && src == Source::Blank;
    let bad = matches!(v, Verdict::Block | Verdict::Give(..)) || matches!(&src, Source::At(u) if above.iter().filter(|a| a.1.without_fragment() == u.without_fragment()).count() > 1);
    if bad || fr.kids.len() >= MAX || above.len() > DEEP {
        d.img_events.push((n, true));
        return 0;
    }
    let attr = |k: &str| d.d.attr(n, k).map(str::to_string);
    let allow = sandbox(h, &d, n);
    let name = attr("name").unwrap_or_default();
    let no_scroll = attr("scrolling").is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "no" | "off" | "noscroll"));
    let doc = &mut *d;
    let dark = doc.force_dark || doc.st.style_of(&doc.d, n).dark;
    d.flush();
    let (r, z) = place(&d, n).unwrap_or((Rect::default(), 1.));
    let (win, gen, tx) = (fr.empty.remove(&n).unwrap_or_else(number), d.gen, d.tx.clone());
    let ups = above.iter().map(|a| a.0).collect();
    let w = Within { win, above, name, allow, sessions: h.sessions.clone(), blobs: d.blobs.clone(), no_scroll, dark: dark.into(), csp: d.csp.clone(), dir: if d.d.tag(n) == "iframe" { Dir::Frame } else { Dir::Object }, seat: d.seat.as_ref().map_or(0, |s| s.no), told: told.into(), known: false.into() };
    let w = Arc::new(w);
    let cfg = Config { w: r.w / z, h: r.h / z, scale: d.scale, look: fr.look.clone(), visible: d.visible, screen: h.screen, outer: h.outer.get(), privileged: false, headless: h.headless, within: Some(w.clone()), around: (0, 0), sessions: Default::default() };
    let up = fr.held_up.clone();
    super::frame_doc::expect(win, ups, if let Source::At(u) = &src { u.is_http().then(|| u.origin()) } else { None });
    let handle = tab::spawn(cfg, Arc::new(move |ev| {
        if !(matches!(ev, Out::Frame(_)) && (up.load(Ordering::SeqCst) == 2 || up.compare_exchange(1, 2, Ordering::SeqCst, Ordering::SeqCst).is_ok())) {
            let _ = tx.send(Msg::Kid { gen, node: n, win, ev });
        }
    }));
    windows(|w| w.insert(win, handle.tx.clone()));
    let mut o = open(src, from, &d, n);
    if let Some(by) = by {
        (o.nav.post, o.nav.form) = (by.post, by.form);
    }
    handle.send(Cmd::Open(Box::new(o)));
    d.imgs.frames.insert(n, Arc::new(Bitmap::new(0, 0)));
    fr.kids.insert(n, Kid { handle, win, referenced: false, size: (r.w / z, r.h / z, d.scale), seen: true, fresh: true, dark, loading: true, cursor: Cursor::Default, status: String::new(), media: 0, ticket: 0, choice: 0, full: false, allow, within: w });
    // Those that came before it may look for it at once.
    tell_others(h.win, &mut d, &mut fr);
    win
}
/// Says which frames there are, for windows that may know nothing else of this page.
fn tell_others(win: u32, d: &mut Doc, fr: &mut Frames) {
    d.frames_told = true;
    let none = d.d.named(Name::Tag(Atom::new("iframe"))).is_some_and(|l| l.is_empty());
    let all = if none { vec![] } else { super::nodes::by_names(&d.d, d.d.root, None, "iframe") };
    fr.empty.retain(|n, _| all.contains(n));
    let l = all.iter().take(MAX).map(|n| {
        let win = fr.kids.get(n).map_or_else(|| *fr.empty.entry(*n).or_insert_with(number), |k| k.win);
        (win, d.d.attr(*n, "name").unwrap_or_default().to_string())
    });
    super::frame_doc::frames_are(win, l.collect());
}
/// What `sandbox` on the element of a frame leaves it, and what this page is left itself.
fn sandbox(h: &Host, d: &Doc, n: NodeId) -> Option<Allow> {
    let own = d.d.attr(n, "sandbox").map(Allow::read);
    match h.allow.get() {
        Some(p) => Some(p.and(own)),
        None => own,
    }
}
/// A frame cannot take another `sandbox` than it was made with. So if the element says something else by now, the
/// frame must not get the next page: a new one is made for that.
fn stale(h: &Host, n: NodeId) -> bool {
    let old = h.frames.borrow().kids.get(&n).map(|k| k.allow);
    old.is_some_and(|a| a != sandbox(h, &h.doc.borrow(), n))
}
fn open(s: Source, from: Url, d: &Doc, n: NodeId) -> Open {
    let note = Some(Note { to: d.tally.clone(), by: d.d.tag(n), held: false });
    let (url, text) = match s {
        Source::Blank => ("about:blank".into(), Some((String::new(), d.base.clone()))),
        Source::At(u) => (u.to_string(), None),
        Source::Text(t) => ("about:srcdoc".into(), Some((t, d.base.clone()))),
    };
    Open { nav: Nav { url, replace: true, rules: d.csp.get(), ..Default::default() }, from, text, note }
}
/// A script wants something of the window of a frame, which has to know by then if it has been taken out of the page.
pub fn settle(h: &Host, win: u32) {
    let n = h.frames.borrow().kids.iter().find(|(n, k)| k.win == win && !h.doc.borrow().d.connected(**n)).map(|k| *k.0);
    n.into_iter().for_each(|n| drop_kid(h, n));
}
fn drop_kid(h: &Host, n: NodeId) {
    let k = h.frames.borrow_mut().kids.remove(&n);
    let mut d = h.doc.borrow_mut();
    d.imgs.drawn.get_mut().remove(&n);
    if d.imgs.frames.remove(&n).is_some() {
        d.need_paint = true;
    }
    // The page may have waited for it.
    let _ = d.tx.send(Msg::More { gen: d.gen });
    drop(d);
    tell_others(h.win, &mut h.doc.borrow_mut(), &mut h.frames.borrow_mut());
    if let Some(k) = k.filter(|k| k.referenced) {
        // Removing an iframe closes its browsing context, but the window object stays alive for
        // anyone still holding it. Keep its engine reachable over the bridge (the bridge still
        // checks origins on every call), and close the oldest when too many build up.
        windows(|w| w.remove(&k.win));
        let _ = k.handle.tx.send(Msg::Detached);
        let mut fr = h.frames.borrow_mut();
        fr.retired.push(k);
        if fr.retired.len() > MAX_RETIRED {
            fr.retired.remove(0);
        }
    }
    let f = &mut *h.frames.borrow_mut();
    for x in [&mut f.held, &mut f.inside] {
        if *x == n {
            *x = 0;
        }
    }
}

/// Retain a detached engine only while its parent has a reference to its window.
pub fn hold_frame(h: &Host, win: u32, held: bool) {
    let mut fr = h.frames.borrow_mut();
    if let Some(k) = fr.kids.values_mut().find(|k| k.win == win) {
        k.referenced = held;
    } else if !held {
        fr.retired.retain(|k| k.win != win);
    }
}

/// Whether the page still has to wait for one before it is complete itself.
pub fn busy(h: &Host) -> bool {
    let d = h.doc.borrow();
    let waits = |n| d.d.connected(n) && !d.d.attr(n, "loading").is_some_and(|l| l.eq_ignore_ascii_case("lazy"));
    h.frames.borrow().kids.iter().any(|(n, k)| k.loading && waits(*n)) || !h.privileged && d.frame_news.iter().any(|f| waits(f.0) && source(&d, f.0).is_some())
}

/// Starts and ends frames, and tells them about their size and whether they can be seen.
pub fn look(h: &Host) {
    {
        let (mut d, mut fr) = (h.doc.borrow_mut(), h.frames.borrow_mut());
        if !d.frames_told || fr.empty.keys().any(|n| !d.d.connected(*n)) {
            tell_others(h.win, &mut d, &mut fr);
        }
    }
    if h.frames.borrow().kids.is_empty() && h.doc.borrow().frame_news.is_empty() {
        return;
    }
    let news = std::mem::take(&mut h.doc.borrow_mut().frame_news);
    for (n, new) in news {
        let has = h.frames.borrow().kids.contains_key(&n);
        if !h.doc.borrow().d.connected(n) {
            continue;
        }
        // Roblox and others launch their desktop client through a hidden iframe's `src`. Hand that
        // address up to the page's confirmation dialog once, rather than trying to frame a protocol.
        let ext = {
            let d = h.doc.borrow();
            d.d.attr(n, "src").map(str::trim).filter(|s| !s.is_empty() && d.d.tag(n) == "iframe").and_then(|raw| d.resolve(raw)).map(|u| u.to_string()).filter(|u| crate::page::tab::external_url_ok(u))
        };
        if let Some(u) = ext {
            external_protocol(h, &u);
            if has {
                drop_kid(h, n);
            }
            continue;
        }
        if has && new {
            drop_kid(h, n);
        } else if has {
            let old = stale(h, n);
            let d = h.doc.borrow();
            match source(&d, n) {
                // The page is for a frame with the `sandbox` that the element has now.
                Some(s) if old => {
                    drop(d);
                    drop_kid(h, n);
                    make(h, n, s, None);
                }
                Some(s) => h.frames.borrow().kids[&n].handle.send(Cmd::Open(Box::new(open(s, d.site(), &d, n)))),
                None => {
                    drop(d);
                    drop_kid(h, n);
                    // The empty page is there at once.
                    h.doc.borrow_mut().img_events.push((n, true));
                }
            }
            continue;
        }
        let far = {
            let mut d = h.doc.borrow_mut();
            d.d.attr(n, "loading").is_some_and(|l| l.eq_ignore_ascii_case("lazy")) && !d.imgs.shut.contains(&n) && {
                d.flush();
                let r = d.l.bounding(&d.d, n);
                d.l.box_of(n) == 0 || r.y > d.vh * 2. + 400. || r.y + r.h < -d.vh - 400.
            }
        };
        if far {
            h.doc.borrow_mut().frame_news.push((n, new));
        } else if window(h, n) == 0 && new {
            // Empty frames are ready at once.
            let told = h.frames.borrow_mut().told.remove(&n);
            let mut d = h.doc.borrow_mut();
            if !told && !d.img_events.contains(&(n, true)) {
                d.img_events.push((n, true));
            }
        }
    }
    let gone: Vec<NodeId> = {
        let d = h.doc.borrow();
        h.frames.borrow().kids.keys().copied().filter(|n| d.d.el(*n).is_none() || !d.d.connected(*n)).collect()
    };
    gone.into_iter().for_each(|n| drop_kid(h, n));
    // A script right behind a frame gets to it first.
    let on = h.goes_on();
    for k in h.frames.borrow_mut().kids.values_mut().filter(|k| k.fresh && !on) {
        k.fresh = false;
        k.handle.send(Cmd::Come);
    }
    let d = h.doc.borrow();
    if d.need_layout || d.wants_frame() && d.visible {
        // The next frame knows better.
        return;
    }
    let fr = &mut *h.frames.borrow_mut();
    for (n, k) in fr.kids.iter_mut() {
        let p = place(&d, *n);
        let (r, z) = p.unwrap_or_default();
        let size = if p.is_some() { (r.w / z, r.h / z, d.scale) } else { (0., 0., d.scale) };
        if size != k.size {
            k.size = size;
            k.handle.send(Cmd::Resize { w: size.0, h: size.1, scale: size.2, outer: h.outer.get() });
        }
        let b = d.l.box_of(*n);
        let seen = !fr.hidden && p.is_some() && d.l.b[b as usize].style.visible && r.x < d.vw && r.right() > 0. && r.y < d.vh && r.bottom() > 0.;
        if seen != k.seen {
            k.seen = seen;
            k.handle.send(Cmd::Seen(seen));
        }
        // Without a box nobody can tell, nor see it.
        let dark = if b == 0 { k.dark } else { d.force_dark || d.l.b[b as usize].style.dark };
        if dark != k.dark {
            k.dark = dark;
            k.handle.send(Cmd::Ground(dark));
        }
    }
}

/// The window has another size, which frames are told as well, whether theirs changes or not.
pub fn resized(h: &Host, outer: (f32, f32)) {
    if h.outer.replace(outer) != outer {
        h.frames.borrow().kids.values().for_each(|k| k.handle.send(Cmd::Resize { w: k.size.0, h: k.size.1, scale: k.size.2, outer }));
    }
}

/// Where the page of a frame is in the viewport, and how much it is scaled there.
pub fn place(d: &Doc, n: NodeId) -> Option<(Rect, f32)> {
    let b = d.l.box_of(n);
    let e = d.l.b.get(b as usize).filter(|e| b != 0 && e.w > 0. && e.h > 0.)?;
    let r = d.l.bounding(&d.d, n);
    let k = r.w / e.w;
    let i: [f32; 4] = std::array::from_fn(|j| (e.bw[j] + e.pad[j]) * k);
    let r = r.inset(i);
    (k > 0.).then_some((Rect::new(r.x, r.y, r.w.max(0.), r.h.max(0.)), k))
}

/// Whether the pages around allow an answer to be shown inside of them.
pub fn may_show(r: &Response, w: &Within) -> bool {
    let own = r.url.origin();
    let list = |name: &str| r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name)).flat_map(|h| h.1.split(',')).map(str::to_string).collect::<Vec<_>>();
    let mut said = false;
    for p in list("content-security-policy") {
        let Some(l) = p.split(';').map(str::trim).find(|d| d.split_ascii_whitespace().next().is_some_and(|n| n.eq_ignore_ascii_case("frame-ancestors"))) else { continue };
        said = true;
        let ok = |u: &Url| l.split_ascii_whitespace().skip(1).any(|s| csp::fits(s, u, &r.url, false));
        if !w.above.iter().all(|a| ok(&a.1)) {
            return false;
        }
    }
    // The older way counts only if the newer one is not there.
    said || list("x-frame-options").iter().all(|v| match v.trim().to_ascii_uppercase().as_str() {
        "DENY" => false,
        "SAMEORIGIN" => w.above.iter().all(|a| a.1.origin() == own),
        _ => true,
    })
}

// ---------------------------------------------------------------- news from frames

/// What a frame reports, as far as it is not for the tab.
pub fn news(cx: &Ctx, h: &Host, n: NodeId, win: u32, ev: Out) {
    if h.frames.borrow().kids.get(&n).is_none_or(|k| k.win != win) {
        return;
    }
    let kid = |f: &mut dyn FnMut(&mut Kid)| {
        if let Some(k) = h.frames.borrow_mut().kids.get_mut(&n) {
            f(k);
        }
    };
    let again = |h: &Host| {
        if h.ui.borrow().over() == n && h.frames.borrow().inside == n {
            input::hover(cx, h, n);
        }
    };
    match ev {
        Out::Frame(f) => {
            let seen = h.frames.borrow().kids[&n].seen;
            let mut d = h.doc.borrow_mut();
            if let Some(b) = d.imgs.frames.get_mut(&n) {
                f.apply(b);
                d.need_paint |= seen;
            }
        }
        Out::Loading(false) => {
            let mut known = false;
            kid(&mut |k| (k.loading, known) = (false, k.within.known.swap(false, Ordering::SeqCst)));
            if known {
                return;
            }
            h.arm();
            fire(cx, h, n as i64, "Event", "load", false, false, None);
        }
        Out::Cursor(c) => {
            kid(&mut |k| k.cursor = c);
            again(h);
        }
        Out::Status(s) => {
            kid(&mut |k| k.status = s.clone());
            again(h);
        }
        Out::Media(m) => kid(&mut |k| k.media = m),
        Out::Console(l, t) if l == "eval" => h.send(Out::Console(l, t)),
        Out::Console(l, t) => h.log(&l, format!("[frame] {t}")),
        Out::Fullscreen(on) => {
            let d = h.doc.borrow();
            let may = d.d.attr(n, "allowfullscreen").is_some() || d.d.attr(n, "allow").is_some_and(|a| a.contains("fullscreen"));
            drop(d);
            if on && !may {
                return kid(&mut |k| k.handle.send(Cmd::Fullscreen(false)));
            }
            kid(&mut |k| k.full = on);
            h.arm();
            call::<_, ()>(cx, h, "frameFull", (n, on));
        }
        Out::Menu { x, y, link, img, text, editable } => {
            let p = place(&h.doc.borrow(), n);
            if let Some((r, k)) = p {
                h.send(Out::Menu { x: r.x + x * k, y: r.y + y * k, link, img, text, editable });
            }
        }
        Out::Field { ticket, .. } | Out::Pick { ticket, .. } => {
            kid(&mut |k| k.ticket = ticket);
            h.send(ev);
        }
        Out::Choose { ticket, .. } => {
            kid(&mut |k| k.choice = ticket);
            h.send(ev);
        }
        Out::Dragged(_) => h.send(ev),
        Out::Rolled { dx, dy, smooth } => {
            let mut d = h.doc.borrow_mut();
            d.flush();
            let b = d.l.box_of(n);
            input::roll(h, &mut d, b, dx, dy, smooth);
        }
        Out::Tabbed(back) => {
            if h.doc.borrow().d.focus == n {
                input::tab(cx, h, back);
            }
        }
        Out::Wants(from) => {
            // Pages of others get the keyboard only where nothing else has it, as someone may be typing there. Several
            // frames of theirs can pass it on among themselves.
            let now = h.doc.borrow().d.focus;
            let theirs = || h.frames.borrow().kids.get(&now).is_some_and(|k| super::frame_doc::alike(k.win, &from));
            let own = from == h.origin() && from != "null";
            if now != n && (own || now == 0 || theirs()) {
                input::focus(cx, h, n, false, false);
            }
            if h.within.is_some() && !h.doc.borrow().focused && h.doc.borrow().d.focus == n {
                h.send(Out::Wants(from));
            }
        }
        Out::Crashed(e) => {
            h.log("error", format!("A frame stopped working: {e}"));
            drop_kid(h, n);
        }
        // The policy that counts is that of the page around.
        Out::OpenWin { no, win, name, nav, from, .. } => h.send(Out::OpenWin { no, win, name, nav, from, policy: h.policy() }),
        Out::Ext(_) | Out::Ran { .. } | Out::OpenTab { .. } | Out::OpenExternal(_) | Out::Ask { .. } | Out::Wish { .. } | Out::Load(_) | Out::WinSay { .. } | Out::WinDo { .. } | Out::Heard { .. } | Out::Download { .. } | Out::Copy(_) | Out::Notify(_) | Out::Advise(_) => h.send(ev),
        _ => {}
    }
}
/// What the pointer looks like over a frame, and the link below it.
pub fn shown(h: &Host, n: NodeId) -> Option<(Cursor, String)> {
    h.frames.borrow().kids.get(&n).map(|k| (k.cursor, k.status.clone()))
}
/// Whether something plays in frames.
pub fn media(h: &Host) -> u8 {
    h.frames.borrow().kids.values().fold(0, |b, k| b | k.media)
}
pub fn by_name(h: &Host, name: &str) -> Option<NodeId> {
    let d = &h.doc.borrow().d;
    let mut n = if name.is_empty() || h.privileged { 0 } else { d.root };
    while n != 0 && !(d.tag(n) == "iframe" && d.attr(n, "name") == Some(name)) {
        n = d.next_in(n, d.root);
    }
    (n != 0).then_some(n)
}
/// Sends the frame of an element somewhere, also if it was empty so far.
pub fn send(h: &Host, n: NodeId, nav: Nav) {
    let nav = Nav { target: String::new(), rules: h.doc.borrow().csp.get(), ..nav };
    if crate::page::tab::external_url_ok(&nav.url) {
        return external_protocol(h, &nav.url);
    }
    let u = Url::parse(&nav.url).filter(|u| has_page(&h.doc.borrow(), u));
    // A page is for a frame with the `sandbox` that the element has now, see `stale`.
    if u.is_some() && stale(h, n) {
        drop_kid(h, n);
    }
    if let Some(k) = h.frames.borrow().kids.get(&n) {
        return k.handle.send(Cmd::Open(Box::new(Open { nav, from: h.site(), text: None, note: None })));
    }
    if let Some(u) = u {
        make(h, n, Source::At(u), Some(nav));
    }
}
/// Whether this frame has that name itself.
pub fn is_name(h: &Host, name: &str) -> bool {
    !name.is_empty() && h.within.as_ref().is_some_and(|w| w.name == name)
}
/// Whether the page around this one has the same origin, so that its other frames may be sent somewhere too.
pub fn kin(h: &Host) -> bool {
    h.within.as_ref().is_some_and(|w| w.above[0].1.origin() == h.origin()) && h.origin() != "null"
}
/// Sends the frame with this name somewhere. False if there is none.
pub fn go_named(h: &Host, nav: &Nav) -> bool {
    by_name(h, &nav.target).map(|n| send(h, n, nav.clone())).is_some()
}

// ---------------------------------------------------------------- input

/// Passes something on to all frames.
pub fn tell(h: &Host, c: Cmd) {
    h.frames.borrow().kids.values().for_each(|k| k.handle.send(c.clone()));
}
/// The page stands still, perhaps for hours, and pictures of its frames would only pile up.
pub fn hold(h: &Host, on: bool) {
    if h.frames.borrow().held_up.swap(on as u8, Ordering::SeqCst) == 2 && !on {
        tell(h, Cmd::Redraw);
    }
}
/// Passes something on to the frame that has the focus. False if there is none.
pub fn focused(h: &Host, c: Cmd) -> bool {
    let n = h.doc.borrow().d.focus;
    let f = h.frames.borrow();
    f.kids.get(&n).map(|k| k.handle.send(c)).is_some()
}
/// Passes files on to the frame that asked for them.
pub fn chose(h: &Host, ticket: u32, c: Cmd) -> bool {
    h.frames.borrow().kids.values().find(|k| k.choice == ticket).map(|k| k.handle.send(c)).is_some()
}
/// Passes something on to the frame that asked for logins with this ticket.
pub fn asked(h: &Host, ticket: u64, c: Cmd) -> bool {
    let f = h.frames.borrow();
    f.kids.values().find(|k| k.ticket == ticket).map(|k| k.handle.send(c)).is_some()
}
pub fn fullscreen(h: &Host, on: bool) {
    h.frames.borrow_mut().kids.values_mut().filter(|k| k.full).for_each(|k| {
        k.full = on;
        k.handle.send(Cmd::Fullscreen(on));
    });
}
/// The focus went from one element to another.
pub fn focus_moved(cx: &Ctx, h: &Host, from: NodeId, to: NodeId) {
    let tell = |n: NodeId, on: bool| h.frames.borrow().kids.get(&n).map(|k| k.handle.send(Cmd::Focus(on))).is_some();
    let (a, b) = (tell(from, false), tell(to, true));
    if a != b && h.doc.borrow().focused {
        fire(cx, h, -1, "FocusEvent", if b { "blur" } else { "focus" }, false, false, None);
    }
}

/// Lets a frame have what the pointer does in it, and where it was `before` that. Returns whether one did.
pub fn mouse(cx: &Ctx, h: &Host, m: Mouse, before: &[Mouse]) -> bool {
    if h.frames.borrow().kids.is_empty() {
        return false;
    }
    let held = h.frames.borrow().held;
    let t = if m.kind == MouseKind::Leave || held == 0 && (h.ui.borrow().busy() || h.s.borrow().capture != 0) {
        held
    } else if held != 0 {
        held
    } else {
        let t = input::target_at(h, m.x, m.y);
        if h.frames.borrow().kids.contains_key(&t) { t } else { 0 }
    };
    let was = std::mem::replace(&mut h.frames.borrow_mut().inside, t);
    let to = |n: NodeId, m: Mouse| {
        if let Some(k) = h.frames.borrow().kids.get(&n) {
            k.handle.send(Cmd::Mouse(m));
        }
    };
    if was != 0 && was != t {
        to(was, Mouse { kind: MouseKind::Leave, ..m });
    }
    if t == 0 || m.kind == MouseKind::Leave {
        return false;
    }
    if was != t || m.kind != MouseKind::Move {
        input::hover(cx, h, t);
    }
    let Some((r, k)) = place(&h.doc.borrow(), t) else { return true };
    for m in before.iter().chain([&m]) {
        to(t, Mouse { x: (m.x - r.x) / k, y: (m.y - r.y) / k, ..*m });
    }
    if m.kind == MouseKind::Down {
        // After the frame has heard of it, as the focus only moves after `mousedown`.
        input::focus(cx, h, t, false, false);
        h.frames.borrow_mut().held = t;
    }
    if m.kind == MouseKind::Up && h.ui.borrow().buttons() == 0 {
        h.frames.borrow_mut().held = 0;
    }
    true
}
/// The element of a frame window that is already a kid of this page, without making one.
pub fn node_of_win(h: &Host, win: u32) -> NodeId {
    h.frames.borrow().kids.iter().find(|(_, k)| k.win == win).map_or(0, |(&n, _)| n)
}
impl Frames {
    /// Whether there are so many that some have probably been forgotten. Scripts let go of a window when
    /// their memory is cleaned up, which does not happen by itself while little of it is new.
    pub fn crowded(&self) -> bool {
        // That stops a large page for a moment, so not again at once unless it gets tight.
        let n = self.retired.len();
        n > FEW_RETIRED.max(self.in_use * 2).min(MAX_RETIRED - FEW_RETIRED) && (n > MAX_RETIRED / 2 || self.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(2)))
    }
    pub fn counted(&mut self) {
        (self.in_use, self.asked) = (self.retired.len(), Some(Instant::now()));
    }
    pub fn is_retired(&self, win: u32) -> bool {
        self.retired.iter().any(|k| k.win == win)
    }
}

/// Whether a frame with a page of its own is there.
pub fn is_kid(h: &Host, n: NodeId) -> bool {
    h.frames.borrow().kids.contains_key(&n)
}
/// Lets a frame have what is dragged over it. Returns whether there is one.
pub fn drag(h: &Host, n: NodeId, m: &Drag) -> bool {
    let f = h.frames.borrow();
    let Some(kid) = f.kids.get(&n) else { return false };
    let (r, k) = place(&h.doc.borrow(), n).unwrap_or((Rect::default(), 1.));
    kid.handle.send(Cmd::Drag(Drag { x: (m.x - r.x) / k, y: (m.y - r.y) / k, ..m.clone() }));
    true
}
pub fn wheel(h: &Host, n: NodeId, c: Cmd) -> bool {
    let f = h.frames.borrow();
    let (Some(kid), Some((r, k)), Cmd::Wheel { x, y, dx, dy, mods, smooth }) = (f.kids.get(&n), place(&h.doc.borrow(), n), c) else { return false };
    kid.handle.send(Cmd::Wheel { x: (x - r.x) / k, y: (y - r.y) / k, dx, dy, mods, smooth });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn who_may_embed() {
        let u = |s: &str| Url::parse(s).unwrap();
        let ok = |head: (&str, &str), above: &[&str]| {
            let w = Within { win: 1, above: above.iter().map(|a| (0, u(a))).collect(), name: String::new(), allow: None, sessions: Default::default(), blobs: Default::default(), no_scroll: false, dark: Default::default(), csp: Default::default(), dir: Dir::Frame, seat: 0, told: Default::default(), known: Default::default() };
            let r = Response { url: u("https://a.example/x"), status: 200, status_text: String::new(), headers: vec![(head.0.into(), head.1.into())], body: Default::default(), redirected: false, times: Default::default() };
            may_show(&r, &w)
        };
        let xfo = "x-frame-options";
        assert!(!ok((xfo, "DENY"), &["https://a.example/"]) && !ok((xfo, "SameOrigin"), &["https://b.example/"]) && !ok((xfo, "sameorigin"), &["https://a.example/", "https://b.example/"]));
        assert!(ok((xfo, "sameorigin"), &["https://a.example/y"]) && ok((xfo, "ALLOW-FROM https://z.example"), &["https://b.example/"]) && ok(("x", ""), &["https://b.example/"]));
        let csp = |l: &str, a: &str| ok(("Content-Security-Policy", &format!("default-src 'self'; frame-ancestors {l}")), &[a]);
        assert!(!csp("'none'", "https://a.example/") && csp("'self'", "https://a.example/") && !csp("'self'", "https://b.example/") && csp("*", "https://b.example/"));
        assert!(csp("https://*.example", "https://b.example/") && !csp("https://*.b.example", "https://b.example/") && csp("b.example:*", "https://b.example:8443/") && !csp("b.example", "https://b.example:8443/"));
        assert!(csp("https:", "https://b.example/") && !csp("https:", "http://b.example/") && !csp("", "https://a.example/"));
        assert!(ok(("content-security-policy", "default-src 'none'"), &["https://b.example/"]));
        let sand = |v: &str, outer: Option<&str>| {
            let r = Response { url: u("https://a.example/x"), status: 200, status_text: String::new(), headers: vec![("Content-Security-Policy".into(), v.into())], body: Default::default(), redirected: false, times: Default::default() };
            Allow::of(&r, outer.map(Allow::read))
        };
        assert!(sand("default-src 'none'; img-src x", None).is_none() && sand("default-src 'none'; Sandbox", None) == Some(Allow::read("")));
        assert!(sand("sandbox allow-scripts allow-forms", Some("allow-scripts")) == Some(Allow::read("allow-scripts")) && sand("x", Some("allow-forms")) == Some(Allow::read("allow-forms")));
    }
    #[test]
    fn blank_and_srcdoc_sources() {
        use crate::page::doc::env_for;
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut d = Doc::new(Url::parse("https://site.test/dir/page.html").unwrap(), env_for(800., 600., 1., false), tx, 1);
        let html = "<!doctype html><iframe id=a></iframe><iframe id=b src=''></iframe><iframe id=c src='about:blank'></iframe><iframe id=d srcdoc='<p>hi</p>' src='other.html'></iframe><iframe id=e src='sub/f.html'></iframe><iframe id=f src='data:text/html,x'></iframe>";
        d.d = crate::html::parse_document(html.into());
        let by_id = |s: &str| { let root = d.d.root; let mut n = d.d.next_in(root, root); while n != 0 { if d.d.attr(n, "id") == Some(s) { return n; } n = d.d.next_in(n, root); } panic!("{s}") };
        assert_eq!(source(&d, by_id("a")), Some(Source::Blank));
        assert_eq!(source(&d, by_id("b")), Some(Source::Blank));
        assert_eq!(source(&d, by_id("c")), Some(Source::Blank));
        assert_eq!(source(&d, by_id("d")), Some(Source::Text("<p>hi</p>".into())));
        assert_eq!(source(&d, by_id("e")), Some(Source::At(Url::parse("https://site.test/dir/sub/f.html").unwrap())));
        assert_eq!(source(&d, by_id("f")), Some(Source::At(Url::parse("data:text/html,x").unwrap())));
        let o = open(Source::Blank, d.site(), &d, 0);
        assert_eq!(o.nav.url, "about:blank");
        assert_eq!(o.text.as_ref().map(|t| &t.1), Some(&Url::parse("https://site.test/dir/page.html").unwrap()));
    }
    #[test]
    fn site_around() {
        let w = |l: &[&str]| Within { win: 1, above: l.iter().map(|a| (0, Url::parse(a).unwrap())).collect(), name: String::new(), allow: None, sessions: Default::default(), blobs: Default::default(), no_scroll: false, dark: Default::default(), csp: Default::default(), dir: Dir::Frame, seat: 0, told: Default::default(), known: Default::default() };
        assert_eq!(&*w(&["https://b.org/", "https://a.org/"]).top_for("b.org"), "a.org");
        assert_eq!(&*w(&["https://x.a.org/", "https://a.org/"]).top_for("a.org"), "a.org");
        // The page around knows more than the one in the middle of the same site.
        assert_eq!(&*w(&["https://b.org/", "https://a.org/"]).top_for("a.org"), "b.org");
        let mut u = Url::parse("https://ads.net/").unwrap();
        assert_eq!(u.page(), "ads.net");
        w(&["https://b.org/", "https://www.a.org/"]).around(&mut u);
        assert_eq!((u.around.top.as_deref(), u.page()), (Some("a.org"), "www.a.org"));
    }
}
