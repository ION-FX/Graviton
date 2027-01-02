//! Pictures of one document: source selection, loading state and size-matched decoding.
use super::moving::Motion;
use super::Msg;
use crate::css::cascade::Env;
use crate::css::media;
use crate::css::parse::{split_comma, tokenize, trim};
use crate::css::style::{cx_for, Style};
use crate::css::values::length_px;
use crate::dom::*;
use crate::gfx::font::Fonts;
use crate::gfx::image;
use crate::gfx::Bitmap;
use crate::layout::Res;
use crate::net::url::Url;
use crate::paint::Pics;
use crate::svg::SvgImage;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

/// Decoded pixels one document may hold on to beyond what is on screen.
const BUDGET: usize = 24 << 20;

pub enum State {
    Loading,
    Ready(Arc<Vec<u8>>, (f32, f32)),
    Svg(Box<SvgImage>),
    Failed,
}
pub(super) struct Sized {
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) bm: Arc<Bitmap>,
    pub(super) used: u64,
}
pub struct Img {
    pub state: State,
    /// Blocked.
    pub off: bool,
    pub(super) sizes: Vec<Sized>,
    decoding: Vec<(i32, i32)>,
    /// Script may read its pixels: it is from the same site, or from one that allows it.
    pub open: bool,
    /// Its frames, if it moves, and whether it is known that it does not.
    pub(super) motion: Option<Rc<RefCell<Motion>>>,
    pub(super) still: bool,
    /// The same for a drawing.
    pub(super) play: Option<super::moving::Play>,
}
/// Follows the address of a picture that has to be asked for with the rules of `crossorigin`, as
/// the answer can be another one: 'a' without cookies, 'c' with them.
pub const CORS: char = '\u{1}';

pub struct Images {
    pub map: HashMap<Rc<str>, Img>,
    /// Chosen source and its pixel density per element.
    pub of: HashMap<NodeId, (Rc<str>, f32)>,
    /// Current pixels of `<canvas>` elements.
    pub canvas: HashMap<NodeId, (Arc<Bitmap>, (f32, f32))>,
    /// What frames show.
    pub frames: HashMap<NodeId, Arc<Bitmap>>,
    /// The same as they were last drawn. The painter knows pictures by their address: while the old
    /// one is kept here, a change goes to a copy elsewhere and is noticed.
    pub drawn: RefCell<HashMap<NodeId, Arc<Bitmap>>>,
    /// Frames whose page is blocked.
    pub shut: Vec<NodeId>,
    /// What each `<object>` and `<embed>` that has something shows.
    pub held: HashMap<NodeId, Held>,
    /// What videos show.
    pub film: HashMap<NodeId, super::media::Film>,
    pub base: Url,
    /// URLs that layout or paint needed but nobody has requested yet.
    pub asked: RefCell<Vec<(Rc<str>, &'static str)>>,
    pub tx: Sender<Msg>,
    pub gen: u32,
    /// Decode on the calling thread; used for one-off renders.
    pub sync: bool,
    pub decoding: usize,
    /// Those that move and have been drawn, and when one of them last did.
    pub(super) moving: Vec<Rc<RefCell<Motion>>>,
    pub(super) moved: Option<Instant>,
    pub(super) tick: u64,
    /// The drawings that move and have been drawn.
    pub(super) playing: Vec<Rc<str>>,
    pub(super) fonts: Fonts,
    /// What `plain` gave, and when it was last asked for it: some pages send the same picture over and over.
    plain: Vec<(Rc<str>, Arc<Vec<u8>>, u64)>,
}

fn decode_sized(b: &[u8], w: i32, h: i32) -> Option<Bitmap> {
    let bm = std::panic::catch_unwind(|| image::decode(b)).ok()??;
    Some(if (bm.w, bm.h) == (w, h) { bm } else { image::resize(&bm, w, h) })
}

/// A picture as RGBA with its own colours.
pub fn plain_bytes(b: &[u8]) -> Option<Vec<u8>> {
    // One that is broken in a new way must not end the page.
    let bm = std::panic::catch_unwind(|| image::decode_plain(b)).ok()??;
    Some(bm.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect())
}

impl Images {
    pub fn new(base: Url, tx: Sender<Msg>, gen: u32) -> Images {
        Images { map: HashMap::new(), of: HashMap::new(), canvas: HashMap::new(), frames: HashMap::new(), drawn: RefCell::default(), shut: vec![], held: HashMap::new(), film: HashMap::new(), base, asked: RefCell::default(), tx, gen, sync: false, decoding: 0, moving: vec![], moved: None, tick: 0, playing: vec![], fonts: Fonts::default(), plain: vec![] }
    }

