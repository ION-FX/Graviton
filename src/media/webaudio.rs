//! The Web Audio API: sound that a page puts together out of nodes, as the standard says.
//!
//! What is to be heard is worked out on a thread of its own for each context, somewhat ahead of the speaker.
//! What is only wanted as numbers (`OfflineAudioContext`) is worked out as fast as it goes, by a few threads
//! for all of them. Neither ever runs script: that changes the graph under a lock, and hears of news by a
//! message to its page, after which it asks what there is.
mod bus;
mod convolve;
mod decode;
mod fft;
mod graph;
mod nodes;
mod param;
mod squeeze;
mod wave;

use super::player::live::{Feed, Tap};
use super::sound::Speaker;
use bus::{Bus, Q};
use convolve::{Convolve, Room};
pub use decode::{decode_poll, decode_start};
use graph::{Graph, Mode, To};
use nodes::*;
use param::{Ev, Param, What};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use wave::Wave;

/// Sound as it is in a buffer. All channels are as long as the first.
pub struct Pcm {
    pub ch: Vec<Vec<f32>>,
    pub rate: f64,
}
impl Pcm {
    pub fn len(&self) -> usize {
        self.ch.first().map_or(0, Vec::len)
    }
}

/// What is worked out for a page to have, not to hear.
struct Work {
    out: Vec<Vec<f32>>,
    len: u64,
    /// The page wants to change something at these frames.
    stops: BTreeSet<u64>,
    state: State,
}
#[derive(Clone, Copy, PartialEq)]
enum State {
    New,
    Runs,
    Waits,
    Done,
}
struct Shared {
    g: Mutex<Graph>,
    work: Option<Mutex<Work>>,
    cv: Condvar,
    closed: AtomicBool,
    running: AtomicBool,
    /// There is a thread that plays it.
    played: AtomicBool,
    frame: AtomicU64,
    late: AtomicUsize,
    /// Tells the page that there is something new, once until it asks.
    tell: Box<dyn Fn() + Send + Sync>,
    told: AtomicBool,
}
impl Shared {
    fn graph(&self) -> MutexGuard<'_, Graph> {
        self.g.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn news(&self) {
        if !self.told.swap(true, SeqCst) {
            (self.tell)();
        }
    }
}
struct Engine {
    on: Arc<Shared>,
    host: usize,
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.on.closed.store(true, SeqCst);
        self.on.cv.notify_all();
    }
}

thread_local! {
    static ALL: RefCell<HashMap<u32, Engine>> = RefCell::new(HashMap::new());
    /// The buffers that nodes have, by who has them and the number that script has given them.
    static HELD: RefCell<HashMap<(usize, u32), Weak<Pcm>>> = RefCell::new(HashMap::new());
}

/// This document is gone, and all that it plays with it.
pub fn close_host_key(host: usize) {
    ALL.with(|c| c.borrow_mut().retain(|_, e| e.host != host));
    HELD.with(|c| c.borrow_mut().retain(|k, _| k.0 != host));
    decode::forget(host);
}

// ---------------------------------------------------------------- the threads

/// So many threads play at the most, in a process.
const PLAYERS: usize = 64;
static PLAYING: AtomicUsize = AtomicUsize::new(0);

/// What a speaker plays at a rate that it takes: each pair becomes so many, or of so many one is made.
struct Fit {
    more: usize,
    fewer: usize,
    last: [f32; 2],
}
impl Fit {
    fn new(hz: u32) -> Fit {
        Fit { more: 8000usize.div_ceil(hz as usize), fewer: if hz > 192_000 { 4 } else { 1 }, last: [0.; 2] }
    }
    /// So many of the speaker's pairs are so many of ours.
    fn ours(&self, n: usize) -> usize {
        n * self.fewer / self.more
    }
    fn run(&mut self, l: &mut Vec<[f32; 2]>) {
        if self.fewer > 1 {
            let mean = |c: &[[f32; 2]]| [0, 1].map(|k| c.iter().map(|p| p[k]).sum::<f32>() / c.len() as f32);
            *l = l.chunks(self.fewer).map(mean).collect();
        } else if self.more > 1 {
            let n = self.more;
            *l = l.iter().flat_map(|p| {
                let was = std::mem::replace(&mut self.last, *p);
                (1..=n).map(move |i| [0, 1].map(|k| was[k] + (p[k] - was[k]) * i as f32 / n as f32))
            }).collect();
        }
    }
}

