//! One loaded document: DOM, styles, layout, pictures and interaction state.
//! Script bindings and the event loop both work on this; nothing here calls into JS.
use super::early::Early;
use super::host::script_request;
use super::images::{self, Held, Images};
use super::serve::{self, Seat};
use super::stage::{Drawn, Stage};
use super::{Msg, Open, Part};
use crate::css::cascade::{Env, Sheet, Stylist};
use crate::css::media;
use crate::css::parse::{forget_sheets, linked_sheet, parse_sheet_at, tokenize, valid_rules, Import, Rule, Tok};
use crate::css::style::*;
use crate::css::values::{Image, Len, Rgba, Units};
use crate::dom::*;
use crate::gfx::font::{Fonts, Src, WebFont, WebState};
use crate::gfx::damage::{compare, compare_moved};
use crate::gfx::list::List;
use crate::gfx::*;
use crate::given::Body;
use crate::layout::{BoxId, LBox, Layout, Res};
use super::bind;
use crate::net::csp::{self, Broken, Csp, Dir, Guard, Live, Trust};
use crate::net::times::{Note, Tally};
use crate::net::url::Url;
use crate::net::{self, Kind, Request, Response};
use crate::serve::talk;
use crate::paint::{Icons, Mark, Painter, Tiles};

/// What dark pages show where they paint nothing.
pub const DARK: u32 = 0xff12_1212;
use crate::util::{timed, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

/// What a finished request is for.
#[derive(Clone, Debug)]
pub enum Want {
    /// With what `crossorigin` and `integrity` said when it was asked for. The page may have changed that since.
    Sheet(NodeId, Option<Arc<str>>, Arc<str>),
    /// Address and cascade layer of an `@import`.
    Import(String, Option<u32>),
    Image(Rc<str>),
    Font(String),
    Module(String),
    Js(u32),
    Icon,
    /// What a `<link rel=preload>` names, where it waits in `Doc::ahead`, and what `integrity` says.
    Ahead(NodeId, String, String),
}

/// Something that has been asked for before anybody needs it.
pub enum Ahead {
    Coming,
    Here(Result<Response, String>),
    /// Somebody waits for it by now.
    Wanted(Box<dyn FnOnce(Result<Response, String>) + Send>),
}
/// What a link wants to have in advance that others get for it: a script and whether it is a module, or something for `fetch`
/// and what `crossorigin` says.
pub enum Pre {
    Script(NodeId, String, bool, Trust),
    Fetch(NodeId, String, Option<bool>),
}

/// Something that the page's own policy does not allow, for `securitypolicyviolation`.
#[derive(Clone, Debug, PartialEq)]
pub struct Breach {
    /// The element that it stands in, or 0.
    pub node: NodeId,
    pub dir: &'static str,
    /// An address, or a word such as `inline`.
    pub blocked: String,
    /// The beginning of the text, if the policy wants it.
    pub sample: String,
    pub policy: Arc<str>,
    /// It was only noted, and has not been stopped.
    pub quiet: bool,
    /// Where a script has done it: the address, the line and the column.
    pub at: (String, u32, u32),
}
/// The beginning of a text that breaks a policy, as much as the page is told of it.
fn begins(s: &str) -> String {
    let mut n = 0;
    s.chars().take_while(|c| (n += c.len_utf16(), n <= SAMPLE).1).collect()
}
/// So many of them wait for the page at most: a loop may break a rule in each turn.
const MAX_BREACHES: usize = 1000;
/// How much of a text that breaks a policy is told.
const SAMPLE: usize = 40;

/// What a request is for, in the words of a policy.
pub fn dir_of(k: Kind) -> Dir {
    match k {
        Kind::Script => Dir::ScriptElem,
        Kind::Style => Dir::StyleElem,
        Kind::Image => Dir::Img,
        Kind::Font => Dir::Font,
        Kind::Media => Dir::Media,
        Kind::Fetch => Dir::Connect,
        Kind::Document | Kind::Frame => Dir::Frame,
    }
}

fn hash(t: &(impl Hash + ?Sized)) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

/// The request for a picture. `how`: `a` or `c` for one that scripts may look into, the latter with cookies.
fn image_request(u: Url, how: &str, site: Url) -> Request {
    Request { cors: !how.is_empty(), credentials: how != "a" || super::fetch::same(&site, &u), always: how == "c", ..Request::get(u, Kind::Image, Some(site)) }
}
/// What has to be the same for the answer to one request to do for another one as well.
pub fn key(r: &Request) -> String {
    format!("{} {:?} {} {} {} {}", r.always, r.kind, r.cors, r.credentials, r.sums, Url { fragment: None, ..r.url.clone() })
}
/// The request for a font. Other origins have to allow it, and get no cookies.
pub fn font_request(u: Url, site: Url) -> Request {
    Request { cors: true, credentials: super::fetch::same(&site, &u), ..Request::get(u, Kind::Font, Some(site)) }
}
/// The request for a style sheet. `how`: what `crossorigin` says, if it is there.
pub fn style_request(u: Url, how: Option<&str>, site: Url) -> Request {
    let credentials = how.is_none_or(csp::cookies) || super::fetch::same(&site, &u);
    Request { cors: how.is_some(), credentials, always: how.is_some_and(csp::cookies), ..Request::get(u, Kind::Style, Some(site)) }
}

#[derive(Default)]
struct Source {
    /// URL of a `<link>`, or empty for `<style>`.
    url: String,
    /// Hash of the text of a `<style>`.
    text: u64,
    /// The same text, if it is in one piece: comparing the address is enough for most.
    seen: Option<Rc<str>>,
    rules: Option<Rc<Vec<Rule>>>,
    /// The text of a `<link>` and where it is from, if scripts may read it.
    css: Option<(Rc<str>, Url)>,
    /// It is of another site, which has not said that scripts may read it.
    shut: bool,
    /// Rules after CSSOM edits, which replace the others.
    edited: Option<Vec<String>>,
    /// Those rules, parsed on their own so that a change concerns just one of them.
    parts: Vec<Rc<Vec<Rule>>>,
    dirty: bool,
    /// Scripts said `sheet.disabled = true`.
    off: bool,
    /// The policies that were there when a `<style>` got its text. One that comes later does not go for it.
    rules_then: Option<Csp>,
    /// They do not allow it, so there is no sheet.
    barred: bool,
}

pub struct Painted {
    pub size: (i32, i32),
    pub film: Option<(i64, Instant)>,
    pub full: bool,
    pub moved: Option<(IRect, (i32, i32))>,
    pub parts: Vec<Part>,
}

/// Finds the pixels to paint, and those that only have to be moved because something scrolled.
fn changes(old: &Drawn, new: &List, open: Option<&Open>) -> (Option<(IRect, (i32, i32))>, Vec<IRect>) {
    let px = |v: &[IRect]| v.iter().map(|r| r.w() as i64 * r.h() as i64).sum::<i64>();
    let still = compare(&old.items, &new.items);
    if let Some((r, d)) = new.moved(&old.scrolls).filter(|m| px(&still) > 20_000 && open.is_none_or(|o| o.holds(&m.0))) {
        let v = compare_moved(&old.items, &new.items, &r, d);
        if px(&v) * 4 < px(&still) * 3 {
            return (Some((r, d)), v);
        }
    }
    (None, still)
}

pub struct Doc {
    pub d: Dom,
    pub st: Stylist,
    pub fonts: Fonts,
    pub l: Layout,
    pub imgs: Images,
    pub url: Url,
    pub base: Url,
    pub referrer: String,
    /// How it has been opened, as `performance.navigation` numbers it: a link, again, by going back.
    pub opened: u8,
    /// The encoding that the page is in.
    pub charset: &'static str,
    pub vw: f32,
    pub vh: f32,
    /// Device pixels per CSS pixel, zoom included.
    pub scale: f32,
    pub sheets_dirty: bool,
    /// How often the text of a `<style>` changed.
    pub style_texts: u32,
    /// What scripts have made of the styles of some elements lately: the text that is in the attribute, and what it says.
    pub written: HashMap<NodeId, (String, Vec<crate::css::parse::Decl>)>,
    /// Layout has to start over. Changes of single nodes go to `Dom::lay` instead.
    pub need_layout: bool,
    /// Fonts came or went since the last styling.
    new_fonts: bool,
    pub need_paint: bool,
    /// Only videos have new pictures.
    pub need_film: bool,
    /// Media elements that may have something to load.
    pub media: Vec<NodeId>,
    /// Drawing operations of the last frame, which players can change.
    pub stage: Arc<Stage>,
    /// Something has been painted since the page can be seen.
    pub painted: bool,
    /// Whether anything of the page has ever been painted, and whether text or a picture was among it.
    pub first: (bool, bool),
    /// What times of animations count from.
    pub t0: Instant,
    /// When the last frame knew what had to be drawn.
    pub recorded: Instant,
    tiles: Tiles,
    icons: Icons,
    /// Darkens pages that have no dark design of their own.
    pub force_dark: bool,
    /// The caret that was scrolled into view last: field, position and size of the field.
    caret: Option<(NodeId, u32, f32, f32)>,
    shadows: Shadows,
    figures: Figures,
    sources: HashMap<NodeId, Source>,
    imports: HashMap<String, Option<Rc<Vec<Rule>>>>,
    /// Stylesheets that nothing waits for: they are not for this screen, or script has asked for them.
    loose: HashSet<NodeId>,
    /// New elements come from the parser at the moment.
    pub parsing: bool,
    /// By the world of the scripts that have put them there.
    pub adopted: HashMap<NodeId, Vec<(u32, Vec<Rc<Vec<Rule>>>)>>,
    /// Rules in use by a hash of their text.
    parsed: HashMap<u64, std::rc::Weak<Vec<Rule>>>,
    parsed_max: usize,
    pub tx: Sender<Msg>,
    pub gen: u32,
    next: u32,
    pub wants: HashMap<u32, (Want, Arc<AtomicBool>)>,
    /// What the page has ruled out. The frames in it look at the same.
    pub csp: Arc<Live>,
    /// While the module of a worker starts, the policies of the page that has made it: they go for all that it imports
    /// before it runs, as if the page had asked for that.
    pub outside: Option<Csp>,
    /// The number that the server has answered with.
    pub status: u16,
    /// What of that goes for requests that are on their way, and the addresses that were asked for.
    sent: HashMap<u32, (Arc<Guard>, Url)>,
    /// What scripts have not been told about yet.
    pub breaches: Vec<Breach>,
    /// Scripts whose text has been changed by others, if the policy of the page wants to know that.
    pub touched: HashSet<NodeId>,
    pub blobs: Blobs,
    pub lent: Lent,
    /// What has been asked for before the parser got there.
    pub early: Option<Arc<Early>>,
    /// What links have asked for in advance, what else has been asked for, what each link wanted last, and what is to be done.
    pub ahead: HashMap<String, Ahead>,
    asked_for: HashSet<String>,
    links: HashMap<NodeId, String>,
    pub pre: Vec<Pre>,
    /// Scripts that nothing but links has asked for so far. The page does not wait for them.
    pub idle: HashSet<String>,
    /// Its place among those that can have a service worker.
    pub seat: Option<Arc<Seat>>,
    /// What has been asked for, and when all of it was there.
    pub tally: Arc<Tally>,
    /// Stops the page itself from arriving.
    pub stop: Arc<AtomicBool>,
    /// `loading=lazy` images waiting to come near the viewport.
    lazy: Vec<NodeId>,
    pub caret_on: bool,
    pub focused: bool,
    pub visible: bool,
    /// Page background is left transparent (browser chrome).
    pub transparent: bool,
    /// For frames: whether the page around it is dark.
    pub framed: Option<bool>,
    /// The page it belongs to, if it has no address of its own.
    pub from: Option<Url>,
    /// `<iframe>` elements that are new, or have got another address.
    pub frame_news: Vec<(NodeId, bool)>,
    /// Other windows know which frames there are and what they are called, see `frames::tell_others`.
    pub frames_told: bool,
    pub icon: Option<String>,
    /// After how many seconds the page wants to go where, or load again, and whether scripts know.
    pub refresh: Option<(f64, String, bool)>,
    /// The content blocker does not let it load itself again.
    pub stays: bool,
    /// Image elements with a finished load: (node, ok).
    pub img_events: Vec<(NodeId, bool)>,
    /// Pictures that a script has named, and by what element, see `ask_images`.
    pub soon: Vec<(Rc<str>, &'static str)>,
    pub sheet_events: Vec<(NodeId, bool)>,
    pub scroll_events: Vec<NodeId>,
    /// What has come to where it was to go.
    pub scroll_ends: Vec<NodeId>,
    /// Running smooth scrolls: node → (from, to, start time).
    pub glides: HashMap<NodeId, ((f32, f32), (f32, f32), f64)>,
    pub layouts: u32,
    /// Highlighted find-in-page matches: text node ranges.
    pub finds: Vec<(NodeId, u32, u32)>,
    /// What script has marked (`CSS.highlights`), in the order in which it is drawn.
    pub marks: Vec<Marked>,
}
/// Places of the document that a style sheet knows by a name.
pub struct Marked {
    /// The world of the script.
    pub world: u32,
    pub name: Atom,
    pub priority: f64,
    pub places: Vec<(super::caret::Place, super::caret::Place)>,
}

/// The seconds and the address in `5; url=/next`.
fn refresh(v: &str) -> Option<(f64, String)> {
    let v = v.trim_start();
    let n = v.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(v.len());
    // The standard only looks at whole seconds.
    let secs = if v.starts_with('.') { 0. } else { v[..n].split('.').next()?.parse::<f64>().ok()? };
    let rest = &v[n..];
    if !rest.is_empty() && !rest.starts_with(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | ',')) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix([';', ',']).unwrap_or(rest).trim();
    let named = rest.get(..3).filter(|k| k.eq_ignore_ascii_case("url")).and_then(|_| rest[3..].trim_start().strip_prefix('='));
    let u = named.unwrap_or(rest).trim_start();
    let u = match u.chars().next() {
        Some(q @ ('"' | '\'')) => u[1..].split(q).next()?,
        _ => u,
    };
    Some((secs, u.to_string()))
}

/// Bytes and type behind `blob:` addresses. A page shares them with its workers.
pub type Blobs = Arc<std::sync::Mutex<std::collections::HashMap<String, (Body, String)>>>;
/// The blobs a frame has put among those of the page around it: they go when it goes.
#[derive(Default)]
pub struct Lent {
    pub to: Blobs,
    pub names: HashSet<String>,
}
impl Drop for Lent {
    fn drop(&mut self) {
        self.to.lock().unwrap().retain(|k, _| !self.names.contains(k));
    }
}

fn unblob(u: &Url, (body, mime): (Body, String)) -> Option<Response> {
    let body = body.whole().ok()?;
    Some(Response { url: u.clone(), status: 200, status_text: "OK".into(), headers: vec![("content-length".into(), body.len().to_string()), ("content-type".into(), mime)], body, redirected: false, times: Default::default() })
}

pub fn env_for(w: f32, h: f32, dpr: f32, dark: bool) -> Env {
    Env { vw: w, vh: h, dpr, dark, reduced_motion: false }
}

impl Doc {
    pub fn new(url: Url, env: Env, tx: Sender<Msg>, gen: u32) -> Doc {
        let (vw, vh, scale) = (env.vw, env.vh, env.dpr);
        let mut d = Dom::new();
        let st = Stylist::new(env);
        let mut fonts = Fonts::default();
        let imgs = Images::new(url.clone(), tx.clone(), gen);
        let mut l = Layout::default();
        l.update(&mut d, &st, &mut fonts, &imgs, (vw, vh), true);
        Doc {
            d,
            st,
            fonts,
            l,
            imgs,
            base: url.clone(),
            url,
            referrer: String::new(),
            opened: 0,
            charset: "UTF-8",
            vw,
            vh,
            scale,
            sheets_dirty: true,
            style_texts: 0,
            written: HashMap::default(),
            need_layout: true,
            new_fonts: false,
            need_paint: true,
            t0: Instant::now(),
            need_film: false,
            media: vec![],
            stage: Arc::default(),
            painted: false,
            first: (false, false),
            recorded: Instant::now(),
            tiles: Tiles::default(),
            icons: Icons::default(),
            force_dark: false,
            caret: None,
            shadows: Shadows::default(),
            figures: Figures::default(),
            sources: HashMap::default(),
            imports: HashMap::default(),
            loose: HashSet::default(),
            parsing: false,
            adopted: HashMap::default(),
            parsed: HashMap::default(),
            parsed_max: 256,
            tx,
            gen,
            next: 1,
            wants: HashMap::default(),
            csp: Default::default(),
            outside: None,
            status: 200,
            sent: HashMap::default(),
            breaches: vec![],
            touched: HashSet::default(),
            blobs: Default::default(),
            lent: Default::default(),
            early: None,
            ahead: Default::default(),
            asked_for: Default::default(),
            links: Default::default(),
            pre: vec![],
            idle: Default::default(),
            seat: None,
            tally: Arc::default(),
            stop: Arc::default(),
            lazy: vec![],
            caret_on: true,
            focused: true,
            visible: true,
            transparent: false,
            framed: None,
            from: None,
            frame_news: vec![],
            frames_told: true,
            icon: None,
            refresh: None,
            stays: false,
            img_events: vec![],
            soon: vec![],
            sheet_events: vec![],
            scroll_events: vec![],
            scroll_ends: vec![],
            glides: HashMap::default(),
            layouts: 0,
            finds: vec![],
            marks: vec![],
        }
    }

    // ---------------------------------------------------------------- requests

    /// Who asks for things: the page's address and what is around it.
    pub fn site(&self) -> Url {
        self.from.as_ref().unwrap_or(&self.url).clone()
    }
    /// The address changes, but the document stays.
    pub fn move_to(&mut self, u: Url) {
        if self.base == self.url {
            self.base = u.clone();
            self.imgs.base = u.clone();
        }
        self.url = Url { around: self.url.around.clone(), ..u };
    }
    pub fn resolve(&self, u: &str) -> Option<Url> {
        self.base.join(u)
    }

    /// What is behind a `blob:` address, and its type.
    pub fn held(&self, u: &Url) -> Option<(Body, String)> {
        self.blobs.lock().unwrap().get(&u.without_fragment().to_string()).cloned()
    }
    /// The same as an answer to a request.
    pub fn blob(&self, u: &Url) -> Option<Response> {
        unblob(u, self.held(u)?)
    }

    /// Registers something to wait for; the result must arrive as `Msg::Net` with this id.
    pub fn begin(&mut self, want: Want) -> (u32, Arc<AtomicBool>) {
        let id = self.next;
        self.next += 1;
        let stop = Arc::new(AtomicBool::new(false));
        self.wants.insert(id, (want, stop.clone()));
        (id, stop)
    }
    /// Starts a request; its result comes back as `Msg::Net`.
    pub fn request(&mut self, req: Request, want: Want) {
        self.request_as(req, want, |gen, id, res| Msg::Net { gen, id, res })
    }
    /// The same, but `msg` makes a message of the answer, on a thread of the network.
    pub fn request_as(&mut self, mut req: Request, want: Want, msg: impl FnOnce(u32, u32, Result<Response, String>) -> Msg + Send + 'static) {
        // Nobody has asked for the picture of the tab, so nobody hears that there is none.
        let icon = matches!(want, Want::Icon);
        let (id, stop) = self.begin(want);
        let (tx, gen) = (self.tx.clone(), self.gen);
        let done = move |res| drop(tx.send(msg(gen, id, res)));
        let csp = self.csp.get();
        if csp.upgrades() {
            req.url = csp::safer(&req.url);
        }
        // Whoever knows more about what it is for has asked already.
        if req.guard.is_none() {
            let (dir, t) = (dir_of(req.kind), Trust::default());
            if if icon { csp.stops(&csp.request(dir, &req.url, false, &t)) } else { !self.may_load(dir, &req.url, &t) } {
                return done(Err(csp::error(&[])));
            }
            req.guard = self.guard(dir, t);
        }
        if !icon {
            self.remember(id, &req);
            if req.note.is_none() {
                req.note = self.wants.get(&id).and_then(|w| self.note(&w.0, req.late));
            }
        }
        match req.url.scheme.as_str() {
            "blob" => {
                let (b, u) = (self.held(&req.url), req.url);
                let slow = b.as_ref().is_some_and(|b| b.0.on_disk());
                let go = move || done(b.and_then(|b| unblob(&u, b)).ok_or("blob not found".into()));
                if slow { crate::pool::run(go) } else { go() }
            }
            "file" | "graviton" => done(if self.url.scheme == req.url.scheme { super::local(&req.url) } else { Err("not allowed to load local resource".into()) }),
            _ => {
                // What runs in a secure page or styles it does not come over an open line, see `fetch::mixed_load`.
                let (page, kind) = (req.initiator.clone().unwrap_or_else(|| self.site()), req.kind);
                if super::fetch::mixed_load(&page, &req.url, kind) {
                    return done(Err("mixed content blocked".into()));
                }
                // A file that is trusted for what is in it is looked at by who has asked here.
                let summed = req.guard.as_ref().is_some_and(|g| !g.trust.sums.is_empty());
                if let Some(stop) = self.early.as_ref().filter(|_| !summed).and_then(|e| e.claim(&req, &self.tx, gen, id)) {
                    if let Some(w) = self.wants.get_mut(&id) {
                        w.1 = stop;
                    }
                    return;
                }
                req.cancel = Some(stop);
                if req.by.is_none() && !icon {
                    req.by = self.by(&req);
                }
                let own = !matches!(self.wants.get(&id), Some((Want::Ahead(..), _)));
                let ask = move |req| net::net().fetch(req, move |res| done(super::fetch::unmixed(res, &page, kind)));
                if own && matches!(kind, Kind::Style | Kind::Font | Kind::Image) && !icon {
                    let k = key(&req);
                    if self.asked_for.len() < 10_000 {
                        self.asked_for.insert(k.clone());
                    }
                    if self.ahead.contains_key(&k) {
                        let (tx, gen) = (self.tx.clone(), self.gen);
                        return self.claim(&k, Box::new(move |r| match r {
                            // Whoever has asked in advance may have wanted something else of it.
                            Err(_) => ask(req),
                            r => drop(tx.send(Msg::Net { gen, id, res: r })),
                        }));
                    }
                }
                ask(req);
            }
        }
    }
    /// Gives `then` what has been asked for in advance, once it is there.
    pub fn claim(&mut self, k: &str, then: Box<dyn FnOnce(Result<Response, String>) + Send>) {
        match self.ahead.remove(k) {
            Some(Ahead::Here(r)) => then(r),
            _ => drop(self.ahead.insert(k.into(), Ahead::Wanted(then))),
        }
    }
    pub fn ahead_done(&mut self, n: NodeId, k: String, sums: &str, r: Result<Response, String>) {
        let page = self.site();
        let open = |r: &Response| serve::open(r).unwrap_or_else(|| super::fetch::same(&page, &r.url) || super::fetch::allowed(r, &page.origin(), k.starts_with("true")));
        let r = r.and_then(|r| csp::sound(sums, open(&r), &r.body).map(|_| r));
        // What nobody can use is an error as well, but `fetch` can.
        let good = |r: &Response| r.status < 400 || k.is_empty() || k.starts_with("fetch ");
        self.sheet_events.push((n, r.as_ref().is_ok_and(good)));
        match self.ahead.remove(&k) {
            Some(Ahead::Wanted(then)) => then(r),
            Some(_) if r.is_ok() => drop(self.ahead.insert(k, Ahead::Here(r))),
            _ => {}
        }
    }
    /// What a service worker has to know about a request of this page. Those of extensions go past it.
    pub fn by(&self, r: &Request) -> Option<Box<talk::By>> {
        self.seat.as_ref().filter(|_| bind::world() == 0)?.by(r)
    }
    fn note(&self, w: &Want, late: bool) -> Option<Note> {
        let (by, held) = match w {
            Want::Sheet(..) => ("link", !late),
            Want::Ahead(..) => ("link", false),
            Want::Import(..) => ("css", true),
            Want::Font(_) => ("css", false),
            Want::Image(_) => ("css", false),
            Want::Module(_) => ("script", false),
            // Those know themselves what they are.
            Want::Js(_) | Want::Icon => return None,
        };
        Some(Note { to: self.tally.clone(), by, held })
    }
    /// The answer to a request by the same rules, for somebody who waits for it.
    pub fn request_now(&mut self, mut req: Request) -> Result<Response, String> {
        if self.csp.get().upgrades() {
            req.url = csp::safer(&req.url);
        }
        let (guard, url) = (req.guard.clone(), req.url.clone());
        let r = self.request_here(req);
        match guard {
            Some(g) => self.judged(&g, &url, r, super::serve::led),
            None => r,
        }
    }
    fn request_here(&self, req: Request) -> Result<Response, String> {
        match req.url.scheme.as_str() {
            "blob" => self.blob(&req.url).ok_or("blob not found".into()),
            "file" | "graviton" if self.url.scheme != req.url.scheme => Err("not allowed to load local resource".into()),
            "file" | "graviton" => super::local(&req.url),
            _ => {
                let page = req.initiator.clone().unwrap_or_else(|| self.site());
                let by = req.by.clone().or_else(|| self.by(&req));
                super::fetch::wait(Request { by, ..req }, &page)
            }
        }
    }
    pub fn get(&mut self, u: &str, kind: Kind, want: Want) -> bool {
        let Some(u) = self.resolve(u) else { return false };
        self.request(Request::get(u, kind, Some(self.site())), want);
        true
    }

    // ---- the policy of the page

    /// What is asked for goes with the request, for all the places that servers may send it on to.
    pub fn guard(&self, dir: Dir, trust: Trust) -> Option<Arc<Guard>> {
        let (rules, dir) = match &self.outside {
            Some(c) if dir == Dir::ScriptElem => (c.clone(), Dir::Worker),
            _ => (self.csp.get(), dir),
        };
        let upgrade = rules.upgrades();
        // What an extension does in a page is not the page's doing.
        let rules = if trust.free || bind::world() != 0 { Csp::default() } else { rules };
        (upgrade || trust.free || !rules.is_empty()).then(|| Arc::new(Guard { rules, dir, trust, upgrade, also: None }))
    }
    /// Why an element may be trusted with what it wants to load. `parsed`: it stands in the text of the page.
    pub fn trust(&self, n: NodeId, parsed: bool) -> Trust {
        Trust { nonce: self.key(n).unwrap_or("").into(), parsed, sums: self.d.attr(n, "integrity").unwrap_or("").into(), free: bind::world() != 0, cross: self.d.attr(n, "crossorigin").map(csp::cookies) }
    }
    /// The address of a script. An SVG has another attribute for it.
    pub fn script_src(&self, n: NodeId) -> Option<&str> {
        match self.d.el(n)?.ns {
            Ns::Svg => self.d.attr(n, "href").or_else(|| self.d.attr(n, "xlink:href")),
            _ => self.d.attr(n, "src"),
        }
    }
    /// The nonce of an element, unless it looks as if something before it had swallowed the beginning of its tag.
    fn key(&self, n: NodeId) -> Option<&str> {
        let e = self.d.el(n)?;
        let torn = self.d.twice.contains_key(&n) || e.tag.as_str() == "script" && csp::torn(e.attrs.iter().map(|a| (a.0.as_str(), &*a.1)));
        Some(self.d.nonce(n)).filter(|k| !k.is_empty() && !torn)
    }
    /// Asks the policy of the page whether a file may be loaded. What it does not allow is told to the page.
    pub fn may_load(&mut self, dir: Dir, u: &Url, t: &Trust) -> bool {
        let csp = self.csp.get();
        if csp.is_empty() || t.free || bind::world() != 0 {
            return true;
        }
        let u = if csp.upgrades() { csp::safer(u) } else { u.clone() };
        let l = csp.request(dir, &u, false, t);
        !self.broken(&csp, &l, 0, &csp::told_as(&u), "")
    }
    /// The same for a script file, whoever wants it.
    pub fn may_run(&mut self, u: &Url, t: &Trust) -> bool {
        match self.outside.clone() {
            Some(c) => t.free || !c.stops(&c.request(Dir::Worker, &if c.upgrades() { csp::safer(u) } else { u.clone() }, false, t)),
            None => self.may_load(Dir::ScriptElem, u, t),
        }
    }
    /// The same for code or style that is in the page itself.
    pub fn may_inline(&mut self, dir: Dir, n: NodeId, parsed: bool, text: &str) -> bool {
        let csp = self.csp.get();
        if csp.is_empty() || bind::world() != 0 {
            return true;
        }
        self.inline_by(&csp, dir, n, parsed, text)
    }
    fn inline_by(&mut self, csp: &Csp, dir: Dir, n: NodeId, parsed: bool, text: &str) -> bool {
        let l = csp.inline(dir, self.key(n), parsed, text);
        !self.broken(csp, &l, n, "inline", text)
    }
    /// The same for a `javascript:` address.
    pub fn may_address(&mut self, text: &str) -> bool {
        // It stands in the page and runs there, also if an extension has clicked on the link.
        let csp = self.csp.get();
        let l = csp.address(text);
        !self.broken(&csp, &l, 0, "inline", text)
    }
    /// The same for text that a script makes into code.
    pub fn may_eval(&mut self, wasm: bool, text: &str) -> bool {
        if bind::world() != 0 {
            return true;
        }
        let csp = self.csp.get();
        let l = csp.eval(wasm);
        !self.broken(&csp, &l, 0, if wasm { "wasm-eval" } else { "eval" }, text)
    }
    /// Whether it may have connections to other pages.
    pub fn may_peer(&mut self) -> bool {
        let csp = self.csp.get();
        if csp.is_empty() || bind::world() != 0 {
            return true;
        }
        let l = csp.peers();
        !self.broken(&csp, &l, 0, "", "")
    }
    /// Text that is not trusted has got to where it would become markup or code: `sink` is what the place is called.
    pub fn untrusted(&mut self, sink: &str, text: &str, at: Vec<String>) -> bool {
        let csp = self.csp.get();
        let l = csp.untrusted();
        self.broken_at(&csp, &l, "trusted-types-sink", &format!("{sink}|{}", begins(text)), at)
    }
    /// Whether there may be no policy with this name that makes trusted text. `had`: there has been one.
    pub fn bad_policy(&mut self, name: &str, had: bool, at: Vec<String>) -> bool {
        let csp = self.csp.get();
        if csp.is_empty() || bind::world() != 0 {
            return false;
        }
        let l = csp.policy(name, had);
        self.broken_at(&csp, &l, "trusted-types-policy", name, at)
    }
    /// The same as `broken`, and the page is told where in its scripts that was: the address, the line and the column.
    fn broken_at(&mut self, csp: &Csp, l: &[Broken], blocked: &str, text: &str, at: Vec<String>) -> bool {
        let n = self.breaches.len();
        let stop = self.broken(csp, l, 0, blocked, text);
        if let [file, line, col] = &at[..] {
            let at = (file.clone(), line.parse().unwrap_or(0), col.parse().unwrap_or(0));
            self.breaches[n..].iter_mut().for_each(|b| b.at = at.clone());
        }
        stop
    }
    /// Notes what has been broken. Returns whether one of the policies stops it.
    pub fn broken(&mut self, csp: &Csp, l: &[Broken], node: NodeId, blocked: &str, text: &str) -> bool {
        // The page hears of nothing that is not its own.
        for b in l.iter().filter(|_| self.outside.is_none()) {
            let Some(p) = csp.policies().get(b.no).filter(|_| self.breaches.len() < MAX_BREACHES) else { continue };
            // The name of the place comes in front.
            let sample = if !b.sample { String::new() } else if b.dir == Dir::Trusted { text.into() } else { begins(text) };
            self.breaches.push(Breach { node, dir: b.dir.name(), blocked: blocked.into(), sample, policy: p.text.clone(), quiet: p.quiet, at: Default::default() });
        }
        csp.stops(l)
    }
    /// What is left of an answer once it is known where it has come from in the end.
    pub fn judged<T>(&mut self, g: &Guard, asked: &Url, res: Result<T, String>, last: impl FnOnce(&T) -> Option<Url>) -> Result<T, String> {
        let l = g.end(&res, last);
        // The page only learns what it has asked for itself, and not where that has led.
        let stop = self.broken(&g.rules, &l, 0, &csp::told_as(asked), "");
        if stop && res.is_ok() { Err(csp::error(&l)) } else { res }
    }
    /// Takes note of what a request that goes out with a number may do.
    pub fn remember(&mut self, id: u32, req: &Request) {
        if let Some(g) = &req.guard {
            self.sent.insert(id, (g.clone(), req.url.clone()));
        }
    }
    /// Takes note that the answer with a number is there.
    pub fn answered<T>(&mut self, id: u32, res: Result<T, String>, last: impl FnOnce(&T) -> Option<Url>) -> Result<T, String> {
        match self.sent.remove(&id) {
            Some((g, u)) => self.judged(&g, &u, res, last),
            None => res,
        }
    }
    /// Whether the `style` attribute of an element says anything. `tell`: the page hears of it if not.
    pub fn judge_style(&mut self, n: NodeId, tell: bool) {
        let csp = self.csp.get();
        let text = self.d.attr(n, "style").filter(|_| !csp.is_empty() && bind::world() == 0).map(str::to_string);
        let ok = text.is_none_or(|t| {
            let had = self.breaches.len();
            let ok = self.inline_by(&csp, Dir::StyleAttr, n, true, &t);
            if !tell {
                self.breaches.truncate(had);
            }
            ok
        });
        if ok != !self.d.barred.contains_key(&n) {
            if ok { self.d.barred.remove(&n) } else { self.d.barred.insert(n, ()) };
            self.d.full_restyle = true;
        }
    }
    /// Whether an attribute such as `onclick` may be code. `tell`: the page hears of it if not. `k` is its name, or empty
    /// if it was code in another window: then it can be again, but not here.
    pub fn may_handle(&mut self, n: NodeId, k: &str, text: &str, tell: bool) -> bool {
        let had = self.breaches.len();
        let ok = self.may_inline(Dir::ScriptAttr, n, true, text);
        if !tell {
            self.breaches.truncate(had);
        }
        if !k.is_empty() {
            self.mute(n, k, if ok { None } else { Some(Mute::Stopped) });
        }
        ok
    }
    /// Takes note of why such an attribute says nothing, or that it says something, see `Dom::mute`.
    pub fn mute(&mut self, n: NodeId, k: &str, why: Option<Mute>) {
        if let Some(why) = why {
            let (l, k) = (self.d.mute.entry(n).or_default(), Atom::new(k));
            match l.iter_mut().find(|m| m.0 == k) {
                // What has been stopped stays that, whatever a script does.
                Some(m) => m.1 = if m.1 == Mute::Stopped { m.1 } else { why },
                None => l.push((k, why)),
            }
        } else if !self.d.mute.is_empty() {
            self.d.mute.entry(n).and_modify(|l| l.retain(|m| m.0.as_str() != k));
        }
    }
    /// The same for all such attributes of an element in a document without scripts, so that nobody else asks. It can
    /// come to where there are some. `never`: this window has none at all.
    pub fn judge_handlers(&mut self, n: NodeId, never: bool) {
        if self.csp.get().is_empty() && !never {
            return;
        }
        let l: Vec<_> = self.d.el(n).map_or(vec![], |e| e.attrs.iter().filter(|a| a.0.as_str().starts_with("on")).map(|(k, v)| (*k, v.to_string())).collect());
        for (k, v) in l {
            if never || !self.may_handle(n, k.as_str(), &v, false) {
                self.mute(n, k.as_str(), Some(Mute::Stopped));
            }
        }
    }
    /// Takes the nonce out of the attribute, where a style could read it bit by bit.
    pub fn hide_nonce(&mut self, n: NodeId) {
        if let Some(v) = self.d.attr(n, "nonce").filter(|v| !v.is_empty()).map(Rc::from) {
            self.d.nonces.entry(n).or_insert(v);
            self.d.set_attr(n, "nonce", "");
        }
    }
    /// The policies of now go for the text that a `<style>` has now.
    fn style_begins(&mut self, n: NodeId) {
        let now = if bind::world() != 0 { Csp::default() } else { self.csp.get() };
        let s = self.sources.entry(n).or_default();
        if s.barred || !now.is_empty() && s.edited.is_none() {
            // It is looked at again.
            (s.text, s.seen, s.barred) = (0, None, false);
        }
        s.rules_then = Some(now);
    }
    /// Whether a `<style>` was not allowed.
    pub fn sheet_barred(&mut self, n: NodeId) -> bool {
        if self.d.tag(n) == "style" && !self.csp.get().is_empty() && self.sheets_dirty {
            self.flush_style();
        }
        self.sources.get(&n).is_some_and(|s| s.barred)
    }

    pub fn cancel_all(&mut self) {
        self.sent.clear();
        for (_, (_, c)) in self.wants.drain() {
            c.store(true, Ordering::Relaxed);
        }
        self.stop.store(true, Ordering::Relaxed);
    }
    /// Stops everything except requests made by script, which may be farewell beacons.
    pub fn cancel_loads(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for (w, c) in self.wants.values() {
            if !matches!(w, Want::Js(_)) {
                c.store(true, Ordering::Relaxed);
            }
        }
    }
    pub fn abort(&mut self, js: u32) {
        self.wants.retain(|_, (w, c)| {
            let hit = matches!(w, Want::Js(i) if *i == js);
            if hit {
                c.store(true, Ordering::Relaxed);
            }
            !hit
        });
    }
    pub fn fonts_busy(&self) -> bool {
        self.wants.values().any(|(w, _)| matches!(w, Want::Font(_)))
    }
    /// Web fonts for a text in a font, or all: family, weight, style, state, width and letters of each. With `ask`
    /// those that are not there yet get loaded.
    pub fn font_faces(&mut self, font: &str, text: &str, ask: bool) -> Vec<String> {
        self.flush_style();
        let v = if font.is_empty() {
            (0..self.fonts.web.len()).collect()
        } else {
            let s = super::canvas2d::text_style(font, "", "");
            let set = self.fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
            self.fonts.needed(&set, text, ask)
        };
        self.load_fonts();
        let state = |s: &WebState| match s {
            WebState::Idle => "unloaded",
            WebState::Loading => "loading",
            WebState::Ready(_) | WebState::Here(_) => "loaded",
            WebState::Failed => "error",
        };
        v.into_iter().map(|i| &self.fonts.web[i]).flat_map(|w| {
            let wide = |v: i16| format!("{}%", 100. + v as f32 / 10.);
            let wide = if w.wide.0 != w.wide.1 { format!("{} {}", wide(w.wide.0), wide(w.wide.1)) } else if w.wide.0 == 0 { "normal".into() } else { wide(w.wide.0) };
            let span = |r: &(u32, u32)| if r.0 == r.1 { format!("U+{:X}", r.0) } else { format!("U+{:X}-{:X}", r.0, r.1) };
            let letters = if w.ranges.is_empty() { "U+0-10FFFF".into() } else { w.ranges.iter().map(span).collect::<Vec<_>>().join(", ") };
            [w.family.clone(), w.said.clone(), if w.italic { "italic" } else { "normal" }.into(), state(&w.state).into(), wide, letters]
        }).collect()
    }
    /// The contents of a font that script has, which its rule calls `u`.
    pub fn give_font(&mut self, u: &str, b: &[u8]) {
        self.flush_style();
        let data = crate::gfx::woff::to_sfnt(b).map(Arc::new);
        for w in self.fonts.web.iter_mut().filter(|w| w.srcs.first().is_some_and(|s| s.is(u))) {
            w.state = data.clone().map_or(WebState::Failed, WebState::Ready);
        }
        self.fonts.invalidate();
        self.need_layout = true;
    }
    /// Whether anything changed since the last frame.
    pub fn wants_frame(&self) -> bool {
        self.need_paint || self.need_layout || self.sheets_dirty || self.d.relayout || self.d.full_restyle || !self.d.moved.is_empty() || !self.d.dirty.is_empty() || !self.d.dirty_kids.is_empty() || !self.d.has_checks.is_empty() || !self.d.has_rows.is_empty() || !self.scroll_events.is_empty() || !self.scroll_ends.is_empty() || !self.st.events.is_empty()
    }
    /// Stylesheets still loading: these hold back scripts and the first paint.
    pub fn sheets_pending(&self) -> bool {
        self.wants.values().any(|(w, _)| match w {
            Want::Sheet(n, ..) => !self.loose.contains(n),
            w => matches!(w, Want::Import(..)),
        })
    }
    /// Subresources that delay the `load` event.
    pub fn busy(&self) -> bool {
        self.wants.values().any(|(w, _)| match w {
            Want::Js(_) | Want::Icon | Want::Ahead(..) => false,
            Want::Module(u) => !self.idle.contains(u),
            _ => true,
        })
    }

    // ---------------------------------------------------------------- resources in the tree

    /// Looks at a newly inserted or changed element that may refer to a resource.
    pub fn discover_one(&mut self, n: NodeId) {
        match self.d.tag(n) {
            "img" | "input" => self.image_changed(n),
            "video" => {
                self.image_changed(n);
                self.media.push(n);
            }
            "audio" => self.media.push(n),
            "iframe" => {
                self.frame_news.push((n, true));
                self.frame_named(n);
            }
            "source" => {
                let p = self.d.n(n).parent;
                if matches!(self.d.tag(p), "video" | "audio") {
                    self.media.push(p);
                }
                if self.d.tag(p) == "picture" {
                    let kids: Vec<_> = self.d.children(p).filter(|&c| self.d.tag(c) == "img").collect();
                    kids.into_iter().for_each(|k| self.image_changed(k));
                }
            }
            "style" if self.d.connected(n) => {
                self.style_begins(n);
                self.sheets_dirty = true;
            }
            // Only where a page says such things about itself, and not wherever somebody can write.
            "meta" if self.d.attr(n, "http-equiv").is_some_and(|k| k.trim().eq_ignore_ascii_case("content-security-policy")) && self.d.connected(n) && self.d.tag(self.d.n(n).parent) == "head" => {
                let (mut c, own) = (self.csp.get(), self.site());
                c.meta(self.d.attr(n, "content").unwrap_or(""), &own);
                self.csp.set(c);
            }
            "meta" if self.d.attr(n, "name").is_some_and(|k| k.eq_ignore_ascii_case("color-scheme")) && self.d.connected(n) => {
                let v = self.d.attr(n, "content").unwrap_or("").to_ascii_lowercase();
                let has = |k: &str| v.split_ascii_whitespace().any(|x| x == k);
                let s = (has("light") || !has("dark"), has("dark"));
                if self.st.scheme != s {
                    self.st.scheme = s;
                    self.d.full_restyle = true;
                }
            }
            "meta" if self.d.attr(n, "http-equiv").is_some_and(|k| k.trim().eq_ignore_ascii_case("refresh")) && self.d.connected(n) => {
                let v = self.d.attr(n, "content").unwrap_or("").to_string();
                self.refresh_from(&v);
            }
            "link" => self.link_changed(n),
            "object" | "embed" if self.d.connected(n) => self.holder_changed(n),
            // Not one of a document that a script has parsed.
            "base" if self.d.connected(n) => {
                if let Some(u) = self.base_says("href").and_then(|h| self.url.join(&h)) {
                    let csp = self.csp.get();
                    let l = if bind::world() != 0 { vec![] } else { csp.request(Dir::Base, &u, false, &Trust::default()) };
                    if !self.broken(&csp, &l, 0, &csp::told_as(&u), "") {
                        self.imgs.base = u.clone();
                        self.base = u;
                    }
                }
            }
            _ => {}
        }
    }
    /// Finds out what an `<object>` or `<embed>` is to show, and starts to load it.
    fn holder_changed(&mut self, n: NodeId) {
        let u = self.d.attr(n, if self.d.tag(n) == "object" { "data" } else { "src" }).map(str::to_string);
        // A page that has ruled them out hears also of what nobody could have shown.
        let ok = u.is_none() && self.d.attr(n, "type").is_none() || {
            let u = u.and_then(|u| self.resolve(&u)).unwrap_or_else(|| self.site());
            self.may_load(Dir::Object, &u, &Trust::default())
        };
        let now = images::held(&self.d, n).filter(|_| ok).map(|h| h.0);
        let was = match now {
            Some(k) => self.imgs.held.insert(n, k),
            None => self.imgs.held.remove(&n),
        };
        if was != now {
            self.d.lay(n, BUILD);
        }
        if now == Some(Held::Picture) {
            self.image_changed(n);
        } else if self.imgs.of.remove(&n).is_some() {
            self.d.lay(n, BUILD);
        }
        if was == Some(Held::Page) || now == Some(Held::Page) {
            self.frame_news.push((n, was != now));
        }
    }
    /// From a `<meta>` or a header. The one that comes first counts.
    pub fn refresh_from(&mut self, v: &str) {
        if let Some((t, u)) = refresh(v).filter(|r| !self.stays && self.refresh.as_ref().is_none_or(|o| r.0 <= o.0)) {
            let to = if u.is_empty() { Some(u) } else { self.resolve(&u).filter(|u| u.scheme != "javascript").map(|u| u.to_string()) };
            self.refresh = to.map(|u| (t, u, false));
        }
    }
    /// The window of a frame is a global variable with its name.
    fn frame_named(&mut self, n: NodeId) {
        self.frames_told = false;
        if let Some(k) = self.d.attr(n, "name").filter(|_| self.d.connected(n)).map(Atom::new) {
            self.d.new_ids.push(k);
        }
    }
    pub fn attr_changed(&mut self, n: NodeId, k: &str) {
        match (self.d.tag(n), k) {
            // The same address once more is loaded once more, as far as anyone can see.
            ("img", "src") if self.d.attr(n, k).is_none_or(|v| v.trim().is_empty()) || self.imgs.of.contains_key(&n) => {
                let was = self.imgs.of.get(&n).cloned();
                self.image_changed(n);
                let now = self.imgs.of.get(&n);
                if now.is_none() && self.d.attr(n, k).is_some() {
                    self.img_events.push((n, false));
                } else if now.is_some_and(|u| Some(u) == was.as_ref()) && self.imgs.natural(n).is_some() {
                    self.need_paint |= was.is_some_and(|u| self.imgs.start_over(n, &u.0));
                    self.img_events.push((n, true));
                }
            }
            ("img" | "input" | "video" | "audio" | "source", "src" | "srcset" | "sizes" | "media" | "type" | "poster" | "loading" | "crossorigin") => self.discover_one(n),
            ("object", "data" | "type") | ("embed", "src" | "type") => self.discover_one(n),
            ("iframe", "name") => self.frame_named(n),
            ("iframe", "src" | "srcdoc") if self.d.connected(n) => self.frame_news.push((n, false)),
            ("link", "href" | "rel" | "as" | "imagesrcset") => self.link_changed(n),
            ("link", "media" | "disabled") => {
                self.link_changed(n);
                self.sheets_dirty |= self.d.connected(n);
            }
            // A policy that a page has given itself stays as it was.
            ("meta", "content") if self.d.attr(n, "http-equiv").is_some_and(|k| k.trim().eq_ignore_ascii_case("content-security-policy")) => {}
            ("style", "media" | "type") | ("base", "href") | ("meta", "content" | "name") => self.discover_one(n),
            _ => {}
        }
    }

    pub fn image_changed(&mut self, n: NodeId) {
        let Some((u, k)) = images::pick(&self.d, n, &self.st.env) else {
            if self.imgs.of.remove(&n).is_some() {
                self.d.lay(n, BUILD);
            }
            return;
        };
        let u = self.imgs.key(&self.d, n, &u);
        if self.imgs.of.get(&n).is_some_and(|o| o.0 == u) {
            return;
        }
        self.d.lay(n, BUILD);
        // Without a place on the page, a lazy picture would never come into sight.
        if self.imgs.gone(n) {
            self.imgs.of.remove(&n);
        }
        if self.d.attr(n, "loading").is_some_and(|l| l.eq_ignore_ascii_case("lazy")) && !self.imgs.map.contains_key(&u) {
            if !self.lazy.contains(&n) {
                self.lazy.push(n);
            }
            return;
        }
        self.start_image(n, u, k);
    }
    fn start_image(&mut self, n: NodeId, u: Rc<str>, k: f32) {
        self.imgs.start_over(n, &u);
        self.imgs.of.insert(n, (u.clone(), k));
        if self.imgs.begin(u.clone()) {
            // A script may not have said everything about the picture yet.
            self.soon.push((u, ["input", "video", "object", "embed"].into_iter().find(|t| self.d.tag(n) == *t).unwrap_or("img")));
            if self.parsing {
                self.ask_images();
            }
        } else if let Some(i) = self.imgs.map.get(&u) {
            match i.state {
                images::State::Loading => {}
                images::State::Failed => self.img_events.push((n, false)),
                _ => self.img_events.push((n, true)),
            }
        }
    }
    /// Asks for the pictures that scripts have named, now that they are done.
    pub fn ask_images(&mut self) {
        for (u, by) in std::mem::take(&mut self.soon) {
            if !self.imgs.of.values().any(|o| o.0 == u) {
                // It was to be another one in the end.
                self.imgs.map.remove(&u);
            } else if !self.get_image(&u, by) {
                self.imgs.loaded(&u, None);
                let l: Vec<_> = self.imgs.of.iter().filter(|o| o.1 .0 == u).map(|o| (*o.0, false)).collect();
                self.img_events.extend(l);
            }
        }
    }
    /// Whether an image is only loaded when it comes close.
    pub fn waits(&self, n: NodeId) -> bool {
        self.lazy.contains(&n)
    }
    /// Starts lazy images that are close to the viewport, and pictures CSS asked for.
    fn load_visible(&mut self) {
        let list = std::mem::take(&mut self.lazy);
        for n in list {
            if !self.d.connected(n) {
                continue;
            }
            let r = self.l.bounding(&self.d, n);
            let near = self.l.box_of(n) != 0 && r.y < self.vh * 2. + 400. && r.y + r.h > -self.vh - 400. && r.x < self.vw * 2. && r.x + r.w > -self.vw;
            if !near {
                self.lazy.push(n);
                continue;
            }
            if let Some((u, k)) = images::pick(&self.d, n, &self.st.env) {
                let u = self.imgs.key(&self.d, n, &u);
                self.start_image(n, u, k);
                if self.imgs.natural(n).is_some() {
                    self.d.lay(n, BUILD);
                }
            }
        }
        self.load_asked();
    }
    fn load_asked(&mut self) {
        self.ask_images();
        let asked = std::mem::take(&mut *self.imgs.asked.borrow_mut());
        for (u, by) in asked {
            if self.imgs.begin(u.clone()) && !self.get_image(&u, by) {
                self.imgs.loaded(&u, None);
            }
        }
    }

    /// `by`: the element, or `css`.
    fn get_image(&mut self, key: &Rc<str>, by: &'static str) -> bool {
        let (u, how) = key.split_once(images::CORS).unwrap_or((&**key, ""));
        let Some(u) = self.resolve(u) else { return false };
        let r = image_request(u, how, self.site());
        let note = Some(Note { to: self.tally.clone(), by, held: false });
        // That it may be there has been asked already, but not for where it may be sent on to.
        let guard = matches!(by, "object" | "embed").then(|| self.guard(Dir::Object, Trust::default())).flatten();
        self.request(Request { note, guard, ..r }, Want::Image(key.clone()));
        true
    }
    pub fn image_done(&mut self, u: &str, r: Option<Response>) {
        let page = self.site();
        let (from, how) = u.split_once(images::CORS).unwrap_or((u, ""));
        let own = |u: &Url| super::fetch::same(&page, u);
        let own = r.as_ref().is_some_and(|r| serve::open(r).unwrap_or_else(|| Url::parse(from).is_some_and(|u| own(&u)) && own(&r.url)));
        // As in `get_image`: whatever is not 'a' went out with cookies, and then `*` is no leave.
        let r = r.filter(|r| own || how.is_empty() || super::fetch::allowed(r, &page.origin(), how != "a"));
        if let Some(i) = self.imgs.map.get_mut(u) {
            i.open = own || !how.is_empty();
        }
        let body = r.map(|r| r.body);
        let ok = self.imgs.loaded(u, body);
        let nodes: Vec<_> = self.imgs.of.iter().filter(|(_, s)| &*s.0 == u).map(|(n, _)| *n).collect();
        // Images with fixed dimensions only need a repaint.
        for &n in &nodes {
            if !ok || self.moves_layout(n) {
                self.d.lay(n, BUILD);
            }
        }
        // `content: url(…)`, maybe of a picture that an element shows too.
        let made = |b: &LBox| b.node == 0 && matches!(b.style.bg_image.first(), Some(Some(Image::Url(v))) if *self.imgs.resolve(v) == *u) || b.style.picture().is_some_and(|v| *self.imgs.resolve(v) == *u);
        self.need_layout |= self.l.gen_images && (nodes.is_empty() || self.l.b.iter().any(made));
        self.need_paint = true;
        // Nobody hears about posters. Without one, the first picture shows.
        for n in &nodes {
            if let Some(f) = self.imgs.film.get_mut(n).filter(|_| !ok) {
                f.show = true;
            }
        }
        self.img_events.extend(nodes.into_iter().filter(|n| self.d.tag(*n) != "video").map(|n| (n, ok)));
    }
    fn moves_layout(&self, n: NodeId) -> bool {
        let b = self.l.box_of(n);
        if b == 0 {
            return self.st.styles.get(n as usize).is_some_and(|s| s.as_ref().is_some_and(|s| s.display != Display::None));
        }
        let s = &self.l.b[b as usize].style;
        let (w, h) = (matches!(s.width, Len::Px(_) | Len::Pct(_)), matches!(s.height, Len::Px(_)));
        // Percentages of a height may come to nothing.
        !(w && (h || s.height.is_auto() && s.aspect.is_some() && !s.aspect_auto))
    }

    pub fn rel(&self, n: NodeId, want: &str) -> bool {
        self.d.attr(n, "rel").is_some_and(|r| r.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case(want)))
    }
    fn link_changed(&mut self, n: NodeId) {
        if !self.d.connected(n) {
            return;
        }
        let href = self.d.attr(n, "href").unwrap_or("").to_string();
        if self.rel(n, "icon") && !href.is_empty() {
            let svg = href.contains(".svg");
            // Prefer a mid-sized PNG or an SVG over the default .ico.
            let size = self.d.attr(n, "sizes").and_then(|s| s.split(['x', 'X']).next()?.parse::<u32>().ok()).unwrap_or(0);
            if self.icon.is_none() || svg || (32..=96).contains(&size) {
                self.icon = self.resolve(&href).map(|u| u.to_string());
            }
        }
        // `rel="preload stylesheet"` is both; VitePress writes it like that.
        if !self.rel(n, "stylesheet") {
            if ["modulepreload", "preload", "prefetch"].iter().any(|r| self.rel(n, r)) {
                return self.link_ahead(n);
            }
        }
        let off = self.d.attr(n, "disabled").is_some();
        if off && self.sources.get(&n).is_some_and(|s| s.rules.is_some() && self.resolve(&href).is_some_and(|u| s.url == u.to_string())) {
            // Kept for when it is wanted again.
            self.sheets_dirty = true;
            return;
        }
        let on = self.rel(n, "stylesheet") && !self.rel(n, "alternate") && !off;
        if !on || href.is_empty() {
            if self.sources.remove(&n).is_some() {
                self.sheets_dirty = true;
            }
            return;
        }
        let Some(u) = self.resolve(&href) else { return };
        self.sheets_dirty = true;
        if self.sources.get(&n).is_some_and(|s| s.url == u.to_string()) {
            return;
        }
        self.sources.insert(n, Source { url: u.to_string(), ..Default::default() });
        if self.parsing && self.d.attr(n, "media").is_none_or(|m| media::matches(&tokenize(m), &self.st.env)) {
            self.loose.remove(&n);
        } else {
            self.loose.insert(n);
        }
        let late = self.loose.contains(&n);
        let t = self.trust(n, self.parsing);
        if !self.may_load(Dir::StyleElem, &u, &t) {
            return self.sheet_events.push((n, false));
        }
        let sums = t.sums.clone();
        let guard = self.guard(Dir::StyleElem, t);
        let how = self.d.attr(n, "crossorigin");
        let (r, how) = (style_request(u, how, self.site()), how.map(Arc::from));
        let want = Want::Sheet(n, how, sums.as_str().into());
        self.request(Request { late, guard, sums, ..r }, want);
    }

    /// `<link>` with `preload`, `modulepreload` or `prefetch`.
    fn link_ahead(&mut self, n: NodeId) {
        let l = self.d.el(n).map_or(vec![], |e| e.attrs.iter().map(|a| (a.0.as_str().to_string(), a.1.to_string())).collect());
        let t = self.trust(n, self.parsing);
        self.ask_ahead(n, &l, t);
    }
    /// The same for the links that the server has sent with the page. Nobody hears what becomes of them.
    pub fn linked(&mut self, r: &Response) {
        for (_, v) in r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("link")) {
            for (href, mut l) in super::early::links(v).into_iter().take(100) {
                l.retain(|a| a.0 != "href");
                l.push(("href".into(), href));
                let t = super::early::trust(|k| l.iter().find(|a| a.0 == k).map(|a| a.1.as_str()));
                self.ask_ahead(0, &l, t);
            }
        }
    }
    /// Asks for something that the page is going to need. Whoever needs it gets the answer, and the link hears when it is there.
    /// Kinds of files that nobody would take are left alone.
    fn ask_ahead(&mut self, n: NodeId, l: &[(String, String)], t: Trust) {
        let a = |k: &str| l.iter().find(|a| a.0 == k).map(|a| a.1.trim());
        let low = |k: &str| a(k).unwrap_or("").to_ascii_lowercase();
        let rel = low("rel");
        let has = |k: &str| rel.split_ascii_whitespace().any(|r| r == k);
        let (module, later, what, ty) = (has("modulepreload"), !has("preload"), low("as"), low("type"));
        if !(module || has("preload") || has("prefetch")) || !a("media").is_none_or(|m| media::matches(&tokenize(m), &self.st.env)) {
            return;
        }
        let shows = ty.is_empty() || match what.as_str() {
            "script" => ty == "module" || ty.contains("javascript") || ty.contains("ecmascript"),
            "style" => ty == "text/css",
            "font" => ["woff", "ttf", "otf", "sfnt", "truetype", "opentype"].iter().any(|t| ty.contains(t)),
            "image" => crate::css::values::shows(&ty),
            _ => true,
        };
        if !module && !later && (!shows || !matches!(what.as_str(), "script" | "style" | "font" | "image" | "fetch")) {
            return;
        }
        let set = if what == "image" { a("imagesrcset").and_then(|s| images::ahead(s, a("imagesizes"), a("href"), &self.st.env)) } else { None };
        let Some(u) = set.or(a("href").map(str::to_string)).filter(|h| !h.is_empty()).and_then(|h| self.resolve(&h)) else { return };
        // Nothing else can be a module.
        if module && matches!(what.as_str(), "audio" | "document" | "embed" | "fetch" | "font" | "frame" | "iframe" | "image" | "manifest" | "object" | "report" | "style" | "text" | "track" | "video" | "webidentity" | "xslt") {
            return self.sheet_events.push((n, false));
        }
        let id = format!("{module} {later} {what} {:?} {} {u}", t.cross, t.sums);
        if n != 0 && self.links.insert(n, id.clone()) == Some(id) || self.links.len() > 5000 {
            return;
        }
        let site = self.site();
        let plain = |u: Url, kind: Kind| {
            let credentials = t.cross.is_none_or(|c| c) || super::fetch::same(&site, &u);
            Request { cors: t.cross.is_some(), credentials, always: t.cross == Some(true), ..Request::get(u, kind, Some(site.clone())) }
        };
        let r = match what.as_str() {
            _ if module => return self.pre.push(Pre::Script(n, u.to_string(), true, t)),
            "script" if !later => return self.pre.push(Pre::Script(n, u.to_string(), false, t)),
            "fetch" if !later => return self.pre.push(Pre::Fetch(n, u.to_string(), t.cross)),
            "script" => script_request(u, false, t.cross, &site),
            "style" => style_request(u, a("crossorigin"), site.clone()),
            // Without `crossorigin` it is not what `@font-face` asks for.
            "font" if t.cross == Some(false) => font_request(u, site.clone()),
            "font" => plain(u, Kind::Font),
            "image" => image_request(u, match t.cross { None => "", Some(true) => "c", Some(false) => "a" }, site.clone()),
            _ => plain(u, Kind::Fetch),
        };
        let dir = dir_of(r.kind);
        if !self.may_load(dir, &r.url, &t) {
            return self.sheet_events.push((n, false));
        }
        let guard = self.guard(dir, t.clone());
        if later {
            // It only has to be in the cache when another page wants it.
            let headers = vec![("Sec-Purpose".into(), "prefetch".into())];
            return self.request(Request { guard, headers, late: true, ..r }, Want::Ahead(n, String::new(), String::new()));
        }
        let r = Request { sums: if what == "style" { t.sums.clone() } else { String::new() }, ..r };
        let k = key(&r);
        if self.asked_for.contains(&k) || self.ahead.contains_key(&k) {
            // It is there already, or on its way.
            return self.sheet_events.push((n, true));
        }
        if r.url.is_http() {
            self.ahead.insert(k.clone(), Ahead::Coming);
        }
        self.request(Request { guard, ..r }, Want::Ahead(n, k, t.sums));
    }

    /// Whether an answer may be read as a style sheet, going by what the server calls it: the rules that
    /// happen to be found in something else would tell the page what is in it. Old pages get their own
    /// sheets under any name, as in other browsers, but nothing of another site.
    fn is_sheet(&self, r: &Response) -> bool {
        let (mime, own) = (r.mime(), serve::open(r).unwrap_or_else(|| !r.url.is_http() || super::fetch::same(&self.site(), &r.url)));
        r.status < 400 && (mime == "text/css" || !super::fetch::nosniff(r) && (mime.is_empty() || self.d.quirks && own))
    }
    /// Returns what the console should hear of it.
    pub fn sheet_done(&mut self, n: NodeId, how: Option<&str>, sums: &str, r: Result<Response, String>) -> Option<String> {
        let page = self.site();
        let own = |u: &Url| super::fetch::same(&page, u);
        let near = |r: &Response| self.sources.get(&n).and_then(|s| Url::parse(&s.url)).is_some_and(|u| own(&u)) && own(&r.url);
        let near = r.as_ref().is_ok_and(|r| serve::open(r).unwrap_or_else(|| near(r)));
        // With `crossorigin` it only counts if its site agrees, and then scripts may read it as well.
        let agreed = |r: &Response| how.is_some_and(|h| super::fetch::allowed(r, &page.origin(), h.eq_ignore_ascii_case("use-credentials")));
        let ok = matches!(&r, Ok(r) if self.is_sheet(r) && (near || how.is_none() || agreed(r)));
        let open = near || how.is_some();
        let r = r.and_then(|r| if ok { csp::sound(sums, open, &r.body).map(|_| r) } else { Err(String::new()) });
        let why = r.as_ref().err().filter(|_| ok).map(|e| format!("Failed to load the style sheet {}: {e}", self.sources.get(&n).map_or("", |s| &s.url)));
        let ok = r.is_ok();
        if let (true, Ok(r)) = (ok, r) {
            let text = r.text();
            let rules = timed(format_args!("parse {}", r.url), || linked_sheet(&text, &r.url, &mut self.st.layers, None));
            self.find_imports(&rules);
            if let Some(s) = self.sources.get_mut(&n) {
                *s = Source { url: std::mem::take(&mut s.url), rules: Some(rules), css: open.then(|| (text.into(), r.url)), shut: !open, off: s.off, ..Default::default() };
            }
            self.sheets_dirty = true;
        }
        self.sheet_events.push((n, ok));
        why
    }
    pub fn import_done(&mut self, u: String, layer: Option<u32>, r: Result<Response, String>) {
        let rules = match r {
            Ok(r) if self.is_sheet(&r) => linked_sheet(&r.text(), &r.url, &mut self.st.layers, layer),
            _ => Rc::default(),
        };
        self.find_imports(&rules);
        self.imports.insert(u, Some(rules));
        self.sheets_dirty = true;
    }
    fn find_imports(&mut self, rules: &[Rule]) {
        for r in rules {
            if let Rule::Import(i) = r {
                let Import { url, layer, .. } = &**i;
                if let Some(u) = self.resolve(url).map(|u| u.to_string()) {
                    if !self.imports.contains_key(&u) && self.imports.len() < 64 {
                        self.imports.insert(u.clone(), None);
                        self.get(&u, Kind::Style, Want::Import(u.clone(), *layer));
                    }
                }
            }
        }
    }

    // ---- CSSOM
    pub fn sheet_list(&mut self, n: NodeId) -> Vec<String> {
        if let Some(e) = self.sources.get(&n).and_then(|s| s.edited.clone()) {
            return e;
        }
        if self.d.tag(n) == "style" {
            return valid_rules(split_rules(&self.d.text_content(n)), false);
        }
        self.sources.get(&n).and_then(|s| s.css.as_ref()).map_or(vec![], |c| valid_rules(split_rules(&c.0), false))
    }
    /// Whether scripts may neither read nor change a sheet.
    pub fn sheet_shut(&self, n: NodeId) -> bool {
        self.sources.get(&n).is_some_and(|s| s.shut)
    }
    pub fn sheet_edit(&mut self, n: NodeId, f: impl FnOnce(&mut Vec<String>)) {
        if self.sheet_shut(n) {
            return;
        }
        // Move the list out and back so appending many rules stays linear.
        let own = self.sources.get_mut(&n).and_then(|s| s.edited.take());
        let mut l = own.unwrap_or_else(|| self.sheet_list(n));
        f(&mut l);
        let s = self.sources.entry(n).or_default();
        s.edited = Some(l);
        s.dirty = true;
        self.sheets_dirty = true;
    }
    /// Whether a sheet is off, after switching it if `v` says so.
    pub fn sheet_off(&mut self, n: NodeId, v: Option<bool>) -> bool {
        if let Some(v) = v {
            if self.d.tag(n) == "style" || self.sources.contains_key(&n) {
                self.sources.entry(n).or_default().off = v;
                self.sheets_dirty = true;
            }
        }
        self.sources.get(&n).is_some_and(|s| s.off)
    }
    /// What is in `n` changes. If it is a `<style>`, that makes a new sheet, without the edits of the old one.
    pub fn style_text(&mut self, n: NodeId) {
        if self.csp.strict() != 0 && self.d.tag(n) == "script" {
            self.touched.insert(n);
        }
        if self.d.tag(n) == "style" {
            if self.sources.get(&n).is_some_and(|s| s.off || s.edited.is_some()) {
                self.sources.remove(&n);
            }
            if self.d.connected(n) {
                self.style_begins(n);
            }
            self.style_texts += 1;
            self.sheets_dirty = true;
        }
    }

    fn collect(&mut self, root: NodeId, scope: NodeId, out: &mut Vec<Sheet>) {
        let mut n = self.d.next_in(root, root);
        while n != 0 {
            let (tag, sh) = self.d.el(n).map_or(("", 0), |e| (e.tag.as_str(), e.shadow));
            if tag == "style" || tag == "link" && self.d.attr(n, "disabled").is_none() {
                self.collect_one(n, tag == "style", scope, out);
            }
            if sh != 0 {
                self.collect(sh, sh, out);
            }
            n = self.d.next_in(n, root);
        }
        for r in self.adopted.get(&scope).cloned().unwrap_or_default().into_iter().flat_map(|a| a.1) {
            r.iter().for_each(|r| self.st.name_layers(r));
            out.push(Sheet { scope, rules: r, media: vec![], at: 0 });
        }
    }
    /// Parses CSS from script. Components bring the same text along again and again.
    pub fn parse_shared(&mut self, t: &str, base: Option<&Url>) -> Rc<Vec<Rule>> {
        let k = hash(&(t, base.map(|b| b.to_string())));
        if let Some(r) = self.parsed.get(&k).and_then(|w| w.upgrade()) {
            return r;
        }
        let r = Rc::new(parse_sheet_at(t, base, &mut self.st.layers, None));
        if self.parsed.len() >= self.parsed_max {
            self.parsed.retain(|_, w| w.strong_count() > 0);
            self.parsed_max = (self.parsed.len() * 2).max(256);
        }
        self.parsed.insert(k, Rc::downgrade(&r));
        r
    }

    fn collect_one(&mut self, n: NodeId, style: bool, scope: NodeId, out: &mut Vec<Sheet>) {
        let media: Vec<Tok> = self.d.attr(n, "media").map_or(vec![], tokenize);
        if style {
            if self.d.attr(n, "type").is_some_and(|t| !t.is_empty() && !t.eq_ignore_ascii_case("text/css")) {
                return;
            }
            let one = match &self.d.n(self.d.n(n).first) {
                crate::dom::Node { data: Data::Text(t), next: 0, .. } => Some(t.clone()),
                _ => None,
            };
            let text = match self.sources.get_mut(&n) {
                Some(Source { edited: Some(_), .. }) => None,
                Some(s) if one.as_ref().zip(s.seen.as_ref()).is_some_and(|(a, b)| Rc::ptr_eq(a, b)) => None,
                Some(s) => {
                    s.seen = one;
                    Some(self.d.text_content(n)).filter(|t| hash(t) != s.text)
                }
                None => Some(self.d.text_content(n)),
            };
            if let Some(t) = text {
                let base = self.base.clone();
                let csp = self.sources.get(&n).and_then(|s| s.rules_then.clone()).unwrap_or_else(|| self.csp.get());
                let barred = !csp.is_empty() && !self.inline_by(&csp, Dir::StyleElem, n, true, &t);
                if barred {
                    self.sheet_events.push((n, false));
                }
                self.sources.entry(n).or_default().barred = barred;
                let rules = if barred { vec![] } else { parse_sheet_at(&t, Some(&base), &mut self.st.layers, None) };
                self.find_imports(&rules);
                let s = self.sources.entry(n).or_default();
                s.rules = Some(Rc::new(rules));
                s.text = hash(&t);
            }
        }
        let Some(s) = self.sources.get_mut(&n).filter(|s| !s.off) else { return };
        // Scripts change the rules one by one.
        let whole = s.rules.clone().filter(|_| s.edited.is_none());
        if let (Some(l), true) = (s.edited.clone(), s.dirty) {
            s.dirty = false;
            if style {
                s.rules = None;
            }
            let base = s.css.as_ref().map_or_else(|| self.base.clone(), |c| c.1.clone());
            // Each is read by itself, but goes by the namespaces of the sheet.
            let space = |t: &&String| t.get(..10).is_some_and(|n| n.eq_ignore_ascii_case("@namespace"));
            let spaces: String = l.iter().filter(space).cloned().collect();
            let parts: Vec<_> = match spaces.is_empty() {
                true => l.iter().map(|t| self.parse_shared(t, Some(&base))).collect(),
                false => l.iter().filter(|t| !space(t)).map(|t| self.parse_shared(&format!("{spaces}{t}"), Some(&base))).collect(),
            };
            parts.iter().for_each(|r| self.find_imports(r));
            self.sources.get_mut(&n).unwrap().parts = parts;
        }
        let parts = self.sources[&n].parts.clone();
        for rules in whole.into_iter().chain(parts) {
            self.push(scope, rules, media.clone(), out, 0, self.d.n(n).parent);
        }
    }
    fn push(&mut self, scope: NodeId, rules: Rc<Vec<Rule>>, media: Vec<Tok>, out: &mut Vec<Sheet>, depth: u32, at: NodeId) {
        if depth < 8 {
            let on = media::matches(&media, &self.st.env);
            for r in rules.iter() {
                if on {
                    self.st.name_layers(r);
                }
                if let Rule::Import(i) = r {
                    let Import { url, media: m, .. } = &**i;
                    if let Some(Some(sub)) = self.resolve(url).and_then(|u| self.imports.get(&u.to_string()).cloned()) {
                        self.push(scope, sub, if m.is_empty() { media.clone() } else { m.to_vec() }, out, depth + 1, at);
                    }
                }
            }
        }
        let at = if rules.iter().any(Rule::is_about_place) { at } else { 0 };
        out.push(Sheet { scope, rules, media, at });
    }

    fn rebuild(&mut self) {
        self.sheets_dirty = false;
        let mut out = vec![];
        self.st.layers.order.clear();
        self.collect(self.d.root, 0, &mut out);
        self.st.sheets = out;
        let Some(faces) = self.st.rebuild(&mut self.d) else { return };
        let mut old: Vec<Option<WebFont>> = std::mem::take(&mut self.fonts.web).into_iter().map(Some).collect();
        let mut to = vec![None; old.len()];
        for f in faces {
            let (state, tried) = match old.iter().position(|o| o.as_ref().is_some_and(|o| o.family == f.family && o.weight == f.weight && o.italic == f.italic && o.wide == f.wide && o.fit == f.fit && o.srcs == f.srcs)) {
                Some(i) => {
                    to[i] = Some(self.fonts.web.len());
                    old[i].take().map_or((WebState::Idle, 0), |o| (o.state, o.tried))
                }
                None => (WebState::Idle, 0),
            };
            let mut w = WebFont { family: f.family, weight: f.weight, said: f.said, italic: f.italic, wide: f.wide, ranges: f.ranges, srcs: f.srcs, fit: f.fit, tried, state };
            // What the system has is there at once.
            if matches!((&w.state, w.srcs.first()), (WebState::Idle, Some(Src::Local(_)))) {
                w.next();
            }
            self.fonts.web.push(w);
        }
        self.fonts.wanted.clear();
        self.fonts.moved(&to);
        self.fonts.invalidate();
        self.new_fonts = true;
        self.need_layout = true;
    }

    fn load_fonts(&mut self) {
        for i in std::mem::take(&mut self.fonts.wanted) {
            let Some(w) = self.fonts.web.get_mut(i) else { continue };
            if matches!(w.state, WebState::Ready(_) | WebState::Failed) {
                continue;
            }
            if matches!(w.state, WebState::Here(_)) {
                continue;
            }
            let Some(src) = w.next().map(str::to_string) else {
                self.new_fonts = true;
                self.fonts.invalidate();
                self.need_layout = true;
                continue;
            };
            w.state = WebState::Loading;
            if self.wants.values().any(|(w, _)| matches!(w, Want::Font(u) if *u == src)) {
                continue;
            }
            match self.resolve(&src) {
                Some(u) => self.request(font_request(u, self.site()), Want::Font(src)),
                None => self.font_done(&src, None),
            }
        }
    }
    pub fn font_done(&mut self, u: &str, b: Option<Vec<u8>>) {
        let data = b.map(Arc::new);
        for w in self.fonts.web.iter_mut() {
            if matches!(w.state, WebState::Loading) && w.srcs.get(w.tried).is_some_and(|s| s.is(u)) {
                // If this one does not work, the next may.
                w.tried += data.is_none() as usize;
                w.state = data.clone().map_or(if w.tried < w.srcs.len() { WebState::Idle } else { WebState::Failed }, WebState::Ready);
            }
        }
        self.new_fonts = true;
        self.fonts.invalidate();
        self.need_layout = true;
    }

    // ---------------------------------------------------------------- style, layout, paint

    pub fn flush_style(&mut self) {
        // Whoever wants to know how the page looks, what it loads for that is its own doing.
        let _page = bind::acting(0);
        if self.st.look() || self.sheets_dirty {
            timed("sheets", || self.rebuild());
        }
        // The last frame may be long ago: what starts to move does so now.
        self.st.now = self.st.now.max(self.t0.elapsed().as_secs_f64());
        timed("style", || self.st.restyle(&mut self.d));
        let again = std::mem::take(&mut self.new_fonts);
        let fonts = &mut self.fonts;
        if self.st.measure(again, |(f, w, i)| {
            let s = fonts.set(f, *w, *i, &Default::default(), false);
            let mut wide = |t: &str| fonts.shape(&s, 100., t).iter().map(|g| g.adv).sum::<f32>() / 100.;
            let (ch, ic) = (wide("0"), wide("水"));
            let (ex, cap, line) = fonts.heights(&s);
            Units { ch, ex, cap, ic: if ic > 0. { ic } else { 1. }, line }
        }) {
            self.d.full_restyle = true;
            self.st.restyle(&mut self.d);
        }
    }

    /// One line on what the document takes, for `mem:` in the test driver.
    pub fn memory(&self) -> String {
        let mb = |n: usize| n as f32 / (1 << 20) as f32;
        let (enc, dec) = self.imgs.bytes();
        let (items, kept) = {
            let s = self.stage.lock();
            (s.drawn.as_ref().map_or(0, |d| d.items.len()), s.kept.bytes())
        };
        let sheets = crate::css::parse::text_bytes();
        format!(
            "nodes {} ({} free), {} styles, {} boxes; images {:.1} MB encoded, {:.1} decoded; style sheets {:.1}; fonts {:.1}; paint {} items, layers {:.1}",
            self.d.nodes.len(), self.d.free.len(), self.st.styles.iter().flatten().map(std::rc::Rc::as_ptr).collect::<std::collections::HashSet<_>>().len(), self.l.b.len(), mb(enc), mb(dec), mb(sheets), mb(self.fonts.bytes()),
            items, mb(kept + self.tiles.values().map(|t| t.0.px.len() * 4).sum::<usize>())
        )
    }

    /// Computes styles and layout from scratch and tells where they had been different. Only for
    /// tests: updating step by step must give the same.
    pub fn verify(&mut self) -> String {
        self.flush();
        // Both times what moves is seen at the same moment.
        let t0 = std::mem::replace(&mut self.t0, Instant::now());
        self.tick(self.st.now);
        self.flush();
        let state = |s: &Doc| -> Vec<_> {
            let at = |n: usize| Some(&s.l.b[s.l.box_of(n as NodeId) as usize]).filter(|b| b.node == n as NodeId && n != 0).map(|b| [b.x, b.y, b.w, b.h, b.sw, b.sh]);
            (0..s.d.nodes.len()).map(|n| (s.st.styles.get(n).cloned().flatten(), at(n))).collect()
        };
        let old = state(self);
        let moving = self.animating();
        (self.d.full_restyle, self.need_layout) = (true, true);
        self.flush();
        self.t0 = t0;
        let new = state(self);
        let name = |n: usize| {
            let up = std::iter::successors(Some(n as NodeId), |n| Some(self.d.nodes[*n as usize].parent).filter(|p| *p != 0));
            let one = |n: NodeId| format!("{}{}", self.d.tag(n), self.d.attr(n, "class").map_or(String::new(), |c| format!(".{:.24}", c.replace(' ', "."))));
            format!("#{n} {}", up.take(3).map(one).collect::<Vec<_>>().join(" < "))
        };
        // The first words that are different.
        let words = |s: &Style| format!("{s:?}");
        let style = |a: &Style, b: &Style| {
            let (a, b) = (words(a), words(b));
            let at = a.bytes().zip(b.bytes()).position(|(a, b)| a != b).unwrap_or(0);
            let cut = |s: &str| String::from_utf8_lossy(&s.as_bytes()[at.saturating_sub(40)..(at + 40).min(s.len())]).into_owned();
            format!("{:?} is {:?}", cut(&a), cut(&b))
        };
        let (mut styles, mut boxes, mut outer) = (vec![], vec![], HashSet::default());
        for (n, (a, b)) in old.iter().zip(&new).enumerate() {
            match (&a.0, &b.0) {
                (Some(x), Some(y)) if x != y => styles.push(format!("{}: {}", name(n), style(x, y))),
                (Some(_), None) | (None, Some(_)) => styles.push(format!("{}: had {}", name(n), a.0.is_some())),
                _ => {}
            }
            // Nobody sees where something empty is.
            let near = |a: &[f32; 6], b: &[f32; 6]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02) || [a[2], a[3], b[2], b[3]] == [0.; 4];
            if a.1.is_some() != b.1.is_some() || a.1.zip(b.1).is_some_and(|(a, b)| !near(&a, &b)) {
                boxes.push((n, format!("{}: {:?} is {:?}", name(n), a.1, b.1)));
                let size = |s: &Option<[f32; 6]>| s.map(|s| (s[2], s[3]));
                if size(&a.1) != size(&b.1) {
                    outer.extend(std::iter::successors(Some(self.d.nodes[n].parent), |n| Some(self.d.nodes[*n as usize].parent)).take_while(|n| *n != 0));
                }
            }
        }
        // The innermost ones tell more.
        boxes.sort_by_key(|(n, _)| outer.contains(&(*n as NodeId)));
        let boxes: Vec<String> = boxes.into_iter().map(|b| b.1).collect();
        let list = |l: &[String]| l.iter().take(6).map(|s| format!("\n  {s}")).collect::<String>();
        format!("verify: {} nodes{}, {} wrong styles, {} wrong boxes{}{}", old.len(), if moving { ", animations running" } else { "" }, styles.len(), boxes.len(), list(&styles), list(&boxes))
    }

    /// Brings layout up to date with the tree and styles.
    pub fn flush(&mut self) {
        self.flush_style();
        if !self.need_layout && !self.d.relayout && self.d.moved.is_empty() && !self.l.again {
            return;
        }
        self.need_paint = true;
        let all = std::mem::take(&mut self.need_layout);
        if !timed("layout", || self.l.flush(&mut self.d, &mut self.st, &mut self.fonts, &self.imgs, (self.vw, self.vh), all)) {
            return;
        }
        self.layouts += 1;
        let _page = bind::acting(0);
        self.load_fonts();
        self.load_visible();
        self.show_caret();
    }

    /// Scrolls a text field whose caret or size has changed so that the caret can be seen.
    pub fn show_caret(&mut self) {
        let n = self.d.focus;
        let (b, t) = (self.l.box_of(n), self.l.field_text(n));
        if n == 0 || t == 0 || !crate::css::select::is_text_input(&self.d, n) {
            self.caret = None;
            return;
        }
        let Some((_, at)) = self.l.input_sel(&self.d, n) else { return };
        let e = &self.l.b[b as usize];
        let (w, h) = (e.w - e.bw[1] - e.bw[3] - e.pad[1] - e.pad[3], e.h - e.bw[0] - e.bw[2] - e.pad[0] - e.pad[2]);
        let now = Some((n, at, w, h));
        if self.caret == now {
            return;
        }
        self.caret = now;
        let (x, y, lh) = self.l.caret(t, at);
        let frags = || self.l.b[t as usize].inl.iter().flat_map(|i| i.lines.last()).flat_map(|l| &l.frags);
        let end = frags().map(|f| f.x + f.w).fold(0., f32::max);
        let near = |s: f32, a: f32, z: f32, size: f32| s.min(a).max(z - size);
        let s = self.d.el(n).unwrap().scroll;
        if self.d.is_field(n) {
            let k = self.scale;
            let sx = if e.style.rtl {
                // What does not fit is on the left.
                let start = frags().map(|f| f.x).fold(0., f32::min);
                near(s.0.max(start), x, x + 1., w).min(0.)
            } else {
                near(s.0.min(end + 1. - w), x, x + 1., w).max(0.)
            };
            let sx = (sx * k).round() / k;
            if sx != s.0 {
                self.d.el_mut(n).unwrap().scroll.0 = sx;
                self.need_paint = true;
            }
        } else {
            self.set_scroll(n, s.0, near(s.1, y, y + lh, h));
        }
    }

    /// The size of the view in device pixels.
    pub fn pixels(&self) -> (i32, i32) {
        (((self.vw * self.scale).round() as i32).max(1), ((self.vh * self.scale).round() as i32).max(1))
    }

    /// Paints what changed since the last frame. `extra` draws on top of the page.
    /// `send` has to pass it on right away, so that nothing newer from a player gets there first.
    /// `open` tells what can be seen of the browser page.
    pub fn paint(&mut self, extra: &dyn Fn(&mut Canvas, &mut Fonts), open: Option<&Open>, send: &mut dyn FnMut(Painted)) {
        self.flush();
        self.show_caret();
        (self.need_paint, self.need_film, self.painted) = (false, false, true);
        self.imgs.film.values_mut().for_each(|f| (f.seen, f.drawn, f.dims) = (false, None, None));
        let (vw, vh) = self.pixels();
        let view = IRect { x0: 0, y0: 0, x1: vw, y1: vh };
        let sel = super::caret::ranges(self);
        let mut c = Canvas::recorder(view.x1, view.y1);
        let html = self.d.html();
        let dark = html != 0 && self.st.style_of(&self.d, html).dark;
        c.dark = self.force_dark && !dark;
        (c.shadows, c.figures) = (std::mem::take(&mut self.shadows), std::mem::take(&mut self.figures));
        self.record(&mut c, &sel, extra);
        // A dark page within a light one brings its own background.
        let blank = if self.transparent && !(self.framed == Some(false) && (dark || c.dark)) {
            0
        } else if dark || c.dark {
            DARK
        } else {
            0xffff_ffff
        };
        let stage = self.stage.clone();
        let mut set = stage.lock();
        // Players may have shown newer pictures than those that the page knows.
        let mut films = vec![];
        let mut film = None;
        let mut news = vec![];
        for f in self.imgs.film.values_mut() {
            let Some(old) = f.drawn.take() else { continue };
            f.dims = Some((old.w, old.h));
            let new = f.newest().filter(|n| (n.bm.w, n.bm.h) == (old.w, old.h));
            if let Some(n) = &new {
                film = Some((n.pts, n.due)).filter(|_| !set.films.iter().any(|s| Arc::ptr_eq(&s.1, &n.bm)));
            }
            let bm = new.map_or(old.clone(), |n| n.bm);
            if !Arc::ptr_eq(&old, &bm) {
                news.push((old, bm.clone()));
            }
            films.push((f.no, bm));
        }
        let mut list = List::new(&mut c, blank, &set.kept, &news);
        drop(news);
        if !self.first.1 {
            self.first = list.shows();
        }
        let (moved, areas) = match set.drawn.take().filter(|d| d.view == view && d.blank == blank) {
            Some(d) => changes(&d, &list, open),
            _ => (None, vec![view]),
        };
        self.recorded = Instant::now();
        let areas: Vec<IRect> = areas.iter().map(|r| r.and(&view)).filter(|r| !r.is_empty()).collect();
        let full = areas.first() == Some(&view);
        let areas = open.map_or_else(|| areas.clone(), |o| o.limit(areas.clone()));
        let parts = set.draw(&mut list, &areas);
        let (items, scrolls) = (std::mem::take(&mut list.items), std::mem::take(&mut list.scrolls));
        set.drawn = Some(Drawn { view, blank, items, scrolls, list: (!films.is_empty() || self.imgs.moves()).then_some(list) });
        set.films = films;
        send(Painted { size: (view.x1, view.y1), film, full, moved, parts });
        drop(set);
        (self.shadows, self.figures) = (c.shadows, c.figures);
        self.figures.trim();
        self.shadows.retain(|_, s| std::mem::take(&mut s.1));
        self.tiles.retain(|_, t| std::mem::take(&mut t.1));
        self.icons.retain(|_, t| std::mem::take(&mut t.2));
        self.need_paint |= self.imgs.end_frame();
        self.fonts.trim();
        self.load_asked();
        self.load_fonts();
    }

    /// Shows the next frames of pictures whose time has come. If nothing else is new, the rest of the
    /// page is not looked at again.
    pub fn move_pictures(&mut self) {
        let (new, places) = self.imgs.advance();
        if !new.is_empty() {
            self.need_paint |= self.wants_frame() || Some(self.stage.swap(&new)) != places;
        }
        drop(new);
        self.need_paint |= self.imgs.look_ahead();
    }

    /// Drops pictures that only make the next frame faster, once the page has come to rest. While
    /// it can be seen, small ones stay: they take little room but may stand for a lot of work.
    pub fn rest(&mut self, seen: bool) {
        self.l.rest();
        self.st.rest();
        forget_sheets();
        let max = if seen { 1 << 16 } else { 0 };
        let mut s = self.stage.lock();
        match Arc::get_mut(&mut s.kept) {
            Some(k) => k.trim(max),
            None => s.kept = Arc::default(),
        }
        self.tiles.retain(|_, t| t.0.px.len() * 4 <= max);
        self.icons.retain(|_, t| t.0.px.len() * 4 <= max);
        self.shadows.retain(|_, s| s.0.a.len() <= max);
        if !seen {
            self.figures = Figures::default();
        }
    }

    fn record(&mut self, c: &mut Canvas, sel: &[(crate::layout::BoxId, u32, u32)], extra: &dyn Fn(&mut Canvas, &mut Fonts)) {
        let marks = self.shown_marks();
        let mut p = Painter::new(&self.d, &mut self.st, &self.l, &mut self.fonts, &mut self.imgs, std::mem::replace(c, Canvas::new(0, 0)));
        p.caret = (self.focused, self.caret_on);
        p.sel = sel.to_vec();
        p.marks = marks;
        p.tiles = std::mem::take(&mut self.tiles);
        p.icons = std::mem::take(&mut self.icons);
        p.run(self.scale);
        (self.tiles, self.icons) = (p.tiles, p.icons);
        *c = p.c;
        self.paint_finds(c);
        if self.caret_on && self.focused {
            if let Some(r) = self.caret_line() {
                let color = self.st.style_of(&self.d, self.d.focus).color;
                c.fill_rect(&Rect::new(r.x.round(), r.y, 1., r.h), &Paint::color(color));
            }
        }
        extra(c, &mut self.fonts);
    }

    /// Which parts of the texts look different because of `CSS.highlights`.
    fn shown_marks(&mut self) -> HashMap<BoxId, Vec<Mark>> {
        let (mut out, mut looks) = (HashMap::<BoxId, Vec<Mark>>::default(), HashMap::default());
        for k in 0..self.marks.len() {
            let name = self.marks[k].name;
            for i in 0..self.marks[k].places.len() {
                for (b, from, to) in super::caret::between(self, self.marks[k].places[i], true) {
                    let el = self.d.flat_parent(self.l.b[b as usize].node);
                    let look = looks.entry((el, name)).or_insert_with(|| {
                        let s = self.st.marked(&self.d, el, name)?;
                        let own = self.st.style_of(&self.d, el).color;
                        Some((s.bg_color, Some(s.color).filter(|c| *c != own)))
                    });
                    if let Some((behind, ink)) = *look {
                        out.entry(b).or_default().push(Mark { from, to, behind, ink });
                    }
                }
            }
        }
        out
    }

    fn paint_finds(&mut self, c: &mut Canvas) {
        c.m = Mat::scale(self.scale, self.scale);
        for (i, &(n, a, z)) in self.finds.iter().enumerate() {
            for r in self.text_rects(n, a, z) {
                if r.y < self.vh && r.y + r.h > 0. {
                    c.fill_rect(&r, &Paint::color(if i == 0 { Rgba::u8(255, 140, 0, 0.5) } else { Rgba::u8(255, 220, 0, 0.35) }));
                }
            }
        }
    }

    /// Client rects as scripts see them. An element without a box has none, and that is also so for
    /// `display: contents`, whatever is in it.
    pub fn rects(&self, n: NodeId) -> Vec<Rect> {
        if self.l.box_of(n) != 0 { self.l.rects(&self.d, n) } else { vec![] }
    }
    pub fn bounding(&self, n: NodeId) -> Rect {
        Layout::union(&self.rects(n))
    }

    /// The box around an element inside an `<svg>` in its own coordinates, and the way to the viewport.
    pub fn svg_box(&mut self, n: NodeId) -> Option<(Rect, Mat)> {
        let (root, b, area) = self.svg_root(n)?;
        let (r, m) = crate::svg::Ruler { d: &self.d, st: &mut self.st, fonts: &mut self.fonts }.measure(root, n, &area);
        Some((r, self.l.to_view(&self.d, b).mul(&m)))
    }
    /// The letters of a text in an `<svg>`.
    pub fn svg_letters(&mut self, n: NodeId) -> Vec<crate::svg::Letter> {
        let Some((root, _, area)) = self.svg_root(n) else { return vec![] };
        crate::svg::Ruler { d: &self.d, st: &mut self.st, fonts: &mut self.fonts }.letters(root, n, &area)
    }
    /// The outermost `<svg>` around something in one, its box, and the area for what it holds.
    fn svg_root(&self, n: NodeId) -> Option<(NodeId, BoxId, Rect)> {
        if self.d.el(n)?.ns != Ns::Svg {
            return None;
        }
        let mut root = n;
        while self.d.el(self.d.n(root).parent).is_some_and(|e| e.ns == Ns::Svg) {
            root = self.d.n(root).parent;
        }
        let b = self.l.box_of(root);
        if root == n || b == 0 {
            return None;
        }
        let q = &self.l.b[b as usize];
        let area = Rect::new(0., 0., q.w, q.h).inset(std::array::from_fn(|k| q.bw[k] + q.pad[k]));
        Some((root, b, area))
    }

    /// Viewport rectangles of a rendered-text range within one text node, as high as its lines.
    pub fn text_rects(&self, n: NodeId, a: u32, z: u32) -> Vec<Rect> {
        self.text_boxes(n, a, z, true)
    }
    /// The same, or only as high as the letters.
    pub fn text_boxes(&self, n: NodeId, a: u32, z: u32, lines: bool) -> Vec<Rect> {
        let b = self.l.box_of(n);
        if b == 0 {
            return vec![];
        }
        let c = self.l.b[b as usize].cp;
        let Some(i) = &self.l.b[c as usize].inl else { return vec![] };
        let m = self.l.to_view(&self.d, c);
        // Where the range only touches a line counts if it has nothing else.
        let (mut out, mut edge) = (vec![], None);
        for (l, f) in i.lines.iter().flat_map(|l| l.frags.iter().map(move |f| (l, f))) {
            if let crate::layout::FragKind::Text { s, e, .. } = &f.k {
                if f.b != b {
                    continue;
                }
                // Offsets are relative to the start of this text box.
                let st = i.items.iter().find_map(|t| if let crate::layout::Item::Text { b: k, s, .. } = t { (*k == b).then_some(*s) } else { None }).unwrap_or(0);
                let (a, z) = (a.saturating_add(st).max(*s), z.saturating_add(st).min(*e));
                if a <= z {
                    let (x0, x1) = (f.x_of(&i.text, a), f.x_of(&i.text, z));
                    let (x0, x1) = (x0.min(x1), x0.max(x1));
                    let (y, h) = if lines { (l.y, l.h) } else { (f.y, f.h) };
                    let r = m.map_rect(&Rect::new(f.x + x0, y, x1 - x0, h));
                    if a < z { out.push(r) } else { edge = edge.or(Some(r)) }
                }
            }
        }
        if out.is_empty() { edge.into_iter().collect() } else { out }
    }

    /// Advances CSS animations and smooth scrolling.
    pub fn tick(&mut self, now: f64) {
        let now = now.max(self.st.now);
        self.st.now = now;
        if self.st.animating() {
            self.st.tick(&mut self.d, now);
        }
        let g: Vec<_> = self.glides.iter().map(|(n, g)| (*n, *g)).collect();
        for (n, (a, z, t0)) in g {
            let t = ((now - t0) / 0.32).clamp(0., 1.) as f32;
            let k = 1. - (1. - t).powi(3);
            self.set_scroll(n, a.0 + (z.0 - a.0) * k, a.1 + (z.1 - a.1) * k);
            if t >= 1. {
                self.glides.remove(&n);
                if a != z {
                    self.scrolled(n);
                }
            }
        }
    }
    /// A script asks something of an animation in a drawing, or of a drawing.
    pub fn smil(&mut self, n: NodeId, what: crate::svg::smil::Ask) -> f64 {
        self.flush_style();
        let now = self.st.now.max(self.t0.elapsed().as_secs_f64());
        self.st.ask(&mut self.d, now, n, what)
    }
    pub fn animating(&self) -> bool {
        self.st.animating() || !self.glides.is_empty()
    }
    pub fn frame_interval(&self) -> f64 {
        if self.glides.is_empty() { self.st.frame_interval() } else { 1. / 60. }
    }

    // ---------------------------------------------------------------- scrolling

    /// Box whose scroll position belongs to `n`; the viewport for the root element.
    pub fn scroll_box(&self, n: NodeId) -> Option<BoxId> {
        if n == 0 || n == self.d.html() {
            return Some(0);
        }
        let b = self.l.box_of(n);
        if n == self.d.body() && self.d.quirks && (b == 0 || !self.l.b[b as usize].style.scrolls()) {
            return Some(0);
        }
        (b != 0 && self.l.b[b as usize].style.scrolls()).then_some(b)
    }
    pub fn scroll(&self, n: NodeId) -> (f32, f32) {
        self.scroll_box(n).map_or((0., 0.), |b| self.l.scroll_of(&self.d, b))
    }
    pub fn set_scroll(&mut self, n: NodeId, x: f32, y: f32) -> bool {
        let Some(b) = self.scroll_box(n) else { return false };
        let n = if b == 0 { self.d.html() } else { n };
        let (mx, my) = self.l.max_scroll(b);
        let k = self.scale;
        let v = self.l.within(b, (x, y), (mx, my));
        let v = ((v.0 * k).round() / k, (v.1 * k).round() / k);
        let old = self.l.scroll_of(&self.d, b);
        let Some(e) = self.d.el_mut(n) else { return false };
        // It may have been further than there is something now.
        let same = v == old && v == e.scroll;
        e.scroll = v;
        if same {
            return false;
        }
        self.need_paint = true;
        self.l.follow(&self.d, true);
        if !self.scroll_events.contains(&n) {
            self.scroll_events.push(n);
        }
        if !self.glides.contains_key(&n) && !(b == 0 && self.glides.contains_key(&0)) {
            self.scrolled(n);
        }
        self.load_visible();
        true
    }
    fn scrolled(&mut self, n: NodeId) {
        let n = if n == 0 || self.scroll_box(n) == Some(0) { self.d.html() } else { n };
        if !self.scroll_ends.contains(&n) {
            self.scroll_ends.push(n);
        }
    }
    /// Without `smooth`, the style of what scrolls has the say.
    pub fn scroll_to(&mut self, n: NodeId, x: f32, y: f32, smooth: Option<bool>) {
        let smooth = smooth.unwrap_or_else(|| {
            let n = if n == 0 || self.scroll_box(n) == Some(0) { self.d.html() } else { n };
            self.st.styles.get(n as usize).is_some_and(|s| s.as_ref().is_some_and(|s| s.own.is_some() && s.kept("scroll-behavior").is_some_and(|v| &**v == "smooth")))
        });
        let from = self.scroll(n);
        let to = (if x.is_nan() { from.0 } else { x }, if y.is_nan() { from.1 } else { y });
        self.glides.remove(&n);
        if smooth && self.visible && !self.st.env.reduced_motion {
            if let Some(b) = self.scroll_box(n) {
                self.glides.insert(n, (from, self.l.within(b, to, self.l.max_scroll(b)), self.st.now));
            }
        } else {
            self.set_scroll(n, to.0, to.1);
        }
    }

    pub fn scroll_into_view(&mut self, n: NodeId, block: &str, inline: &str, smooth: Option<bool>) {
        self.flush();
        let b = self.l.box_of(n);
        if b != 0 {
            let [t, r, l, u] = ["top", "right", "bottom", "left"].map(|side| self.l.b[b as usize].style.kept_len(&format!("scroll-margin-{side}")).map_or(0., |l| l.px(0.)));
            let around = |q: Rect| Rect::new(q.x - u, q.y - t, (q.w + u + r).max(0.), (q.h + t + l).max(0.));
            self.bring(b, |d| around(d.l.bounding(&d.d, n)), block, inline, smooth);
        }
    }
    /// Scrolls whatever is around the box `b` so that `what` can be seen.
    pub(super) fn bring(&mut self, mut b: BoxId, what: impl Fn(&Self) -> Rect, block: &str, inline: &str, smooth: Option<bool>) {
        loop {
            let fixed = self.l.b[b as usize].style.position == Position::Fixed;
            b = self.l.b[b as usize].cp;
            if b == 0 && fixed {
                // It does not move with the page.
                return;
            }
            if b != 0 && !self.l.b[b as usize].style.scrolls() {
                continue;
            }
            let r = what(self);
            let port = if b == 0 {
                Rect::new(0., 0., self.vw, self.vh)
            } else {
                // What is scrolled is seen between the borders.
                let (r, [t, e, u, l]) = (self.l.rect(&self.d, b), self.l.b[b as usize].bw);
                Rect::new(r.x + l, r.y + t, (r.w - l - e).max(0.), (r.h - t - u).max(0.))
            };
            let node = if b == 0 { 0 } else { self.l.b[b as usize].node };
            // What is at the edges, like a bar that stays at the top, can take room away.
            let port = match self.st.styles.get(if b == 0 { self.d.html() } else { node } as usize).cloned().flatten().filter(|s| s.own.is_some()) {
                Some(s) => {
                    let [t, r, b, l] = ["top", "right", "bottom", "left"].map(|side| s.kept_len(&format!("scroll-padding-{side}")));
                    let px = |l: Option<Len>, of: f32| l.and_then(|l| l.resolve(Some(of))).unwrap_or(0.).max(0.);
                    let (l, t) = (px(l, port.w), px(t, port.h));
                    Rect::new(port.x + l, port.y + t, (port.w - l - px(r, port.w)).max(0.), (port.h - t - px(b, port.h)).max(0.))
                }
                None => port,
            };
            let (sx, sy) = self.scroll(node);
            let ax = |how: &str, p: f32, s: f32, vp: f32, vs: f32| match how {
                "start" => p - vp,
                "end" => p + s - vp - vs,
                "center" => p + s / 2. - vp - vs / 2.,
                "needed" if p + s <= vp || p >= vp + vs => p + s / 2. - vp - vs / 2.,
                _ if p < vp => p - vp,
                _ if p + s > vp + vs => (p + s - vp - vs).min(p - vp),
                _ => 0.,
            };
            let (dx, dy) = (ax(inline, r.x, r.w, port.x, port.w), ax(block, r.y, r.h, port.y, port.h));
            if dx != 0. || dy != 0. {
                self.scroll_to(node, sx + dx, sy + dy, smooth);
            }
            if b == 0 {
                return;
            }
        }
    }

    // ---------------------------------------------------------------- misc

    pub fn resize(&mut self, env: Env) {
        if env == self.st.env {
            return;
        }
        (self.vw, self.vh, self.scale) = (env.vw, env.vh, env.dpr);
        self.st.env = env;
        self.sheets_dirty = true;
        self.need_layout = true;
        let imgs: Vec<_> = self.imgs.of.keys().copied().collect();
        imgs.into_iter().filter(|&n| self.d.attr(n, "srcset").is_some() || self.d.tag(self.d.n(n).parent) == "picture").collect::<Vec<_>>().into_iter().for_each(|n| self.image_changed(n));
    }

    /// An attribute of the first `<base>` that has it. Others do not count.
    pub fn base_says(&self, name: &str) -> Option<String> {
        let mut n = self.d.next_in(self.d.root, self.d.root);
        while n != 0 {
            if let Some(v) = self.d.attr(n, name).filter(|_| self.d.is_html(n, "base")) {
                return Some(v.to_string());
            }
            n = self.d.next_in(n, self.d.root);
        }
        None
    }

    pub fn title(&self) -> String {
        let mut n = self.d.next_in(self.d.root, self.d.root);
        while n != 0 {
            if self.d.is_html(n, "title") {
                return self.d.text_content(n).split_whitespace().collect::<Vec<_>>().join(" ");
            }
            n = self.d.next_in(n, self.d.root);
        }
        String::new()
    }

    pub fn selected_text(&self) -> String {
        if self.d.focus != 0 && crate::css::select::is_text_input(&self.d, self.d.focus) {
            let v = crate::css::select::control_value(&self.d, self.d.focus);
            let e = self.d.el(self.d.focus).unwrap();
            let (a, z) = (e.sel.0.min(e.sel.1), e.sel.0.max(e.sel.1));
            if a != z && !self.d.attr(self.d.focus, "type").is_some_and(|t| t.eq_ignore_ascii_case("password")) {
                return v.chars().skip(a).take(z - a).collect();
            }
        }
        self.l.text_of_ranges(&super::caret::ranges(self))
    }

    /// Highlights matches of `q`; `step` moves between them. Returns the count and the current match.
    pub fn find(&mut self, q: &str, step: i32) -> (usize, usize) {
        self.flush();
        self.need_paint = true;
        let q = q.to_lowercase();
        let cur = self.finds.first().copied();
        self.finds.clear();
        if q.is_empty() {
            return (0, 0);
        }
        let mut n = self.d.next_in(self.d.root, self.d.root);
        while n != 0 {
            let b = self.l.box_of(n);
            if b != 0 && self.d.text_of(n).is_some() {
                let t = self.l.text_of_ranges(&[(b, 0, u32::MAX)]);
                let low = t.to_lowercase();
                // Case folding can change lengths; skip the rare text where it does.
                if low.len() == t.len() {
                    let mut at = 0;
                    while let Some(i) = low[at..].find(&q) {
                        self.finds.push((n, (at + i) as u32, (at + i + q.len()) as u32));
                        at += i + q.len();
                    }
                }
            }
            n = self.d.next_in(n, self.d.root);
        }
        let len = self.finds.len();
        if len == 0 {
            return (0, 0);
        }
        let i = cur.and_then(|c| self.finds.iter().position(|f| (f.0, f.1) == (c.0, c.1))).map_or(0, |i| (i as i32 + step).rem_euclid(len as i32) as usize);
        // The current match is kept first, which is also how it is painted.
        self.finds.rotate_left(i);
        let (n, a, z) = self.finds[0];
        if let Some(r) = self.text_rects(n, a, z).first() {
            if r.y < 40. || r.bottom() > self.vh - 40. {
                let (x, y) = self.scroll(0);
                self.set_scroll(0, x, y + r.y - self.vh / 2.);
            }
        }
        (len, i + 1)
    }

    /// Forgets everything kept for freed nodes.
    pub fn free(&mut self, root: NodeId) {
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            self.st.forget(n);
            self.imgs.of.remove(&n);
            self.imgs.shut.retain(|s| *s != n);
            self.imgs.canvas.remove(&n);
            self.imgs.film.remove(&n);
            self.imgs.held.remove(&n);
            self.sources.remove(&n);
            self.adopted.remove(&n);
            self.glides.remove(&n);
            stack.extend(self.d.children(n));
            if let Some(e) = self.d.el(n) {
                stack.extend([e.shadow, e.content].into_iter().filter(|&x| x != 0));
            }
        }
        self.d.free(root);
    }

    /// Downloads nothing twice: images that no element shows any more are dropped.
    pub fn gc_images(&mut self) {
        let used: HashSet<Rc<str>> = self.imgs.of.values().map(|v| v.0.clone()).collect();
        let css: HashSet<Rc<str>> = self.l.b.iter().flat_map(|b| b.style.bg_image.iter().chain(b.style.mask_image.iter()).flatten().filter_map(|i| if let crate::css::values::Image::Url(u) = i { Some(self.imgs.resolve(u)) } else { None }).collect::<Vec<_>>()).collect();
        self.imgs.map.retain(|u, i| matches!(i.state, images::State::Loading) || used.contains(u) || css.contains(u));
    }
}