    pub fn resolve(&self, u: &str) -> Rc<str> {
        // The mark of `key` is not for pages to write: with it they would choose how the answer is checked.
        if u.contains(CORS) {
            return self.resolve(&u.replace(CORS, "%01"));
        }
        if u.starts_with("data:") || u.starts_with("https:") || u.starts_with("http:") || u.starts_with("blob:") {
            return u.into();
        }
        self.base.join(u).map_or_else(|| u.into(), |u| u.to_string().into())
    }

    /// The name under which the picture of an element is kept.
    pub fn key(&self, d: &Dom, n: NodeId, u: &str) -> Rc<str> {
        let u = self.resolve(u);
        match d.attr(n, "crossorigin") {
            Some(c) if Url::parse(&u).is_some_and(|u| u.is_http()) => format!("{u}{CORS}{}", if c.eq_ignore_ascii_case("use-credentials") { 'c' } else { 'a' }).into(),
            _ => u,
        }
    }
    /// The elements whose picture is still on its way.
    pub fn coming(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.of.iter().filter(|(_, o)| self.map.get(&o.0).is_some_and(|i| matches!(i.state, State::Loading))).map(|o| *o.0)
    }
    /// Whether script may read what the element shows.
    pub fn open(&self, n: NodeId) -> bool {
        self.of.get(&n).and_then(|(u, _)| self.map.get(u)).is_some_and(|i| i.open)
    }

    pub fn begin(&mut self, u: Rc<str>) -> bool {
        if self.map.contains_key(&u) {
            return false;
        }
        self.map.insert(u, Img { state: State::Loading, off: false, sizes: vec![], decoding: vec![], open: false, motion: None, still: false, play: None });
        true
    }

    /// Stores a finished download. Returns whether it is a usable image.
    pub fn loaded(&mut self, u: &str, body: Option<Arc<Vec<u8>>>) -> bool {
        let Some(i) = self.map.get_mut(u) else { return false };
        (i.motion, i.still, i.play) = (None, false, None);
        self.plain.retain(|p| &*p.0 != u);
        i.state = match body {
            Some(b) if image::is_svg(&b) => SvgImage::parse(&b).map_or(State::Failed, |s| State::Svg(Box::new(s))),
            Some(b) => match image::dimensions(&b) {
                Some((w, h)) if w > 0 && h > 0 => State::Ready(b, (w as f32, h as f32)),
                _ => State::Failed,
            },
            None => State::Failed,
        };
        !matches!(i.state, State::Failed)
    }

    pub fn decoded(&mut self, u: &str, w: i32, h: i32, bm: Option<Bitmap>) {
        self.decoding -= 1;
        let tick = self.tick;
        if let Some(i) = self.map.get_mut(u) {
            i.decoding.retain(|d| *d != (w, h));
            match bm {
                Some(bm) => {
                    // Older sizes only served as placeholders.
                    i.sizes.retain(|s| s.used + 2 >= tick && s.w > w / 2);
                    i.sizes.push(Sized { w, h, bm: Arc::new(bm), used: tick });
                }
                None => i.state = State::Failed,
            }
        }
    }

    /// A drawing that has a shape but no size.
    fn loose(&self, u: &str) -> bool {
        matches!(self.map.get(u).map(|i| &i.state), Some(State::Svg(s)) if s.loose)
    }

    pub fn size_of(&self, u: &str) -> Option<(f32, f32)> {
        match &self.map.get(u)?.state {
            State::Ready(_, s) => Some(*s),
            State::Svg(s) => Some(s.size),
            _ => None,
        }
    }

