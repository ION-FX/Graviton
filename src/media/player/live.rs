//! Plays what comes as it happens: tracks of other pages over a connection, or sound that a page makes. There is nothing
//! to go back to and nothing to wait for, so a picture is shown as soon as it is there, and sound with as little in
//! reserve as goes well.
use super::*;
use crate::media::sound::Speaker;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Weak;

/// A bit of what a track brings.
#[derive(Clone)]
pub enum Piece {
    /// A whole picture, still encoded, and whether its colours are those of high definition and use all values, if that
    /// has been said.
    Film(Arc<Packet>, Option<(bool, bool)>),
    /// Pairs of samples, and how many there are in a second.
    Sound(u32, Arc<Vec<[f32; 2]>>),
}
/// Where a track comes from. Whoever wants to have it takes an `Ear`.
pub struct Feed {
    pub video: bool,
    ears: Mutex<Vec<Weak<Ear>>>,
    /// Asks whoever sends the pictures for one that needs none before it.
    key: Mutex<Option<Box<dyn Fn() + Send>>>,
}
impl Feed {
    pub fn new(video: bool) -> Arc<Feed> {
        Arc::new(Feed { video, ears: Mutex::default(), key: Mutex::default() })
    }
    pub fn on_key(&self, f: Option<Box<dyn Fn() + Send>>) {
        *lock(&self.key) = f;
    }
    fn fresh(&self) {
        if let Some(f) = &*lock(&self.key) {
            f();
        }
    }
    pub fn push(&self, p: Piece) {
        let l: Vec<Arc<Ear>> = {
            let mut l = lock(&self.ears);
            l.retain(|e| e.strong_count() > 0);
            l.iter().filter_map(Weak::upgrade).collect()
        };
        l.iter().for_each(|e| e.push(p.clone()));
    }
    /// Whether anybody listens.
    #[cfg(test)]
    pub fn heard(&self) -> bool {
        lock(&self.ears).iter().any(|e| e.strong_count() > 0)
    }
}
fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// A track as a page has it. Several can have the same source, and be switched off each for itself.
pub struct Tap {
    pub feed: Arc<Feed>,
    pub on: AtomicBool,
    pub over: AtomicBool,
}
impl Tap {
    pub fn new(feed: Arc<Feed>) -> Arc<Tap> {
        Arc::new(Tap { feed, on: AtomicBool::new(true), over: AtomicBool::new(false) })
    }
}
/// Somebody who gets what a track brings.
pub struct Ear {
    pub tap: Arc<Tap>,
    q: Mutex<Queue>,
    poke: Box<dyn Fn() + Send + Sync>,
}
#[derive(Default)]
struct Queue {
    l: VecDeque<Piece>,
    size: usize,
    /// Something is missing before the next picture, unless that is one that needs none.
    torn: bool,
}
/// What may wait: bytes of pictures, and pairs of sound.
const MOST_FILM: usize = 16 << 20;
const MOST_SOUND: usize = 96_000;
impl Ear {
    /// `poke` is called on another thread whenever there is something new.
    pub fn new(tap: &Arc<Tap>, poke: impl Fn() + Send + Sync + 'static) -> Arc<Ear> {
        let e = Arc::new(Ear { tap: tap.clone(), q: Mutex::new(Queue { torn: tap.feed.video, ..Default::default() }), poke: Box::new(poke) });
        lock(&tap.feed.ears).push(Arc::downgrade(&e));
        if tap.feed.video {
            tap.feed.fresh();
        }
        e
    }
    fn push(&self, p: Piece) {
        if self.tap.over.load(Relaxed) {
            return;
        }
        let on = self.tap.on.load(Relaxed);
        let mut q = lock(&self.q);
        match &p {
            Piece::Film(f, _) => {
                if q.size + f.data.len() > MOST_FILM {
                    *q = Queue { torn: true, ..Default::default() };
                }
                if q.torn && !f.key {
                    drop(q);
                    return self.tap.feed.fresh();
                }
                q.torn = false;
                q.size += f.data.len();
                q.l.push_back(p);
            }
            Piece::Sound(hz, s) => {
                while q.size > MOST_SOUND {
                    match q.l.pop_front() {
                        Some(Piece::Sound(_, s)) => q.size -= s.len(),
                        _ => break,
                    }
                }
                q.size += s.len();
                q.l.push_back(if on { p } else { Piece::Sound(*hz, Arc::new(vec![[0.; 2]; s.len()])) });
            }
        }
        drop(q);
        (self.poke)();
    }
    pub fn take(&self) -> Option<Piece> {
        let mut q = lock(&self.q);
        let p = q.l.pop_front()?;
        q.size -= match &p {
            Piece::Film(f, _) => f.data.len(),
            Piece::Sound(_, s) => s.len(),
        };
        Some(p)
    }
    fn waits(&self) -> usize {
        lock(&self.q).l.len()
    }
    /// Forgets what waits. The next picture has to be one that needs none before it.
    fn skip(&self) {
        *lock(&self.q) = Queue { torn: self.tap.feed.video, ..Default::default() };
    }
    /// What has come cannot be used, so that it has to begin anew.
    fn tear(&self) {
        self.skip();
        self.tap.feed.fresh();
    }
}

