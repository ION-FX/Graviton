//! Sound output through ALSA on Linux (which leads to PipeWire or PulseAudio on most desktops),
//! and through the Win32 `waveOut` device on Windows. The mixer and its fade envelope are shared.
#[cfg(unix)]
use super::av::{functions, Dl};
#[cfg(unix)]
use std::ffi::{c_char, c_int, c_long, c_uint};
use std::ffi::c_void;
use std::collections::VecDeque;
use std::ptr::null_mut;
use crate::apart::{self, inside, shared::Map};
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
#[cfg(unix)]
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type P = *mut c_void;
#[cfg(unix)]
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

#[cfg(unix)]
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
#[cfg(unix)]
struct Out {
    a: &'static Api,
    p: P,
    running: bool,
    size: usize,
}

#[cfg(unix)]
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
#[cfg(unix)]
impl Drop for Out {
    fn drop(&mut self) {
        // SAFETY: closed once.
        unsafe { (self.a.snd_pcm_close)(self.p) };
    }
}

/// Size of the device's buffer in microseconds.
#[cfg(unix)]
const ROOM: c_uint = 160_000;

/// Bookkeeping of fixed-size blocks for the `waveOut` backend. It is separate from the Win32
/// handles so tests can drive it with simulated hardware and check every block transition.
#[cfg(any(windows, test))]
struct Blocks {
    /// Pairs that fit in one block.
    chunk: usize,
    /// Pairs in each block.
    len: Vec<usize>,
    /// Blocks given to the device and not finished yet, in the order they play.
    queued: VecDeque<usize>,
    /// Blocks free to fill; the last is the next one taken.
    free: Vec<usize>,
}
#[cfg(any(windows, test))]
impl Blocks {
    const COUNT: usize = 32;
    fn new(hz: u32) -> Blocks {
        // Blocks of about 5 ms: 32 of them hold 160 ms, as the ALSA buffer does.
        let chunk = (hz as usize / 200).max(1);
        Blocks { chunk, len: vec![0; Self::COUNT], queued: VecDeque::new(), free: (0..Self::COUNT).rev().collect() }
    }
    fn size(&self) -> usize {
        self.chunk * Self::COUNT
    }
    /// Recycles blocks the device reports as done.
    fn reap(&mut self, mut done: impl FnMut(usize) -> bool) {
        let mut q = VecDeque::with_capacity(self.queued.len());
        while let Some(i) = self.queued.pop_front() {
            if done(i) { self.free.push(i); } else { q.push_back(i); }
        }
        self.queued = q;
    }
    fn room(&self) -> usize {
        self.free.len() * self.chunk
    }
    /// Pairs handed to the device that it has not finished yet.
    fn delay(&self) -> usize {
        self.queued.iter().map(|&i| self.len[i]).sum()
    }
    /// Hands blocks filled from `s` to `put`, which returns false if the device refused one.
    fn push(&mut self, s: &[[i16; 2]], mut put: impl FnMut(usize, &[[i16; 2]]) -> bool) -> usize {
        let mut off = 0;
        while off < s.len() {
            let Some(i) = self.free.pop() else { break };
            let n = (s.len() - off).min(self.chunk);
            if !put(i, &s[off..off + n]) {
                self.free.push(i);
                break;
            }
            self.len[i] = n;
            self.queued.push_back(i);
            off += n;
        }
        off
    }
    /// Takes all blocks back after a device reset, which has marked them done.
    fn reset(&mut self) {
        self.queued.clear();
        self.free = (0..Self::COUNT).rev().collect();
        self.len.fill(0);
    }
}

#[cfg(windows)]
#[repr(C)]
struct WaveFormatEx {
    format: u16,
    channels: u16,
    rate: u32,
    bytes_per_sec: u32,
    align: u16,
    bits: u16,
    extra: u16,
}
#[cfg(windows)]
#[repr(C)]
struct WaveHdr {
    data: *mut u8,
    len: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut WaveHdr,
    reserved: usize,
}
#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn waveOutOpen(h: *mut P, dev: u32, fmt: *const WaveFormatEx, callback: usize, instance: usize, flags: u32) -> u32;
    fn waveOutClose(h: P) -> u32;
    fn waveOutPrepareHeader(h: P, wh: *mut WaveHdr, size: u32) -> u32;
    fn waveOutUnprepareHeader(h: P, wh: *mut WaveHdr, size: u32) -> u32;
    fn waveOutWrite(h: P, wh: *mut WaveHdr, size: u32) -> u32;
    fn waveOutRestart(h: P) -> u32;
    fn waveOutReset(h: P) -> u32;
}