    /// Element state for `complete`/`naturalWidth`: 0 none or failed, 1 loading, 2 ready.
    pub fn status(&self, n: NodeId) -> (u8, f32, f32, Rc<str>) {
        let Some((u, k)) = self.of.get(&n) else { return (0, 0., 0., "".into()) };
        let name = |u: &Rc<str>| u.split_once(CORS).map_or_else(|| u.clone(), |u| u.0.into());
        match self.map.get(u).map(|i| &i.state) {
            Some(State::Loading) | None => (1, 0., 0., name(u)),
            Some(State::Failed) => (0, 0., 0., name(u)),
            Some(_) => {
                let s = self.size_of(u).unwrap();
                (2, (s.0 / k).round(), (s.1 / k).round(), name(u))
            }
        }
    }

    /// Call once per painted frame: evicts pixels that have not been drawn recently. Returns whether
    /// there are new ones to paint.
    pub fn end_frame(&mut self) -> bool {
        self.tick += 1;
        // Some have gone from the page.
        self.moving.retain(|m| Rc::strong_count(m) > 1);
        self.trim();
        self.plain.retain(|p| p.2 + 60 > self.tick);
        !self.moving.is_empty() && self.look_ahead()
    }
    fn trim(&mut self) {
        let motions = self.moving.iter().map(|m| m.borrow()).map(|m| (m.used, m.bytes()));
        let mut all: Vec<(u64, usize)> = self.map.values().flat_map(|i| i.sizes.iter().map(|s| (s.used, s.bm.px.len() * 4))).chain(motions).collect();
        let mut total: usize = all.iter().map(|a| a.1).sum();
        if total <= BUDGET {
            return;
        }
        all.sort_unstable();
        let mut cut = 0;
        for (used, b) in all {
            if total <= BUDGET || used + 1 >= self.tick {
                break;
            }
            total -= b;
            cut = used + 1;
        }
        for i in self.map.values_mut() {
            i.sizes.retain(|s| s.used >= cut);
        }
        self.moving.iter().map(|m| m.borrow_mut()).filter(|m| m.used < cut).for_each(|mut m| m.drop_pixels());
    }

    /// Encoded and decoded bytes held.
    pub fn bytes(&self) -> (usize, usize) {
        let enc = self.map.values().map(|i| if let State::Ready(b, _) = &i.state { b.len() } else { 0 }).sum();
        let still: usize = self.map.values().flat_map(|i| &i.sizes).map(|s| s.bm.px.len() * 4).sum();
        (enc, still + self.moving.iter().map(|m| m.borrow().bytes()).sum::<usize>())
    }
    /// Drops every decoded picture (background tabs).
    pub fn drop_pixels(&mut self) {
        self.map.values_mut().for_each(|i| i.sizes.clear());
        self.moving.iter().for_each(|m| m.borrow_mut().drop_pixels());
    }

    fn get(&mut self, u: &Rc<str>, w: i32, h: i32) -> Option<Arc<Bitmap>> {
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        let i = self.map.get_mut(u)?;
        if !self.sync {
            if let Some(b) = i.frame((w, h), self.tick, &mut self.moving) {
                return b;
            }
            i.seen(u, self.tick, &mut self.playing);
        }
        if let Some(s) = i.sizes.iter_mut().find(|s| (s.w, s.h) == (w, h)) {
            s.used = self.tick;
            return Some(s.bm.clone());
        }
        let bm = match &mut i.state {
            State::Svg(s) => s.render(w, h, &mut self.fonts),
            State::Ready(b, (nw, nh)) => {
                if self.sync || b.len() < 3000 || *nw * *nh < 5000. {
                    match decode_sized(b, w, h) {
                        Some(b) => b,
                        None => {
                            i.state = State::Failed;
                            return None;
                        }
                    }
                } else {
                    if !i.decoding.contains(&(w, h)) {
                        i.decoding.push((w, h));
                        self.decoding += 1;
                        let (tx, u, gen) = (self.tx.clone(), u.to_string(), self.gen);
                        let b = b.clone();
                        crate::pool::run(move || {
                            let bm = decode_sized(&b, w, h);
                            let _ = tx.send(Msg::Decoded { gen, url: u, w, h, bm });
                        });
                    }
                    // Meanwhile show whatever size is around.
                    let s = i.sizes.iter_mut().max_by_key(|s| s.w)?;
                    s.used = self.tick;
                    return Some(s.bm.clone());
                }
            }
            _ => return None,
        };
        let bm = Arc::new(bm);
        i.sizes.push(Sized { w, h, bm: bm.clone(), used: self.tick });
        Some(bm)
    }