/// One track in the player.
struct Seat {
    ear: Arc<Ear>,
    dec: Option<Decoder>,
    broken: u32,
    out: Option<Speaker>,
    hz: u32,
    /// So many milliseconds of sound are kept in reserve: more each time that it was not enough.
    spare: u32,
    volume: f32,
    rise: usize,
    mute: bool,
}
/// The least that is kept in reserve, the most, and how much more than that may wait.
const SPARE: u32 = 40;
const MOST_SPARE: u32 = 240;
const OVER: u32 = 160;

impl Seat {
    fn quiet(&mut self) {
        if let Some(o) = &self.out {
            o.pause();
            o.cut();
        }
        self.volume = -1.;
    }
    fn hear(&mut self, volume: f32, tell: &dyn Fn(Ev)) -> bool {
        let mut any = false;
        while let Some(Piece::Sound(hz, s)) = self.ear.take() {
            any = true;
            if self.out.as_ref().is_some_and(|o| o.gone()) {
                (self.out, self.mute) = (None, true);
                tell(Ev::Warn(NO_SOUND.into()));
            }
            if self.mute || hz == 0 || s.is_empty() {
                continue;
            }
            if self.out.is_none() || hz != self.hz {
                (self.out, self.hz, self.volume) = (Speaker::new(hz), hz, -1.);
                self.mute = self.out.is_none();
            }
            let Some(o) = &self.out else { continue };
            let (waits, ms) = (o.waits(), hz as usize / 1000);
            if waits == 0 {
                if self.volume >= 0. {
                    self.spare = (self.spare + 20).min(MOST_SPARE);
                }
                o.seam();
                self.rise = o.ramp();
                o.add(std::iter::repeat_n([0.; 2], self.spare as usize * ms));
            } else if waits > (self.spare + OVER) as usize * ms {
                // The other side is faster than the loudspeaker, or it all came at once.
                o.seam();
                self.rise = o.ramp();
                continue;
            }
            let mut l = s.to_vec();
            if !l.iter().flatten().all(|s| s.abs() <= 4.) {
                l.fill([0.; 2]);
            }
            rise(&mut l, &mut self.rise, o.ramp());
            o.add(l);
            if self.volume != volume {
                self.volume = volume;
                o.play(volume);
            }
        }
        if let Some(o) = self.out.as_ref().filter(|_| self.volume >= 0. && self.volume != volume) {
            self.volume = volume;
            o.play(volume);
        }
        any
    }
}

