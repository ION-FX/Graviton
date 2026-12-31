//! `<video>` and `<audio>`: connects the elements with their players, fills the buffers of media
//! sources, and paints the control bar.
use super::doc::Doc;
use super::host::Host;
use super::js::call;
use super::rest::{FILM, HEARD, PLAYS};
use super::{Msg, Out};
use crate::css::values::Rgba;
use crate::dom::NodeId;
use crate::gfx::font::Fonts;
use crate::gfx::shape::{first_strong, places};
use crate::gfx::*;
use crate::media::player::{self, Answer, Ev, Fetch, Got, Peek, Player, Shown};
use crate::media::*;
use crate::net::csp::{self, Dir, Trust};
use crate::net::times::Note;
use crate::net::url::Url;
use crate::net::{self, Kind, Request, Use};
use rquickjs::Ctx;
/// Reads exactly `b` from a file at offset `at`, without moving its cursor.
fn read_exact_at(f: &std::fs::File, b: &mut [u8], at: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_exact_at(f, b, at);
    #[cfg(windows)]
    {
        let (mut b, mut at) = (b, at);
        while !b.is_empty() {
            let n = std::os::windows::fs::FileExt::seek_read(f, b, at)?;
            if n == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            b = &mut b[n..];
            at += n as u64;
        }
        Ok(())
    }
}
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Elem {
    pub player: Player,
    /// Events of players that are gone must not reach the next one.
    no: u32,
    bufs: Vec<Src>,
    /// Pictures come from another site that has not allowed reading them.
    pub foreign: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    was_in: bool,
}
impl Drop for Elem {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A `SourceBuffer`.
struct Src {
    id: u32,
    parser: Parser,
    tracks: Vec<Arc<Track>>,
    dur: Option<Us>,
    video: bool,
    audio: bool,
    /// Start of the next group of frames in the mode that ignores their times.
    group: Us,
    shift: Option<Us>,
    /// The latest frame of sound and of pictures: when it is decoded and how long it lasts.
    last: [Option<(Us, Us)>; 2],
}
enum Parser {
    Mp4(mp4::Parser),
    WebM(webm::Parser),
}
impl Parser {
    fn new(of: Container) -> Option<Parser> {
        match of {
            Container::Mp4 => Some(Parser::Mp4(Default::default())),
            Container::WebM => Some(Parser::WebM(Default::default())),
            _ => None,
        }
    }
}

/// Encoded data that a media source may hold.
const QUOTA_VIDEO: usize = 32 << 20;
const QUOTA_AUDIO: usize = 4 << 20;

/// What a video element shows, for painting and layout.
#[derive(Default)]
pub struct Film {
    /// The number of the player, and where its pictures are.
    pub no: u32,
    pub from: Option<Peek>,
    /// There has been a picture.
    had: bool,
    /// Size of the video; 0 before it is known.
    pub size: (f32, f32),
    /// Replaces the poster.
    pub show: bool,
    /// The size in device pixels at which it was painted last, and whether it was.
    pub want: (i32, i32),
    pub seen: bool,
    /// The picture that was just painted, and the size of the one in the last frame.
    pub drawn: Option<Arc<Bitmap>>,
    pub dims: Option<(i32, i32)>,
    pub msg: Option<&'static str>,
    pub bar: Bar,
    /// When script read its pixels.
    pub read: Option<Instant>,
}
impl Film {
    pub fn newest(&self) -> Option<Shown> {
        self.from.as_ref()?.shown()
    }
}
#[derive(Default, Clone)]
pub struct Bar {
    pub now: Us,
    pub dur: Option<Us>,
    pub until: Us,
    pub playing: bool,
    pub muted: bool,
    /// It fills the screen.
    pub full: bool,
}

fn secs(t: Us) -> f64 {
    t as f64 / 1e6
}
/// Seconds from script. Infinity is the end of time.
pub fn micros(t: f64) -> Us {
    if t.is_nan() { 0 } else { (t * 1e6).clamp(-4e15, 4e15).round() as Us }
}

/// How the player gets the bytes at an address. `cors`: the element has `crossorigin`, and `include`
/// if that says `use-credentials`.
fn fetcher(d: &Doc, url: &Url, cors: bool, include: bool, stop: &Arc<AtomicBool>, foreign: &Arc<AtomicBool>, trust: Trust, by: &'static str) -> Result<Fetch, String> {
    match url.scheme.as_str() {
        "blob" => {
            let b = d.held(url).ok_or("The address does not exist any more.")?.0;
            if !b.on_disk() {
                return Ok(player::whole(b.whole().map_err(|e| e.to_string())?));
            }
            let n = b.len();
            Ok(Box::new(move |from, to, answer| {
                let b = b.clone();
                crate::pool::run(move || {
                    let mut v = vec![];
                    answer(b.read(from, to.min(n).saturating_sub(from) as usize, &mut v).map(|()| Got { at: from, data: Arc::new(v), total: Some(n) }).map_err(|e| e.to_string()));
                });
            }))
        }
        "data" => {
            let r = net::net().fetch_blocking(Request::get(url.clone(), Kind::Media, None))?;
            Ok(player::whole(r.body))
        }
        "file" if d.url.scheme == "file" => {
            let path = String::from_utf8_lossy(&net::url::percent_decode(&url.path)).into_owned();
            let f = crate::shell::helper::open(&path).map_err(|e| format!("{path}: {e}"))?;
            let n = f.metadata().map_err(|e| e.to_string())?.len();
            let f = Arc::new(f);
            Ok(Box::new(move |a, b, answer| {
                let f = f.clone();
                crate::pool::run(move || {
                    let mut v = vec![0; b.min(n).saturating_sub(a) as usize];
                    answer(read_exact_at(&f, &mut v, a).map(|()| Got { at: a, data: Arc::new(v), total: Some(n) }).map_err(|e| e.to_string()));
                });
            }))
        }
        "http" | "https" | crate::ext::store::SCHEME => {
            let (url, from, stop, foreign) = (url.clone(), d.site(), stop.clone(), foreign.clone());
            // With `crossorigin` cookies go to the page's own site only, unless it says `use-credentials`:
            // then `*` is no leave, as for pictures and `fetch`.
            let cookies = !cors || include || super::fetch::same(&from, &url);
            // The origin that the first part came from.
            let first: Arc<std::sync::OnceLock<String>> = Arc::default();
            // All of it counts as one in `performance`, which is there as soon as the first part is.
            let note = std::sync::Mutex::new(Some(Note { to: d.tally.clone(), by, held: false }));
            // Each part can be sent on elsewhere, but the page hears only once that it may not be from there.
            let (guard, live, told) = (d.guard(Dir::Media, trust), d.csp.clone(), Arc::new(AtomicBool::new(false)));
            let seat = d.seat.clone();
            Ok(Box::new(move |a, b, answer: Answer| {
                let mut r = Request::get(url.clone(), Kind::Media, Some(from.clone()));
                r.headers = vec![("Range".into(), format!("bytes={a}-{}", b - 1)), ("Accept-Encoding".into(), "identity".into())];
                (r.cors, r.credentials, r.always, r.cancel) = (cors, cookies, include, Some(stop.clone()));
                r.role = if by == "audio" { Use::Audio } else { Use::None };
                (r.guard, r.note) = (guard.clone(), note.lock().unwrap().take());
                r.by = seat.as_ref().and_then(|s| s.by(&r));
                let (from, foreign, first) = (from.clone(), foreign.clone(), first.clone());
                let (guard, live, told, asked) = (guard.clone(), live.clone(), told.clone(), csp::told_as(&url));
                net::net().fetch(r, move |r| {
                    if let Some(g) = guard {
                        let l = g.end(&r, super::serve::led);
                        if !l.is_empty() && !told.swap(true, Ordering::Relaxed) {
                            live.tell(g.rules.clone(), l, asked);
                        }
                    }
                    // The address can lead to another site.
                    if r.as_ref().is_ok_and(|r| !super::serve::open(r).unwrap_or_else(|| super::fetch::same(&from, &r.url))) {
                        if !cors {
                            foreign.store(true, Ordering::Relaxed);
                        } else if r.as_ref().is_ok_and(|r| !super::fetch::allowed(r, &from.origin(), include)) {
                            return answer(Err("The other site does not allow it.".into()));
                        }
                    }
                    // Without leave all of it has to come from one place, as in other browsers: put together
                    // from the answers of several, it would tell a page how long those of another site are.
                    if !cors && r.as_ref().is_ok_and(|r| *first.get_or_init(|| r.url.origin()) != r.url.origin()) {
                        return answer(Err("The parts come from different sites.".into()));
                    }
                    answer(r.and_then(|r| part(r, a)))
                });
            }))
        }
        s => Err(format!("Media cannot be loaded from {s}: addresses.")),
    }
}
fn part(r: net::Response, a: u64) -> Result<Got, String> {
    match r.status {
        206 => {
            // bytes 0-1023/146515
            let v = r.header("content-range").unwrap_or("");
            let (range, total) = v.trim_start_matches("bytes").trim().split_once('/').unwrap_or((v, ""));
            let at = range.split('-').next().and_then(|s| s.trim().parse().ok()).unwrap_or(a);
            if at != a {
                return Err("The server sent another part than the one asked for.".into());
            }
            Ok(Got { at, total: total.trim().parse().ok(), data: r.body })
        }
        200 => Ok(Got { at: 0, total: Some(r.body.len() as u64), data: r.body }),
        s => Err(format!("The server answered with status {s}.")),
    }
}

/// Starts a player. Without an address, the data comes from a media source.
pub fn open(h: &Host, n: NodeId, url: &str, cors: bool) -> Result<(), String> {
    let stop = Arc::new(AtomicBool::new(false));
    let mut d = h.doc.borrow_mut();
    let foreign = Arc::new(AtomicBool::new(false));
    let fetch = if url.is_empty() {
        None
    } else {
        let mut u = d.resolve(url).ok_or("The address is not valid.")?;
        if d.csp.get().upgrades() {
            u = csp::safer(&u);
        }
        let t = Trust { free: super::bind::world() != 0, ..Default::default() };
        if !d.may_load(Dir::Media, &u, &t) {
            return Err(csp::error(&[]));
        }
        foreign.store(u.is_http() && u.origin() != d.site().origin() && !cors, Ordering::Relaxed);
        let include = cors && d.d.attr(n, "crossorigin").is_some_and(|c| c.eq_ignore_ascii_case("use-credentials"));
        Some(fetcher(&d, &u, cors, include, &stop, &foreign, t, d.d.tag(n))?)
    };
    drop(d);
    put(h, n, stop, foreign, |show, tell| Player::new(fetch, show, tell))
}
/// Shows what comes as it happens, or goes on with other tracks.
pub fn live(h: &Host, n: NodeId, taps: Vec<Arc<player::live::Tap>>) -> Result<(), String> {
    if with(h, n, |e| e.player.with(|s| s.taps = taps.clone())).is_some() {
        return Ok(());
    }
    put(h, n, Default::default(), Default::default(), |show, tell| Player::live(taps, show, tell))
}
fn put(h: &Host, n: NodeId, stop: Arc<AtomicBool>, foreign: Arc<AtomicBool>, make: impl FnOnce(player::Show, Box<dyn Fn(Ev) + Send + Sync>) -> Option<Player>) -> Result<(), String> {
    static NO: AtomicU32 = AtomicU32::new(1);
    let no = NO.fetch_add(1, Ordering::Relaxed);
    let mut d = h.doc.borrow_mut();
    let (tx, gen, stage) = (d.tx.clone(), d.gen, d.stage.clone());
    let show = Box::new(move |new: &Shown| stage.show(no, new));
    let player = make(show, Box::new(move |ev| _ = tx.send(Msg::Media { gen, node: n, no, ev }))).ok_or("No thread could be started.")?;
    d.imgs.film.insert(n, Film { no, from: Some(player.peek()), ..Default::default() });
    drop(d);
    h.s.borrow_mut().players.insert(n, Elem { player, no, bufs: vec![], foreign, stop, was_in: false });
    Ok(())
}
pub fn close(h: &Host, n: NodeId) {
    h.s.borrow_mut().players.remove(&n);
    let mut d = h.doc.borrow_mut();
    if d.imgs.film.remove(&n).is_some() {
        d.d.lay(n, crate::dom::BUILD);
    }
}
fn with<T>(h: &Host, n: NodeId, f: impl FnOnce(&mut Elem) -> T) -> Option<T> {
    h.s.borrow_mut().players.get_mut(&n).map(f)
}

/// Says in the element's box what is missing, if nothing can be decoded here.
pub fn complain(h: &Host, n: NodeId) {
    if !av::any() {
        let mut d = h.doc.borrow_mut();
        d.imgs.film.entry(n).or_default().msg = Some(av::MISSING);
        d.need_paint = true;
    }
}

/// Something a player has to say. Returns what script should hear.
pub fn event(cx: &Ctx, h: &Host, n: NodeId, no: u32, ev: Ev) {
    if with(h, n, |e| e.no) != Some(no) {
        return;
    }
    // What was sent before the latest jump is not true any more.
    if with(h, n, |e| { let s = e.player.lock(); matches!(ev, Ev::Seeked(_)) && s.seeking() || ev == Ev::Ended && !s.ended() }) == Some(true) {
        return;
    }
    let say = |what: &str, v: f64, text: &str| {
        call::<_, ()>(cx, h, "mediaEvent", (n, what, v, text));
    };
    match ev {
        Ev::Frame => {
            let (f, (natural, watch)) = with(h, n, |e| (e.player.frame(), { let s = e.player.lock(); (s.natural, s.watch) })).unwrap();
            let Some(Shown { bm, pts, .. }) = f else { return };
            let changed = {
                let mut d = h.doc.borrow_mut();
                let d = &mut *d;
                let Some(f) = d.imgs.film.get_mut(&n) else { return };
                let size = (natural.0 as f32, natural.1 as f32);
                let changed = f.size != size;
                if changed || !std::mem::replace(&mut f.had, true) && f.show {
                    d.d.lay(n, crate::dom::BUILD);
                }
                f.size = size;
                // Only with the same measures can it take the place of the one before.
                let same = f.seen && f.dims == Some((bm.w, bm.h));
                if f.show && same { d.need_film = true } else { d.need_paint |= f.show }
                changed
            };
            if changed {
                say("size", 0., "");
            }
            if watch {
                say("frame", secs(pts), "");
            }
        }
        Ev::Known => {
            let size = with(h, n, |e| e.player.lock().natural).unwrap();
            {
                let mut d = h.doc.borrow_mut();
                if let Some(f) = d.imgs.film.get_mut(&n) {
                    f.size = (size.0 as f32, size.1 as f32);
                }
                d.d.lay(n, crate::dom::BUILD);
            }
            say("known", 0., "");
        }
        // What went wrong with the media of another site that has not allowed reading it would tell
        // script how that site answered: it only hears that it failed, the rest is for the console.
        Ev::Failed(e) if with(h, n, |p| p.foreign.load(Ordering::Relaxed)) == Some(true) => {
            h.log("warn", format!("Media: {e}"));
            say("failed", 0., "The media of another site failed: network or data error.");
        }
        Ev::Failed(e) => say("failed", 0., &e),
        Ev::Warn(e) => h.log("warn", e),
        Ev::Ready(r) => say("ready", r as f64, ""),
        Ev::Time => say("time", 0., ""),
        Ev::Progress => say("progress", 0., ""),
        Ev::Seeked(r) => say("seeked", r as f64, ""),
        Ev::Ended => say("ended", 0., ""),
    }
    bar_changed(h, n);
}

/// Takes over what the bar of an element shows.
fn bar_changed(h: &Host, n: NodeId) {
    let mut d = h.doc.borrow_mut();
    if d.d.attr(n, "controls").is_none() {
        return;
    }
    let bar = with(h, n, |e| {
        e.player.with(|s| {
            let now = s.now();
            Bar { now, dur: s.dur, until: s.ranges().iter().find(|r| r.0 <= now + SEC / 10 && now <= r.1).map_or(0, |r| r.1), playing: s.playing(), muted: s.silent(), full: false }
        })
    });
    if let (Some(b), Some(f)) = (bar, d.imgs.film.get_mut(&n)) {
        f.bar = b;
        d.need_paint = true;
    }
}

/// Tells players whether anyone can see them. Returns elements that have left the document.
pub fn look(h: &Host, visible: bool) -> Vec<NodeId> {
    let mut s = h.s.borrow_mut();
    if s.players.is_empty() {
        return vec![];
    }
    let d = h.doc.borrow();
    let mut gone = vec![];
    for (n, e) in s.players.iter_mut() {
        let is_in = d.d.connected(*n);
        if e.was_in && !is_in {
            gone.push(*n);
        }
        e.was_in = is_in;
        let Some(f) = d.imgs.film.get(n) else { continue };
        let read = f.read.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        // Until something has been painted, nobody knows.
        let on = visible && (!is_in || f.seen || read || !d.painted);
        e.player.view(on, if f.seen { f.want } else { (0, 0) });
    }
    gone
}

// ---------------------------------------------------------------- media sources

pub fn add_buffer(h: &Host, n: NodeId, id: u32, ty: &str) -> bool {
    let Some(m) = mime(ty) else { return false };
    let Some(parser) = Parser::new(m.of) else { return false };
    let has = |v: bool| m.codecs.iter().flatten().any(|c| c.video() == v);
    // Without a list of codecs, the type has to do.
    let (video, audio) = if m.codecs.is_empty() { (!m.audio_only, m.audio_only) } else { (has(true), has(false)) };
    with(h, n, |e| {
        if e.bufs.iter().any(|b| b.video && video || b.audio && audio) {
            return false;
        }
        e.bufs.push(Src { id, parser, tracks: vec![], dur: None, video, audio, group: 0, shift: None, last: [None; 2] });
        true
    })
    .unwrap_or(false)
}
fn buffer<T>(h: &Host, n: NodeId, id: u32, f: impl FnOnce(&mut Src, &mut player::State) -> T) -> Option<T> {
    with(h, n, |e| {
        let b = e.bufs.iter_mut().find(|b| b.id == id)?;
        Some(e.player.with(|s| f(b, s)))
    })
    .flatten()
}
fn publish(h: &Host, n: NodeId) {
    with(h, n, |e| {
        // Playing starts when all buffers know what they hold.
        if e.bufs.iter().all(|b| !b.tracks.is_empty()) {
            let t: Vec<_> = e.bufs.iter().flat_map(|b| b.tracks.iter().cloned()).collect();
            e.player.with(|s| s.tracks = t);
        }
    });
}
pub fn drop_buffer(h: &Host, n: NodeId, id: u32) {
    buffer(h, n, id, |b, s| {
        if b.video {
            s.video = Default::default();
        }
        if b.audio {
            s.audio = Default::default();
        }
    });
    with(h, n, |e| e.bufs.retain(|b| b.id != id));
    publish(h, n);
}
pub fn change_type(h: &Host, n: NodeId, id: u32, ty: &str) -> bool {
    let Some(p) = mime(ty).and_then(|m| Parser::new(m.of)) else { return false };
    buffer(h, n, id, |b, _| b.parser = p).is_some()
}
/// Whether `len` more bytes fit, after throwing away what has been played.
pub fn room(h: &Host, n: NodeId, id: u32, len: usize) -> bool {
    buffer(h, n, id, |b, s| {
        let now = s.now();
        let (v, a) = (QUOTA_VIDEO.saturating_sub(len), QUOTA_AUDIO.saturating_sub(len));
        // A single large piece is taken if there is nothing else.
        (!b.video || s.video.evict(now, v) || s.video.is_empty()) && (!b.audio || b.video || s.audio.evict(now, a) || s.audio.is_empty())
    })
    .unwrap_or(true)
}

/// Settings of a `SourceBuffer` for an append.
pub struct Append {
    pub offset: Us,
    pub window: (Us, Us),
    /// Frames follow each other whatever their times say.
    pub sequence: bool,
}
/// Takes a piece of data apart. The error is a text for people.
pub fn append(h: &Host, n: NodeId, id: u32, data: &[u8], a: &Append) -> Result<(), String> {
    let r = buffer(h, n, id, |b, s| {
        let mut out = vec![];
        let r = match &mut b.parser {
            Parser::Mp4(p) => p.push(data, &mut out),
            Parser::WebM(p) => p.push(data, &mut out),
        };
        let mut new = false;
        for f in out {
            match f {
                Found::Init(t, d) => {
                    if let Some(t) = t.iter().find(|t| !av::plays(t.codec)) {
                        return Err(av::why_not(t.codec));
                    }
                    (b.video, b.audio) = (t.iter().any(|t| t.codec.video()), t.iter().any(|t| !t.codec.video()));
                    (b.tracks, b.dur, new) = (t, d, true);
                }
                Found::Packet(mut p) => {
                    let k = p.track.codec.video() as usize;
                    // What does not follow the frames before goes to the end of them.
                    if b.last[k].is_some_and(|(t, d)| p.dts < t || p.dts - t > (2 * d).max(buffer::GAP)) {
                        (b.shift, b.last) = (None, [None; 2]);
                    }
                    b.last[k] = Some((p.dts, p.dur));
                    let by = if a.sequence { *b.shift.get_or_insert(b.group - p.pts) } else { a.offset };
                    (p.pts, p.dts) = (p.pts + by, p.dts + by);
                    b.group = b.group.max(p.pts + p.dur);
                    let to = if p.track.codec.video() { &mut s.video } else { &mut s.audio };
                    to.add(p, a.window);
                }
            }
        }
        r.map(|()| new)
    });
    match r {
        Some(Ok(new)) => {
            if new {
                publish(h, n);
            }
            Ok(())
        }
        Some(Err(e)) => Err(e),
        None => Err("The media source is closed.".into()),
    }
}
/// The duration that the start of the data names; `None` if there was none yet.
pub fn told_duration(h: &Host, n: NodeId, id: u32) -> Option<f64> {
    buffer(h, n, id, |b, _| (!b.tracks.is_empty()).then(|| b.dur.filter(|d| *d > 0).map_or(f64::INFINITY, secs))).flatten()
}
/// What has been added to the times of the latest frames if they follow each other.
pub fn shift(h: &Host, n: NodeId, id: u32) -> Option<f64> {
    buffer(h, n, id, |b, _| b.shift.map(secs)).flatten()
}
/// `abort`: what comes next starts anew, at `group` if times are ignored.
pub fn reset(h: &Host, n: NodeId, id: u32, group: Option<Us>) {
    buffer(h, n, id, |b, s| {
        match &mut b.parser {
            Parser::Mp4(p) => p.restart(0),
            Parser::WebM(p) => p.restart(0),
        }
        (b.shift, b.last) = (None, [None; 2]);
        b.group = group.unwrap_or(b.group);
        if b.video {
            s.video.cut();
        }
        if b.audio {
            s.audio.cut();
        }
    });
}
pub fn erase(h: &Host, n: NodeId, id: u32, from: Us, to: Us) {
    buffer(h, n, id, |b, s| {
        if b.video {
            s.video.erase(from, to);
        }
        if b.audio {
            s.audio.erase(from, to);
        }
    });
}
fn flat(v: Vec<(Us, Us)>) -> Vec<f64> {
    v.into_iter().flat_map(|r| [secs(r.0.max(0)), secs(r.1)]).collect()
}
pub fn buffered(h: &Host, n: NodeId, id: u32) -> Vec<f64> {
    buffer(h, n, id, |b, s| {
        flat(match (b.video, b.audio) {
            (true, true) => buffer::common(s.video.ranges(), s.audio.ranges()),
            (true, _) => s.video.ranges().to_vec(),
            _ => s.audio.ranges().to_vec(),
        })
    })
    .unwrap_or_default()
}

// ---------------------------------------------------------------- simple questions from script

pub fn command(h: &Host, n: NodeId, what: u32, v: f64) {
    with(h, n, |e| match what {
        0 => e.player.play(v != 0.),
        1 => e.player.seek(micros(v)),
        2 => e.player.sound(v as f32),
        3 => e.player.rate(v),
        4 => e.player.eager(),
        5 => e.player.with(|s| s.watch = v != 0.),
        6 => e.player.with(|s| s.dur = v.is_finite().then(|| micros(v))),
        7 => e.player.with(|s| s.whole = v != 0.),
        _ => {}
    });
    if what == 8 {
        let mut d = h.doc.borrow_mut();
        if let Some(f) = d.imgs.film.get_mut(&n) {
            f.show = v != 0.;
            d.need_paint = true;
            // The poster may have had another size.
            d.d.lay(n, crate::dom::BUILD);
        }
    }
    bar_changed(h, n);
}
/// Time, duration, width, height, pictures shown and dropped, whether everything is there, the
/// end of what is there, and whether there is a picture and sound.
pub fn state(h: &Host, n: NodeId) -> Vec<f64> {
    with(h, n, |e| {
        e.player.with(|s| {
            let end = s.end();
            vec![secs(s.now()), s.dur.map_or(f64::NAN, secs), s.natural.0 as f64, s.natural.1 as f64, s.shown as f64, s.dropped as f64, s.whole as u8 as f64, secs(end), s.has(true) as u8 as f64, s.has(false) as u8 as f64]
        })
    })
    .unwrap_or_default()
}
/// What plays on the page, as bits from `rest.rs`.
pub fn kinds(h: &Host) -> u8 {
    h.s.borrow().players.values().fold(0, |b, e| {
        let s = e.player.lock();
        let on = s.playing() && !s.ended();
        b | if on && !s.silent() && s.has(false) { HEARD } else { 0 } | if on { PLAYS } else { 0 } | if s.dur != Some(0) { FILM } else { 0 }
    }) | super::frames::media(h)
}
/// Whether something plays that can be heard, or seen where the page is right now.
pub fn watched(h: &Host) -> bool {
    let (s, d) = (h.s.borrow(), h.doc.borrow());
    s.players.iter().any(|(n, e)| {
        let seen = d.imgs.film.get(n).is_some_and(|f| f.seen);
        let s = e.player.lock();
        s.playing() && !s.ended() && (seen && s.shown > 0 || !s.silent() && s.has(false))
    })
}
pub fn now(h: &Host, n: NodeId) -> f64 {
    with(h, n, |e| secs(e.player.lock().now().max(0))).unwrap_or(0.)
}
pub fn ranges(h: &Host, n: NodeId) -> Vec<f64> {
    with(h, n, |e| flat(e.player.with(|s| s.ranges()))).unwrap_or_default()
}
/// 0: no, 1: perhaps, 2: probably.
pub fn can(ty: &str) -> u32 {
    let Some(m) = mime(ty) else { return 0 };
    if m.codecs.is_empty() {
        let c = match m.of {
            Container::Mp4 => if m.audio_only { Codec::Aac } else { Codec::H264 },
            Container::WebM => if m.audio_only { Codec::Opus } else { Codec::Vp9 },
            Container::Mp3 => Codec::Mp3,
            Container::Wav => Codec::Pcm(16),
        };
        return av::plays(c) as u32;
    }
    if player::can(&m) { 2 } else { 0 }
}
/// Set by the shell, see `avoidAv1` in its settings.
pub static AVOID_AV1: AtomicBool = AtomicBool::new(false);
/// Whether sites that stream should take another format, although this one could be played: they
/// compress AV1 the most.
pub fn avoid(ty: &str) -> bool {
    AVOID_AV1.load(Ordering::Relaxed) && av::plays(Codec::Vp9) && mime(ty).is_some_and(|m| m.codecs.iter().flatten().any(|c| *c == Codec::Av1))
}
/// Whether only a missing library keeps this from being played.
pub fn lack(ty: &str) -> bool {
    !av::any() && mime(ty).is_some_and(|m| m.codecs.iter().all(|c| c.is_ok()))
}
/// Tells the user once what to install. Players of pages only say that there is no format for them.
pub fn note(h: &Host) {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if !TOLD.swap(true, Ordering::Relaxed) {
        h.send(Out::Advise(av::missing()));
    }
}
/// Whether the type is supported and plays without stutter.
pub fn smooth(ty: &str, size: (f64, f64), fps: f64) -> (bool, bool) {
    let Some(mut m) = mime(ty).filter(|_| can(ty) > 0) else { return (false, false) };
    if size.0 > 0. {
        m.size = (size.0 as u32, size.1 as u32);
    }
    let v = m.codecs.iter().flatten().find(|c| c.video()).copied();
    (true, v.is_none_or(|c| player::smooth(&m, c, if fps > 0. { fps as f32 } else { m.fps })))
}

// ---------------------------------------------------------------- the control bar

/// Height of the bar, and of an `<audio>` element.
pub const BAR: f32 = 40.;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Play,
    Mute,
    Full,
    /// A place on the line, from 0 to 1.
    Line(f32),
}
/// How far along the line a point is.
pub fn along(r: &Rect, x: f32, audio: bool) -> f32 {
    let l = parts(r, audio).line;
    ((x - l.x) / l.w.max(1.)).clamp(0., 1.)
}
struct Parts {
    bar: Rect,
    play: Rect,
    line: Rect,
    time: f32,
    sound: Rect,
    full: Rect,
}
fn parts(r: &Rect, audio: bool) -> Parts {
    let h = BAR.min(r.h);
    let bar = Rect::new(r.x, r.bottom() - h, r.w, h);
    // Narrow boxes leave out the time, and then the button for the sound.
    let (time, sound) = (if r.w >= 260. { 92. } else { 0. }, if r.w >= 140. { h } else { 0. });
    let full = if !audio && r.w >= 180. { h } else { 0. };
    let x = bar.x + h + time;
    let end = bar.right() - full;
    Parts { bar, play: Rect::new(bar.x, bar.y, h, h), line: Rect::new(x + 6., bar.y, (end - sound - x - 14.).max(0.), h), time, sound: Rect::new(end - sound, bar.y, sound, h), full: Rect::new(end, bar.y, full, h) }
}
pub fn hit(r: &Rect, x: f32, y: f32, audio: bool) -> Option<Hit> {
    let p = parts(r, audio);
    if !p.bar.contains(x, y) {
        return None;
    }
    Some(if p.play.contains(x, y) {
        Hit::Play
    } else if p.sound.w > 0. && p.sound.contains(x, y) {
        Hit::Mute
    } else if p.full.w > 0. && p.full.contains(x, y) {
        Hit::Full
    } else {
        Hit::Line(along(r, x, audio))
    })
}