/// Splits stylesheet text into top-level rules, without comments.
pub fn split_rules(css: &str) -> Vec<String> {
    let b = css.as_bytes();
    let (mut out, mut cur, mut depth, mut i, mut st) = (vec![], String::new(), 0, 0, 0);
    let mut flush = |cur: &mut String| {
        let t = cur.trim();
        if !t.is_empty() && t != ";" {
            out.push(t.to_string());
        }
        cur.clear();
    };
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'*') => {
                cur.push_str(&css[st..i]);
                let from = i;
                i = css[i + 2..].find("*/").map_or(b.len(), |e| i + e + 4);
                st = i;
                // Two words do not become one.
                let word = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'\\' | b'#' | b'@' | 0x80..));
                if word(b[..from].last()) && word(b.get(i)) {
                    cur.push_str("/**/");
                }
                continue;
            }
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    i += 1 + (b[i] == b'\\') as usize;
                }
            }
            b'\\' => i += 1,
            b'{' | b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            c @ (b'}' | b';') => {
                depth -= (c == b'}') as i32;
                if depth <= 0 {
                    depth = 0;
                    cur.push_str(&css[st..=i]);
                    st = i + 1;
                    flush(&mut cur);
                }
            }
            _ => {}
        }
        i += 1;
    }
    cur.push_str(css.get(st..).unwrap_or(""));
    flush(&mut cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refreshing() {
        let r = |s: &str| refresh(s).map(|(t, u)| format!("{t} {u}"));
        for (s, want) in [("5", "5 "), (" 0;url=/a", "0 /a"), ("0; URL = '/a b' x", "0 /a b"), ("3,\"c", "3 c"), ("1.9 /d", "1 /d"), ("0;", "0 "), ("0;urlx", "0 urlx"), (".5;url=x", "0 x")] {
            assert_eq!(r(s).as_deref(), Some(want), "{s}");
        }
        assert_eq!((r("x"), r("5x"), r("")), (None, None, None));
    }
    /// Whether scripts may read what a server has sent for a `<link>`, or `None` if it does not count at all.
    #[test]
    fn who_reads_sheets() {
        crate::page::worlds::tests::page("<body><link>", |js, _| {
            let mut d = js.host.doc.borrow_mut();
            let n = (1..).find(|n| d.d.tag(*n) == "link").unwrap();
            let mut go = |from: &str, how: Option<&str>, allow: &str, now: &str| {
                let url = Url::parse(from).unwrap();
                // The page changes the attribute while the answer is on its way.
                d.d.set_attr(n, "crossorigin", now);
                d.sources.insert(n, Source { url: from.into(), ..Default::default() });
                let headers = allow.split(';').filter_map(|h| h.split_once(": ")).map(|(k, v)| (k.into(), v.into())).collect();
                d.sheet_done(n, how, "", Ok(Response { url, status: 200, status_text: String::new(), headers, body: Arc::new(b"a{color:red}".to_vec()), redirected: false, times: Default::default() }));
                d.sources[&n].rules.is_some().then(|| !d.sheet_shut(n) && d.sheet_list(n).len() == 1)
            };
            let (own, other) = ("https://shop.example/a.css", "https://cdn.example/a.css");
            let all = "access-control-allow-origin: *";
            let us = "access-control-allow-origin: https://shop.example;access-control-allow-credentials: true";
            assert_eq!([go(own, None, "", ""), go(own, Some(""), "", "")], [Some(true); 2]);
            assert_eq!([go(other, None, "", ""), go(other, None, all, "anonymous"), go(other, None, us, "use-credentials")], [Some(false); 3]);
            assert_eq!([go(other, Some(""), "", ""), go(other, Some("use-credentials"), all, "anonymous")], [None; 2]);
            assert_eq!([go(other, Some("anonymous"), all, ""), go(other, Some("use-credentials"), us, "")], [Some(true); 2]);
        });
    }
    /// What links ask for in advance, and who gets it.
    #[test]
    fn what_links_ask_for() {
        crate::page::worlds::tests::page("<body><link>", |js, _| {
            let mut d = js.host.doc.borrow_mut();
            let n = (1..).find(|n| d.d.tag(*n) == "link").unwrap();
            let mut link = |l: &str| {
                let l: Vec<(String, String)> = l.split(' ').map(|a| a.split_once('=').unwrap()).map(|(k, v)| (k.into(), v.into())).collect();
                let t = super::super::early::trust(|k| l.iter().find(|a| a.0 == k).map(|a| a.1.as_str()));
                (d.ahead.clear(), d.pre.clear(), d.sheet_events.clear(), d.links.clear());
                d.ask_ahead(n, &l, t);
                let pre = d.pre.iter().map(|p| match p {
                    Pre::Script(_, u, module, t) => format!("script {u} {module} {:?}", t.cross),
                    Pre::Fetch(_, u, how) => format!("fetch {u} {how:?}"),
                });
                pre.chain(d.ahead.keys().cloned()).chain(d.sheet_events.iter().map(|e| format!("event {}", e.1))).collect::<Vec<_>>().join(" ")
            };
            assert_eq!(link("rel=preload as=script href=x.js"), "script https://shop.example/a/x.js false None");
            assert_eq!(link("rel=modulepreload href=x.js crossorigin=use-credentials"), "script https://shop.example/a/x.js true Some(true)");
            assert_eq!(link("rel=preload as=fetch href=/x crossorigin="), "fetch https://shop.example/x Some(false)");
            // What nobody is going to want: other kinds of files, and those that only another window would show.
            for l in ["rel=preload href=x", "rel=preload as=nonsense href=x", "rel=preload as=image type=image/nonsense href=x", "rel=preload as=style type=text/plain href=x", "rel=preload as=style media=print href=x", "rel=preload as=style href=", "rel=stylesheet as=style href=x"] {
                assert_eq!(link(l), "", "{l}");
            }
            assert_eq!(link("rel=modulepreload as=image href=x"), "event false");
            // It is for whoever asks in the same way.
            let (site, u) = (d.site(), |s: &str| Url::parse(s).unwrap());
            let sheet = |to: &str, how| key(&style_request(u(to), how, site.clone()));
            let own = sheet("https://shop.example/x.css", None);
            assert_eq!(own, sheet("https://shop.example/x.css#a", None));
            let l: HashSet<String> = [None, Some(""), Some("use-credentials")].into_iter().map(|h| sheet("https://cdn.example/x.css", h)).collect();
            assert_eq!(l.len(), 3);
            let answer = |s: &str, status| Ok(Response { url: u(s), status, status_text: String::new(), headers: vec![], body: Arc::new(b"a".to_vec()), redirected: false, times: Default::default() });
            // Before it is there, and after that. Whoever comes next asks the server.
            let (tx, rx) = std::sync::mpsc::channel();
            let hear = || {
                let tx = tx.clone();
                Box::new(move |r: Result<Response, String>| tx.send(r.is_ok()).unwrap())
            };
            d.ahead.insert(own.clone(), Ahead::Coming);
            d.claim(&own, hear());
            assert!(rx.try_recv().is_err());
            d.ahead_done(n, own.clone(), "", answer("https://shop.example/x.css", 200));
            assert_eq!((rx.try_recv(), d.ahead.len(), d.sheet_events.pop()), (Ok(true), 0, Some((n, true))));
            d.ahead.insert(own.clone(), Ahead::Coming);
            d.ahead_done(n, own.clone(), "", answer("https://shop.example/x.css", 200));
            d.claim(&own, hear());
            assert_eq!((rx.try_recv(), d.ahead.len()), (Ok(true), 0));
            // Something else than what `integrity` says is for nobody.
            const NOT: &str = "sha256-a4ayc/80/OGda4BO/1o/V0etpOqiLx1JwB5S3beHW0s=";
            for (sums, status, ok) in [(NOT, 200, false), ("", 404, false)] {
                d.ahead.insert(own.clone(), Ahead::Coming);
                d.ahead_done(n, own.clone(), sums, answer("https://shop.example/x.css", status));
                assert_eq!(d.sheet_events.pop(), Some((n, ok)));
            }
        });
    }
    #[test]
    fn marked_texts() {
        use crate::page::worlds::tests::{eval, page};
        let html = r#"<style>::highlight(a) { background: #ff0; color: #000 } p.x::highlight(b) { color: red }</style><p id=p style="color: #00f">one <b>two</b> three</p><p class=x>four</p>"#;
        page(html, |js, _| {
            let go = |t: &str| {
                let said = eval(js, "", t);
                assert!(!said.contains("Error"), "{said}");
                js.cx.with(|cx| crate::page::js::checkpoint(&cx, &js.host));
                let mut d = js.host.doc.borrow_mut();
                d.flush();
                let mut l: Vec<_> = d.shown_marks().into_iter().flat_map(|(b, l)| l.into_iter().map(move |m| (b, m))).map(|(b, m)| (d.l.text_of_ranges(&[(b, m.from, m.to)]), m.behind, m.ink)).collect();
                l.sort_by(|a, b| a.0.cmp(&b.0));
                l
            };
            let (yellow, black, red) = (Rgba::u8(255, 255, 0, 1.), Some(Rgba::u8(0, 0, 0, 1.)), Some(Rgba::u8(255, 0, 0, 1.)));
            let range = "const p = document.getElementById('p'), r = new Range(); r.setStart(p.firstChild, 2); r.setEnd(p.lastChild, 3); const h = new Highlight(r); CSS.highlights.set('a', h);";
            assert_eq!(go(range), [(" th".to_string(), yellow, black), ("e ".into(), yellow, black), ("two".into(), yellow, black)]);
            // The rule for `b` is about other paragraphs.
            assert_eq!(go("CSS.highlights.set('b', h); CSS.highlights.delete('a')"), []);
            assert_eq!(go("r.selectNodeContents(document.querySelector('.x'))"), [("four".to_string(), Rgba::CLEAR, red)]);
            assert_eq!(go("h.clear()"), []);
        });
    }
    #[test]
    fn rule_splitting() {
        assert_eq!(split_rules("/*x*/a{b:c}@media x{d{e:f}g{}} @import 'q;}';h{content:'}'}"), ["a{b:c}", "@media x{d{e:f}g{}}", "@import 'q;}';", "h{content:'}'}"]);
    }
}
