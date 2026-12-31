//! Playback of one element: a thread that decodes, keeps sound and picture together and hands
//! finished pictures to the page.
pub mod live;

use super::av::{self, Decoder, Picture, Raw, Step};
use super::buffer::{Buffer, Key};
use super::file::{File, Into, Next};
use super::sound::Speaker;
use super::yuv::Work;
use super::*;
use crate::gfx::Bitmap;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What the page hears about.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    /// Tracks, size and duration are known.
    Known,
    /// How much of what comes next is there, as in `readyState`.
    Ready(u8),
    /// A new picture waits to be fetched.
    Frame,
    Time,
    Progress,
    /// With what `Ready` says.
    Seeked(u8),
    Ended,
    Failed(String),
    /// Something for the console.
    Warn(String),
}

/// A finished picture, its time, and when it should be on the screen.
#[derive(Clone)]
pub struct Shown {
    pub bm: Arc<Bitmap>,
    pub pts: Us,
    pub due: Instant,
}
/// Puts a picture on the screen at once if it can.
pub type Show = Box<dyn Fn(&Shown) -> bool + Send + Sync>;

/// Fetches bytes of a file: from, to, and whom to give them.
pub type Fetch = Box<dyn Fn(u64, u64, Answer) + Send>;
pub type Answer = Box<dyn FnOnce(Result<Got, String>) + Send>;
/// Position, bytes, and the size of the whole file.
pub struct Got {
    pub at: u64,
    pub data: Arc<Vec<u8>>,
    pub total: Option<u64>,
}

pub struct State {
    pub video: Buffer,
    pub audio: Buffer,
    pub tracks: Vec<Arc<Track>>,
    /// What it plays if that comes as it happens.
    pub taps: Vec<Arc<live::Tap>>,
    pub dur: Option<Us>,
    /// All data is there.
    pub whole: bool,
    /// A file has been read from this time on, up to these times for pictures and for sound. What is not there in
    /// between is not going to come.
    read: Option<(Us, [Us; 2])>,
    playing: bool,
    /// Plenty should be loaded in advance.
    pub eager: bool,
    rate: f64,
    volume: f32,
    seek: Option<Us>,
    seeking: bool,
    /// The picture can be seen, and how large it is in device pixels.
    visible: bool,
    size: (i32, i32),
    closed: bool,
    /// Media time at an instant, and whether it runs.
    clock: (Us, Instant, bool),
    ready: u8,
    frame: Option<Shown>,
    /// Script wants to hear about every picture.
    pub watch: bool,
    told: bool,
    pub shown: u32,
    pub dropped: u32,
    /// Size of the picture as it should look.
    pub natural: (u32, u32),
    inbox: Option<(u32, Result<Got, String>)>,
    /// Something was changed since the player last looked.
    news: bool,
    pub ended: bool,
}
impl State {
    pub fn now(&self) -> Us {
        let (t, at, runs) = self.clock;
        if runs { t + (at.elapsed().as_micros() as f64 * self.rate) as i64 } else { t }
    }
    pub fn has(&self, video: bool) -> bool {
        self.tracks.iter().any(|t| t.codec.video() == video)
    }
    /// The frame to start decoding with in order to show or hear `t`.
    fn start(&self, video: bool, t: Us) -> Option<Key> {
        let b = if video { &self.video } else { &self.audio };
        // In a file it can begin much later than the other one.
        b.start(t).or_else(|| b.first().filter(|f| self.read.is_some_and(|r| t >= r.0 && f.1 < r.1[!video as usize])).map(|f| f.0))
    }
    /// The end of what can be played from `t` on without a break.
    fn until(&mut self, t: Us) -> Option<Us> {
        let mut v = if self.has(true) { Some(self.video.until(t)) } else { None };
        let mut a = if self.has(false) { Some(self.audio.until(t)) } else { None };
        if let Some((_, to)) = self.read.filter(|r| t >= r.0) {
            if self.whole {
                return Some(self.end()).filter(|e| *e > t);
            }
            for (u, to) in [&mut v, &mut a].into_iter().zip(to) {
                *u = u.map(|u| u.max(Some(to).filter(|to| *to > t)));
            }
        }
        if !self.whole {
            return match (v, a) {
                (Some(v), Some(a)) => Some(v?.min(a?)),
                (v, a) => v.or(a)?,
            };
        }
        // One of them may be shorter than the other.
        let end = self.end();
        [v, a].into_iter().flatten().flatten().max().map(|m| if m + 2 * GRACE >= end { end } else { m })
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn ended(&self) -> bool {
        self.ended
    }
    /// A jump is not finished.
    pub fn seeking(&self) -> bool {
        self.seeking
    }
    pub fn silent(&self) -> bool {
        self.volume == 0.
    }
    pub fn end(&mut self) -> Us {
        self.video.end().max(self.audio.end())
    }
    pub fn ranges(&mut self) -> Vec<(Us, Us)> {
        let end = self.end();
        let whole = self.whole;
        // At the end, the longer one counts.
        let full = |r: &[(Us, Us)]| {
            let mut r = r.to_vec();
            if let Some(l) = r.last_mut().filter(|_| whole) {
                l.1 = end;
            }
            r
        };
        let r = match (self.has(true), self.has(false)) {
            (true, true) => buffer::common(&full(self.video.ranges()), &full(self.audio.ranges())),
            (true, _) => self.video.ranges().to_vec(),
            _ => self.audio.ranges().to_vec(),
        };
        r.into_iter().map(|r| (r.0.max(0), r.1)).collect()
    }
}
const GRACE: Us = 100_000;

struct Shared {
    m: Mutex<State>,
    wake: Condvar,
    show: Show,
    tell: Box<dyn Fn(Ev) + Send + Sync>,
}

/// Looks at the pictures of a player, even when that is gone.
pub struct Peek(Arc<Shared>);
impl Peek {
    pub fn shown(&self) -> Option<Shown> {
        self.0.m.lock().unwrap_or_else(|e| e.into_inner()).frame.clone()
    }
}

/// The page's side. Playback ends when it is dropped.
pub struct Player(Arc<Shared>);
impl Drop for Player {
    fn drop(&mut self) {
        self.lock().closed = true;
        self.0.wake.notify_one();
    }
}
impl Player {
    pub fn new(fetch: Option<Fetch>, show: Show, tell: Box<dyn Fn(Ev) + Send + Sync>) -> Option<Player> {
        Player::start(fetch, None, show, tell)
    }
    /// One that plays what comes as it happens.
    pub fn live(taps: Vec<Arc<live::Tap>>, show: Show, tell: Box<dyn Fn(Ev) + Send + Sync>) -> Option<Player> {
        Player::start(None, Some(taps), show, tell)
    }
    fn start(fetch: Option<Fetch>, taps: Option<Vec<Arc<live::Tap>>>, show: Show, tell: Box<dyn Fn(Ev) + Send + Sync>) -> Option<Player> {
        let is_live = taps.is_some();
        let st = State {
            video: Buffer::default(),
            audio: Buffer::default(),
            tracks: vec![],
            taps: taps.unwrap_or_default(),
            dur: None,
            whole: false,
            read: fetch.as_ref().map(|_| (0, [0; 2])),
            playing: false,
            eager: false,
            rate: 1.,
            volume: 1.,
            seek: None,
            seeking: false,
            visible: true,
            size: (0, 0),
            closed: false,
            clock: (0, Instant::now(), false),
            ready: 0,
            frame: None,
            watch: false,
            told: false,
            shown: 0,
            dropped: 0,
            natural: (0, 0),
            inbox: None,
            news: false,
            ended: false,
        };
        let s = Arc::new(Shared { m: Mutex::new(st), wake: Condvar::new(), show, tell });
        let t = s.clone();
        let run = move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| if is_live { live::Live::new(t.clone()).run() } else { Loop::new(t.clone(), fetch).run() }));
            if r.is_err() {
                (t.tell)(Ev::Failed("Playback has crashed.".into()));
            }
            drop(t);
            give_back();
        };
        std::thread::Builder::new().name("media".into()).stack_size(1 << 20).spawn(run).ok()?;
        Some(Player(s))
    }
    pub fn peek(&self) -> Peek {
        Peek(self.0.clone())
    }
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.m.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn change<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut s = self.lock();
        let r = f(&mut s);
        s.news = true;
        drop(s);
        self.0.wake.notify_one();
        r
    }
    pub fn play(&self, on: bool) {
        self.change(|s| {
            let t = s.now();
            (s.playing, s.ended) = (on, s.ended && !on);
            s.eager |= on;
            if !on {
                s.clock = (t, Instant::now(), false);
            }
        });
    }
    pub fn eager(&self) {
        self.change(|s| s.eager = true);
    }
    pub fn sound(&self, volume: f32) {
        self.change(|s| s.volume = volume);
    }
    pub fn rate(&self, r: f64) {
        self.change(|s| {
            s.clock = (s.now(), Instant::now(), s.clock.2);
            s.rate = r.clamp(0.0625, 16.);
        });
    }
    pub fn seek(&self, t: Us) {
        self.change(|s| {
            (s.seek, s.seeking, s.ended) = (Some(t.max(0)), true, false);
            s.clock = (t.max(0), Instant::now(), false);
        });
    }
    /// Where the picture is painted.
    pub fn view(&self, visible: bool, size: (i32, i32)) {
        let same = {
            let s = self.lock();
            s.visible == visible && (s.size == size || !visible)
        };
        if !same {
            self.change(|s| {
                s.visible = visible;
                if visible {
                    s.size = size;
                }
            });
        }
    }
    /// The latest picture, for somebody who was told about it.
    pub fn frame(&self) -> Option<Shown> {
        let mut s = self.lock();
        s.told = false;
        s.frame.clone()
    }
    /// Does something with the buffers, and has the player look at them.
    pub fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        self.change(f)
    }
}