fn text(c: &mut Canvas, fonts: &mut Fonts, size: f32, s: &str, x: f32, base: f32, color: Rgba) -> f32 {
    let set = fonts.set(&sans(), 400, false, &Default::default(), false);
    let g = fonts.line(&set, size, s, first_strong(s) == Some(true));
    let mut p = Path::new();
    let w = places(&g, |_| 0., |q, dx, dy| {
        if let Some(f) = fonts.insts.get(q.face as usize) {
            p.extend(&f.outline(q.id, size).transform(&Mat::translate(x + dx, base + dy)));
        }
    });
    c.fill_path(&p, false, &Paint::color(color));
    w
}
fn sans() -> std::rc::Rc<[std::rc::Rc<str>]> {
    std::rc::Rc::new(["sans-serif".into()])
}
fn clock(t: Us) -> String {
    let s = (t / SEC).max(0);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn paint_bar(c: &mut Canvas, fonts: &mut Fonts, r: &Rect, b: &Bar, audio: bool) {
    let p = parts(r, audio);
    let (white, dim) = (Rgba::u8(255, 255, 255, 1.), Rgba::u8(255, 255, 255, 0.3));
    let round = if audio { [(8., 8.); 4] } else { [(0., 0.); 4] };
    c.fill_rrect(&p.bar, round, &Paint::color(if audio { Rgba::u8(45, 46, 54, 1.) } else { Rgba::u8(0, 0, 0, 0.6) }));
    let (x, y) = (p.play.x + p.play.w / 2., p.bar.y + p.bar.h / 2.);
    if b.playing {
        for dx in [-5., 1.5] {
            c.fill_rect(&Rect::new(x + dx, y - 6., 3.5, 12.), &Paint::color(white));
        }
    } else {
        let mut t = Path::new();
        t.move_to(x - 4.5, y - 7.);
        t.line_to(x + 7., y);
        t.line_to(x - 4.5, y + 7.);
        t.close();
        c.fill_path(&t, false, &Paint::color(white));
    }
    if p.time > 0. {
        let s = b.dur.map_or_else(|| clock(b.now), |d| format!("{} / {}", clock(b.now), clock(d)));
        text(c, fonts, 12., &s, p.play.right() + 2., y + 4., white);
    }
    if p.line.w > 0. {
        let l = Rect::new(p.line.x, y - 2., p.line.w, 4.);
        let of = |t: Us| b.dur.filter(|d| *d > 0).map_or(0., |d| (t as f64 / d as f64).clamp(0., 1.) as f32);
        let k = [(2., 2.); 4];
        c.fill_rrect(&l, k, &Paint::color(dim));
        c.fill_rrect(&Rect { w: l.w * of(b.until), ..l }, k, &Paint::color(dim));
        c.fill_rrect(&Rect { w: l.w * of(b.now), ..l }, k, &Paint::color(white));
        c.fill_rrect(&Rect::new(l.x + l.w * of(b.now) - 6., y - 6., 12., 12.), [(6., 6.); 4], &Paint::color(white));
    }
    if p.sound.w > 0. {
        let x = p.sound.x + p.sound.w / 2.;
        let mut s = Path::new();
        for (i, (dx, dy)) in [(-9., -3.), (-5., -3.), (0., -7.5), (0., 7.5), (-5., 3.), (-9., 3.)].into_iter().enumerate() {
            if i == 0 { s.move_to(x + dx, y + dy) } else { s.line_to(x + dx, y + dy) }
        }
        s.close();
        c.fill_path(&s, false, &Paint::color(white));
        if b.muted {
            let mut s = Path::new();
            for k in [1f32, -1.] {
                // Two thin bars that cross.
                for (i, (dx, dy)) in [(3., -3.7 * k), (3.8, -4.5 * k), (11.2, 2.9 * k), (10.4, 3.7 * k)].into_iter().enumerate() {
                    if i == 0 { s.move_to(x + dx, y + dy) } else { s.line_to(x + dx, y + dy) }
                }
                s.close();
            }
            c.fill_path(&s, false, &Paint::color(white));
        } else {
            c.fill_rrect(&Rect::new(x + 3., y - 3.5, 1.8, 7.), [(0.9, 0.9); 4], &Paint::color(white));
            c.fill_rrect(&Rect::new(x + 7., y - 6., 1.8, 12.), [(0.9, 0.9); 4], &Paint::color(white));
        }
    }
    if p.full.w > 0. {
        let x = p.full.x + p.full.w / 2.;
        // Four corners that point out, or in.
        let (far, near) = if b.full { (2.5, 7.5) } else { (7.5, 2.5) };
        for (i, j) in [(-1f32, -1f32), (1., -1.), (-1., 1.), (1., 1.)] {
            let span = |a: f32, b: f32, s: f32| if s < 0. { (-a.max(b), (a - b).abs()) } else { (a.min(b), (a - b).abs()) };
            let edge = |s: f32| if s < 0. { -far - 0.9 } else { far - 0.9 };
            let ((ax, aw), (ay, ah)) = (span(far, near, i), span(far, near, j));
            c.fill_rect(&Rect::new(x + ax, y + edge(j), aw, 1.8), &Paint::color(white));
            c.fill_rect(&Rect::new(x + edge(i), y + ay, 1.8, ah), &Paint::color(white));
        }
    }
}

/// A message in the middle of a dark box.
pub fn paint_message(c: &mut Canvas, fonts: &mut Fonts, r: &Rect, msg: &str) {
    c.save();
    c.clip_rect(r);
    c.fill_rect(r, &Paint::color(Rgba::u8(24, 24, 28, 1.)));
    let size = if r.w < 320. { 12. } else { 14. };
    let set = fonts.set(&sans(), 400, false, &Default::default(), false);
    let mut lines = vec![(String::new(), 0f32)];
    for w in msg.split(' ') {
        let l = lines.last_mut().unwrap();
        let next = if l.0.is_empty() { w.to_string() } else { format!("{} {w}", l.0) };
        let wide: f32 = fonts.line(&set, size, &next, false).iter().map(|g| g.adv).sum();
        if wide > r.w - 24. && !l.0.is_empty() {
            let one = fonts.line(&set, size, w, false).iter().map(|g| g.adv).sum();
            lines.push((w.to_string(), one));
        } else {
            *l = (next, wide);
        }
    }
    let step = size * 1.4;
    let mut y = r.y + (r.h - lines.len() as f32 * step) / 2. + size;
    for (s, w) in lines {
        text(c, fonts, size, &s, r.x + (r.w - w) / 2., y, Rgba::u8(225, 225, 230, 1.));
        y += step;
    }
    c.restore();
}
