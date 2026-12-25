//! Sound output through ALSA, which leads to PipeWire or PulseAudio on most desktops.
use super::av::{functions, Dl};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void};
use std::collections::VecDeque;
use std::ptr::null_mut;
use crate::apart::{self, inside, shared::Map};
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

type P = *mut c_void;
functions!(Api {
    snd_pcm_open: fn(*mut P, *const c_char, c_int, c_int) -> c_int;
    snd_pcm_set_params: fn(P, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int;
    snd_pcm_avail_update: fn(P) -> c_long;
    snd_pcm_writei: fn(P, *const c_void, usize) -> c_long;
    snd_pcm_delay: fn(P, *mut c_long) -> c_int;
    snd_pcm_start: fn(P) -> c_int;
    snd_pcm_drop: fn(P) -> c_int;
    snd_pcm_prepare: fn(P) -> c_int;
    snd_pcm_recover: fn(P, c_int, c_int) -> c_int;
    snd_pcm_close: fn(P) -> c_int;
    snd_lib_error_set_handler: fn(Option<unsafe extern "C" fn()>) -> c_int;
});

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        /// Takes the place of printing messages. It ignores its arguments, however many there are.
        unsafe extern "C" fn quiet() {}
        let a = Api::load(&[Dl::open("libasound.so.2")?])?;
        // SAFETY: a caller cleans up after its own arguments in the C calling conventions of Linux.
        unsafe { (a.snd_lib_error_set_handler)(Some(quiet)) };
        Some(a)
    })
    .as_ref()
}

/// An open output for pairs of samples.
struct Out {
    a: &'static Api,
    p: P,
    running: bool,
    size: usize,
}

impl Out {
    fn open(rate: u32) -> Option<Out> {
        let a = api()?;
        let mut p = null_mut();
        // SAFETY: as documented; the handle is closed when it goes.
        unsafe {
            const NONBLOCK: c_int = 1;
            if (a.snd_pcm_open)(&mut p, c"default".as_ptr(), 0, NONBLOCK) < 0 || p.is_null() {
                return None;
            }
            let mut o = Out { a, p, running: false, size: 0 };
            // Signed 16 bits, interleaved, converted if the device has another rate.
            if (a.snd_pcm_set_params)(p, if cfg!(target_endian = "little") { 2 } else { 3 }, 3, 2, rate, 1, ROOM) < 0 {
                return None;
            }
            o.size = o.room()?.0;
            (o.size > 0).then_some(o)
        }
    }
    /// How many pairs fit now, and whether it had run dry. `None` if the device is gone.
    fn room(&mut self) -> Option<(usize, bool)> {
        // SAFETY: the handle is open.
        let mut n = unsafe { (self.a.snd_pcm_avail_update)(self.p) };
        let dry = n < 0;
        if dry {
            // It ran dry, or the computer was asleep.
            self.running = false;
            n = unsafe {
                if (self.a.snd_pcm_recover)(self.p, n as c_int, 1) < 0 {
                    return None;
                }
                (self.a.snd_pcm_avail_update)(self.p)
            };
        }
        usize::try_from(n).ok().map(|n| (n, dry))
    }
    /// Writes as many pairs as fit and returns their number.
    fn write(&mut self, s: &[[i16; 2]]) -> usize {
        // SAFETY: the buffer holds that many frames of two samples.
        let n = unsafe { (self.a.snd_pcm_writei)(self.p, s.as_ptr().cast(), s.len()) };
        usize::try_from(n).unwrap_or(0)
    }
    /// Starts playing what has been written.
    fn start(&mut self) {
        if !self.running {
            // SAFETY: starting twice only returns an error.
            unsafe { (self.a.snd_pcm_start)(self.p) };
            self.running = true;
        }
    }
    /// Pairs that have been written but not heard yet.
    fn delay(&self) -> usize {
        let mut d = 0;
        // SAFETY: writes one number.
        if unsafe { (self.a.snd_pcm_delay)(self.p, &mut d) } < 0 { 0 } else { d.max(0) as usize }
    }
    /// Lets the device rest. Only silence may be left in it.
    fn stop(&mut self) {
        // SAFETY: the handle is open.
        unsafe {
            (self.a.snd_pcm_drop)(self.p);
            (self.a.snd_pcm_prepare)(self.p);
        }
        self.running = false;
    }
}
impl Drop for Out {
    fn drop(&mut self) {
        // SAFETY: closed once.
        unsafe { (self.a.snd_pcm_close)(self.p) };
    }
}