/// An open Windows waveform output for pairs of 16-bit samples.
#[cfg(windows)]
struct Slot {
    hdr: Box<WaveHdr>,
    buf: Box<[[i16; 2]]>,
}
#[cfg(windows)]
struct Out {
    h: P,
    slots: Vec<Slot>,
    blocks: Blocks,
    running: bool,
    size: usize,
}
#[cfg(windows)]
impl Out {
    fn open(rate: u32) -> Option<Out> {
        let fmt = WaveFormatEx {
            // WAVE_FORMAT_PCM, stereo, signed 16 bits little-endian.
            format: 1,
            channels: 2,
            rate,
            bytes_per_sec: rate * 4,
            align: 4,
            bits: 16,
            extra: 0,
        };
        let mut h = null_mut();
        // SAFETY: format and handle out-pointer are valid; no callback runs (CALLBACK_NULL).
        if unsafe { waveOutOpen(&mut h, u32::MAX, &fmt, 0, 0, 0) } != 0 || h.is_null() {
            return None;
        }
        let blocks = Blocks::new(rate);
        let mut slots = Vec::with_capacity(Blocks::COUNT);
        for _ in 0..Blocks::COUNT {
            let mut buf = vec![[0; 2]; blocks.chunk].into_boxed_slice();
            let hdr = Box::new(WaveHdr {
                data: buf.as_mut_ptr().cast::<u8>(),
                len: (blocks.chunk * 4) as u32,
                recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            });
            slots.push(Slot { hdr, buf });
        }
        let mut o = Out { h, slots, size: blocks.size(), blocks, running: false };
        const HDR_BYTES: u32 = size_of::<WaveHdr>() as u32;
        // Prepare each header once; they stay prepared across writes until closed.
        // SAFETY: each header and its buffer live in boxes at fixed addresses until drop.
        let ok = o.slots.iter_mut().all(|s| {
            let hp: *mut WaveHdr = &mut *s.hdr;
            unsafe { waveOutPrepareHeader(o.h, hp, HDR_BYTES) == 0 }
        });
        ok.then_some(o)
    }
    fn hdr(&self, i: usize) -> *mut WaveHdr {
        &*self.slots[i].hdr as *const WaveHdr as *mut WaveHdr
    }
    fn reap(&mut self) {
        const DONE: u32 = 1; // WHDR_DONE
        let hdrs: Vec<*mut WaveHdr> = (0..self.slots.len()).map(|i| self.hdr(i)).collect();
        // SAFETY: only reads flags of headers owned by this open device.
        self.blocks.reap(|i| unsafe { (*hdrs[i]).flags & DONE != 0 });
    }
    /// How many pairs fit now, and whether it had run dry. `None` if the device is gone.
    fn room(&mut self) -> Option<(usize, bool)> {
        self.reap();
        let dry = self.running && self.blocks.queued.is_empty();
        if dry {
            self.running = false;
        }
        Some((self.blocks.room(), dry))
    }
    /// Writes as many pairs as fit and returns their number.
    fn write(&mut self, s: &[[i16; 2]]) -> usize {
        self.reap();
        const HDR_BYTES: u32 = size_of::<WaveHdr>() as u32;
        let h = self.h;
        let mut hdrs: Vec<*mut WaveHdr> = (0..self.slots.len()).map(|i| self.hdr(i)).collect();
        let dsts: Vec<*mut [i16; 2]> = self.slots.iter().map(|s| s.buf.as_ptr() as *mut [i16; 2]).collect();
        self.blocks.push(s, |i, part| {
            // SAFETY: the slot is free, so the device is not reading it; `part` fits `chunk`.
            unsafe {
                std::ptr::copy_nonoverlapping(part.as_ptr(), dsts[i], part.len());
                (*hdrs[i]).len = (part.len() * 4) as u32;
                (*hdrs[i]).recorded = 0;
                (*hdrs[i]).flags &= !1; // clear WHDR_DONE; WHDR_PREPARED stays set
                waveOutWrite(h, hdrs[i], HDR_BYTES) == 0
            }
        })
    }
    fn start(&mut self) {
        if !self.running {
            // SAFETY: a no-op for a device that is already playing.
            unsafe { waveOutRestart(self.h) };
            self.running = true;
        }
    }
    fn delay(&mut self) -> usize {
        self.reap();
        self.blocks.delay()
    }
    /// Lets the device rest. `Line::run` only calls this once the fade has finished and only
    /// silence is left in the queue, so resetting cuts nothing audible.
    fn stop(&mut self) {
        // SAFETY: the handle is open; all buffers belong to us and are marked done by reset.
        unsafe { waveOutReset(self.h) };
        self.blocks.reset();
        self.running = false;
    }
}
#[cfg(windows)]
impl Drop for Out {
    fn drop(&mut self) {
        const HDR_BYTES: u32 = size_of::<WaveHdr>() as u32;
        // SAFETY: reset stops playback before any header is unprepared or memory freed; close is last.
        unsafe {
            waveOutReset(self.h);
            for i in 0..self.slots.len() {
                waveOutUnprepareHeader(self.h, self.hdr(i), HDR_BYTES);
            }
            waveOutClose(self.h);
        }
    }
}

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
        #[cfg(unix)]
        let mut tries = if api().is_some() { 20 } else { 1 };
        #[cfg(windows)]
        let mut tries = 20;
        let mut o = loop {
            // Nobody waits for it any more.
            if self.lock().over {
                return;
            }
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

/// How many threads feed a device, in this whole process. One whose sound has been let go lives a
/// moment longer, so a tab that lets go and asks anew all the time would add threads without end.
/// A tab holds 32 sounds at most and a page seldom more than a few, so this is far from what is used.
static LIVE: AtomicU32 = AtomicU32::new(0);
const MOST: u32 = 256;
/// A place among them, given back when its thread ends, however it ends.
struct Live;
impl Live {
    fn new() -> Option<Live> {
        if LIVE.fetch_add(1, Relaxed) >= MOST {
            LIVE.fetch_sub(1, Relaxed);
            return None;
        }
        Some(Live)
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Relaxed);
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
        let live = Live::new()?;
        let l = Arc::new(Line::default());
        (l.lock().hz, l.lock().now, l.lock().seen) = (hz, -1., seen);
        l.lock().note();
        let s = l.clone();
        let run = move || {
            // Kept until the thread ends, and given back as well if it never starts.
            let _live = live;
            s.run(hz)
        };
        std::thread::Builder::new().name("sound".into()).stack_size(256 << 10).spawn(run).ok()?;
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
    #[cfg(any(target_os = "linux", windows))] // elsewhere tabs are in the same process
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

    /// Drives `Reel` and the `Blocks` queue of the Windows backend together against simulated
    /// hardware: no sample step may click, no reset may discard audible samples, and every frame
    /// written must either have been played or still be sitting in the device queue.
    #[test]
    fn block_queue_never_clicks_or_loses_frames() {
        let mut blocks = Blocks::new(HZ);
        assert_eq!(blocks.size(), HZ as usize / 200 * Blocks::COUNT);
        let mut buf = vec![vec![[0i16; 2]; blocks.chunk]; Blocks::COUNT];
        let mut done = vec![false; Blocks::COUNT];
        let mut playhead = 0usize;
        let (mut consumed, mut discarded, mut resets) = (0u64, 0u64, 0u64);
        let line = Line { m: Mutex::new(Reel { hz: HZ, volume: 1., now: 1., playing: true, ..Default::default() }), wake: Condvar::new() };
        let s = Here(Arc::new(line));
        let mut l = vec![];
        // One continuous 440 Hz sine, fed by pair index so only the mixer and device queue can introduce steps.
        let mut pair_idx = s.add(tone(0, HZ as usize));
        let mut heard: Vec<[i16; 2]> = vec![];
        let size = blocks.size();
        let goal = (HZ as usize * 80 / 1000).min(size);
        let mut quiet_ticks = 0usize;
        // 2 seconds in 2.5 ms ticks (120 pairs), with the driver waking every 5 ms.
        for tick in 0..(HZ as usize * 2 / 120) {
            // Simulated sound card consumes 120 pairs per 2.5 ms.
            let mut want_play = 120;
            while want_play > 0 {
                if blocks.queued.is_empty() {
                    playhead = 0;
                    break;
                }
                let i = blocks.queued[0];
                if done[i] {
                    blocks.reap(|k| done[k]);
                    playhead = 0;
                    continue;
                }
                let avail = blocks.len[i] - playhead;
                let n = avail.min(want_play);
                heard.extend_from_slice(&buf[i][playhead..playhead + n]);
                playhead += n;
                consumed += n as u64;
                want_play -= n;
                if playhead == blocks.len[i] {
                    done[i] = true;
                    playhead = 0;
                }
            }
            blocks.reap(|k| done[k]);

            let ms = tick * 5 / 2;
            if tick % 2 == 0 {
                // Pauses, jumps, volume changes, seams, a starved gap and the end.
                match ms {
                    40 => { s.pause(); }
                    120 => { s.play(0.8); }
                    200 => { pair_idx = s.cut(); }
                    300 => { s.play(0.25); }
                    360 => s.seam(),
                    900 => s.end(),
                    _ => {}
                }
                // 500..620 ms: feed nothing, so the device starves.
                if (ms < 500 || ms >= 620) && ms < 880 {
                    let want_pairs = 240;
                    if s.0.lock().q.len() < 4096 {
                        let count = want_pairs * 10;
                        assert_eq!(s.add(tone(pair_idx as usize, count)), pair_idx);
                        pair_idx += count as u64;
                    }
                }
                let mut r = s.0.lock();
                let room = blocks.room();
                let fill = size - room;
                let want = goal.saturating_sub(fill);
                l.clear();
                r.take(want, fill > goal * 5 / 8, &mut l);
                drop(r);
                let n = blocks.push(&l, |i, part| {
                    buf[i][..part.len()].copy_from_slice(part);
                    done[i] = false;
                    true
                });
                let mut r = s.0.lock();
                if n < l.len() {
                    r.out -= (l.len() - n) as u64;
                    r.log.clear();
                }
                // Only silence may ever be reset away, after 500 ms of quiet like `Line::run`.
                let idle = r.fade == 0 && r.old.is_empty() && (r.q.is_empty() || !r.playing || r.over);
                if !idle {
                    quiet_ticks = 0;
                } else {
                    quiet_ticks += 5;
                }
                let out_frames = r.out;
                drop(r);
                if idle && quiet_ticks >= 500 {
                    for &i in &blocks.queued {
                        for s in &buf[i][playhead..blocks.len[i]] {
                            assert_eq!(*s, [0; 2], "reset would discard audible samples at {ms} ms");
                        }
                    }
                    discarded += (blocks.delay() - playhead) as u64;
                    blocks.reset();
                    done.fill(false);
                    playhead = 0;
                    quiet_ticks = 0;
                    resets += 1;
                }
                assert_eq!(out_frames, consumed + discarded + (blocks.delay() - playhead) as u64, "frame conservation failed at {ms} ms");
            }
        }
        assert!(heard.len() > HZ as usize / 4, "heard only {} frames", heard.len());
        assert!(step(&heard) < 1800, "largest sample step in heard output was {}", step(&heard));
        assert!(resets > 0, "expected the device to rest and reset");
    }

    #[test]
    fn blocks_handle_refusals_and_partials() {
        let mut b = Blocks::new(HZ);
        let full = vec![[1i16; 2]; b.chunk * 3 + 17];
        // Refuse the fourth block: only whole accepted blocks count.
        let mut calls = 0;
        let n = b.push(&full, |_, part| {
            calls += 1;
            calls < 4 && !part.is_empty()
        });
        assert_eq!(calls, 4);
        assert_eq!(n, b.chunk * 3);
        assert_eq!(b.delay(), n);
        assert_eq!(b.queued.len(), 3);
        b.reap(|_| true);
        assert_eq!(b.delay(), 0);
        assert_eq!(b.free.len(), Blocks::COUNT);
    }
}