pub(super) struct Live {
    s: Arc<Shared>,
    screen: Screen,
    seats: Vec<Seat>,
    /// Since when there has been something to hear, and whether the page knows of it all.
    since: Option<Instant>,
    known: bool,
    dark: bool,
    slept: bool,
    ticked: Instant,
}
impl Live {
    pub(super) fn new(s: Arc<Shared>) -> Live {
        Live { s, screen: Screen::default(), seats: vec![], since: None, known: false, dark: false, slept: false, ticked: Instant::now() }
    }
    pub(super) fn run(mut self) {
        let s = self.s.clone();
        loop {
            let mut st = lock(&s.m);
            if st.closed {
                return;
            }
            (st.news, st.rate, st.whole) = (false, 1., false);
            let (playing, volume, visible, size) = (st.playing, st.volume, st.visible, st.size);
            let taps: Vec<Arc<Tap>> = st.taps.iter().filter(|t| !t.over.load(Relaxed)).cloned().collect();
            let runs = playing && self.known;
            if runs != st.clock.2 {
                st.clock = (st.now(), Instant::now(), runs);
            }
            drop(st);
            self.seat(&taps);
            let again = self.turn(playing, volume, visible, size);
            let st = lock(&s.m);
            if again || st.closed || st.news {
                continue;
            }
            drop(s.wake.wait_timeout(st, Duration::from_millis(250)));
        }
    }
    /// The first track with pictures is seen, and all sounds are heard.
    fn seat(&mut self, taps: &[Arc<Tap>]) {
        let film = taps.iter().find(|t| t.feed.video);
        let want: Vec<&Arc<Tap>> = taps.iter().filter(|t| !t.feed.video).chain(film).collect();
        self.seats.retain(|s| want.iter().any(|t| Arc::ptr_eq(t, &s.ear.tap)));
        for t in want {
            if self.seats.iter().all(|s| !Arc::ptr_eq(t, &s.ear.tap)) {
                let s = self.s.clone();
                let ear = Ear::new(t, move || {
                    lock(&s.m).news = true;
                    s.wake.notify_one();
                });
                self.seats.push(Seat { ear, dec: None, broken: 0, out: None, hz: 0, spare: SPARE, volume: -1., rise: 0, mute: false });
            }
        }
    }
    /// Does what there is to do, and says whether there is more.
    fn turn(&mut self, playing: bool, volume: f32, visible: bool, size: (i32, i32)) -> bool {
        let s = self.s.clone();
        let mut more = false;
        let mut heard = false;
        for seat in self.seats.iter_mut().filter(|s| !s.ear.tap.feed.video) {
            if playing {
                heard |= seat.hear(volume, &s.tell);
            } else {
                heard |= seat.ear.waits() > 0;
                seat.ear.skip();
                if seat.volume >= 0. {
                    seat.quiet();
                }
            }
        }
        if heard {
            self.since.get_or_insert_with(Instant::now);
        }
        let film = self.seats.iter_mut().find(|s| s.ear.tap.feed.video);
        let has = film.is_some();
        if let Some(seat) = film {
            let there = self.screen.now.is_some();
            if there && (!playing || !visible) {
                // It goes on with a picture that needs none of those that nobody has seen.
                seat.ear.skip();
                self.slept = true;
                if visible {
                    self.screen.put(&s, 0, false, 0, size);
                }
            } else {
                if std::mem::take(&mut self.slept) {
                    seat.ear.tear();
                }
                let on = seat.ear.tap.on.load(Relaxed);
                if there && !on && !self.dark {
                    self.dark = true;
                    black(&s, size);
                } else if on && std::mem::take(&mut self.dark) {
                    self.screen.size = (0, 0);
                }
                if let Some(Piece::Film(p, colours)) = seat.ear.take() {
                    more = seat.ear.waits() > 0;
                    match cook(seat, &p, colours) {
                        Ok(Some(pic)) => {
                            self.screen.now = Some(pic);
                            if on && !more {
                                let pts = p.pts;
                                self.screen.put(&s, pts, true, 0, size);
                            } else {
                                let mut st = lock(&s.m);
                                (st.shown, st.dropped) = (st.shown + 1, st.dropped + on as u32);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => (s.tell)(Ev::Warn(e)),
                    }
                } else if on {
                    // Only its size may be another one.
                    self.screen.put(&s, 0, false, 0, size);
                }
            }
        }
        let ready = if has { self.screen.now.is_some() || self.since.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) } else { self.since.is_some() };
        if ready && !self.known {
            self.known = true;
            let mut st = lock(&s.m);
            // What it has in the way of tracks, for those who ask.
            let one = |codec| Arc::new(Track { id: 0, codec, extra: vec![], size: (0, 0), pixel: (1, 1), turn: 0, rate: 48_000, channels: 2 });
            if has {
                st.tracks.push(one(Codec::Vp8));
            }
            if self.seats.iter().any(|s| !s.ear.tap.feed.video) {
                st.tracks.push(one(Codec::Opus));
            }
            st.ready = 4;
            drop(st);
            (s.tell)(Ev::Known);
            (s.tell)(Ev::Ready(4));
            more = true;
        }
        if playing && self.known && self.ticked.elapsed() > Duration::from_millis(250) {
            self.ticked = Instant::now();
            (s.tell)(Ev::Time);
        }
        more
    }
}
/// Shows a picture without anything on it.
fn black(s: &Shared, size: (i32, i32)) {
    let (w, h) = if size.0 > 0 && size.1 > 0 { size } else { (2, 2) };
    let mut bm = crate::apart::shared::picture(w, h);
    (bm.w, bm.h, bm.solid) = (w, h, true);
    bm.px.fill(0xff00_0000);
    let shown = Shown { bm: Arc::new(bm), pts: 0, due: Instant::now() };
    let mut st = lock(&s.m);
    (st.frame, st.told) = (Some(shown.clone()), true);
    drop(st);
    (s.show)(&shown);
    (s.tell)(Ev::Frame);
}
/// Decodes a picture.
fn cook(seat: &mut Seat, p: &Packet, colours: Option<(bool, bool)>) -> Result<Option<Picture>, String> {
    if seat.dec.as_ref().is_none_or(|d| *d.track != *p.track) {
        // With one thread each picture comes out at once.
        seat.dec = Some(Decoder::new(&p.track, 1)?);
    }
    let d = seat.dec.as_mut().unwrap();
    d.told = colours;
    let mut last = None;
    let mut bad = !d.send(Some(p));
    loop {
        match d.take() {
            Step::Frame(raw) => last = d.picture(raw).or(last),
            Step::Failed => {
                bad = true;
                break;
            }
            _ => break,
        }
    }
    if bad && last.is_none() {
        seat.broken += 1;
        seat.dec = None;
        seat.ear.tear();
        if seat.broken == 20 {
            return Err("The pictures cannot be decoded.".into());
        }
    }
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(key: bool) -> Piece {
        let track = Arc::new(Track { id: 0, codec: Codec::Vp8, extra: vec![], size: (0, 0), pixel: (1, 1), turn: 0, rate: 0, channels: 0 });
        Piece::Film(Arc::new(Packet { track, pts: 0, dts: 0, dur: 0, key, data: vec![0; 9].into(), veil: None }), None)
    }
    /// Pictures begin with one that needs none before it, and it is asked for until it comes.
    #[test]
    fn films_begin_with_a_key() {
        let f = Feed::new(true);
        let n = Arc::new(Mutex::new(0));
        let m = n.clone();
        f.on_key(Some(Box::new(move || *m.lock().unwrap() += 1)));
        let t = Tap::new(f.clone());
        assert!(!f.heard());
        let e = Ear::new(&t, || {});
        assert!(f.heard() && *n.lock().unwrap() == 1);
        f.push(film(false));
        assert!(e.take().is_none() && *n.lock().unwrap() == 2);
        f.push(film(true));
        f.push(film(false));
        assert!(e.waits() == 2 && *n.lock().unwrap() == 2);
        e.tear();
        f.push(film(false));
        assert!(e.waits() == 0 && *n.lock().unwrap() == 4);
        t.over.store(true, Relaxed);
        f.push(film(true));
        assert_eq!(e.waits(), 0);
        drop(e);
        assert!(!f.heard());
    }
    /// What is switched off is silent, and nobody has to listen for ever.
    #[test]
    fn silence() {
        let f = Feed::new(false);
        let (a, b) = (Tap::new(f.clone()), Tap::new(f.clone()));
        b.on.store(false, Relaxed);
        let (x, y) = (Ear::new(&a, || {}), Ear::new(&b, || {}));
        f.push(Piece::Sound(8000, Arc::new(vec![[0.5; 2]; 80])));
        let of = |e: &Ear| match e.take() {
            Some(Piece::Sound(8000, s)) => (s.len(), s[0][0]),
            _ => (0, 0.),
        };
        assert_eq!((of(&x), of(&y)), ((80, 0.5), (80, 0.)));
        for _ in 0..3000 {
            f.push(Piece::Sound(8000, Arc::new(vec![[0.5; 2]; 80])));
        }
        assert!(x.waits() < 1300);
    }
}