/// Size of the device's buffer in microseconds.
const ROOM: c_uint = 160_000;

/// What the player hands over. Sound never starts, stops or jumps at once: that is a loud click,
/// whatever the volume of the sound itself.
#[derive(Default)]
struct Reel {
    hz: u32,
    /// Pairs that wait; the first is the next one for the device.
    q: VecDeque<[f32; 2]>,
    /// Counts pairs since the start: the first in `q`.
    head: u64,
    /// The rest of what was playing before a jump.
    old: VecDeque<[f32; 2]>,
    playing: bool,
    /// Nothing will follow.
    ended: bool,
    over: bool,
    gone: bool,
    volume: f32,
    /// How loud it is now because of the volume, and because it fades in or out.
    now: f32,
    /// Pairs until it is silent; as many as `ramp()` when it is not fading.
    fade: usize,
    /// The device is off, and somebody has to say when there is something to do.
    resting: bool,
    /// Written to the device in all, and what: from which pair on which one of ours, if any.
    out: u64,
    log: VecDeque<(u64, Option<u64>)>,
    /// How much the device had not played yet at an instant.
    left: Option<(u64, Instant)>,
    /// Where all this is noted for the process that it belongs to.
    seen: Option<Map>,
}

/// How long fading takes, in pairs.
fn ramp(hz: u32) -> usize {
    (hz / 125).max(1) as usize
}
impl Reel {
    fn ramp(&self) -> usize {
        ramp(self.hz)
    }
    fn note(&mut self) {
        if let Some(m) = self.seen.take() {
            // SAFETY: large enough, and only made of atomic numbers.
            unsafe { &*m.place::<Seen>() }.note(self);
            self.seen = Some(m);
        }
    }
    /// Notes that the next pair for the device is this one of ours.
    fn mark(&mut self, of: Option<u64>) {
        let at = self.out;
        let same = match (self.log.back(), of) {
            (Some((a, Some(b))), Some(c)) => at.wrapping_sub(*a) == c.wrapping_sub(*b),
            (Some((_, None)), None) => true,
            _ => false,
        };
        if !same {
            self.log.push_back((at, of));
        }
    }
    /// Adds up to `want` pairs to `to`. If more has to come, there is time to wait for it (`calm`).
    fn take(&mut self, want: usize, calm: bool, to: &mut Vec<[i16; 2]>) {
        let (from, end) = (to.len(), to.len() + want);
        let ramp = self.ramp();
        while to.len() < end {
            let room = end - to.len();
            // The end of what was there before goes first.
            let past = !self.old.is_empty();
            let have = if past { self.old.len() } else { self.q.len() };
            let up = !past && self.playing && !self.over && have > ramp;
            let n = if up {
                room.min(have - ramp)
            } else {
                // If more is about to come, there is no need to fade out yet.
                if !past && self.playing && !self.over && !self.ended && (calm || to.len() > from) {
                    return;
                }
                if self.fade == 0 {
                    if past {
                        self.old.clear();
                        continue;
                    }
                    if self.ended {
                        self.head += have as u64;
                        self.q.clear();
                    }
                    break;
                }
                room.min(have).min(self.fade)
            };
            if n == 0 {
                // There was not enough left to fade out.
                self.fade = 0;
                break;
            }
            self.mark((!past).then_some(self.head));
            let step = 100. / self.hz as f32;
            for _ in 0..n {
                let s = if past { self.old.pop_front() } else { self.q.pop_front() }.unwrap_or_default();
                self.fade = if up { (self.fade + 1).min(ramp) } else { self.fade - 1 };
                self.now += (self.volume - self.now).clamp(-step, step);
                let k = self.fade as f32 / ramp as f32 * self.now * 32767.;
                to.push(s.map(|s| (s * k).round().clamp(-32768., 32767.) as i16));
            }
            self.out += n as u64;
            if !past {
                self.head += n as u64;
            }
        }
        let n = end - to.len();
        if n > 0 {
            self.mark(None);
            to.resize(end, [0; 2]);
            self.out += n as u64;
        }
    }
    /// Which pair is heard now. `None` while it is silent.
    fn heard(&mut self) -> Option<u64> {
        let (left, at) = self.left?;
        let at = self.out.saturating_sub(left.saturating_sub((at.elapsed().as_secs_f64() * self.hz as f64) as u64));
        while self.log.get(1).is_some_and(|l| l.0 <= at) {
            self.log.pop_front();
        }
        let l = self.log.front().filter(|l| l.0 <= at)?;
        l.1.map(|n| n + at - l.0)
    }
}