    /// The current picture of a video at the size at which it is shown, and its real size.
    pub fn film_pixels(&mut self, n: NodeId) -> Option<(Arc<Bitmap>, (f32, f32))> {
        let f = self.film.get_mut(&n)?;
        f.read = Some(std::time::Instant::now());
        Some((f.newest()?.bm, f.size)).filter(|_| f.size.0 >= 1. && f.size.1 >= 1.)
    }
    /// Full-resolution pixels, for canvas drawing. Of pictures that move, the one that stands for them.
    pub fn full(&mut self, n: NodeId) -> Option<Arc<Bitmap>> {
        if let Some((b, _)) = self.canvas.get(&n) {
            return Some(b.clone());
        }
        if self.film.contains_key(&n) {
            let (b, (w, h)) = self.film_pixels(n)?;
            let same = (b.w, b.h) == (w as i32, h as i32);
            return Some(if same { b } else { Arc::new(image::resize(&b, w as i32, h as i32)) });
        }
        let (u, _) = self.of.get(&n)?.clone();
        let (w, h) = self.size_of(&u)?;
        let old = std::mem::replace(&mut self.sync, true);
        let r = self.get(&u, w as i32, h as i32);
        self.sync = old;
        r
    }

    /// The picture of an element as RGBA, as it is in the file: what `full` gives has lost some of the colours that one sees
    /// through. Nothing for what script may not read, and for drawings.
    pub fn plain(&mut self, n: NodeId, w: i32, h: i32) -> Option<Arc<Vec<u8>>> {
        let (u, _) = self.of.get(&n)?.clone();
        let Img { open: true, state: State::Ready(b, size), .. } = self.map.get(&u)? else { return None };
        if (size.0 as i32, size.1 as i32) != (w, h) {
            return None;
        }
        if let Some(p) = self.plain.iter_mut().find(|p| p.0 == u) {
            p.2 = self.tick;
            return Some(p.1.clone());
        }
        let r = Arc::new(plain_bytes(b).filter(|r| r.len() == w as usize * h as usize * 4)?);
        while !self.plain.is_empty() && self.plain.iter().map(|p| p.1.len()).sum::<usize>() + r.len() > BUDGET {
            self.plain.remove(0);
        }
        if r.len() <= BUDGET {
            self.plain.push((u, r.clone(), self.tick));
        }
        Some(r)
    }