fn play(s: Arc<Shared>, hz: u32) {
    let mut fit = Fit::new(hz);
    let mut speaker = Speaker::new((hz as usize * fit.more / fit.fewer) as u32);
    let mut playing = false;
    let mut pairs: Vec<[f32; 2]> = Vec::with_capacity(8192);
    let target = (hz as usize * 180 / 1000).max(2048);
    let mut heard: Option<u64> = None;
    let mut change = Instant::now();
    let mut was = false;
    let mut clock: Option<(Instant, u64)> = None;
    let turn = |g: &mut Graph, to: &mut Vec<[f32; 2]>| {
        g.turn();
        let b = g.out();
        let r = b.ch(b.n.min(2) - 1);
        let fit = |v: f32| if v.is_nan() { 0. } else { v.clamp(-1., 1.) };
        to.extend(b.ch(0).iter().zip(r).map(|(l, r)| [fit(*l), fit(*r)]));
    };
    while !s.closed.load(SeqCst) {
        let mut pause = false;
        let news;
        {
            let mut g = s.graph();
            let run = s.running.load(SeqCst);
            if run {
                if !was {
                    change = Instant::now();
                    heard = speaker.as_ref().and_then(|o| o.heard());
                }
                let stalled = speaker.as_ref().is_none_or(|o| {
                    let h = o.heard();
                    if h != heard {
                        (heard, change) = (h, Instant::now());
                    }
                    o.gone() || change.elapsed() > Duration::from_millis(if heard.is_some() { 120 } else { 70 })
                });
                if stalled {
                    // Without a speaker the time goes on all the same.
                    (speaker, playing) = (None, false);
                    let (start, base) = *clock.get_or_insert_with(|| (Instant::now(), g.frame));
                    let due = base + (start.elapsed().as_secs_f64() * hz as f64) as u64;
                    for _ in 0..64 {
                        if g.frame + Q as u64 <= due {
                            turn(&mut g, &mut pairs);
                        }
                    }
                } else if let Some(waits) = speaker.as_ref().map(|o| fit.ours(o.waits())).filter(|w| *w < target) {
                    clock = None;
                    while pairs.len() < (target - waits).min(8192) {
                        turn(&mut g, &mut pairs);
                    }
                }
            } else {
                (pause, playing, clock) = (playing, false, None);
            }
            was = run;
            s.frame.store(g.frame, SeqCst);
            news = !g.ended.is_empty();
        }
        if news {
            s.news();
        }
        if let Some(o) = &speaker {
            if !pairs.is_empty() {
                fit.run(&mut pairs);
                o.add(pairs.drain(..));
            }
            if was && !playing {
                o.play(1.0);
                playing = true;
            } else if pause {
                o.pause();
            }
        }
        s.late.store(speaker.as_ref().map_or(0, |o| fit.ours(o.waits())), SeqCst);
        pairs.clear();
        let ms = if !was { 40 } else if speaker.is_some() { 2 } else { 4 };
        let g = s.graph();
        if !s.closed.load(SeqCst) {
            drop(s.cv.wait_timeout(g, Duration::from_millis(ms)));
        }
    }
    if let Some(o) = speaker.filter(|_| playing) {
        o.pause();
    }
}

/// What is to be worked out, and how many threads do it.
static JOBS: Mutex<(VecDeque<Arc<Shared>>, usize)> = Mutex::new((VecDeque::new(), 0));