#[derive(Default)]
struct Line {
    m: Mutex<Reel>,
    wake: Condvar,
}
impl Line {
    fn lock(&self) -> MutexGuard<'_, Reel> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// There is no device any more.
    fn leave(&self) {
        let mut r = self.lock();
        r.gone = true;
        r.note();
    }
    /// Feeds the device. Nothing else happens on this thread, so nothing can hold it up.
    fn run(&self, hz: u32) {
        // The sound before this one may still be fading out on a device that takes only one.
        let mut tries = if api().is_some() { 20 } else { 1 };
        let mut o = loop {
            if let Some(o) = Out::open(hz) {
                break o;
            }
            tries -= 1;
            if tries == 0 {
                self.leave();
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        let ms = |n: usize| hz as usize * n / 1000;
        // More is kept ready if it ever was too little.
        let mut goal = ms(80).min(o.size);
        let mut l = vec![];
        let mut quiet: Option<Instant> = None;
        loop {
            let Some((room, dry)) = o.room() else {
                self.leave();
                return;
            };
            let fill = o.size.saturating_sub(room);
            let mut r = self.lock();
            if dry {
                // What it had is lost, and it begins anew.
                goal = (goal + ms(40)).min(o.size);
                r.fade = 0;
            }
            let idle = r.fade == 0 && r.old.is_empty() && (r.q.is_empty() || !r.playing || r.over);
            if !idle {
                quiet = None;
            } else if r.over && (!o.running || quiet.is_some_and(|q| q.elapsed() > Duration::from_millis(200))) {
                return;
            } else if !o.running || quiet.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(500) {
                // Only silence is left. A short break is not worth turning the device off: that throws away what it
                // has, and as it takes whole blocks, nobody knows exactly whether the end of a sound is among it.
                if o.running {
                    o.stop();
                }
                (r.left, r.resting, quiet) = (None, true, None);
                r.log.clear();
                r.note();
                self.wake.wait(r).unwrap_or_else(|e| e.into_inner()).resting = false;
                continue;
            }
            l.clear();
            // Devices take a whole block at a time, and nobody says how large it is.
            let want = goal.saturating_sub(fill);
            r.take(want, fill > goal * 5 / 8, &mut l);
            drop(r);
            if !l.is_empty() {
                let n = o.write(&l);
                if n > 0 {
                    o.start();
                }
                if n < l.len() {
                    // Lost, because the device has just run dry.
                    let mut r = self.lock();
                    r.out -= (l.len() - n) as u64;
                    r.log.clear();
                }
            }
            let left = o.delay() as u64;
            let mut r = self.lock();
            r.left = Some((left, Instant::now()));
            r.note();
            // Whoever changes something wakes it up.
            let w = if l.len() < want { 8 } else { 25 };
            drop(self.wake.wait_timeout(r, Duration::from_millis(w)));
        }
    }
}

/// What the process of a tab can see of its sound, in memory of the browser. `turn` is odd while something
/// changes.
#[repr(C)]
pub struct Seen {
    turn: AtomicU32,
    gone: AtomicU32,
    head: AtomicU64,
    out: AtomicU64,
    /// Nothing is heard if it is `NONE`.
    left: AtomicU64,
    /// In nanoseconds since the start of the program.
    at: AtomicU64,
    log: [[AtomicU64; 2]; 16],
}
const NONE: u64 = u64::MAX;
impl Seen {
    fn note(&self, r: &mut Reel) {
        // Forgets what has been heard.
        r.heard();
        let turn = self.turn.load(Relaxed);
        self.turn.store(turn | 1, Relaxed);
        fence(Release);
        self.gone.store(r.gone as u32, Relaxed);
        self.head.store(r.head, Relaxed);
        self.out.store(r.out, Relaxed);
        self.left.store(r.left.map_or(NONE, |l| l.0), Relaxed);
        self.at.store(r.left.map_or(0, |l| l.1.saturating_duration_since(crate::apart::start()).as_nanos() as u64), Relaxed);
        let mut l = r.log.iter();
        for s in &self.log {
            let (at, of) = l.next().map_or((NONE, NONE), |l| (l.0, l.1.unwrap_or(NONE)));
            s[0].store(at, Relaxed);
            s[1].store(of, Relaxed);
        }
        self.turn.store((turn | 1).wrapping_add(1), Release);
    }
    fn read<T>(&self, f: impl Fn(&Seen) -> T) -> T {
        loop {
            let turn = self.turn.load(Acquire);
            if turn & 1 == 0 {
                let v = f(self);
                fence(Acquire);
                if self.turn.load(Relaxed) == turn {
                    return v;
                }
            }
            std::thread::yield_now();
        }
    }
    fn heard(&self, hz: u32) -> Option<u64> {
        let (out, left, at, log) = self.read(|s| (s.out.load(Relaxed), s.left.load(Relaxed), s.at.load(Relaxed), s.log.each_ref().map(|l| (l[0].load(Relaxed), l[1].load(Relaxed)))));
        if left == NONE {
            return None;
        }
        let gone = (crate::apart::start() + Duration::from_nanos(at)).elapsed().as_secs_f64() * hz as f64;
        let at = out.saturating_sub(left.saturating_sub(gone as u64));
        let l = log.iter().take_while(|l| l.0 != NONE && l.0 <= at).last()?;
        (l.1 != NONE).then(|| l.1 + at - l.0)
    }
}

/// Plays sound on a thread of its own.
pub enum Speaker {
    Here(Here),
    /// The browser does it for the process of a tab.
    There(Voice),
}
/// Sound that the browser plays for this process.
pub struct Voice {
    id: u32,
    hz: u32,
    map: Map,
    /// How many pairs there have been in all, and up to where they have been forgotten.
    added: AtomicU64,
    floor: AtomicU64,
}
impl Voice {
    pub fn new(id: u32, hz: u32, map: Map) -> Option<Voice> {
        (map.len >= size_of::<Seen>()).then_some(Voice { id, hz, map, added: AtomicU64::new(0), floor: AtomicU64::new(0) })
    }
    fn seen(&self) -> &Seen {
        // SAFETY: large enough, and only made of atomic numbers.
        unsafe { &*self.map.place() }
    }
    fn say(&self, what: apart::Sound) {
        inside::me().inspect(|t| t.sound(self.id, what));
    }
}
impl Drop for Voice {
    fn drop(&mut self) {
        self.say(apart::Sound::Drop);
    }
}

impl Speaker {
    pub fn new(hz: u32) -> Option<Speaker> {
        match inside::me() {
            Some(t) => t.voice(hz).map(Speaker::There),
            None => Here::new(hz).map(Speaker::Here),
        }
    }
    /// There is no device.
    pub fn gone(&self) -> bool {
        match self {
            Speaker::Here(s) => s.0.lock().gone,
            Speaker::There(v) => v.seen().gone.load(Relaxed) != 0,
        }
    }
    /// Adds sound and returns the number of its first pair.
    pub fn add(&self, s: impl IntoIterator<Item = [f32; 2]>) -> u64 {
        match self {
            Speaker::Here(l) => l.add(s),
            Speaker::There(v) => {
                let b: Vec<u8> = s.into_iter().flat_map(|p| [p[0].to_le_bytes(), p[1].to_le_bytes()]).flatten().collect();
                let n = b.len() as u64 / 8;
                inside::me().filter(|_| n > 0).inspect(|t| t.add_sound(v.id, b));
                v.added.fetch_add(n, Relaxed)
            }
        }
    }
    /// The last part of what waits and the first of what comes do not belong together.
    pub fn seam(&self) {
        match self {
            Speaker::Here(l) => l.seam(),
            Speaker::There(v) => v.say(apart::Sound::Seam),
        }
    }
    /// How many pairs of sound fade in or out at a time.
    pub fn ramp(&self) -> usize {
        match self {
            Speaker::Here(l) => l.0.lock().ramp(),
            Speaker::There(v) => ramp(v.hz),
        }
    }
    /// How many pairs wait.
    pub fn waits(&self) -> usize {
        match self {
            Speaker::Here(l) => l.0.lock().q.len(),
            Speaker::There(v) => {
                let head = v.seen().read(|s| s.head.load(Relaxed)).max(v.floor.load(Relaxed));
                v.added.load(Relaxed).saturating_sub(head) as usize
            }
        }
    }
    pub fn play(&self, volume: f32) {
        match self {
            Speaker::Here(l) => l.play(volume),
            Speaker::There(v) => v.say(apart::Sound::Play(volume)),
        }
    }
    /// Fades out. Returns the pair with which it will go on.
    pub fn pause(&self) -> u64 {
        match self {
            Speaker::Here(l) => l.pause(),
            Speaker::There(v) => inside::me().and_then(|t| t.pause_sound(v.id)).unwrap_or(v.added.load(Relaxed)),
        }
    }
    /// Nothing more will come.
    pub fn end(&self) {
        match self {
            Speaker::Here(l) => l.0.lock().ended = true,
            Speaker::There(v) => v.say(apart::Sound::End),
        }
    }
    /// Forgets what waits and returns the number of the next pair.
    pub fn cut(&self) -> u64 {
        match self {
            Speaker::Here(l) => l.cut(),
            Speaker::There(v) => {
                let n = v.added.load(Relaxed);
                v.floor.store(n, Relaxed);
                v.say(apart::Sound::Cut);
                n
            }
        }
    }
    /// Which pair is heard now. `None` while it is silent.
    pub fn heard(&self) -> Option<u64> {
        match self {
            Speaker::Here(l) => l.0.lock().heard(),
            Speaker::There(v) => v.seen().heard(v.hz),
        }
    }
}

/// The sound of this process.
pub struct Here(Arc<Line>);
impl Here {
    fn new(hz: u32) -> Option<Here> {
        Here::start(hz, None)
    }
    /// The same for a tab, which looks at `seen`.
    pub fn for_tab(hz: u32, seen: Map) -> Option<Here> {
        (seen.len >= size_of::<Seen>()).then(|| Here::start(hz, Some(seen)))?
    }
    fn start(hz: u32, seen: Option<Map>) -> Option<Here> {
        let l = Arc::new(Line::default());
        (l.lock().hz, l.lock().now, l.lock().seen) = (hz, -1., seen);
        l.lock().note();
        let s = l.clone();
        std::thread::Builder::new().name("sound".into()).stack_size(256 << 10).spawn(move || s.run(hz)).ok()?;
        Some(Here(l))
    }
    pub fn add(&self, s: impl IntoIterator<Item = [f32; 2]>) -> u64 {
        let mut r = self.0.lock();
        let n = r.head + r.q.len() as u64;
        r.q.extend(s);
        r.ended = false;
        if r.resting && r.playing {
            self.0.wake.notify_one();
        }
        n
    }
    pub fn seam(&self) {
        let mut r = self.0.lock();
        let k = r.ramp().min(r.q.len());
        let at = r.q.len() - k;
        r.q.range_mut(at..).enumerate().for_each(|(i, s)| *s = s.map(|s| s * (1. - (i + 1) as f32 / k as f32)));
    }
    /// How many seconds wait.
    pub fn waits(&self) -> usize {
        let r = self.0.lock();
        r.q.len() / r.hz.max(1) as usize
    }
    pub fn play(&self, volume: f32) {
        let mut r = self.0.lock();
        if r.now < 0. {
            r.now = volume;
        }
        r.volume = volume;
        if !std::mem::replace(&mut r.playing, true) {
            drop(r);
            self.0.wake.notify_one();
        }
    }
    pub fn pause(&self) -> u64 {
        let mut r = self.0.lock();
        let was = std::mem::take(&mut r.playing);
        let rest = if was && r.old.is_empty() { r.fade } else { 0 };
        let n = r.head + rest.min(r.q.len()) as u64;
        drop(r);
        self.0.wake.notify_one();
        n
    }
    pub fn end(&self) {
        self.0.lock().ended = true;
    }
    pub fn cut(&self) -> u64 {
        let mut r = self.0.lock();
        let n = r.ramp().min(r.q.len());
        r.head += r.q.len() as u64;
        let q = std::mem::take(&mut r.q);
        if r.fade > 0 && r.old.is_empty() {
            r.old.extend(q.into_iter().take(n));
        }
        r.note();
        r.head
    }
}
impl Drop for Here {
    fn drop(&mut self) {
        self.0.lock().over = true;
        self.0.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HZ: u32 = 48000;
    fn tone(from: usize, n: usize) -> impl Iterator<Item = [f32; 2]> {
        (from..from + n).map(|i| [(i as f32 * 440. * std::f32::consts::TAU / HZ as f32).sin() * 0.9; 2])
    }
    /// A tab gets the same answers through the memory that both see.
    #[test]
    fn seen_from_a_tab() {
        let (map, fd) = Map::for_others(4096).unwrap();
        let v = Voice::new(1, HZ, Map::open(fd, false).unwrap()).unwrap();
        let mut r = reel(6000);
        r.seen = Some(map);
        let mut l = vec![];
        for n in [1000, 300, 2000, 9000, 100] {
            r.take(n, false, &mut l);
            for left in [0, 400, 1500, 4000] {
                r.left = Some((left, Instant::now() + Duration::from_secs(9)));
                r.note();
                assert_eq!(v.seen().heard(HZ), r.heard(), "{n} {left}");
                assert_eq!(v.seen().read(|s| s.head.load(Relaxed)), r.head);
            }
        }
        r.left = None;
        r.note();
        assert_eq!(v.seen().heard(HZ), None);
        std::mem::forget(v);
    }
    fn reel(n: usize) -> Reel {
        Reel { hz: HZ, playing: true, volume: 1., now: 1., q: tone(30, n).collect(), ..Default::default() }
    }
    /// The largest step from one sample to the next. The tone alone has steps of up to 1700.
    fn step(l: &[[i16; 2]]) -> i32 {
        l.windows(2).map(|w| (w[0][0] as i32 - w[1][0] as i32).abs()).max().unwrap()
    }

    #[test]
    fn nothing_clicks() {
        let quiet = |l: &[[i16; 2]]| assert!(l[0][0].abs() < 1800 && step(l) < 1800 && l.last() == Some(&[0; 2]), "{} {} {:?}", l[0][0], step(l), l.last());
        // Pausing.
        let (mut r, mut l) = (reel(9000), vec![]);
        r.take(4000, false, &mut l);
        assert!((r.head, l.iter().any(|s| s[0] > 29000)) == (4000, true));
        r.playing = false;
        r.take(4000, false, &mut l);
        assert!((r.head, r.out, l.len()) == (4384, 8000, 8000));
        quiet(&l);
        // Going on where it stopped.
        r.playing = true;
        l.clear();
        r.take(2000, false, &mut l);
        assert_eq!(r.head, 6384);
        assert!(l[0][0].abs() < 1800 && step(&l) < 1800);
        // Running out of sound: it waits as long as it can.
        l.clear();
        r.take(9000, true, &mut l);
        assert_eq!((l.len(), r.q.len()), (9000 - 6384 - 384, 384));
        r.take(500, false, &mut l);
        assert_eq!((r.q.len(), r.fade), (0, 0));
        assert!(step(&l) < 1800 && l.last() == Some(&[0; 2]));
        // The end.
        let (mut r, mut l) = (Reel { ended: true, ..reel(3000) }, vec![]);
        r.take(4000, false, &mut l);
        assert_eq!(l.len(), 4000);
        quiet(&l);
        // Changing the volume.
        let (mut r, mut l) = (reel(9000), vec![]);
        r.take(3000, false, &mut l);
        r.volume = 0.;
        r.take(3000, false, &mut l);
        quiet(&l);
    }

    #[test]
    fn jumps_and_seams_fade() {
        let s = Here(Arc::new(Line { m: Mutex::new(reel(6000)), ..Default::default() }));
        let mut l = vec![];
        s.0.lock().take(1000, false, &mut l);
        assert_eq!((s.cut(), s.waits()), (6000, 0));
        assert_eq!(s.add(tone(77, 5000)), 6000);
        s.0.lock().take(2000, false, &mut l);
        assert!(step(&l) < 1800, "{}", step(&l));
        // Before the jump, the fading rest, and what came after it.
        assert_eq!(s.0.lock().log, [(0, Some(0)), (1000, None), (1384, Some(6000))]);
        s.0.lock().left = Some((0, Instant::now() + Duration::from_secs(9)));
        assert_eq!(s.0.lock().heard(), Some(6000 + 3000 - 1384));
        s.seam();
        s.0.lock().take(3000, false, &mut l);
        assert!(step(&l) < 1800);
        assert_eq!(s.pause(), s.0.lock().head + 384);
    }
}