// ---------------------------------------------------------------- pictures

/// Decoded pictures that wait may take this many bytes, but there are 3 to 8 of them.
const QUEUE: usize = 14 << 20;

/// What the thread that decodes pictures and the one that shows them share. One picture in a group
/// may take longer than it is shown, which must not hold up those that are ready.
#[derive(Default)]
struct Deck {
    /// Decoded pictures with the time until which each is shown.
    q: VecDeque<(Picture, Us)>,
    /// Pictures before this time are only needed for decoding.
    from: Us,
    drained: bool,
    /// Counts jumps: pictures from before one are not wanted any more.
    turn: u32,
    now: Us,
    /// There may be something to do.
    go: bool,
    over: bool,
    failed: Option<String>,
}
impl Deck {
    /// Whether the first picture that waits is the right one after a jump, not just one that is
    /// needed to decode it.
    fn good(&self) -> bool {
        self.q.len() > 1 || self.drained || self.q.front().is_some_and(|f| f.0.raw.pts() >= self.from)
    }
    fn full(&self) -> bool {
        let one = self.q.front().map_or(1, |f| f.0.raw.size().0 as usize * f.0.raw.size().1 as usize * 3 / 2);
        self.q.len() >= (QUEUE / one.max(1)).clamp(3, 8)
    }
}

#[derive(Default)]
struct Table {
    m: Mutex<Deck>,
    wake: Condvar,
}
impl Table {
    fn lock(&self) -> MutexGuard<'_, Deck> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Decodes pictures on a thread of its own.
struct Cook {
    s: Arc<Shared>,
    t: Arc<Table>,
    dec: Option<Decoder>,
    /// The packet that was decoded last.
    key: Option<Key>,
    turn: u32,
    /// There were no more packets, so the decoder is giving out what it still has.
    ending: bool,
    hurry: bool,
    broken: u32,
}
impl Cook {
    fn run(mut self) {
        loop {
            let mut d = self.t.lock();
            while !d.over && (!d.go || d.full() && d.turn == self.turn) {
                d = self.t.wake.wait(d).unwrap_or_else(|e| e.into_inner());
            }
            if d.over {
                return;
            }
            let anew = d.turn != self.turn;
            (self.turn, d.go) = (d.turn, false);
            let now = d.now;
            drop(d);
            if anew {
                (self.key, self.ending) = (None, false);
                if let Some(d) = &mut self.dec {
                    d.flush();
                }
            }
            match self.step(now) {
                Ok(more) => self.t.lock().go |= more,
                Err(e) => {
                    let mut d = self.t.lock();
                    (d.failed, d.over) = (Some(e), true);
                    drop(d);
                    return self.call();
                }
            }
        }
    }
    /// Has the player look at what is new.
    fn call(&self) {
        self.s.m.lock().unwrap_or_else(|e| e.into_inner()).news = true;
        self.s.wake.notify_one();
    }
    /// Changes the deck unless there has been a jump, and tells the player if it waits for that.
    fn put(&self, f: impl FnOnce(&mut Deck)) -> bool {
        let mut d = self.t.lock();
        if d.turn != self.turn {
            return false;
        }
        let was = d.good() && !d.q.is_empty();
        f(&mut d);
        let new = !was && d.good();
        drop(d);
        if new {
            self.call();
        }
        true
    }
    fn picture(&mut self, raw: Raw) -> Result<(), String> {
        let pts = raw.pts();
        let Some(p) = self.dec.as_mut().and_then(|d| d.picture(raw)) else { return Err("The video uses a colour format that Graviton does not know.".into()) };
        self.put(|d| {
            // The next picture ends this one.
            if let Some(l) = d.q.back_mut() {
                l.1 = pts;
            }
            d.q.push_back((p, pts + 40_000));
            if d.q.len() > 1 && (pts <= d.from || d.q[1].0.raw.pts() <= d.from) {
                d.q.pop_front();
            }
        });
        Ok(())
    }