    /// `by`: see `Entry::by` in `times.rs`.
    fn ask(&self, u: &Rc<str>, by: &'static str) {
        if !u.is_empty() && !self.map.contains_key(u) {
            let mut a = self.asked.borrow_mut();
            if !a.iter().any(|x| x.0 == *u) {
                a.push((u.clone(), by));
            }
        }
    }
}

impl Res for Images {
    fn natural(&self, n: NodeId) -> Option<(f32, f32)> {
        if let Some((_, s)) = self.canvas.get(&n) {
            return Some(*s);
        }
        if let Some(f) = self.film.get(&n).filter(|f| f.size.0 > 0.) {
            return Some(f.size);
        }
        let (u, k) = self.of.get(&n)?;
        self.size_of(u).map(|s| (s.0 / k, s.1 / k))
    }
    fn image(&self, url: &str) -> Option<(f32, f32)> {
        self.url_size(url)
    }
    fn broken(&self, n: NodeId) -> bool {
        self.of.get(&n).and_then(|(u, _)| self.map.get(u)).is_some_and(|i| matches!(i.state, State::Failed))
    }
    fn fills(&self, n: NodeId) -> bool {
        self.of.get(&n).is_some_and(|(u, _)| self.loose(u))
    }
    fn held(&self, n: NodeId) -> Option<Held> {
        self.held.get(&n).copied()
    }
    fn gone(&self, n: NodeId) -> bool {
        self.shut.contains(&n) || self.of.get(&n).and_then(|(u, _)| self.map.get(u)).is_some_and(|i| i.off)
    }
}

impl Pics for Images {
    fn node(&mut self, n: NodeId, w: i32, h: i32) -> Option<Arc<Bitmap>> {
        if let Some((b, _)) = self.canvas.get(&n) {
            return Some(b.clone());
        }
        let (u, k) = self.of.get(&n)?.clone();
        if w == 0 {
            // Natural-size probe: only the dimensions matter.
            let (w, h) = self.size_of(&u)?;
            return Some(Arc::new(Bitmap { w: (w / k).round().max(1.) as i32, h: (h / k).round().max(1.) as i32, px: vec![].into(), solid: false }));
        }
        self.get(&u, w, h)
    }
    fn film(&mut self, n: NodeId) -> Option<&mut super::media::Film> {
        self.film.get_mut(&n)
    }
    fn frame(&self, n: NodeId) -> Option<Arc<Bitmap>> {
        let b = self.frames.get(&n).filter(|b| b.w > 0)?;
        self.drawn.borrow_mut().insert(n, b.clone());
        Some(b.clone())
    }
    fn url(&mut self, url: &str, w: i32, h: i32) -> Option<Arc<Bitmap>> {
        let u = self.resolve(url);
        self.ask(&u, "css");
        self.get(&u, w, h)
    }
    fn image_size(&self, url: &str) -> Option<(f32, f32)> {
        self.ask(&self.resolve(url), "image");
        self.url_size(url)
    }
    fn url_size(&self, url: &str) -> Option<(f32, f32)> {
        let u = self.resolve(url);
        self.ask(&u, "css");
        self.size_of(&u)
    }
    fn sheet(&mut self, url: &str) -> Option<Box<SvgImage>> {
        let u = self.resolve(url);
        let web = Url::parse(&u).filter(|u| u.origin() == self.base.origin())?.is_http();
        self.ask(&u, "css");
        // `<base>` can call any site the page's own. On the web only what was found to be that is read into the page.
        let s = &mut self.map.get_mut(&u).filter(|i| i.open || !web)?.state;
        if !matches!(s, State::Svg(_)) {
            return None;
        }
        let State::Svg(b) = std::mem::replace(s, State::Loading) else { return None };
        Some(b)
    }
    fn done(&mut self, url: &str, s: Box<SvgImage>) {
        let u = self.resolve(url);
        if let Some(i) = self.map.get_mut(&u) {
            i.state = State::Svg(s);
        }
    }
    fn fills(&self, url: &str) -> bool {
        self.loose(&self.resolve(url))
    }
}

/// Parses `srcset` into (url, descriptor value, is width descriptor).
fn srcset(s: &str) -> Vec<(&str, f32, bool)> {
    let mut out = vec![];
    let mut r = s;
    loop {
        r = r.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if r.is_empty() {
            return out;
        }
        let e = r.find(|c: char| c.is_ascii_whitespace()).unwrap_or(r.len());
        let u = &r[..e];
        r = &r[e..];
        if u.ends_with(',') {
            out.push((u.trim_end_matches(','), 1., false));
            continue;
        }
        let e = r.find(',').unwrap_or(r.len());
        let d = r[..e].trim();
        r = &r[e..];
        let (v, w) = match d.strip_suffix('w') {
            Some(n) => (n.parse().unwrap_or(0.), true),
            None => (d.strip_suffix('x').and_then(|n| n.parse().ok()).unwrap_or(1.), false),
        };
        out.push((u, v, w));
    }
}

fn slot_width(sizes: Option<&str>, env: &Env) -> f32 {
    let cx = cx_for(&Style::default(), 16., env.vw, env.vh, env.dark);
    for q in split_comma(&tokenize(sizes.unwrap_or("100vw"))) {
        let q = trim(q);
        let Some((l, cond)) = q.split_last() else { continue };
        if trim(cond).is_empty() || media::matches(cond, env) {
            if let Some(v) = length_px(l, &cx) {
                return v.max(1.);
            }
        }
    }
    env.vw
}

/// `src` takes part if it is given and there is nothing else for a normal screen.
fn from_set<'a>(d: &'a Dom, n: NodeId, sizes: Option<&'a str>, src: Option<&'a str>, env: &Env) -> Option<(&'a str, f32)> {
    choose(d.attr(n, "srcset")?, d.attr(n, "sizes").or(sizes), src, env)
}
/// The picture that a link asks for in advance if there are several.
pub fn ahead(set: &str, sizes: Option<&str>, src: Option<&str>, env: &Env) -> Option<String> {
    choose(set, sizes, src, env).map(|p| p.0.trim().to_string())
}
fn choose<'a>(set: &'a str, sizes: Option<&'a str>, src: Option<&'a str>, env: &Env) -> Option<(&'a str, f32)> {
    let mut c = srcset(set);
    if let Some(u) = src.map(|u| u.trim()).filter(|u| !u.is_empty() && !c.is_empty() && c.iter().all(|x| !x.2 && x.1 != 1.)) {
        c.push((u, 1., false));
    }
    let sw = slot_width(sizes, env);
    for x in c.iter_mut() {
        if x.2 {
            x.1 /= sw;
        }
    }
    c.retain(|x| x.1 > 0.);
    c.sort_by(|a, b| a.1.total_cmp(&b.1));
    c.iter().find(|x| x.1 >= env.dpr - 0.05).or(c.last()).map(|x| (x.0, x.1))
}