fn render(s: Arc<Shared>) {
    let mut j = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    j.0.push_back(s);
    let most = std::thread::available_parallelism().map_or(1, |n| n.get() - 1).clamp(1, 3);
    if j.1 < most && std::thread::Builder::new().name("sound".into()).stack_size(1 << 20).spawn(work).is_ok() {
        j.1 += 1;
    }
}
fn work() {
    loop {
        let s = {
            let mut j = JOBS.lock().unwrap_or_else(|e| e.into_inner());
            match j.0.pop_front() {
                Some(s) => s,
                None => {
                    j.1 -= 1;
                    return;
                }
            }
        };
        // None of them keeps the others waiting for long.
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(&s, Duration::from_millis(50)))).unwrap_or(true);
        if !done {
            JOBS.lock().unwrap_or_else(|e| e.into_inner()).0.push_back(s);
        }
    }
}
/// Works for so long. Says whether that was all for now.
fn step(s: &Shared, time: Duration) -> bool {
    let (Some(w), start) = (&s.work, Instant::now()) else { return true };
    while start.elapsed() < time {
        if s.closed.load(SeqCst) {
            return true;
        }
        let mut g = s.graph();
        let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..32 {
            let at = g.frame;
            let ends = at >= w.len;
            if ends || w.stops.remove(&at) {
                w.state = if ends { State::Done } else { State::Waits };
                s.frame.store(at, SeqCst);
                drop((g, w));
                s.news();
                return true;
            }
            g.turn();
            let (b, n) = (g.out(), (w.len - at).min(Q as u64) as usize);
            for (i, o) in w.out.iter_mut().enumerate() {
                // One channel is silence, which is there already.
                if !b.quiet && i < b.n {
                    o[at as usize..][..n].copy_from_slice(&b.ch(i)[..n]);
                }
            }
        }
        s.frame.store(g.frame, SeqCst);
        if !g.ended.is_empty() {
            drop((g, w));
            s.news();
        }
    }
    false
}

// ---------------------------------------------------------------- what script does

fn with<T: Default>(id: u32, f: impl FnOnce(&Shared, &mut Graph) -> T) -> T {
    let s = ALL.with(|c| c.borrow().get(&id).map(|e| e.on.clone()));
    s.map(|s| f(&s, &mut s.graph())).unwrap_or_default()
}
fn within<T: Default>(id: u32, node: u32, f: impl FnOnce(&mut graph::Node, f64, f64) -> T) -> T {
    with(id, |_, g| {
        let (now, hz) = (g.now(), g.hz);
        g.node(node).map(|n| f(n, now, hz)).unwrap_or_default()
    })
}