    /// Takes finished pictures and decodes another packet. False if there is none.
    fn step(&mut self, now: Us) -> Result<bool, String> {
        loop {
            let d = self.t.lock();
            if d.full() || d.turn != self.turn {
                return Ok(true);
            }
            drop(d);
            let Some(d) = &mut self.dec else { break };
            match d.take() {
                Step::Frame(raw) => {
                    self.broken = 0;
                    self.picture(raw)?;
                }
                Step::Failed => {
                    self.broken += 1;
                    if self.broken > 200 {
                        return Err("The video cannot be decoded.".into());
                    }
                }
                Step::More => break,
                Step::End => {
                    if self.ending {
                        self.put(|d| d.drained = true);
                    }
                    break;
                }
            }
        }
        let mut from = self.t.lock().from;
        let mut st = self.s.m.lock().unwrap_or_else(|e| e.into_inner());
        if st.closed || st.seek.is_some() {
            return Ok(false);
        }
        let want = from.max(if self.key.is_some() { now } else { 0 });
        let mut next = match &self.key {
            None => st.start(true, want).and_then(|k| Some((k, st.video.get(&k)?))),
            Some(k) => st.video.after(k),
        };
        if let (Some((k, p)), Some(old)) = (next.clone(), self.key) {
            // A gap ends in a stop, not in a jump.
            if st.video.until(p.pts).is_none() || p.pts > now + 20 * SEC {
                next = None;
            } else if k.1 != old.1 && !p.key {
                // Someone has put another version here, which has to be started properly.
                let n = st.video.start(p.pts);
                next = n.and_then(|k| Some((k, st.video.get(&k)?)));
                from = from.max(p.pts);
            } else if now - p.pts > SEC {
                // Far behind: go on closer to where the sound is.
                if let Some(n) = st.video.skip_to(&k, now) {
                    st.dropped += 1;
                    next = st.video.get(&n).map(|p| (n, p));
                    from = from.max(now);
                }
            }
        }
        let whole = st.whole;
        drop(st);
        let Some((k, p)) = next else {
            if whole && self.key.is_some() && !self.ending {
                if let Some(d) = &mut self.dec {
                    self.ending = true;
                    d.send(None);
                    return Ok(true);
                }
            }
            return Ok(false);
        };
        if self.ending {
            // Nothing goes in after the end, so it has to start over.
            self.ending = false;
            if let Some(d) = &mut self.dec {
                d.flush();
            }
            if !p.key {
                self.key = None;
                self.put(|d| (d.drained, d.from) = (false, from.max(p.pts)));
                return Ok(true);
            }
        }
        if !self.put(|d| (d.drained, d.from) = (false, from)) {
            return Ok(true);
        }
        if self.dec.as_ref().is_none_or(|d| *d.track != *p.track) {
            // Get the last pictures out of the old one.
            if let Some(d) = &mut self.dec {
                d.send(None);
                while let Step::Frame(raw) = self.dec.as_mut().unwrap().take() {
                    if raw.pts() > from {
                        self.picture(raw)?;
                    }
                }
            }
            let area = p.track.size.0 as u64 * p.track.size.1 as u64;
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as i64;
            self.dec = Some(Decoder::new(&p.track, if area > 1_000_000 { 4 } else if area > 450_000 { 2 } else { 1 }.min(cores))?);
            self.hurry = false;
        }
        let d = self.dec.as_mut().unwrap();
        let late = self.key.is_some() && now - p.pts > 150_000;
        if late != self.hurry {
            self.hurry = late;
            d.hurry(late);
        }
        // If it is full, the next step empties it first.
        if d.send(Some(&p)) {
            self.key = Some(k);
        }
        Ok(true)
    }
}

#[derive(Default)]
struct Screen {
    /// Missing until the first picture is wanted, and while the player rests.
    t: Option<Arc<Table>>,
    /// The one that is on the screen, for when its size changes.
    now: Option<Picture>,
    size: (i32, i32),
    work: Work,
    /// Bitmaps to use again once the page has let go of them.
    spare: Vec<Arc<Bitmap>>,
    from: Us,
}
impl Drop for Screen {
    fn drop(&mut self) {
        self.rest();
    }
}

impl Screen {
    /// Ends decoding and frees the decoder.
    fn rest(&mut self) {
        if let Some(t) = self.t.take() {
            let mut d = t.lock();
            d.over = true;
            d.q.clear();
            drop(d);
            t.wake.notify_one();
        }
        self.spare = vec![];
    }
    fn restart(&mut self, t: Us) {
        self.from = t;
        if let Some(k) = &self.t {
            let mut d = k.lock();
            d.q.clear();
            (d.from, d.now, d.drained, d.turn) = (t, t, false, d.turn.wrapping_add(1));
        }
    }
    /// Has pictures decoded until enough of them wait.
    fn feed(&mut self, s: &Arc<Shared>, now: Us) -> Result<(), String> {
        if self.t.is_none() {
            let t = Arc::new(Table::default());
            t.lock().from = self.from;
            let c = Cook { s: s.clone(), t: t.clone(), dec: None, key: None, turn: 0, ending: false, hurry: false, broken: 0 };
            let run = move || {
                let (s, t) = (c.s.clone(), c.t.clone());
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.run())).is_err() {
                    t.lock().failed = Some("Decoding has crashed.".into());
                    s.m.lock().unwrap_or_else(|e| e.into_inner()).news = true;
                    s.wake.notify_one();
                }
                drop((s, t));
                give_back();
            };
            std::thread::Builder::new().name("decode".into()).stack_size(1 << 20).spawn(run).map_err(|e| e.to_string())?;
            self.t = Some(t);
        }
        let t = self.t.as_ref().unwrap();
        let mut d = t.lock();
        if let Some(e) = d.failed.take() {
            return Err(e);
        }
        (d.now, d.go) = (now, true);
        if !d.full() {
            drop(d);
            t.wake.notify_one();
        }
        Ok(())
    }
    fn good(&self) -> bool {
        self.t.as_ref().is_some_and(|t| t.lock().good())
    }
    /// Hands the picture for `now` to the page. Returns when the next one is due.
    fn show(&mut self, s: &Shared, now: Us, size: (i32, i32)) -> Option<Us> {
        let mut lost = 0;
        let mut new = false;
        let mut next = None;
        if let Some(t) = &self.t {
            let mut d = t.lock();
            let good = d.good();
            while good && d.q.front().is_some_and(|f| f.0.raw.pts() <= now) {
                lost += new as u32;
                new = true;
                self.now = d.q.pop_front().map(|f| f.0);
            }
            next = d.q.front().map(|f| f.0.raw.pts());
            drop(d);
            if new {
                // There is room for others.
                t.wake.notify_one();
            }
        }
        self.put(s, now, new, lost, size);
        next
    }
    /// Draws the picture that is to be seen, if it is new or its size is.
    fn put(&mut self, s: &Shared, now: Us, new: bool, lost: u32, size: (i32, i32)) {
        if let Some(p) = &self.now {
            let (w, h) = p.shown;
            let size = if size.0 > 0 && size.1 > 0 { size } else { (w.min(1280) as i32, (h as i64 * w.min(1280) as i64 / w.max(1) as i64) as i32) };
            if new || size != self.size {
                self.size = size;
                let i = self.spare.iter_mut().position(|b| Arc::get_mut(b).is_some());
                let mut bm = i.map(|i| self.spare.swap_remove(i)).unwrap_or_default();
                self.work.draw(p, size.0, size.1, Arc::get_mut(&mut bm).unwrap());
                self.spare.push(bm.clone());
                self.spare.truncate(4);
                let mut st = s.m.lock().unwrap_or_else(|e| e.into_inner());
                let pts = p.raw.pts();
                let shown = Shown { bm, pts, due: Instant::now() - Duration::from_micros(((now - pts).max(0) as f64 / st.rate) as u64) };
                st.frame = Some(shown.clone());
                let same = std::mem::replace(&mut st.natural, (w, h)) == (w, h);
                if new {
                    st.shown += 1 + lost;
                    st.dropped += lost;
                }
                let watch = st.watch;
                drop(st);
                // The page only has to know if it wants to, or if something else changes with it.
                let done = same && (s.show)(&shown);
                if (!done || watch) && !std::mem::replace(&mut s.m.lock().unwrap_or_else(|e| e.into_inner()).told, true) {
                    (s.tell)(Ev::Frame);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- sound

/// Changes the speed of sound without changing its pitch: joins pieces where they fit best.
#[derive(Default)]
struct Stretch {
    inp: Vec<[f32; 2]>,
    tail: Vec<[f32; 2]>,
}
impl Stretch {
    /// Takes from `inp` and returns how many samples were used up. `hz` is the sample rate.
    fn step(&mut self, rate: f64, hz: u32, out: &mut VecDeque<[f32; 2]>) -> Option<usize> {
        let ms = |n: u32| (hz * n / 1000) as usize;
        let (seq, over, seek) = (ms(50), ms(10), ms(15));
        let skip = ((seq - over) as f64 * rate) as usize;
        if self.inp.len() < (seek + seq).max(skip) {
            return None;
        }
        let mut best = (0, f32::MIN);
        if self.tail.len() == over {
            let mono = |s: &[f32; 2]| s[0] + s[1];
            for at in (0..seek).step_by(4) {
                let (mut dot, mut sum) = (0., 1e-3);
                for i in (0..over).step_by(4) {
                    let (a, b) = (mono(&self.tail[i]), mono(&self.inp[at + i]));
                    dot += a * b;
                    sum += b * b;
                }
                let v = dot / f32::sqrt(sum);
                if v > best.1 {
                    best = (at, v);
                }
            }
            for i in 0..over {
                let k = i as f32 / over as f32;
                let (a, b) = (self.tail[i], self.inp[best.0 + i]);
                out.push_back([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k]);
            }
        } else {
            out.extend(&self.inp[..over]);
        }
        out.extend(&self.inp[best.0 + over..best.0 + seq - over]);
        self.tail.clear();
        self.tail.extend_from_slice(&self.inp[best.0 + seq - over..best.0 + seq]);
        self.inp.drain(..skip);
        Some(skip)
    }
    /// What is left at the end and too short for another step.
    fn rest(mut self) -> Vec<[f32; 2]> {
        let n = self.tail.len();
        if n > 0 {
            self.inp.resize(self.inp.len().max(n), [0.; 2]);
        }
        for (i, (a, b)) in self.tail.iter().zip(&mut self.inp).enumerate() {
            let k = i as f32 / n as f32;
            *b = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
        }
        self.inp
    }
}

/// Decodes sound for the thread that plays it.
#[derive(Default)]
struct Voice {
    out: Option<Speaker>,
    /// There is no way to make sound; the wall clock takes over.
    mute: bool,
    dec: Option<Decoder>,
    key: Option<Key>,
    /// Samples are counted. These are the first ones that belong to the marks.
    base: u64,
    /// From which sample on which time it is, and how fast time goes there.
    marks: VecDeque<(u64, Us, f64)>,
    /// Sound at another rate, which has to wait for the end of what is playing.
    held: Option<(Us, u32, Vec<[f32; 2]>)>,
    /// Where the next decoded samples should begin.
    expect: Option<Us>,
    from: Us,
    rate: f64,
    hz: u32,
    drained: bool,
    stretch: Stretch,
    /// Time at the start of what `stretch` still has.
    at: Us,
    tmp: Vec<[f32; 2]>,
    broken: u32,
    /// Something could not be decoded, so what comes next does not continue what was before.
    torn: bool,
    /// How many of the next samples still fade in, as the first piece can be very short.
    rise: usize,
}

/// Decoders need the sound from a little earlier before they get it right.
const WARM: Us = 80_000;

impl Voice {
    fn restart(&mut self, t: Us, rate: f64) {
        if let Some(d) = &mut self.dec {
            d.flush();
        }
        self.base = self.out.as_ref().map_or(0, |o| o.cut());
        self.marks.clear();
        (self.stretch, self.held) = (Stretch::default(), None);
        (self.key, self.expect, self.from, self.rate, self.drained, self.rise) = (None, None, t, rate, false, 0);
    }
    fn time(&self, n: u64) -> Option<Us> {
        let m = self.marks.iter().rev().find(|m| m.0 <= n).filter(|_| n >= self.base)?;
        Some(m.1 + ((n - m.0) as f64 * 1e6 / self.hz as f64 * m.2) as i64)
    }
    /// What is heard at this moment, unless it is silent.
    fn heard(&mut self) -> Option<Us> {
        let n = self.out.as_ref()?.heard()?;
        while self.marks.get(1).is_some_and(|m| m.0 <= n) {
            self.marks.pop_front();
        }
        self.time(n)
    }
    /// Falls silent. Returns where it will go on.
    fn pause(&mut self) -> Option<Us> {
        let n = self.out.as_ref()?.pause();
        self.time(n)
    }
    fn play(&self, volume: f32) {
        if let Some(o) = &self.out {
            o.play(volume);
        }
    }
    /// Samples that wait, in microseconds.
    fn ahead(&self) -> Us {
        self.out.as_ref().map_or(0, |o| us(o.waits() as i64, self.hz))
    }

    fn fill(&mut self, s: &Shared) -> Result<(), String> {
        if self.out.as_ref().is_some_and(|o| o.gone()) {
            (self.out, self.mute) = (None, true);
            (s.tell)(Ev::Warn(NO_SOUND.into()));
        }
        while self.ahead() < 500_000 && !self.mute {
            if let Some((pts, hz, mut l)) = self.held.take() {
                if self.ahead() > 0 {
                    self.held = Some((pts, hz, l));
                    break;
                }
                self.add(pts, hz, &mut l, true);
                continue;
            }
            let st = s.m.lock().unwrap_or_else(|e| e.into_inner());
            if st.closed || st.seek.is_some() {
                break;
            }
            let next = match &self.key {
                None => st.audio.start(self.from - WARM).or_else(|| st.start(false, self.from)).and_then(|k| Some((k, st.audio.get(&k)?))),
                Some(k) => st.audio.after(k),
            };
            let file = st.read.is_some();
            let (from, whole) = (self.expect.unwrap_or(self.from), st.whole);
            drop(st);
            let next = match next {
                // Silence that is not in the file.
                Some((_, p)) if file && p.pts > from + SEC / 2 => {
                    let hz = if self.hz > 0 { self.hz } else { p.track.rate.max(8000) };
                    self.add(from, hz, &mut vec![[0.; 2]; hz as usize / 4], true);
                    self.torn = true;
                    continue;
                }
                n => n.filter(|(_, p)| self.expect.is_none_or(|e| p.pts < e + SEC / 2)),
            };
            let Some((k, p)) = next else {
                if whole && !self.drained && self.key.is_some() {
                    self.drained = true;
                    if let Some(d) = self.dec.as_mut().filter(|d| d.keeps()) {
                        let (mut l, mut hz) = (vec![], self.hz);
                        d.send(None);
                        while let Step::Frame(raw) = d.take() {
                            hz = d.samples(&raw, &mut l).unwrap_or(hz);
                        }
                        d.flush();
                        if let (true, Some(at)) = (hz == self.hz && l.iter().flatten().all(|s| s.abs() <= 4.), self.expect) {
                            self.add(at, hz, &mut l, false);
                        }
                        // Pages may still add something. The decoder begins anew then, which would click.
                        self.torn = true;
                    }
                    if let Some(o) = &self.out {
                        o.add(std::mem::take(&mut self.stretch).rest());
                        o.end();
                    }
                }
                break;
            };
            self.drained = false;
            // Someone has put another version here. If it does not fit exactly, it starts anew.
            let mut seam = self.key.is_some_and(|o| o.1 != k.1) && self.expect.is_some_and(|e| (p.pts - e).abs() > 1500);
            if let (true, Some(d)) = (seam, &mut self.dec) {
                d.flush();
            }
            self.key = Some(k);
            let mut l = std::mem::take(&mut self.tmp);
            l.clear();
            let mut pts = p.pts;
            let hz = if matches!(p.track.codec, Codec::Pcm(_) | Codec::Float) {
                pcm(&p, &mut l);
                p.track.rate
            } else {
                if self.dec.as_ref().is_none_or(|d| *d.track != *p.track) {
                    seam |= self.dec.is_some();
                    self.dec = Some(Decoder::new(&p.track, 1)?);
                }
                let d = self.dec.as_mut().unwrap();
                d.send(Some(&p));
                let mut hz = p.track.rate;
                let mut first = true;
                loop {
                    match d.take() {
                        Step::Frame(raw) => {
                            self.broken = 0;
                            if std::mem::take(&mut first) && raw.pts() > i64::MIN / 2 {
                                pts = raw.pts();
                            }
                            hz = d.samples(&raw, &mut l).unwrap_or(hz);
                        }
                        Step::Failed => {
                            self.broken += 1;
                            self.torn = true;
                            if self.broken > 200 {
                                return Err("The sound cannot be decoded.".into());
                            }
                            break;
                        }
                        _ => break,
                    }
                }
                hz
            };
            // New decoders often have nothing to say about their first packet.
            seam |= std::mem::take(&mut self.torn);
            if l.is_empty() {
                self.torn = seam;
            }
            // Far louder than anything can be: damaged data, which would be a terrible noise.
            if !l.iter().flatten().all(|s| s.abs() <= 4.) {
                l.fill([0.; 2]);
                (seam, self.torn) = (true, true);
            }
            self.add(pts, hz, &mut l, seam);
            self.tmp = l;
        }
        Ok(())
    }

    /// `seam`: this does not continue what was there before.
    fn add(&mut self, pts: Us, hz: u32, l: &mut Vec<[f32; 2]>, mut seam: bool) {
        if l.is_empty() || hz == 0 {
            return;
        }
        if hz != self.hz || self.out.is_none() {
            // Another rate needs another device.
            if let Some(o) = self.out.as_ref().filter(|o| o.waits() > 0 && self.marks.len() > 0) {
                o.end();
                self.held = Some((pts, hz, std::mem::take(l)));
                return;
            }
            self.out = Speaker::new(hz);
            self.mute = self.out.is_none();
            (self.hz, self.base) = (hz, 0);
            self.marks.clear();
        }
        let Some(out) = &self.out else { return };
        let want = self.expect.unwrap_or(self.from);
        let off = pts - want;
        let count = |t: Us| (t as i128 * hz as i128 / SEC as i128) as usize;
        let mut gap = 0;
        if off < -20_000 || off < 0 && self.expect.is_none() {
            l.drain(..count(-off).min(l.len()));
            seam = true;
        } else if off > 20_000 {
            gap = count(off.min(SEC));
            seam = true;
        }
        if l.is_empty() {
            self.torn = true;
            return;
        }
        if self.expect.is_none() {
            self.at = want;
        }
        if seam && (self.expect.is_some() || gap > 0) {
            // Both sides fade, as the two do not meet in the same place.
            out.seam();
            self.rise = out.ramp();
        }
        rise(l, &mut self.rise, out.ramp());
        l.splice(..0, std::iter::repeat_n([0.; 2], gap));
        self.expect = Some(self.expect.map_or(self.at, |e| e) + us(l.len() as i64, hz));
        if self.rate == 1. {
            let n = out.add(l.iter().copied());
            if self.marks.is_empty() {
                self.marks.push_back((n, self.at, 1.));
            }
            self.at += us(l.len() as i64, hz);
        } else {
            self.stretch.inp.append(l);
            let mut done = VecDeque::new();
            while let Some(n) = self.stretch.step(self.rate, hz, &mut done) {
                self.marks.push_back((out.add(done.drain(..)), self.at, self.rate));
                self.at += us(n as i64, hz);
            }
        }
    }
}

/// Fades in the samples of which `left` are still missing until the full loudness, which takes `all`.
fn rise(l: &mut [[f32; 2]], left: &mut usize, all: usize) {
    for s in l.iter_mut().take(*left) {
        *s = s.map(|s| s * (all - *left) as f32 / all as f32);
        *left -= 1;
    }
}

fn pcm(p: &Packet, out: &mut Vec<[f32; 2]>) {
    let (n, ch) = (if let Codec::Pcm(bits) = p.track.codec { bits as usize / 8 } else { 4 }, p.track.channels.max(1) as usize);
    let one = |b: &[u8]| match n {
        1 => (b[0] as f32 - 128.) / 128.,
        2 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.,
        3 => (i32::from_le_bytes([0, b[0], b[1], b[2]])) as f32 / 2147483648.,
        _ if p.track.codec == Codec::Float => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        _ => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.,
    };
    out.extend(p.data.chunks_exact(n * ch).map(|c| [one(c), one(if ch > 1 { &c[n..] } else { c })]));
}

// ---------------------------------------------------------------- the thread

/// Paused for this long, a player gives back its decoders.
const REST: Duration = Duration::from_secs(10);

struct Loop {
    s: Arc<Shared>,
    fetch: Option<Fetch>,
    file: File,
    /// Number of the request under way.
    asked: Option<u32>,
    no: u32,
    screen: Screen,
    voice: Voice,
    /// Playing has stopped because data is missing.
    stalled: bool,
    running: bool,
    /// Where the sound goes on after a pause.
    on: Option<Us>,
    known: usize,
    dur: Option<Us>,
    ticked: Instant,
    failed: bool,
    was_visible: bool,
    first: bool,
    /// When somebody last wanted it to play or to show another picture.
    active: Instant,
    /// There are no decoders, only the last picture.
    resting: bool,
    /// Playback waits until there are pictures again.
    waking: bool,
    /// The jump that `load` has seen.
    sought: Option<Us>,
}

/// Encoded data that files may take.
const FILE_VIDEO: usize = 24 << 20;
const FILE_AUDIO: usize = 4 << 20;

impl Loop {
    fn new(s: Arc<Shared>, fetch: Option<Fetch>) -> Loop {
        Loop { s, fetch, file: File::default(), asked: None, no: 0, screen: Screen::default(), voice: Voice { rate: 1., ..Default::default() }, stalled: true, running: false, on: None, known: 0, dur: None, ticked: Instant::now(), failed: false, was_visible: true, first: true, active: Instant::now(), resting: false, waking: false, sought: None }
    }
    fn lock(&self) -> MutexGuard<'_, State> {
        self.s.m.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn fail(&mut self, why: String) {
        if !std::mem::replace(&mut self.failed, true) {
            (self.s.tell)(Ev::Failed(why));
        }
    }

    fn run(mut self) {
        loop {
            let mut st = self.lock();
            if st.closed {
                return;
            }
            st.news = false;
            drop(st);
            let mut wait = if self.failed { Duration::from_secs(3600) } else { self.turn() };
            // Decoders hold many pictures, and others may want the sound device.
            if !self.first && (self.screen.t.is_some() || self.voice.dec.is_some()) {
                match REST.checked_sub(self.active.elapsed()) {
                    Some(left) => wait = wait.min(left.max(Duration::from_millis(1))),
                    None if !wait.is_zero() => self.rest(),
                    None => {}
                }
            }
            if !wait.is_zero() {
                let s = self.s.clone();
                let g = s.m.lock().unwrap_or_else(|e| e.into_inner());
                // Something may have changed since it was looked at.
                if g.closed || g.news {
                    continue;
                }
                drop(s.wake.wait_timeout(g, wait));
            }
        }
    }

    fn turn(&mut self) -> Duration {
        self.load();
        // What has changed.
        let (now, playing, runs, rate, volume, visible, size, seek, seeking, whole);
        let (until, end, fin, video, audio);
        {
            let s = self.s.clone();
            let mut st = s.m.lock().unwrap_or_else(|e| e.into_inner());
            // One that came after `load` had looked waits for the next turn, or nobody would fetch what it needs.
            if self.fetch.is_some() && st.seek != self.sought {
                return Duration::ZERO;
            }
            seek = st.seek.take();
            (playing, rate, volume, visible, size, seeking, whole) = (st.playing, st.rate, st.volume, st.visible, st.size, st.seeking, st.whole);
            (now, runs) = (st.now(), st.clock.2);
            (video, audio) = (st.has(true), st.has(false));
            until = st.until(now);
            end = if whole { Some(st.end()) } else { None };
            // Files may announce more than they have. Pages expect the time to be `duration` at the end.
            fin = end.max(st.dur.filter(|_| whole)).unwrap_or(now);
            if self.known == 0 && !st.tracks.is_empty() {
                // What cannot be decoded is left out, unless nothing remains.
                let l: Vec<_> = st.tracks.iter().filter(|t| av::plays(t.codec)).cloned().collect();
                if l.is_empty() {
                    let c = st.tracks[0].codec;
                    drop(st);
                    self.fail(av::why_not(c));
                    return Duration::ZERO;
                }
                st.tracks = l;
            }
            let n = st.tracks.len();
            if n > 0 && (n != self.known || st.dur != self.dur) {
                (self.known, self.dur) = (n, st.dur);
                // Later on, the pictures say how large they are.
                if let Some(t) = st.tracks.iter().find(|t| t.codec.video()).filter(|_| self.screen.now.is_none()) {
                    st.natural = t.shown(t.size);
                }
                drop(st);
                (self.s.tell)(Ev::Known);
            }
        }
        if self.known == 0 {
            return Duration::from_secs(3600);
        }
        if playing || seeking || seek.is_some() {
            self.active = Instant::now();
            self.waking |= std::mem::take(&mut self.resting) && playing;
        }
        if let Some(t) = seek.or(self.waking.then_some(now).filter(|_| self.screen.t.is_none())) {
            self.stop();
            self.screen.restart(t);
            self.voice.restart(t, rate);
            (self.stalled, self.on) = (true, None);
        }
        // The clock also stands still if it was paused and went on before this thread could see it.
        if !(playing && runs) {
            self.stop();
        }
        if rate != self.voice.rate && audio {
            self.voice.restart(now, rate);
            (self.running, self.on) = (false, None);
        }
        if visible != self.was_visible {
            self.was_visible = visible;
            if visible {
                self.screen.restart(now);
            }
        }
        // Decode ahead.
        if video && (visible || self.first) && !self.resting {
            if let Err(e) = self.screen.feed(&self.s, now) {
                self.fail(e);
                return Duration::ZERO;
            }
        }
        let loud = audio && (0.25..=4.).contains(&rate) && !self.voice.mute;
        if loud && (playing || self.voice.key.is_none()) && (playing || seeking) {
            if let Err(e) = self.voice.fill(&self.s) {
                self.fail(e);
                return Duration::ZERO;
            }
        }
        // Is there enough?
        let pic = !video || self.screen.now.is_some() && seek.is_none() && !seeking && !self.waking || self.screen.good() || !visible && !self.first;
        self.waking &= !pic;
        let ahead = until.map_or(0, |u| u - now);
        let last = end.is_some_and(|e| until.is_some_and(|u| u >= e));
        let over = end.is_some_and(|e| now >= e) && end != Some(0);
        let mut ready = match until {
            _ if !pic => 1,
            _ if over => 4,
            None => 1,
            // Pages feed their own player as they see fit.
            _ if last || ahead > if self.fetch.is_some() { 3 * SEC } else { SEC / 4 } => 4,
            _ if ahead > 250_000 => 3,
            _ => 2,
        };
        if ready > 2 && self.stalled && playing && !last && !over && ahead < SEC / 2 {
            ready = 2;
        }
        if ready == 2 && !self.stalled && ahead > 0 {
            // It goes on until there is really nothing left.
            ready = if self.fetch.is_some() { 3 } else { 4 };
        }
        let was = std::mem::replace(&mut self.lock().ready, ready);
        if seeking && ready >= 2 {
            self.first = false;
            self.show(now, size);
            let mut st = self.lock();
            // There may be another one already.
            if st.seek.is_none() {
                st.seeking = false;
                drop(st);
                (self.s.tell)(Ev::Seeked(ready));
            }
        }
        if ready >= 2 && self.first {
            self.first = false;
            self.show(now, size);
        }
        // Start and stop.
        if was != ready && !(over && playing) {
            (self.s.tell)(Ev::Ready(ready));
        }
        if playing && ready >= 3 && !over && !(seeking && ready < 2) {
            self.stalled = false;
            if !self.running {
                self.running = true;
                if loud {
                    self.voice.play(volume);
                }
                // The sound goes on where it faded out, which is a little later.
                let on = self.on.take().filter(|t| loud && (0..SEC / 2).contains(&(t - now)));
                let mut st = self.lock();
                // It may have been paused or have jumped since the start of this turn.
                if st.playing && st.seek.is_none() {
                    st.clock = (on.unwrap_or(now), Instant::now(), true);
                }
                drop(st);
                self.ticked = Instant::now();
            }
        } else if self.running {
            self.stop();
            self.stalled = true;
            let mut st = self.lock();
            // Not past what there is.
            if st.seek.is_none() {
                st.clock = (if over { fin } else { until.or(end).map_or(now, |u| now.min(u)) }, Instant::now(), false);
            }
        }
        if over && playing {
            let mut st = self.lock();
            if st.seek.is_none() && !std::mem::replace(&mut st.ended, true) {
                (st.playing, st.clock) = (false, (fin, Instant::now(), false));
                drop(st);
                self.show(now, size);
                (self.s.tell)(Ev::Ended);
                (self.s.tell)(Ev::Ready(ready));
            }
            return Duration::from_secs(3600);
        }
        if !self.running {
            if self.screen.size != size && visible {
                self.show(now, size);
            }
            return Duration::from_secs(if self.asked.is_some() { 20 } else { 3600 });
        }
        // The sound says what time it is, as long as there is some.
        if loud {
            self.voice.play(volume);
            if let Some(t) = self.voice.heard() {
                let mut st = self.lock();
                if st.seek.is_none() && st.playing {
                    let guess = st.now();
                    // Devices report in steps, which must not show in the picture.
                    let off = t - guess;
                    st.clock = (guess + if off.abs() > 60_000 { off } else { off / 16 }, Instant::now(), true);
                }
            }
        }
        let now = self.lock().now();
        let next = if visible && video { self.show(now, size) } else { None };
        if self.ticked.elapsed() > Duration::from_millis(250) {
            self.ticked = Instant::now();
            (self.s.tell)(Ev::Time);
        }
        let real = |t: Us| Duration::from_micros(((t.max(0)) as f64 / rate) as u64);
        let mut w = Duration::from_millis(100);
        if let Some(n) = next {
            w = w.min(real(n - now));
        } else if visible && video {
            w = w.min(Duration::from_millis(5));
        }
        if let Some(u) = until {
            w = w.min(real(u - now));
        }
        w.max(Duration::from_micros(300))
    }

    fn show(&mut self, now: Us, size: (i32, i32)) -> Option<Us> {
        self.screen.show(&self.s, now, size)
    }

    /// Lets go of everything that is quickly made again, after a while without playing.
    fn rest(&mut self) {
        self.resting = true;
        let t = self.lock().now();
        self.screen.rest();
        self.screen.from = t;
        self.voice.restart(t, self.voice.rate);
        (self.voice.dec, self.voice.out) = (None, None);
        give_back();
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.running) {
            self.on = self.voice.pause();
        }
    }

    /// Gets more of a file.
    fn load(&mut self) {
        if self.fetch.is_none() {
            return;
        }
        let s = self.s.clone();
        let mut st = s.m.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *st;
        self.sought = st.seek;
        if let Some((n, r)) = st.inbox.take() {
            if self.asked == Some(n) {
                self.asked = None;
                let r = r.and_then(|g| {
                    self.file.total = g.total.or(self.file.total);
                    let mut to = Into { video: &mut st.video, audio: &mut st.audio, tracks: &mut st.tracks, dur: &mut st.dur };
                    let total = self.file.total;
                    // A server that sends everything at once.
                    if g.at == 0 && total == Some(g.data.len() as u64) {
                        self.whole(g.data.clone());
                    }
                    self.file.got(g.at, g.data, 0, &mut to)
                });
                (s.tell)(Ev::Progress);
                if let Err(e) = r {
                    return self.fail(e);
                }
            }
        }
        if let Some(t) = st.seek {
            // From the end of what is there, if there is something.
            // The sound of a video may still be there when its pictures are not.
            let lost = st.video.lost(t) || st.audio.lost(t);
            // Everything from there on may be there already.
            if lost || !st.whole || st.read.is_none_or(|r| t < r.0) || st.until(t).is_none() {
                st.whole = false;
                let e = st.until(t).filter(|_| !lost).unwrap_or(t);
                let mut to = Into { video: &mut st.video, audio: &mut st.audio, tracks: &mut st.tracks, dur: &mut st.dur };
                self.file.seek(e, &mut to);
                st.read = Some((e, [e; 2]));
                self.asked = None;
            }
        }
        // The answers that are here already come without a turn of the loop.
        for _ in 0..64 {
            if let Some(r) = &mut st.read {
                r.1 = self.file.passed(&st.video, &st.audio);
            }
            let now = st.seek.unwrap_or_else(|| st.now());
            let ahead = st.until(now).map_or(0, |u| u - now);
            let (v, a) = (st.video.bytes(), st.audio.bytes());
            if self.asked.is_some() || st.whole || st.tracks.is_empty() && self.failed {
                return;
            }
            let full = !st.video.evict(now, FILE_VIDEO) || !st.audio.evict(now, FILE_AUDIO);
            // Nothing is ahead of the last byte. Then the file still has to be told that this was all.
            let more = self.file.passed(&st.video, &st.audio) != [file::END; 2];
            if more && !st.tracks.is_empty() && (ahead > if st.eager { 30 * SEC } else { 3 * SEC } || full && ahead > SEC || v + a > 2 * (FILE_VIDEO + FILE_AUDIO)) {
                return;
            }
            let mut to = Into { video: &mut st.video, audio: &mut st.audio, tracks: &mut st.tracks, dur: &mut st.dur };
            match self.file.next() {
                Next::Done => {
                    self.file.finish(&mut to);
                    st.whole = true;
                    (s.tell)(Ev::Progress);
                    if st.dur.is_none() && !st.tracks.is_empty() {
                        st.dur = Some(st.end());
                    }
                    if st.tracks.is_empty() {
                        self.fail("The file has no video or sound in a known format.".into());
                    }
                    return;
                }
                Next::Get(a, b) => {
                    if let Some((at, d, skip)) = self.file.have(a, b) {
                        if let Err(e) = self.file.got(at, d, skip, &mut to) {
                            return self.fail(e);
                        }
                        continue;
                    }
                    self.no += 1;
                    self.asked = Some(self.no);
                    let (n, back) = (self.no, s.clone());
                    let answer: Answer = Box::new(move |r| {
                        let mut st = back.m.lock().unwrap_or_else(|e| e.into_inner());
                        // The answer to a request from before a jump may come after the one that counts.
                        if st.inbox.as_ref().is_some_and(|i| i.0 > n) {
                            return;
                        }
                        (st.inbox, st.news) = (Some((n, r)), true);
                        drop(st);
                        back.wake.notify_one();
                    });
                    self.fetch.as_ref().unwrap()(a, b, answer);
                    return;
                }
            }
        }
    }
    /// From now on the bytes come from here.
    fn whole(&mut self, d: Arc<Vec<u8>>) {
        self.fetch = Some(whole(d));
    }
}

/// Serves a file that is in memory.
pub fn whole(d: Arc<Vec<u8>>) -> Fetch {
    Box::new(move |a, b, answer| {
        let (n, d) = (d.len() as u64, d.clone());
        let part = if a == 0 && b >= n { d.clone() } else { Arc::new(d[a.min(n) as usize..b.min(n) as usize].to_vec()) };
        // Not on this thread, which has the state locked.
        crate::pool::run(move || answer(Ok(Got { at: a, data: part, total: Some(n) })));
    })
}

/// Returns memory to the system after large pieces have been freed.
fn give_back() {
    if crate::page::heap_slack() > 8 << 20 {
        crate::page::trim_heap();
    }
}

/// Everything that is needed to say whether a kind of file can be played.
pub fn can(m: &Mime) -> bool {
    m.codecs.iter().all(|c| c.is_ok_and(|c| (!m.audio_only || !c.video()) && av::plays(c))) && (!m.high10 || av::lib().is_some())
}

/// How well: large pictures at high rates are too much without help from the graphics card. Sites
/// choose the quality by this. A core from 2014 decodes 340 million pixels of simple pictures in a
/// second; difficult ones take several times as long, and the page needs its share.
pub fn smooth(m: &Mime, codec: Codec, fps: f32) -> bool {
    let px = m.size.0 as f32 * m.size.1 as f32 * if fps > 0. { fps } else { 30. };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) as f32;
    px <= cores * if codec == Codec::Av1 { 40e6 } else { 60e6 }
}

pub const NO_SOUND: &str = "No sound device could be opened (libasound.so.2), so videos play without sound.";

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::channel;

    /// A quiet WAV file.
    fn wav(hz: u32, n: u32) -> Vec<u8> {
        let le = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        [&b"RIFF\0\0\0\0WAVEfmt "[..], &le(&[16, 1 | 1 << 16, hz, hz * 2, 2 | 16 << 16]), b"data", &le(&[n * 2]), &vec![0; n as usize * 2]].concat()
    }

    #[test]
    fn plays_to_the_end() {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let p = Player::new(Some(whole(Arc::new(wav(8000, 4000)))), Box::new(|_| true), Box::new(move |e| drop(tx.lock().unwrap().send(e)))).unwrap();
        let wait = |f: &dyn Fn(&Ev) -> bool| {
            let mut l = vec![];
            while l.last().is_none_or(|e| !f(e)) {
                l.push(rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("nothing after {l:?}")));
            }
            l
        };
        // Only the beginning is loaded until somebody wants more.
        p.eager();
        let l = wait(&|e| matches!(e, Ev::Ready(4)));
        assert!(l.contains(&Ev::Known));
        assert_eq!(p.with(|s| (s.dur, s.ranges(), s.now())), (Some(SEC / 2), vec![(0, SEC / 2)], 0));
        p.seek(SEC / 4);
        assert!(!wait(&|e| matches!(e, Ev::Seeked(_))).contains(&Ev::Ended));
        let t = Instant::now();
        p.play(true);
        wait(&|e| *e == Ev::Ended);
        let now = p.lock().now();
        assert!(now == SEC / 2 && t.elapsed() > Duration::from_millis(100));
        // Everything is there, so nothing has to come for a jump back from the end.
        for t in [SEC / 2, 0] {
            p.seek(t);
            wait(&|e| matches!(e, Ev::Seeked(4)));
        }
        p.play(true);
        wait(&|e| *e == Ev::Ended);
    }

    #[test]
    fn films_have_an_end() {
        // Ten pictures and one second of sound, for the kinds that this system can decode.
        for (d, codecs) in [(&include_bytes!("../../tests/media/small.mp4")[..], [Codec::H264, Codec::Aac]), (include_bytes!("../../tests/media/small.webm"), [Codec::Vp9, Codec::Opus])] {
            if !codecs.iter().all(|c| av::plays(*c)) {
                eprintln!("{codecs:?} cannot be tried here");
                continue;
            }
            let (tx, rx) = channel();
            let tx = Mutex::new(tx);
            let p = Player::new(Some(whole(Arc::new(d.to_vec()))), Box::new(|_| true), Box::new(move |e| drop(tx.lock().unwrap().send(e)))).unwrap();
            p.view(true, (64, 48));
            p.eager();
            p.play(true);
            let mut l = vec![];
            while l.last() != Some(&Ev::Ended) {
                l.push(rx.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| panic!("{codecs:?}: nothing after {l:?}")));
            }
            let s = p.lock();
            assert_eq!((s.natural, s.has(true), s.has(false)), ((64, 48), true, true));
            assert!(s.shown >= 5 && s.now() >= SEC, "{} pictures, {} us", s.shown, s.now());
            // The last picture is full of colours, not grey or green.
            let px = &s.frame.as_ref().unwrap().bm.px;
            let all = |i: u32| px.iter().map(|p| (p >> i & 255) as u8).collect::<std::collections::HashSet<u8>>().len();
            assert!([0, 8, 16].iter().all(|i| all(*i) > 20));
        }
    }

    #[test]
    fn quick_changes_are_not_lost() {
        // The page changes something in the middle of a turn, which is where it is told something.
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let at: Arc<Mutex<Option<Peek>>> = Arc::default();
        let (peek, what) = (at.clone(), Arc::new(AtomicU32::new(0)));
        let todo = what.clone();
        let p = Player::new(
            Some(whole(Arc::new(wav(8000, 80_000)))),
            Box::new(|_| true),
            Box::new(move |e| {
                if let (Ev::Ready(4) | Ev::Seeked(4), Some(s)) = (&e, &*peek.lock().unwrap()) {
                    let mut s = s.0.m.lock().unwrap();
                    match todo.swap(0, Ordering::Relaxed) {
                        1 => (s.playing, s.news) = (false, true),
                        2 => (s.seek, s.seeking, s.clock, s.news) = (Some(5 * SEC), true, (5 * SEC, Instant::now(), false), true),
                        _ => {}
                    }
                }
                drop(tx.lock().unwrap().send(e));
            }),
        )
        .unwrap();
        *at.lock().unwrap() = Some(p.peek());
        let wait = |n| (0..n).for_each(|_| while !matches!(rx.recv_timeout(Duration::from_secs(10)).expect("nothing comes"), Ev::Seeked(_)) {});
        p.eager();
        p.play(true);
        p.seek(SEC);
        wait(1);
        // Paused: the clock may not be started any more.
        what.store(1, Ordering::Relaxed);
        p.seek(2 * SEC);
        wait(1);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(p.lock().now(), 2 * SEC);
        // A jump: it counts, not the place where the clock would have been started.
        what.store(2, Ordering::Relaxed);
        p.play(true);
        p.seek(3 * SEC);
        wait(2);
        std::thread::sleep(Duration::from_millis(150));
        assert!((5 * SEC..7 * SEC).contains(&p.lock().now()), "{}", p.lock().now());
        // Paused and played again before the thread sees it.
        p.play(false);
        p.play(true);
        let t = p.lock().now();
        std::thread::sleep(Duration::from_millis(300));
        assert!(p.lock().now() > t + SEC / 10);
    }

    #[test]
    fn late_answers_do_not_replace_new_ones() {
        // 100 seconds, which come in several pieces.
        let d = Arc::new(wav(8000, 800_000));
        let (asked, again) = channel();
        let held = Mutex::new((0, None::<Box<dyn FnOnce() + Send>>));
        let fetch: Fetch = Box::new(move |a, b, answer| {
            let (n, part) = (d.len() as u64, d[(a as usize).min(d.len())..(b as usize).min(d.len())].to_vec());
            let go: Box<dyn FnOnce() + Send> = Box::new(move || answer(Ok(Got { at: a, data: Arc::new(part), total: Some(n) })));
            let mut h = held.lock().unwrap();
            h.0 += 1;
            if h.0 == 2 {
                h.1 = Some(go);
                let _ = asked.send(());
                return;
            }
            // The one from before the jump comes right after the one from behind it.
            let old = h.1.take();
            std::thread::spawn(move || {
                go();
                old.map(|f| f());
            });
        });
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let p = Player::new(Some(fetch), Box::new(|_| true), Box::new(move |e| drop(tx.lock().unwrap().send(e)))).unwrap();
        p.eager();
        again.recv_timeout(Duration::from_secs(10)).unwrap();
        p.seek(70 * SEC);
        while !matches!(rx.recv_timeout(Duration::from_secs(5)).expect("the jump does not end"), Ev::Seeked(_)) {}
        assert!(p.with(|s| s.ranges().iter().any(|r| r.0 <= 70 * SEC && r.1 > 71 * SEC)));
    }

    #[test]
    fn short_pieces_fade_in_together() {
        let (mut l, mut left) = (vec![], 480);
        for n in [48, 200, 1024] {
            let mut p = vec![[1.; 2]; n];
            rise(&mut p, &mut left, 480);
            l.extend(p);
        }
        assert!(left == 0 && l[0] == [0.; 2] && l[480] == [1.; 2] && l.windows(2).all(|w| (0. ..0.01).contains(&(w[1][0] - w[0][0]))));
    }

    #[test]
    fn other_speeds_keep_the_pitch() {
        let hz = 48000;
        for rate in [0.5, 1.5, 2.] {
            let (mut s, mut out) = (Stretch::default(), VecDeque::new());
            s.inp = (0..hz).map(|i| [(i as f32 * 440. * std::f32::consts::TAU / hz as f32).sin(); 2]).collect();
            let mut used = 0;
            while let Some(n) = s.step(rate, hz, &mut out) {
                used += n;
            }
            let v: Vec<f32> = out.iter().map(|s| s[0]).collect();
            let secs = v.len() as f64 / hz as f64;
            assert!((used as f64 / hz as f64 / secs - rate).abs() < 0.01, "{rate}: {used} became {}", v.len());
            let waves = v.windows(2).filter(|w| w[0] < 0. && w[1] >= 0.).count() as f64 / secs;
            assert!((waves - 440.).abs() < 8. && v.windows(2).all(|w| (w[1] - w[0]).abs() < 0.12), "{rate}: {waves} Hz");
            // The end joins up without a step.
            let l: Vec<f32> = v[v.len() - 1..].iter().copied().chain(s.rest().iter().map(|s| s[0])).collect();
            assert!(l.len() > 400 && l.windows(2).all(|w| (w[1] - w[0]).abs() < 0.12), "{rate}");
        }
    }
}