/// What an `<object>` or `<embed>` shows instead of what is written in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Held {
    Picture,
    Page,
}
/// What one is to show, and from where. By its type, or else by what the address ends in; what nobody can show
/// here, like the programs of old, leaves what is written inside.
pub fn held(d: &Dom, n: NodeId) -> Option<(Held, String)> {
    let u = d.attr(n, if d.tag(n) == "object" { "data" } else { "src" })?.trim();
    let mime = d.attr(n, "type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let low = u.to_ascii_lowercase();
    let path = low.split(['?', '#']).next().unwrap_or("");
    // Without the name of the server, which has dots of its own.
    let path = path.split_once("//").map_or(path, |r| r.1.split_once('/').map_or("", |p| p.1));
    let end = path.rsplit('/').next().and_then(|name| name.rsplit_once('.')).map_or("", |e| e.1);
    let of = |m: &str| match m {
        m if m.starts_with("image/") => crate::css::values::shows(m).then_some(Held::Picture),
        "text/html" | "text/plain" | "text/xml" | "application/xml" | "application/xhtml+xml" => Some(Held::Page),
        _ => None,
    };
    let k = match (mime.as_str(), low.strip_prefix("data:")) {
        _ if u.is_empty() => None,
        ("", Some(rest)) => of(rest.split([',', ';']).next().unwrap_or("")),
        ("", None) => match end {
            "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => Some(Held::Picture),
            "" | "htm" | "html" | "xhtml" | "php" | "asp" | "aspx" | "jsp" | "cgi" | "txt" | "xml" => Some(Held::Page),
            _ => None,
        },
        (m, _) => of(m),
    };
    k.map(|k| (k, u.to_string()))
}

/// Chooses the resource an image-like element should show.
pub fn pick(d: &Dom, n: NodeId, env: &Env) -> Option<(String, f32)> {
    let some = |u: &str, k: f32| (!u.trim().is_empty()).then(|| (u.trim().to_string(), k));
    match d.tag(n) {
        "video" => return some(d.attr(n, "poster")?, 1.),
        "input" => return some(d.attr(n, "src").filter(|_| d.attr(n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("image")))?, 1.),
        "object" | "embed" => return held(d, n).filter(|h| h.0 == Held::Picture).map(|h| (h.1, 1.)),
        "img" => {}
        _ => return None,
    }
    let p = d.n(n).parent;
    if d.is_html(p, "picture") {
        for s in d.children(p) {
            if s == n {
                break;
            }
            if d.tag(s) != "source" || !d.attr(s, "media").is_none_or(|m| media::matches(&tokenize(m), env)) {
                continue;
            }
            if !d.attr(s, "type").is_none_or(crate::css::values::shows) {
                continue;
            }
            if let Some((u, k)) = from_set(d, s, d.attr(n, "sizes"), None, env) {
                return some(u, k);
            }
        }
    }
    if let Some((u, k)) = from_set(d, n, None, d.attr(n, "src"), env) {
        return some(u, k);
    }
    some(d.attr(n, "src")?, 1.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn which_picture() {
        let d = crate::html::parse_document("<!doctype html><body><img crossorigin><img src=a srcset='b 2x'><img crossorigin=use-credentials>".to_string());
        let l: Vec<NodeId> = d.children(d.body()).collect();
        let im = Images::new(Url::parse("http://a.test/").unwrap(), std::sync::mpsc::channel().0, 1);
        let key = |i: usize, u: &str| im.key(&d, l[i], u).to_string();
        // With `crossorigin` the answer can be another one, so what came without it does not do.
        let all = [key(0, "http://b.test/p"), key(1, "http://b.test/p"), key(2, "http://b.test/p"), key(0, "data:,")];
        assert_eq!(all, ["http://b.test/p\u{1}a", "http://b.test/p", "http://b.test/p\u{1}c", "data:,"]);
        // A page cannot write the mark itself.
        assert_eq!([key(1, "http://b.test/p\u{1}c"), key(0, "http://b.test/p\u{1}c")], ["http://b.test/p%01c", "http://b.test/p%01c\u{1}a"]);
        let on = |dpr| pick(&d, l[1], &Env { vw: 300., vh: 150., dpr, dark: false, reduced_motion: true }).unwrap().0;
        assert_eq!([on(1.), on(2.)], ["a", "b"]);
    }
    /// A letter typed into a frame changes few pixels; the painter must notice it all the same.
    #[test]
    fn changed_frames_are_noticed() {
        use crate::gfx::canvas::Paint;
        use crate::gfx::Mat;
        use crate::page::{Frame, Part};
        let mut im = Images::new(Url::parse("http://a.test/").unwrap(), std::sync::mpsc::channel().0, 1);
        im.frames.insert(5, Arc::new(Bitmap::new(400, 300)));
        let key = |im: &Images| Paint::Image { bm: im.frame(5).unwrap(), inv: Mat::ID, repeat: (false, false), smooth: false, alpha: 256 }.hash((0, 0));
        let mut last = key(&im);
        for i in 0..50 {
            // Up to three changes between two drawings.
            for j in 0..i % 3 + 1 {
                let bm = Arc::new(Bitmap { w: 2, h: 2, px: vec![i + j; 4].into(), solid: false });
                let f = Frame { size: (400, 300), full: false, moved: None, parts: vec![Part { x: 7, y: 9, bm }], hole: None, over: vec![], dim: 0., film: None };
                f.apply(im.frames.get_mut(&5).unwrap());
            }
            let now = key(&im);
            assert_ne!(last, now, "change {i}");
            assert_eq!(now, key(&im));
            last = now;
        }
    }
    #[test]
    fn what_objects_hold() {
        let of = |h: &str| {
            let d = crate::html::parse_document(format!("<!doctype html><body>{h}"));
            held(&d, d.children(d.body()).next().unwrap()).map(|h| h.0)
        };
        let (pic, page) = (Some(Held::Picture), Some(Held::Page));
        assert_eq!([of("<object data=a/logo.SVG?v=1.2>"), of("<object data=x type=image/png>"), of("<embed src='data:image/svg+xml,<svg>'>")], [pic; 3]);
        assert_eq!([of("<object data=https://a.test>"), of("<object data=https://a.test/b.c/embed/x>"), of("<embed src=x.html>"), of("<object data=a.b type='text/html; charset=x'>")], [page; 4]);
        assert_eq!([of("<object>"), of("<object data=''>"), of("<embed src=x.swf>"), of("<object data=x.pdf>"), of("<object data=x type=application/x-shockwave-flash>"), of("<object data=x.png type=image/tiff>")], [None; 6]);
    }
    #[test]
    fn source_selection() {
        let env = Env { vw: 1000., vh: 800., dpr: 1., dark: false, reduced_motion: false };
        let pick1 = |h: &str| {
            let d = crate::html::parse_document(h.into());
            let mut n = d.root;
            while d.tag(n) != "img" {
                n = d.next_in(n, d.root);
            }
            pick(&d, n, &env)
        };
        assert_eq!(pick1("<img src=a srcset='b 200w, c,d 600w, e 1200w' sizes='(min-width: 900px) 50vw, 100vw'>"), Some(("c,d".into(), 1.2)));
        assert_eq!(pick1("<img src=a srcset='b 1x, c 2x'>").unwrap().0, "b");
        assert_eq!(pick1("<picture><source type=image/avif srcset=x><source media='(max-width: 10px)' srcset=y><source srcset=z type=image/webp><img src=a></picture>").unwrap().0, "z");
    }
}