/// A new context. With a length it is one whose sound the page gets, and nobody hears.
pub fn open(host: usize, hz: f64, channels: usize, len: u64, tell: impl Fn() + Send + Sync + 'static) -> u32 {
    static NO: AtomicU32 = AtomicU32::new(1);
    let channels = channels.clamp(1, bus::MOST);
    let work = (len > 0).then(|| Mutex::new(Work { out: vec![], len, stops: BTreeSet::new(), state: State::New }));
    let on = Arc::new(Shared {
        g: Mutex::new(Graph::new(if hz >= 1. { hz } else { 48_000. }, channels)),
        work,
        cv: Condvar::new(),
        closed: AtomicBool::new(false),
        running: AtomicBool::new(false),
        played: AtomicBool::new(false),
        frame: AtomicU64::new(0),
        late: AtomicUsize::new(0),
        tell: Box::new(tell),
        told: AtomicBool::new(false),
    });
    let id = NO.fetch_add(1, Relaxed);
    ALL.with(|c| c.borrow_mut().insert(id, Engine { on, host }));
    id
}
pub fn close(id: u32) {
    let e = ALL.with(|c| c.borrow_mut().remove(&id));
    drop(e);
}
/// Nobody hears it any more, but script can still look at what is there.
pub fn end(id: u32) {
    ALL.with(|c| {
        if let Some(e) = c.borrow().get(&id) {
            e.on.closed.store(true, SeqCst);
            e.on.cv.notify_all();
        }
    });
}
/// How many frames have been worked out that are still to be heard.
pub fn late(id: u32) -> f64 {
    ALL.with(|c| c.borrow().get(&id).map_or(0., |e| e.on.late.load(SeqCst) as f64))
}
/// How many frames there have been.
pub fn time(id: u32) -> f64 {
    ALL.with(|c| c.borrow().get(&id).map_or(0., |e| e.on.frame.load(SeqCst) as f64))
}
/// Goes on or waits. Says no if that cannot be.
pub fn run(id: u32, on: bool) -> bool {
    let Some(s) = ALL.with(|c| c.borrow().get(&id).map(|e| e.on.clone())) else { return false };
    if let Some(w) = &s.work {
        let channels = s.graph().node(graph::DEST).map_or(1, |n| n.count);
        let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
        if !on || matches!(w.state, State::Runs | State::Done) {
            return false;
        }
        if w.state == State::New {
            // There may not be so much room.
            for _ in 0..channels {
                let mut v: Vec<f32> = vec![];
                if v.try_reserve_exact(w.len as usize).is_err() {
                    w.out.clear();
                    return false;
                }
                v.resize(w.len as usize, 0.);
                w.out.push(v);
            }
        }
        w.state = State::Runs;
        drop(w);
        render(s);
        return true;
    }
    let g = s.graph();
    s.running.store(on, SeqCst);
    s.frame.store(g.frame, SeqCst);
    let hz = g.hz as u32;
    drop(g);
    s.cv.notify_all();
    if on && !s.played.swap(true, SeqCst) {
        let t = s.clone();
        let ok = PLAYING.fetch_add(1, SeqCst) < PLAYERS
            && std::thread::Builder::new().name("webaudio".into()).stack_size(1 << 20).spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| play(t, hz)));
                PLAYING.fetch_sub(1, SeqCst);
            }).is_ok();
        if !ok {
            PLAYING.fetch_sub(1, SeqCst);
            s.played.store(false, SeqCst);
            s.running.store(false, SeqCst);
        }
        return ok;
    }
    true
}
/// It is to wait before this frame. Says no if that is over or has been said before.
pub fn stop_at(id: u32, frame: u64) -> bool {
    let Some(s) = ALL.with(|c| c.borrow().get(&id).map(|e| e.on.clone())) else { return false };
    let g = s.graph();
    let Some(w) = &s.work else { return false };
    let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
    // It has begun this one already, unless it waits before it.
    let over = if w.state == State::Runs { frame <= g.frame && g.frame > 0 } else { frame < g.frame };
    !over && frame < w.len && w.stops.insert(frame)
}
/// What script has not been told yet, two numbers each: 0 and a node that has ended, 1 and the frame at which it waits, or 2
/// once all is there.
pub fn news(id: u32) -> Vec<f64> {
    let Some(s) = ALL.with(|c| c.borrow().get(&id).map(|e| e.on.clone())) else { return vec![] };
    if !s.told.swap(false, SeqCst) {
        return vec![];
    }
    let mut g = s.graph();
    let mut all: Vec<f64> = std::mem::take(&mut g.ended).into_iter().flat_map(|n| [0., n as f64]).collect();
    match s.work.as_ref().map(|w| w.lock().unwrap_or_else(|e| e.into_inner()).state) {
        Some(State::Waits) => all.extend([1., g.frame as f64]),
        Some(State::Done) => all.extend([2., 0.]),
        _ => {}
    }
    all
}
/// All channels of what has been worked out.
pub fn take(id: u32) -> Vec<Vec<u8>> {
    let Some(s) = ALL.with(|c| c.borrow().get(&id).map(|e| e.on.clone())) else { return vec![] };
    let Some(w) = &s.work else { return vec![] };
    let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
    if w.state != State::Done {
        return vec![];
    }
    std::mem::take(&mut w.out).into_iter().map(|c| c.iter().flat_map(|v| v.to_ne_bytes()).collect()).collect()
}

/// The kinds of nodes, by the numbers that `media.js` has for them. `params` has five numbers for each parameter: what it
/// is, what it is by itself, the least, the most, and whether one value counts for a piece.
pub fn node(ctx: u32, kind: u32, a: f64, b: f64, params: &[f64]) -> u32 {
    let l = params.chunks_exact(5).map(|p| {
        let (lo, hi) = if p[2] <= p[3] { (p[2], p[3]) } else { (f32::MIN as f64, f32::MAX as f64) };
        Param::new(p[0], p[1], lo, hi, p[4] != 0.)
    }).collect::<Vec<_>>();
    with(ctx, |_, g| {
        let n = l.len();
        let (kind, need, ins, outs) = match kind {
            1 => (Kind::Gain, 1, 1, 1),
            2 => (Kind::Pan, 1, 1, 1),
            3 => (Kind::Space(Box::new(Space { model: 1, set: [1., 10_000., 1., 360., 360., 0.] })), 6, 1, 1),
            4 => (Kind::Biquad(Biquad::default()), 4, 1, 1),
            5 => (Kind::Sound(Box::default()), 2, 0, 1),
            6 => (Kind::Tone(Box::default()), 2, 0, 1),
            7 => (Kind::Steady(When::default()), 1, 0, 1),
            8 => (Kind::Squeeze(Box::new(squeeze::Squeeze::new(g.hz))), 5, 1, 1),
            9 => (Kind::Look(Box::default()), 0, 1, 1),
            10 => {
                let most = a * g.hz;
                if !(0. ..=(1u64 << 26) as f64).contains(&most) || !g.room(most as usize) {
                    return 0;
                }
                (Kind::Late(Box::new(Late::new(most))), 1, 1, 1)
            }
            11 => (Kind::Convolve(None), 0, 1, 1),
            12 => (Kind::Bend(Box::default()), 0, 1, 1),
            13 => (Kind::Split, 0, 1, b as usize),
            14 => (Kind::Merge, 0, a as usize, 1),
            _ => return 0,
        };
        if n != need { 0 } else { g.add(kind, l, ins, outs) }
    })
}
/// A filter that is given by its numbers.
pub fn iir(ctx: u32, forward: Vec<f64>, back: Vec<f64>) -> u32 {
    if forward.is_empty() || back.first().is_none_or(|v| *v == 0. || !v.is_finite()) {
        return 0;
    }
    with(ctx, |_, g| g.add(Kind::Iir(Box::new(Iir::new(forward, back))), vec![], 1, 1))
}
/// A node that has the sound of a track, and one that makes a track.
pub fn hear(ctx: u32, tap: &Arc<Tap>) -> u32 {
    with(ctx, |_, g| g.add(Kind::Hear(Box::new(Hear::new(tap))), vec![], 0, 1))
}
pub fn tell(ctx: u32, feed: Arc<Feed>) -> u32 {
    with(ctx, |_, g| g.add(Kind::Tell(Box::new(Tell::new(feed))), vec![], 1, 0))
}
pub fn leave(ctx: u32, node: u32) {
    with(ctx, |_, g| g.leave(node))
}
fn to(at: u32, param: bool) -> To {
    if param { To::Param(at) } else { To::In(at) }
}
pub fn connect(ctx: u32, src: u32, out: u32, dst: u32, at: u32, param: bool) -> bool {
    with(ctx, |_, g| g.tie(src, out, dst, to(at, param)))
}
/// What is less than 0 can be any.
pub fn disconnect(ctx: u32, src: u32, out: i32, dst: i32, at: i32, param: bool) -> bool {
    let some = |v: i32| u32::try_from(v).ok();
    with(ctx, |_, g| g.untie(src, some(out), some(dst), some(at).map(|v| to(v, param))))
}
/// Changes one thing about a node that is no parameter.
pub fn put(ctx: u32, node: u32, what: u32, v: f64) {
    within(ctx, node, |n, _, _| match (what, &mut n.kind) {
        (0, _) => n.count = (v as usize).clamp(1, bus::MOST),
        (1, _) => n.mode = [Mode::Max, Mode::Clamped, Mode::Explicit][(v as usize).min(2)],
        (2, _) => n.speakers = v == 0.,
        (3, Kind::Biquad(b)) => b.kind = v as u32,
        (3, Kind::Tone(t)) => t.wave = known(v as u32),
        (3, Kind::Space(s)) => s.model = v as u32,
        (3, Kind::Bend(b)) => b.times = v as u32,
        (4, Kind::Sound(s)) => s.looped = v != 0.,
        (5, Kind::Sound(s)) => s.from = v,
        (6, Kind::Sound(s)) => s.to = v,
        (7, Kind::Look(l)) => l.forget(),
        (10..=15, Kind::Space(s)) => s.set[what as usize - 10] = v,
        _ => {}
    })
}
fn floats(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]])).collect()
}
/// Gives a node numbers to work with: a buffer, a curve, or the parts of a wave. `key` is the number that script has given
/// to a buffer. `flag` says whether it is made as loud as others.
pub fn data(host: usize, ctx: u32, node: u32, key: u32, rate: f64, flag: bool, l: &[&[u8]]) -> bool {
    let sound = || {
        let len = l.iter().map(|b| b.len() / 4).max().unwrap_or(0);
        let mut ch: Vec<Vec<f32>> = l.iter().map(|b| floats(b)).collect();
        ch.iter_mut().for_each(|c| c.resize(len, 0.));
        Pcm { ch, rate }
    };
    enum For {
        Sound,
        Room(f64),
        Curve,
        Wave,
    }
    let kind = within(ctx, node, |n, _, hz| match &n.kind {
        Kind::Sound(_) => Some(For::Sound),
        Kind::Convolve(_) => Some(For::Room(hz)),
        Kind::Bend(_) => Some(For::Curve),
        Kind::Tone(_) => Some(For::Wave),
        _ => None,
    });
    // It is made before the graph is held, as it can take a while.
    let kind = match kind {
        Some(For::Sound) if l.is_empty() => Made::Sound(None),
        Some(For::Sound) => Made::Sound(Some(HELD.with(|c| {
            let mut c = c.borrow_mut();
            // The same buffer is often played many times. If nothing in it has changed, one is enough for all.
            let same = |p: &Arc<Pcm>| p.rate == rate && p.ch.len() == l.len() && p.ch.iter().zip(l).all(|(a, b)| a.len() == b.len() / 4 && a.iter().zip(b.chunks_exact(4)).all(|(a, b)| a.to_ne_bytes() == b));
            if let Some(p) = c.get(&(host, key)).and_then(Weak::upgrade).filter(same) {
                return p;
            }
            let p = Arc::new(sound());
            if c.len() > 64 && c.len().is_power_of_two() {
                c.retain(|_, w| w.strong_count() > 0);
            }
            c.insert((host, key), Arc::downgrade(&p));
            p
        }))),
        Some(For::Room(_)) if l.is_empty() || l[0].len() < 4 => Made::Room(None),
        Some(For::Room(hz)) if matches!(l.len(), 1 | 2 | 4) => Made::Room(Some(Box::new(Convolve::new(Arc::new(Room::new(&sound().ch, hz, flag)))))),
        Some(For::Curve) => Made::Curve(l.first().map(|b| floats(b).into()).filter(|c: &Arc<[f32]>| c.len() > 1)),
        Some(For::Wave) if l.len() == 2 => Made::Wave(Arc::new(Wave::new(floats(l[0]).into_iter().zip(floats(l[1])).skip(1).collect(), flag))),
        _ => return false,
    };
    enum Made {
        Sound(Option<Arc<Pcm>>),
        Room(Option<Box<Convolve>>),
        Curve(Option<Arc<[f32]>>),
        Wave(Arc<Wave>),
    }
    within(ctx, node, |n, _, _| {
        match (kind, &mut n.kind) {
            (Made::Sound(p), Kind::Sound(s)) => s.pcm = p,
            (Made::Room(c), Kind::Convolve(o)) => *o = c,
            (Made::Curve(c), Kind::Bend(b)) => b.curve = c,
            (Made::Wave(w), Kind::Tone(t)) => t.wave = Some(w),
            _ => return false,
        }
        true
    })
}
/// `len` is how much of a buffer is played at most, if it is not less than 0.
pub fn start(ctx: u32, node: u32, when: f64, offset: f64, len: f64) {
    within(ctx, node, |n, now, _| {
        let w = match &mut n.kind {
            Kind::Sound(s) => {
                (s.offset, s.length) = (offset.max(0.), (len >= 0.).then_some(len));
                &mut s.when
            }
            Kind::Tone(t) => &mut t.when,
            Kind::Steady(w) => w,
            _ => return,
        };
        w.start = Some(when.max(now));
    })
}
pub fn stop(ctx: u32, node: u32, when: f64) {
    within(ctx, node, |n, now, _| {
        let w = match &mut n.kind {
            Kind::Sound(s) => &mut s.when,
            Kind::Tone(t) => &mut t.when,
            Kind::Steady(w) => w,
            _ => return,
        };
        w.stop = when.max(now);
    })
}

fn param<T: Default>(ctx: u32, node: u32, slot: u32, f: impl FnOnce(&mut Param, f64) -> T) -> T {
    within(ctx, node, |n, now, _| n.params.get_mut(slot as usize).map(|p| f(p, now)).unwrap_or_default())
}
pub fn param_get(ctx: u32, node: u32, slot: u32) -> Option<f64> {
    param(ctx, node, slot, |p, _| Some(p.get() as f64))
}
pub fn param_set(ctx: u32, node: u32, slot: u32, v: f64) -> bool {
    param(ctx, node, slot, |p, now| p.set(v, now))
}
pub fn param_slow(ctx: u32, node: u32, slot: u32, slow: bool) {
    param(ctx, node, slot, |p, _| p.slow = slow)
}
/// 0 set, 1 straight, 2 by the same factor, 3 closer and closer with the time constant `x`, 4 nothing from then on, 5 as it is
/// then. Says no if a curve is in the way.
pub fn param_plan(ctx: u32, node: u32, slot: u32, kind: u32, v: f64, t: f64, x: f64) -> bool {
    param(ctx, node, slot, |p, now| {
        let what = match kind {
            0 => What::Set,
            1 => What::Lin,
            2 => What::Exp,
            3 => What::Target(x),
            4 => {
                p.cancel(t, now);
                return true;
            }
            _ => {
                p.hold(t, now);
                return true;
            }
        };
        p.add(Ev { t, v, what }, now)
    })
}
pub fn param_curve(ctx: u32, node: u32, slot: u32, t: f64, time: f64, curve: &[u8]) -> bool {
    let l = floats(curve);
    l.len() > 1 && time > 0. && param(ctx, node, slot, |p, now| p.add(Ev { t, v: 0., what: What::Curve(time, l.into()) }, now))
}

/// What script wants to know of a node: the last `a` values (0), how loud `a / 2` frequencies are (1), what a filter does with
/// the tones in `tones` (2: how loud, then how turned), or by how much sound is being made less loud (3).
pub fn ask(ctx: u32, node: u32, what: u32, a: f64, b: f64, tones: &[u8]) -> Vec<u8> {
    let l: Vec<f32> = with(ctx, |_, g| {
        let (frame, hz) = (g.frame, g.hz);
        let Some(n) = g.node(node) else { return vec![] };
        let set: Vec<f64> = n.params.iter().map(|p| p.get() as f64).collect();
        let two = |(mut x, y): (Vec<f32>, Vec<f32>)| {
            x.extend(y);
            x
        };
        match (what, &mut n.kind) {
            (0, Kind::Look(l)) => l.time(a as usize),
            (1, Kind::Look(l)) => l.tones(a as usize, b, frame),
            (2, Kind::Biquad(f)) => two(f.answer(hz, [set[0], set[1], set[2], set[3]], &floats(tones))),
            (2, Kind::Iir(f)) => two(f.answer(hz, &floats(tones))),
            (3, Kind::Squeeze(s)) => vec![s.meter],
            _ => vec![],
        }
    });
    l.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANY: [f64; 3] = [f32::MIN as f64, f32::MAX as f64, 0.];
    fn bytes(l: &[f32]) -> Vec<u8> {
        l.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }
    fn wait(id: u32) -> Vec<f64> {
        for _ in 0..2000 {
            let n = news(id);
            if !n.is_empty() {
                return n;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("nothing has happened");
    }
    fn done(id: u32) -> Vec<Vec<f32>> {
        take(id).iter().map(|c| floats(c)).collect()
    }

    /// From the beginning to the end, as a page does it, with a stop on the way.
    #[test]
    fn sound_that_nobody_hears() {
        let c = open(77, 48_000., 2, 1000, || {});
        let s = node(c, 5, 0., 0., &[[1., 1.], [0., 0.]].map(|v| [v[0], v[1], ANY[0], ANY[1], 1.]).concat());
        let g = node(c, 1, 0., 0., &[0.5, 1., ANY[0], ANY[1], 0.]);
        assert!(s > 0 && g > s && node(c, 1, 0., 0., &[]) == 0 && node(c, 99, 0., 0., &[]) == 0 && node(999_999, 1, 0., 0., &[0.; 5]) == 0);
        let (l, r) = (bytes(&[1.; 600]), bytes(&[-1.; 600]));
        assert!(data(77, c, s, 1, 48_000., false, &[&l, &r]) && connect(c, s, 0, g, 0, false) && connect(c, g, 0, 1, 0, false));
        start(c, s, 100. / 48_000., 0., -1.);
        assert!(stop_at(c, 512) && !stop_at(c, 512) && !stop_at(c, 1024) && news(c).is_empty());
        assert!(run(c, true) && !run(c, true));
        assert_eq!(wait(c), [1., 512.]);
        assert!(time(c) == 512. && take(c).is_empty() && !stop_at(c, 384));
        assert!(param_set(c, g, 0, 0.25) && param_get(c, g, 0) == Some(0.25));
        assert!(run(c, true));
        let mut l = wait(c);
        if l == [0., s as f64] {
            l.extend(wait(c));
        }
        assert_eq!(l, [0., s as f64, 2., 0.]);
        let o = done(c);
        assert_eq!((o.len(), o[0].len(), o[1].len(), time(c)), (2, 1000, 1000, 1024.));
        for i in 0..1000 {
            let v = if !(100..700).contains(&i) { 0. } else if i < 512 { 0.5 } else { 0.25 };
            assert_eq!((o[0][i], o[1][i]), (v, -v), "{i}");
        }
        close(c);
        assert!(!run(c, true) && param_get(c, g, 0).is_none() && !stop_at(c, 0));
    }

    /// Many at a time, some of which never end, do not hold up each other.
    #[test]
    fn all_of_them_get_their_turn() {
        let long: Vec<u32> = (0..4).map(|_| open(78, 8000., 1, 1 << 27, || {})).collect();
        long.iter().for_each(|c| assert!(run(*c, true)));
        let c = open(79, 8000., 1, 100, || {});
        assert!(run(c, true));
        assert_eq!(wait(c), [2., 0.]);
        assert_eq!(done(c), [vec![0.; 100]]);
        close_host_key(78);
        close_host_key(79);
        assert!(long.iter().all(|c| !run(*c, true)));
        for _ in 0..500 {
            if JOBS.lock().unwrap().0.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("what nobody wants any more is still worked at");
    }

    #[test]
    fn rates_that_no_speaker_has() {
        let run = |hz: u32, l: &[f32]| {
            let (mut f, mut v) = (Fit::new(hz), l.iter().map(|v| [*v, -v]).collect::<Vec<_>>());
            f.run(&mut v);
            assert!(v.iter().all(|p| p[0] == -p[1]) && f.ours(v.len()) == l.len() && (8000..=192_000).contains(&(hz as usize * f.more / f.fewer)));
            v.iter().map(|p| p[0]).collect::<Vec<_>>()
        };
        assert_eq!(run(48_000, &[1., 2., 3.]), [1., 2., 3.]);
        assert_eq!(run(4000, &[1., 2., 0.]), [0.5, 1., 1.5, 2., 1., 0.]);
        assert_eq!(run(768_000, &[1., 2., 3., 4., 5., 5., 5., 5.]), [2.5, 5.]);
        run(3000, &[1.; 9]);
        run(192_001, &[1.; 8]);
        run(7999, &[1.; 8]);
    }

    /// The time goes on whether there is a speaker or not, and stands still when the page says so.
    #[test]
    fn what_is_heard_goes_on() {
        let c = open(80, 48_000., 2, 0, || {});
        let s = node(c, 7, 0., 0., &[0., 0., ANY[0], ANY[1], 0.]);
        start(c, s, 0., 0., -1.);
        stop(c, s, 0.01);
        assert!(connect(c, s, 0, 1, 0, false) && time(c) == 0. && run(c, true));
        assert_eq!(wait(c), [0., s as f64]);
        assert!(time(c) >= 480. && run(c, false));
        let t = time(c);
        std::thread::sleep(Duration::from_millis(60));
        assert!(time(c) == t && take(c).is_empty());
        close(c);
        assert_eq!(time(c), 0.);
    }

    /// The same buffer is there once, until something in it changes.
    #[test]
    fn buffers_are_shared() {
        let c = open(81, 48_000., 1, 10, || {});
        let one = || node(c, 5, 0., 0., &[1., 1., ANY[0], ANY[1], 1., 0., 0., ANY[0], ANY[1], 1.]);
        let (a, b, d) = (one(), one(), one());
        let x = bytes(&[1., 2., 3.]);
        let y = bytes(&[1., 2., 4.]);
        for (n, l) in [(a, &x), (b, &x), (d, &y)] {
            assert!(data(81, c, n, 5, 48_000., false, &[l]));
        }
        let of = |n| within(c, n, |n, _, _| if let Kind::Sound(s) = &n.kind { s.pcm.clone() } else { None }).unwrap();
        assert!(Arc::ptr_eq(&of(a), &of(b)) && !Arc::ptr_eq(&of(a), &of(d)) && of(d).ch[0][2] == 4. && of(a).ch[0][2] == 3.);
        // One whose bytes a page has taken away is silent, and does not stand in the way.
        assert!(data(81, c, a, 6, 48_000., false, &[&x, &[]]) && of(a).ch[1] == [0.; 3]);
        assert!(data(81, c, a, 0, 0., false, &[]));
        close_host_key(81);
        assert!(HELD.with(|h| h.borrow().is_empty()));
    }
}
