//! Web Audio API: an in-process mixing graph whose PCM goes to the sound device through the
//! same click-free `Speaker` as `<audio>` (so device fade-in/out envelopes are shared with it).
//!
//! Graph topology, automation timelines and mixing live on a dedicated thread per context and
//! never call JavaScript. Script sends short mutex commands from its own thread and polls for
//! `ended` notifications and background decode results on its main thread.

use super::av::{self, Decoder, Step};
use super::buffer::Buffer;
use super::file::{File, Into as FileInto, Next};
use super::sound::Speaker;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Frames mixed per block on the audio thread.
const BLOCK: usize = 256;
pub const DEFAULT_RATE: u32 = 48_000;
const F32_MIN: f64 = -3.4028234663852886e38;
const F32_MAX: f64 = 3.4028234663852886e38;

// ---------------------------------------------------------------- WAV decoding

struct Decoded {
    rate: u32,
    chans: Vec<Vec<f32>>,
}

fn clean(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// RIFF/WAVE little-endian PCM 8/16/24/32 bit and IEEE float 32/64 bit (also WAVE_FORMAT_EXTENSIBLE).
fn parse_wav(b: &[u8]) -> Option<Decoded> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let u32le = |o: usize| b.get(o..o + 4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    let mut i = 12usize;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let sz = u32le(i + 4)? as usize;
        let body = i + 8;
        let end = body.saturating_add(sz).min(b.len());
        if id == b"fmt " && fmt.is_none() {
            if sz < 16 || end - body < 16 {
                return None;
            }
            let mut kind = u16::from_le_bytes([b[body], b[body + 1]]);
            let ch = u16::from_le_bytes([b[body + 2], b[body + 3]]);
            let rate = u32::from_le_bytes([b[body + 4], b[body + 5], b[body + 6], b[body + 7]]);
            let bits = u16::from_le_bytes([b[body + 14], b[body + 15]]);
            if kind == 0xfffe {
                // WAVE_FORMAT_EXTENSIBLE: first two bytes of SubFormat GUID.
                if sz < 40 || end - body < 40 {
                    return None;
                }
                kind = u16::from_le_bytes([b[body + 24], b[body + 25]]);
            }
            fmt = Some((kind, ch, rate, bits));
        } else if id == b"data" && data.is_none() {
            data = Some(&b[body..end]);
        }
        i = body.saturating_add(sz).saturating_add(sz & 1);
    }
    let (kind, ch, rate, bits) = fmt?;
    let data = data?;
    if !(1..=32).contains(&ch) || !(1000..=384_000).contains(&rate) {
        return None;
    }
    let bps = (bits as usize) / 8;
    let frame = ch as usize * bps;
    if bps == 0 || frame == 0 {
        return None;
    }
    let ok = match (kind, bits) {
        (1, 8 | 16 | 24 | 32) => true,
        (3, 32 | 64) => true,
        _ => false,
    };
    if !ok {
        return None;
    }
    let n = data.len() / frame;
    if n == 0 || n > (1 << 27) / ch as usize {
        return None;
    }
    let chn = ch as usize;
    let mut chans = vec![Vec::with_capacity(n); chn];
    for f in data[..n * frame].chunks_exact(frame) {
        for (c, out) in chans.iter_mut().enumerate() {
            let s = &f[c * bps..(c + 1) * bps];
            let v = match (kind, bits) {
                (1, 8) => (s[0] as f32 - 128.) / 128.,
                (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.,
                (1, 24) => ((s[2] as i8 as i32) << 16 | (s[1] as i32) << 8 | s[0] as i32) as f32 / 8388608.,
                (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2147483648.,
                (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                (3, 64) => f64::from_le_bytes(s.try_into().unwrap()) as f32,
                _ => 0.,
            };
            out.push(clean(v));
        }
    }
    Some(Decoded { rate, chans })
}

/// Linear resampling of planar channels from `rate` to `out_rate`.
fn resample(d: Decoded, out_rate: u32) -> Decoded {
    if d.rate == out_rate || out_rate == 0 {
        return d;
    }
    let n = d.chans.first().map_or(0, |c| c.len());
    if n == 0 {
        return Decoded { rate: out_rate, chans: d.chans };
    }
    let out_len = ((n as u64 * out_rate as u64 + d.rate as u64 / 2) / d.rate as u64).max(1) as usize;
    let ratio = d.rate as f64 / out_rate as f64;
    let chans = d.chans.iter().map(|src| {
        let mut dst = Vec::with_capacity(out_len);
        for j in 0..out_len {
            let p = j as f64 * ratio;
            let i0 = (p.floor() as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let f = (p - p.floor()).clamp(0.0, 1.0) as f32;
            dst.push(src[i0] * (1. - f) + src[i1] * f);
        }
        dst
    }).collect();
    Decoded { rate: out_rate, chans }
}

/// Decoding through Graviton's existing demuxers and FFmpeg decoders (MP3, MP4/AAC, WebM, ...).
/// Returns planar channels at their natural decoded sample rate.
fn via_decoder(b: &[u8]) -> Result<Decoded, ()> {
    if b.is_empty() || !av::any() {
        return Err(());
    }
    let (mut file, mut video, mut audio, mut tracks, mut dur) = (File::default(), Buffer::default(), Buffer::default(), vec![], None);
    file.total = Some(b.len() as u64);
    for _ in 0..40_000 {
        match file.next() {
            Next::Done => {
                let mut to = FileInto { video: &mut video, audio: &mut audio, tracks: &mut tracks, dur: &mut dur };
                file.finish(&mut to);
                break;
            }
            Next::Get(a, c) => {
                if a >= b.len() as u64 || c <= a {
                    let mut to = FileInto { video: &mut video, audio: &mut audio, tracks: &mut tracks, dur: &mut dur };
                    file.finish(&mut to);
                    break;
                }
                let part = b[a as usize..c.min(b.len() as u64) as usize].to_vec();
                let mut to = FileInto { video: &mut video, audio: &mut audio, tracks: &mut tracks, dur: &mut dur };
                file.got(a, Arc::new(part), 0, &mut to).map_err(|_| ())?;
            }
        }
    }
    let Some(track) = tracks.iter().find(|t| !t.codec.video() && av::plays(t.codec)).cloned() else { return Err(()) };
    let mut packets = Vec::new();
    if let Some((mut k, _)) = audio.first() {
        for _ in 0..1_000_000 {
            if let Some(p) = audio.get(&k) {
                if p.track.id == track.id && av::plays(p.track.codec) {
                    packets.push(p);
                }
            }
            match audio.after(&k) {
                Some((nk, _)) => k = nk,
                None => break,
            }
        }
    }
    if packets.is_empty() {
        return Err(());
    }
    let mut dec = Decoder::new(&track, 1).map_err(|_| ())?;
    let mut raw: Vec<[f32; 2]> = Vec::new();
    let mut rate = track.rate.max(1000);
    let mut broken = 0u32;
    let mut drain = |dec: &mut Decoder, raw: &mut Vec<[f32; 2]>| -> bool {
        for _ in 0..8192 {
            match dec.take() {
                Step::Frame(f) => {
                    if let Some(r) = dec.samples(&f, raw) {
                        rate = r.clamp(1000, 384_000);
                    }
                    if raw.len() > 384_000 * 600 {
                        return false;
                    }
                }
                Step::More | Step::End => break,
                Step::Failed => {
                    broken += 1;
                    break;
                }
            }
        }
        broken < 200
    };
    for p in &packets {
        dec.send(Some(p));
        if !drain(&mut dec, &mut raw) {
            break;
        }
    }
    dec.send(None);
    drain(&mut dec, &mut raw);
    if raw.len() < 8 {
        return Err(());
    }
    let mono = raw.iter().all(|p| p[0] == p[1]);
    let chans = if mono {
        vec![raw.iter().map(|p| clean(p[0])).collect()]
    } else {
        vec![raw.iter().map(|p| clean(p[0])).collect(), raw.iter().map(|p| clean(p[1])).collect()]
    };
    Ok(Decoded { rate, chans })
}

fn decode_to_rate(b: &[u8], want_rate: u32) -> Result<Decoded, ()> {
    let want = if (8000..=192_000).contains(&want_rate) { want_rate } else { DEFAULT_RATE };
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE") {
        return Ok(resample(parse_wav(b).ok_or(())?, want));
    }
    Ok(resample(via_decoder(b)?, want))
}

/// Packs decode output as `[status, channels, length, rate]` (u32 LE) + planar f32 samples.
fn pack_decoded(r: Result<Decoded, ()>) -> Vec<u8> {
    match r {
        Ok(d) if !d.chans.is_empty() && !d.chans[0].is_empty() => {
            let (channels, len, rate) = (d.chans.len() as u32, d.chans[0].len() as u32, d.rate);
            let mut v = Vec::with_capacity(16 + 4 * len as usize * channels as usize);
            for x in [1u32, channels, len, rate] { v.extend_from_slice(&x.to_le_bytes()); }
            for c in &d.chans {
                for &s in c { v.extend_from_slice(&s.to_le_bytes()); }
            }
            v
        }
        _ => vec![0; 16],
    }
}

/// What has been decoded, by who asked for it: the thread, its host there and the number that the page
/// chose, since every page counts from one. With it the time, the number of the request, and the
/// result once it is there.
type DecodedFor = HashMap<(std::thread::ThreadId, usize, u32), (Instant, u64, Option<Vec<u8>>)>;
fn dec_results() -> &'static Mutex<DecodedFor> {
    static M: OnceLock<Mutex<DecodedFor>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}
static DEC_NO: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------- AudioParam timelines

#[derive(Clone, Copy, Debug)]
enum PEv {
    Set { t: f64, v: f64 },
    Lin { t: f64, v: f64 },
    Exp { t: f64, v: f64 },
    Target { t: f64, v: f64, tau: f64 },
}
impl PEv {
    fn t(&self) -> f64 {
        match *self {
            PEv::Set { t, .. } | PEv::Lin { t, .. } | PEv::Exp { t, .. } | PEv::Target { t, .. } => t,
        }
    }
}

struct Param {
    base: f64,
    base_t: f64,
    min: f64,
    max: f64,
    events: Vec<PEv>,
}

fn after_event(e: &PEv, t: f64, prev: &[PEv], base: f64, base_t: f64) -> f64 {
    match *e {
        PEv::Set { v, .. } | PEv::Lin { v, .. } | PEv::Exp { v, .. } => v,
        PEv::Target { t: ts, v: target, tau } => {
            let v_start = eval_events(prev, base, base_t, ts);
            if tau <= 0.0 { target } else { target + (v_start - target) * (-(t - ts).max(0.0) / tau).exp() }
        }
    }
}

/// Value of an automation timeline `ev` (sorted by time) at time `t`.
fn eval_events(ev: &[PEv], base: f64, base_t: f64, t: f64) -> f64 {
    let k = ev.partition_point(|e| e.t() <= t);
    if k == ev.len() {
        if k == 0 { return base; }
        return after_event(&ev[k - 1], t, &ev[..k - 1], base, base_t);
    }
    match ev[k] {
        PEv::Lin { t: te, v: ve } | PEv::Exp { t: te, v: ve } => {
            let (t0, v0) = if k == 0 {
                (base_t, base)
            } else {
                (ev[k - 1].t(), after_event(&ev[k - 1], ev[k - 1].t(), &ev[..k - 1], base, base_t))
            };
            let frac = if te > t0 { ((t - t0) / (te - t0)).clamp(0.0, 1.0) } else { 1.0 };
            if matches!(ev[k], PEv::Lin { .. }) {
                v0 + (ve - v0) * frac
            } else {
                let a = v0.abs().max(1e-12) * if v0 < 0.0 { -1.0 } else { 1.0 };
                a * (ve / a).powf(frac)
            }
        }
        _ => {
            if k == 0 { base } else { after_event(&ev[k - 1], t, &ev[..k - 1], base, base_t) }
        }
    }
}

impl Param {
    fn new(default: f64, min: f64, max: f64) -> Param {
        Param { base: default, base_t: 0.0, min, max, events: Vec::new() }
    }
    fn value_at(&self, t: f64) -> f64 {
        let v = eval_events(&self.events, self.base, self.base_t, t.max(0.0));
        if v.is_finite() { v.clamp(self.min, self.max) } else { self.base.clamp(self.min, self.max) }
    }
    fn set_base(&mut self, v: f64, now_t: f64) {
        self.base = v;
        self.base_t = now_t.max(0.0);
        if !self.events.is_empty() {
            self.events.retain(|e| e.t() > self.base_t);
            self.events.insert(0, PEv::Set { t: self.base_t, v });
        }
    }
    fn sched(&mut self, kind: u32, v: f64, t: f64, x: f64) {
        match kind {
            0 => self.events.push(PEv::Set { t, v }),
            1 => self.events.push(PEv::Lin { t, v }),
            2 => self.events.push(PEv::Exp { t, v }),
            3 => self.events.push(PEv::Target { t, v, tau: x }),
            4 => {
                self.events.retain(|e| e.t() < t);
                return;
            }
            5 => {
                let held = self.value_at(t);
                self.events.retain(|e| e.t() < t);
                self.events.push(PEv::Set { t, v: held });
                return;
            }
            _ => return,
        }
        self.events.sort_by(|a, b| a.t().partial_cmp(&b.t()).unwrap_or(std::cmp::Ordering::Equal));
    }
}

/// Micro-smoothing (linear ramp over ~2 ms) for direct parameter jumps so `gain.value = 0`
/// never clicks. Pure automation curves are evaluated per sample on top of this.
struct Glide {
    cur: f32,
    from: f32,
    to: f32,
    done: u32,
    len: u32,
}
impl Glide {
    fn new(v: f32) -> Glide {
        Glide { cur: v, from: v, to: v, done: 1, len: 1 }
    }
    fn tick(&mut self, target: f32, n: u32) -> f32 {
        if (target - self.to).abs() > 1e-5 {
            self.from = self.cur;
            self.to = target;
            self.done = 0;
            self.len = n.max(1);
        }
        if self.done < self.len {
            self.done += 1;
            self.cur = self.from + (self.to - self.from) * (self.done as f32 / self.len as f32);
        } else {
            self.cur = self.to;
        }
        self.cur
    }
}

/// Equal-power stereo pan gains for `(pan in [-1, 1], input channels)`.
fn pan_gains(pan: f32, in_ch: u8) -> (f32, f32) {
    let pan = pan.clamp(-1.0, 1.0);
    if in_ch <= 1 {
        let a = (pan as f64 + 1.0) * PI / 4.0;
        (a.cos() as f32, a.sin() as f32)
    } else if pan < 0.0 {
        (1.0, (pan as f64 * -FRAC_PI_2).cos() as f32)
    } else {
        ((pan as f64 * FRAC_PI_2).cos() as f32, 1.0)
    }
}

/// Continuous linear read of buffer at fractional sample position `x`.
fn buf_at(ch: &[f32], x: f64) -> f32 {
    let len = ch.len();
    if len == 0 { return 0.0; }
    let x = x.clamp(0.0, (len - 1) as f64);
    let i0 = x.floor() as usize;
    let i1 = (i0 + 1).min(len - 1);
    let f = (x - i0 as f64) as f32;
    ch[i0] * (1. - f) + ch[i1] * f
}

/// Linearly interpolated sample on loop-phase lattice with exact continuity at wrap, even for
/// fractional `ls` and fractional loop span.
fn sample_linear(ch: &[f32], pos: f64, ls: f64, le: f64, loop_on: bool) -> f32 {
    if ch.is_empty() { return 0.0; }
    if !loop_on || le <= ls + 1e-6 { return buf_at(ch, pos); }
    let span = le - ls;
    let u = (pos - ls).rem_euclid(span); // loop-phase position in [0, span)
    let k = u.floor();
    let next_u = k + 1.0;
    if next_u < span {
        let a = buf_at(ch, ls + k);
        let b = buf_at(ch, ls + next_u);
        a + (b - a) * (u - k) as f32
    } else {
        let a = buf_at(ch, ls + k);
        let b = buf_at(ch, ls);
        let frac = ((u - k) / (span - k)).clamp(0.0, 1.0) as f32;
        a + (b - a) * frac
    }
}

// ---------------------------------------------------------------- Biquad filter

#[derive(Clone, Copy, Default)]
struct BqMem { s1: f32, s2: f32 }

fn biquad_coeffs(kind: u32, f: f32, q: f32, gain_db: f32, hz: f64) -> [f32; 5] {
    let w = 2.0 * PI * (f as f64).clamp(5.0, hz * 0.48) / hz;
    let (cw, sw) = (w.cos(), w.sin());
    let alpha = sw / (2.0 * (q as f64).max(1e-4));
    let a = 10f64.powf(gain_db as f64 / 40.0);
    let (b0, b1, b2, a0, a1, a2) = match kind {
        0 => ((1.0 - cw) * 0.5, 1.0 - cw, (1.0 - cw) * 0.5, 1.0 + alpha, -2.0 * cw, 1.0 - alpha), // lowpass
        1 => ((1.0 + cw) * 0.5, -(1.0 + cw), (1.0 + cw) * 0.5, 1.0 + alpha, -2.0 * cw, 1.0 - alpha), // highpass
        2 => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cw, 1.0 - alpha), // bandpass
        3 => (1.0, -2.0 * cw, 1.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha), // notch
        4 => (1.0 - alpha, -2.0 * cw, 1.0 + alpha, 1.0 + alpha, -2.0 * cw, 1.0 - alpha), // allpass
        5 => {
            // peaking
            let al = sw / (2.0 * (q as f64).max(1e-4));
            (1.0 + al * a, -2.0 * cw, 1.0 - al * a, 1.0 + al / a, -2.0 * cw, 1.0 - al / a)
        }
        6 => {
            // low shelf
            let s = 2.0 * a.sqrt() * alpha;
            (a * ((a + 1.0) - (a - 1.0) * cw + s), 2.0 * a * ((a - 1.0) - (a + 1.0) * cw), a * ((a + 1.0) - (a - 1.0) * cw - s), (a + 1.0) + (a - 1.0) * cw + s, -2.0 * ((a - 1.0) + (a + 1.0) * cw), (a + 1.0) + (a - 1.0) * cw - s)
        }
        _ => {
            // high shelf
            let s = 2.0 * a.sqrt() * alpha;
            (a * ((a + 1.0) + (a - 1.0) * cw + s), -2.0 * a * ((a - 1.0) + (a + 1.0) * cw), a * ((a + 1.0) + (a - 1.0) * cw - s), (a + 1.0) - (a - 1.0) * cw + s, 2.0 * ((a - 1.0) - (a + 1.0) * cw), (a + 1.0) - (a - 1.0) * cw - s)
        }
    };
    [(b0 / a0) as f32, (b1 / a0) as f32, (b2 / a0) as f32, (a1 / a0) as f32, (a2 / a0) as f32]
}

fn biquad_run(c: &[f32; 5], m: &mut BqMem, x: f32) -> f32 {
    let y = c[0] * x + m.s1;
    m.s1 = c[1] * x - c[3] * y + m.s2;
    m.s2 = c[2] * x - c[4] * y;
    if y.is_finite() { y.clamp(-16.0, 16.0) } else { 0.0 }
}

// ---------------------------------------------------------------- Graph nodes

struct BufData {
    chans: Vec<Vec<f32>>,
    rate: u32,
}
impl BufData {
    fn len(&self) -> usize { self.chans.first().map_or(0, |c| c.len()) }
}

struct Src {
    buf: Option<Arc<BufData>>,
    loop_on: bool,
    loop_start: f64,
    loop_end: f64,
    rate: Param,
    rgl: Glide,
    started: bool,
    done: bool,
    start_frame: u64,
    offset_sec: f64,
    stop_frame: Option<u64>,
    dur_frames: Option<u64>,
    pos: f64,
    inited: bool,
}

enum NodeKind {
    Dest,
    Gain { p: Param, gl: Glide },
    Pan { p: Param, gl: Glide },
    Biquad { kind: u32, freq: Param, q: Param, gain: Param, gf: Glide, gq: Glide, gg: Glide, mem: [BqMem; 2] },
    Source(Src),
}

struct Node {
    id: u32,
    inputs: u32,
    outputs: u32,
    kind: NodeKind,
    out: Vec<[f32; 2]>,
    ch: u8,
    incoming: Vec<usize>,
}

struct Graph {
    hz: u32,
    frames: u64,
    nodes: Vec<Node>,
    by_id: HashMap<u32, usize>,
    next_id: u32,
    edges: Vec<(u32, u32, u32, u32)>,
    topo_dirty: bool,
    order: Vec<usize>,
    extra_sources: Vec<usize>,
    finished: Vec<u32>,
    in_tmp: Vec<[f32; 2]>,
}

impl Graph {
    fn new(hz: u32) -> Graph {
        let mut by_id = HashMap::new();
        by_id.insert(1, 0);
        Graph {
            hz,
            frames: 0,
            nodes: vec![Node { id: 1, inputs: 1, outputs: 0, kind: NodeKind::Dest, out: vec![[0.0; 2]; BLOCK], ch: 2, incoming: Vec::new() }],
            by_id,
            next_id: 2,
            edges: Vec::new(),
            topo_dirty: true,
            order: Vec::new(),
            extra_sources: Vec::new(),
            finished: Vec::new(),
            in_tmp: vec![[0.0; 2]; BLOCK],
        }
    }
    fn param_mut(&mut self, node: u32, slot: u32) -> Option<&mut Param> {
        let &idx = self.by_id.get(&node)?;
        match &mut self.nodes[idx].kind {
            NodeKind::Gain { p, .. } if slot == 0 => Some(p),
            NodeKind::Pan { p, .. } if slot == 0 => Some(p),
            NodeKind::Biquad { freq, q, gain, .. } => match slot {
                0 => Some(freq),
                1 => Some(q),
                2 => Some(gain),
                _ => None,
            },
            NodeKind::Source(s) if slot == 0 => Some(&mut s.rate),
            _ => None,
        }
    }
    fn rebuild_links(&mut self) {
        for n in &mut self.nodes { n.incoming.clear(); }
        let mut pairs = Vec::with_capacity(self.edges.len());
        for &(s, d, _, _) in &self.edges {
            if let (Some(&si), Some(&di)) = (self.by_id.get(&s), self.by_id.get(&d)) {
                pairs.push((di, si));
            }
        }
        for (di, si) in pairs { self.nodes[di].incoming.push(si); }
        self.topo_dirty = true;
    }
    fn topo(&mut self) {
        if !self.topo_dirty { return; }
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut seen = vec![false; self.nodes.len()];
        fn visit(g: &Graph, n: usize, seen: &mut [bool], order: &mut Vec<usize>) {
            if seen[n] { return; }
            seen[n] = true;
            for &s in &g.nodes[n].incoming { visit(g, s, seen, order); }
            order.push(n);
        }
        visit(self, 0, &mut seen, &mut order);
        self.extra_sources = self.nodes.iter().enumerate()
            .filter(|(i, n)| !seen[*i] && matches!(n.kind, NodeKind::Source(_)))
            .map(|(i, _)| i)
            .collect();
        self.order = order;
        self.topo_dirty = false;
    }
}

fn render_source(src: &mut Src, out: &mut [[f32; 2]], ch_out: &mut u8, frame0: u64, hz: u32, id: u32, finished: &mut Vec<u32>) {
    let n = out.len();
    if src.done {
        out.fill([0.0; 2]);
        return;
    }
    if !src.started {
        out.fill([0.0; 2]);
        return;
    }
    let mut end_at = n;
    let finish = |src: &mut Src, out: &mut [[f32; 2]], at: usize, finished: &mut Vec<u32>| {
        for s in out[at..].iter_mut() { *s = [0.0; 2]; }
        src.done = true;
        finished.push(id);
    };
    let Some(buf) = &src.buf else {
        // A source without a buffer plays zero seconds and ends at once.
        finish(src, out, 0, finished);
        return;
    };
    let len = buf.len();
    if len == 0 || frame0 + n as u64 <= src.start_frame {
        if len == 0 { finish(src, out, 0, finished); } else { out.fill([0.0; 2]); }
        return;
    }
    if !src.inited {
        src.pos = src.offset_sec.max(0.0) * buf.rate as f64;
        src.inited = true;
    }
    let nch = buf.chans.len();
    *ch_out = if nch <= 1 { 1 } else { 2 };
    let len_f = len as f64;
    let ratio = buf.rate as f64 / hz as f64;
    let ls = (src.loop_start.max(0.0) * buf.rate as f64).clamp(0.0, len_f);
    let mut le = if src.loop_end > 0.0 { (src.loop_end * buf.rate as f64).min(len_f) } else { len_f };
    let mut loop_on = src.loop_on;
    if le - ls < 2.0 {
        le = len_f;
    }
    if le - ls < 2.0 {
        loop_on = false;
    }
    let span = le - ls;
    let end_f: Option<u64> = match (src.stop_frame, src.dur_frames) {
        (Some(a), Some(b)) => Some(a.min(src.start_frame.saturating_add(b))),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(src.start_frame.saturating_add(b)),
        (None, None) => None,
    };
    let atk_frames = ((0.003 * hz as f64).round() as u64).max(1) as f32;
    let rel_frames = ((0.005 * hz as f64).round() as u64).max(1) as f32;
    let smooth_n = ((0.002 * hz as f64).round() as u32).max(1);
    let ch0 = &buf.chans[0];
    let ch1 = &buf.chans[if nch > 1 { 1 } else { 0 }];

    for i in 0..n {
        let f = frame0 + i as u64;
        if f < src.start_frame {
            out[i] = [0.0; 2];
            continue;
        }
        if let Some(ef) = end_f {
            if f >= ef {
                end_at = i;
                break;
            }
        }
        if !loop_on {
            // Bounds check before reading; fractional pos only interpolates valid indices.
            if src.pos >= len_f || src.pos < 0.0 {
                end_at = i;
                break;
            }
        } else if span > 0.0 && (src.pos < ls || src.pos >= le) {
            src.pos = ls + (src.pos - ls).rem_euclid(span);
        }
        let r = src.rgl.tick(src.rate.value_at(f as f64 / hz as f64) as f32, smooth_n).clamp(-32.0, 32.0) as f64;
        let step = r * ratio;
        let s0 = sample_linear(ch0, src.pos, ls, le, loop_on);
        let s1 = if nch > 1 { sample_linear(ch1, src.pos, ls, le, loop_on) } else { s0 };
        let atk = (((f - src.start_frame) as f32) / atk_frames).clamp(0.0, 1.0);
        let mut rel = 1.0f32;
        if let Some(ef) = end_f {
            let fspan = (ef - src.start_frame).min(rel_frames as u64).max(1) as f32;
            rel = ((ef - f) as f32 / fspan).clamp(0.0, 1.0);
        }
        if !loop_on && step.abs() > 1e-9 {
            let rem_ctx = if step > 0.0 { (len_f - src.pos) / step } else { src.pos / (-step) };
            rel = rel.min((rem_ctx / rel_frames as f64).clamp(0.0, 1.0) as f32);
        }
        let env = atk * rel;
        out[i] = [s0 * env, s1 * env];
        src.pos += step;
    }
    if end_at < n {
        finish(src, out, end_at, finished);
    }
}

fn mix_block(g: &mut Graph, out: &mut Vec<[f32; 2]>) {
    g.topo();
    let order = g.order.clone();
    let frame0 = g.frames;
    let hz = g.hz;
    let t_sec = |i: usize| (frame0 + i as u64) as f64 / hz as f64;
    let smooth_n = ((0.002 * hz as f64).round() as u32).max(1);
    for ni in order {
        let inc = g.nodes[ni].incoming.clone();
        g.in_tmp.fill([0.0; 2]);
        let mut in_ch = 1u8;
        for &sidx in &inc {
            let src = &g.nodes[sidx];
            in_ch = in_ch.max(src.ch);
            for i in 0..BLOCK {
                let s = src.out[i];
                g.in_tmp[i][0] += s[0];
                g.in_tmp[i][1] += s[1];
            }
        }
        let mix_in = std::mem::take(&mut g.in_tmp);
        let node = &mut g.nodes[ni];
        match &mut node.kind {
            NodeKind::Dest => {
                for i in 0..BLOCK {
                    node.out[i] = [mix_in[i][0].clamp(-1.0, 1.0), mix_in[i][1].clamp(-1.0, 1.0)];
                }
                node.ch = 2;
            }
            NodeKind::Gain { p, gl } => {
                node.ch = in_ch;
                for i in 0..BLOCK {
                    let target = if p.events.is_empty() { p.base as f32 } else { p.value_at(t_sec(i)) as f32 };
                    let k = gl.tick(target, smooth_n);
                    node.out[i] = [mix_in[i][0] * k, mix_in[i][1] * k];
                }
            }
            NodeKind::Pan { p, gl } => {
                node.ch = 2;
                for i in 0..BLOCK {
                    let target = if p.events.is_empty() { p.base as f32 } else { p.value_at(t_sec(i)) as f32 };
                    let pv = gl.tick(target, smooth_n);
                    let (lg, rg) = pan_gains(pv, in_ch);
                    node.out[i] = [mix_in[i][0] * lg, mix_in[i][1] * rg];
                }
            }
            NodeKind::Biquad { kind, freq, q, gain, gf, gq, gg, mem } => {
                node.ch = in_ch;
                for i in 0..BLOCK {
                    let t = t_sec(i);
                    let fv = gf.tick(freq.value_at(t) as f32, smooth_n);
                    let qv = gq.tick(q.value_at(t) as f32, smooth_n);
                    let gv = gg.tick(gain.value_at(t) as f32, smooth_n);
                    let c = biquad_coeffs(*kind, fv, qv, gv, hz as f64);
                    let l = biquad_run(&c, &mut mem[0], mix_in[i][0]);
                    let r = biquad_run(&c, &mut mem[1], mix_in[i][1]);
                    node.out[i] = [l, r];
                }
            }
            NodeKind::Source(s) => {
                let id = node.id;
                render_source(s, &mut node.out, &mut node.ch, frame0, hz, id, &mut g.finished);
            }
        }
        g.in_tmp = mix_in;
    }
    // Started sources that are not connected to destination still advance and fire `ended`.
    for ni in g.extra_sources.clone() {
        let node = &mut g.nodes[ni];
        if let NodeKind::Source(s) = &mut node.kind {
            let id = node.id;
            render_source(s, &mut node.out, &mut node.ch, frame0, hz, id, &mut g.finished);
        }
    }
    out.extend_from_slice(&g.nodes[0].out);
    g.frames += BLOCK as u64;
}

// ---------------------------------------------------------------- Context engine & threads

struct Inner {
    hz: u32,
    g: Mutex<Graph>,
    cv: Condvar,
    closed: AtomicBool,
    running: AtomicBool,
    state: AtomicI32, // 0 suspended, 1 running, 2 closed
    frames: AtomicU64,
}

struct Engine {
    inner: Arc<Inner>,
    host: usize,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.inner.closed.store(true, Relaxed);
        self.inner.state.store(2, Relaxed);
        self.inner.running.store(false, Relaxed);
        self.inner.cv.notify_all();
    }
}

thread_local! {
    static CTXS: RefCell<HashMap<u32, Rc<Engine>>> = RefCell::new(HashMap::new());
}
static CTX_NO: AtomicU32 = AtomicU32::new(1);

pub fn close_host_key(host: usize) {
    CTXS.with(|c| {
        let mut m = c.borrow_mut();
        let keys: Vec<u32> = m.iter().filter(|(_, e)| e.host == host).map(|(&k, _)| k).collect();
        for k in keys { m.remove(&k); }
    });
    // What is being decoded for it is for nobody now.
    dec_results().lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| k.1 != host);
}

fn with_engine<T>(id: u32, f: impl FnOnce(&Engine) -> T) -> Option<T> {
    CTXS.with(|c| c.borrow().get(&id).map(|e| f(e)))
}

fn wa_thread(inner: Arc<Inner>) {
    let hz = inner.hz;
    let mut speaker = Speaker::new(hz);
    let mut playing_spk = false;
    let mut rendered: Vec<[f32; 2]> = Vec::with_capacity(8192);
    let target = (hz as usize * 180 / 1000).max(2048);
    let mut last_heard: Option<u64> = None;
    let mut last_change = Instant::now();
    let mut was_running = false;
    let mut fb_clock: Option<(Instant, u64)> = None;

    loop {
        if inner.closed.load(Relaxed) {
            if let Some(o) = speaker.take() {
                if playing_spk { o.pause(); }
            }
            return;
        }
        let mut produced = false;
        let mut want_pause = false;
        {
            let mut g = inner.g.lock().unwrap_or_else(|e| e.into_inner());
            let run = inner.running.load(Relaxed) && !inner.closed.load(Relaxed);
            if run {
                if !was_running {
                    last_change = Instant::now();
                    last_heard = speaker.as_ref().and_then(|o| o.heard());
                }
                let stalled = match speaker.as_ref() {
                    None => true,
                    Some(o) if o.gone() => true,
                    Some(o) => {
                        let h = o.heard();
                        if h != last_heard {
                            last_heard = h;
                            last_change = Instant::now();
                        }
                        let limit = if last_heard.is_some() { 120 } else { 70 };
                        last_change.elapsed() > Duration::from_millis(limit)
                    }
                };
                if stalled {
                    if speaker.is_some() { speaker = None; playing_spk = false; }
                    let (start, base) = *fb_clock.get_or_insert_with(|| (Instant::now(), g.frames));
                    let due = (start.elapsed().as_secs_f64() * hz as f64) as u64;
                    let have = g.frames.saturating_sub(base);
                    let mut nblocks = 0;
                    while have + (nblocks as u64 + 1) * BLOCK as u64 <= due && nblocks < 32 {
                        mix_block(&mut g, &mut rendered);
                        nblocks += 1;
                    }
                    produced = nblocks > 0;
                } else {
                    fb_clock = None;
                    if let Some(o) = speaker.as_ref() {
                        let waits = o.waits();
                        if waits < target {
                            let want = (target - waits).min(8192).max(BLOCK);
                            let mut added = 0usize;
                            while added < want {
                                mix_block(&mut g, &mut rendered);
                                added += BLOCK;
                            }
                            produced = true;
                        }
                    }
                }
            } else if playing_spk {
                want_pause = true;
                playing_spk = false;
            }
            was_running = run;
            inner.frames.store(g.frames, Relaxed);
        }
        if inner.closed.load(Relaxed) { continue; }
        if let Some(o) = speaker.as_ref() {
            if produced && !rendered.is_empty() {
                o.add(rendered.drain(..));
            }
            if inner.running.load(Relaxed) && !playing_spk {
                o.play(1.0);
                playing_spk = true;
            } else if want_pause {
                o.pause();
            }
        }
        rendered.clear();
        let ms = if inner.running.load(Relaxed) { if speaker.is_some() { 2 } else { 4 } } else { 40 };
        let g = inner.g.lock().unwrap_or_else(|e| e.into_inner());
        drop(inner.cv.wait_timeout(g, Duration::from_millis(ms)));
    }
}

// ---------------------------------------------------------------- Script-facing API

pub fn open(host: usize, hz: u32, run: bool) -> u32 {
    let hz = if (8000..=192_000).contains(&hz) { hz } else { DEFAULT_RATE };
    let mut g = Graph::new(hz);
    g.topo();
    let inner = Arc::new(Inner {
        hz,
        g: Mutex::new(g),
        cv: Condvar::new(),
        closed: AtomicBool::new(false),
        running: AtomicBool::new(run),
        state: AtomicI32::new(if run { 1 } else { 0 }),
        frames: AtomicU64::new(0),
    });
    if std::thread::Builder::new().name("webaudio".into()).stack_size(512 << 10).spawn({
        let inner = inner.clone();
        move || wa_thread(inner)
    }).is_err() {
        return 0;
    }
    let id = CTX_NO.fetch_add(1, Relaxed).max(1);
    let engine = Rc::new(Engine { inner, host });
    CTXS.with(|c| c.borrow_mut().insert(id, engine));
    id
}

pub fn close(id: u32) {
    if let Some(e) = CTXS.with(|c| c.borrow().get(&id).cloned()) {
        e.inner.closed.store(true, Relaxed);
        e.inner.state.store(2, Relaxed);
        e.inner.running.store(false, Relaxed);
        e.inner.cv.notify_all();
    }
    CTXS.with(|c| c.borrow_mut().remove(&id));
}

pub fn state(id: u32) -> i32 {
    CTXS.with(|c| c.borrow().get(&id).map_or(2, |e| e.inner.state.load(Relaxed)))
}

pub fn time_frames(id: u32) -> f64 {
    CTXS.with(|c| c.borrow().get(&id).map_or(0.0, |e| e.inner.frames.load(Relaxed) as f64))
}

pub fn resume(id: u32) {
    with_engine(id, |e| {
        let g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        if e.inner.closed.load(Relaxed) { return; }
        e.inner.running.store(true, Relaxed);
        e.inner.state.store(1, Relaxed);
        drop(g);
        e.inner.cv.notify_all();
    });
}

pub fn suspend(id: u32) {
    with_engine(id, |e| {
        let _g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        if e.inner.closed.load(Relaxed) { return; }
        e.inner.running.store(false, Relaxed);
        e.inner.state.store(0, Relaxed);
        e.inner.frames.store(_g.frames, Relaxed);
        drop(_g);
        e.inner.cv.notify_all();
    });
}

/// Node kinds: 2 Gain, 3 StereoPanner, 4 Biquad, 5 Source. Destination is id 1.
pub fn node(ctx: u32, kind: u32, name: &str, a: f64, b: f64) -> u32 {
    CTXS.with(|c| {
        let m = c.borrow();
        let Some(e) = m.get(&ctx) else { return 0 };
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let id = g.next_id;
        g.next_id += 1;
        let (inputs, outputs, nk, ch) = match kind {
            2 => (1, 1, NodeKind::Gain { p: Param::new(if a.is_finite() { a } else { 1.0 }, F32_MIN, F32_MAX), gl: Glide::new(a as f32) }, 2),
            3 => (1, 1, NodeKind::Pan { p: Param::new(if a.is_finite() { a } else { 0.0 }, -1.0, 1.0), gl: Glide::new(a as f32) }, 2),
            4 => {
                let kt = match name {
                    "highpass" => 1,
                    "bandpass" => 2,
                    "notch" => 3,
                    "allpass" => 4,
                    "peaking" => 5,
                    "lowshelf" => 6,
                    "highshelf" => 7,
                    _ => 0,
                };
                (1, 1, NodeKind::Biquad { kind: kt, freq: Param::new(if a.is_finite() { a } else { 350.0 }, 0.0, (g.hz / 2) as f64), q: Param::new(if b.is_finite() { b } else { 1.0 }, 0.00001, 1000.0), gain: Param::new(0.0, F32_MIN, F32_MAX), gf: Glide::new(a as f32), gq: Glide::new(b as f32), gg: Glide::new(0.0), mem: [BqMem::default(); 2] }, 2)
            }
            5 => (0, 1, NodeKind::Source(Src { buf: None, loop_on: false, loop_start: 0.0, loop_end: 0.0, rate: Param::new(1.0, F32_MIN, F32_MAX), rgl: Glide::new(1.0), started: false, done: false, start_frame: 0, offset_sec: 0.0, stop_frame: None, dur_frames: None, pos: 0.0, inited: false }), 2),
            _ => return 0,
        };
        g.nodes.push(Node { id, inputs, outputs, kind: nk, out: vec![[0.0; 2]; BLOCK], ch, incoming: Vec::new() });
        let idx = g.nodes.len() - 1;
        g.by_id.insert(id, idx);
        g.topo_dirty = true;
        id
    })
}

fn path_exists(edges: &[(u32, u32, u32, u32)], from: u32, to: u32) -> bool {
    let mut stack = vec![from];
    let mut seen: Vec<u32> = Vec::new();
    while let Some(n) = stack.pop() {
        if n == to { return true; }
        if seen.contains(&n) { continue; }
        seen.push(n);
        for &(s, d, _, _) in edges {
            if s == n { stack.push(d); }
        }
    }
    false
}

/// Returns 1 connected, 0 cycle (`NotSupportedError`), 2 bad index (`IndexSizeError`), 3 bad node.
pub fn connect(ctx: u32, src: u32, dst: u32, out: u32, inp: u32) -> u32 {
    CTXS.with(|c| {
        let m = c.borrow();
        let Some(e) = m.get(&ctx) else { return 3 };
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let (Some(&si), Some(&di)) = (g.by_id.get(&src), g.by_id.get(&dst)) else { return 3 };
        if out >= g.nodes[si].outputs || inp >= g.nodes[di].inputs { return 2; }
        if src == dst || path_exists(&g.edges, dst, src) { return 0; }
        g.edges.push((src, dst, out, inp));
        g.rebuild_links();
        e.inner.cv.notify_all();
        1
    })
}

/// Wildcards are `u32::MAX` (dst, out, inp).
pub fn disconnect(ctx: u32, src: u32, dst: u32, out: u32, inp: u32) {
    CTXS.with(|c| {
        let m = c.borrow();
        let Some(e) = m.get(&ctx) else { return };
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let before = g.edges.len();
        g.edges.retain(|&(s, d, o, i)| {
            !(s == src && (dst == u32::MAX || dst == d) && (out == u32::MAX || out == o) && (inp == u32::MAX || inp == i))
        });
        if g.edges.len() != before {
            g.rebuild_links();
            e.inner.cv.notify_all();
        }
    });
}

pub fn set_loop(ctx: u32, node: u32, on: bool, ls: f64, le: f64) {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        if let Some(&i) = g.by_id.get(&node) {
            if let NodeKind::Source(s) = &mut g.nodes[i].kind {
                s.loop_on = on;
                if ls.is_finite() { s.loop_start = ls.max(0.0); }
                if le.is_finite() { s.loop_end = le.max(0.0); }
            }
        }
    });
}

pub fn set_buffer(ctx: u32, node: u32, rate: u32, chans: Vec<Vec<u8>>) -> bool {
    with_engine(ctx, |e| {
        if chans.is_empty() {
            let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
            if let Some(&i) = g.by_id.get(&node) {
                if let NodeKind::Source(s) = &mut g.nodes[i].kind { s.buf = None; }
                return true;
            }
            return false;
        }
        let chans_f: Vec<Vec<f32>> = chans.into_iter().map(|bytes| {
            bytes.chunks_exact(4).map(|b| clean(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))).collect()
        }).collect();
        if chans_f.is_empty() { return false; }
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let Some(&i) = g.by_id.get(&node) else { return false };
        if let NodeKind::Source(s) = &mut g.nodes[i].kind {
            let buf = Arc::new(BufData { chans: chans_f, rate: rate.max(1000) });
            s.buf = Some(buf);
            e.inner.cv.notify_all();
            true
        } else { false }
    }).unwrap_or(false)
}

pub fn set_biquad_type(ctx: u32, node: u32, code: u32) {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        if let Some(&i) = g.by_id.get(&node) {
            if let NodeKind::Biquad { kind, .. } = &mut g.nodes[i].kind { *kind = code.min(7); }
        }
    });
}

pub fn start(ctx: u32, node: u32, when: f64, offset: f64, dur: f64) -> bool {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let now_frames = g.frames;
        let hz = g.hz;
        let Some(&i) = g.by_id.get(&node) else { return false };
        if let NodeKind::Source(s) = &mut g.nodes[i].kind {
            if s.started || s.done { return false; }
            s.started = true;
            let req = if when.is_finite() && when > 0.0 { (when * hz as f64).round().max(0.0) as u64 } else { 0 };
            s.start_frame = req.max(now_frames);
            s.offset_sec = if offset.is_finite() { offset.max(0.0) } else { 0.0 };
            if dur.is_finite() && dur >= 0.0 {
                s.dur_frames = Some((dur * hz as f64).round() as u64);
            }
            e.inner.cv.notify_all();
            true
        } else { false }
    }).unwrap_or(false)
}

pub fn stop(ctx: u32, node: u32, when: f64) -> bool {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let now_frames = g.frames;
        let hz = g.hz;
        let Some(&i) = g.by_id.get(&node) else { return false };
        if let NodeKind::Source(s) = &mut g.nodes[i].kind {
            if !s.started { return false; }
            if s.done { return true; }
            let rel = ((0.005 * hz as f64).round() as u64).max(1);
            let req = if when.is_finite() && when > 0.0 { (when * hz as f64).round().max(0.0) as u64 } else { 0 };
            s.stop_frame = Some(req.max(now_frames.saturating_add(rel)));
            e.inner.cv.notify_all();
            true
        } else { false }
    }).unwrap_or(false)
}

pub fn param_get(ctx: u32, node: u32, slot: u32) -> f64 {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let now_t = g.frames as f64 / g.hz as f64;
        g.param_mut(node, slot).map_or(0.0, |p| {
            if p.events.is_empty() { p.base } else { p.value_at(now_t) }
        })
    }).unwrap_or(0.0)
}

pub fn param_set(ctx: u32, node: u32, slot: u32, v: f64) {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let now_t = g.frames as f64 / g.hz as f64;
        if let Some(p) = g.param_mut(node, slot) { p.set_base(v, now_t); }
        e.inner.cv.notify_all();
    });
}

pub fn param_sched(ctx: u32, node: u32, slot: u32, kind: u32, v: f64, t: f64, x: f64) -> bool {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        let Some(p) = g.param_mut(node, slot) else { return false };
        if kind != 4 && kind != 5 && !v.is_finite() { return false; }
        p.sched(kind, v, t, x);
        e.inner.cv.notify_all();
        true
    }).unwrap_or(false)
}

pub fn ended(ctx: u32) -> Vec<u32> {
    with_engine(ctx, |e| {
        let mut g = e.inner.g.lock().unwrap_or_else(|x| x.into_inner());
        std::mem::take(&mut g.finished)
    }).unwrap_or_default()
}

/// Decodes for one host. Only that host gets the result, on the thread that asked, and only while it
/// still waits for it: another page must not get it by asking under the same number.
pub fn decode_start_for(host: usize, id: u32, data: Vec<u8>, out_rate: u32) {
    let key = (std::thread::current().id(), host, id);
    let no = DEC_NO.fetch_add(1, Relaxed);
    dec_results().lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Instant::now(), no, None));
    crate::pool::run(move || {
        let work = std::panic::catch_unwind(|| decode_to_rate(&data, out_rate)).unwrap_or(Err(()));
        let packed = pack_decoded(work);
        let mut m = dec_results().lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        m.retain(|_, (t, _, r)| r.is_none() || now.duration_since(*t) < Duration::from_secs(120));
        // Nobody waits if the host has gone, or has asked anew under this number.
        if let Some(e) = m.get_mut(&key).filter(|e| e.1 == no) {
            *e = (now, no, Some(packed));
        }
    });
}

pub fn decode_poll_for(host: usize, id: u32) -> Option<Vec<u8>> {
    let key = (std::thread::current().id(), host, id);
    let mut m = dec_results().lock().unwrap_or_else(|e| e.into_inner());
    if m.get(&key)?.2.is_none() {
        return None;
    }
    m.remove(&key)?.2
}

/// The same for callers that do not say which host they are: those of one thread share the numbers.
pub fn decode_start(id: u32, data: Vec<u8>, out_rate: u32) {
    decode_start_for(0, id, data, out_rate)
}

pub fn decode_poll(id: u32) -> Option<Vec<u8>> {
    decode_poll_for(0, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav16(ch: u16, rate: u32, frames: usize, sample: impl Fn(usize, usize) -> i16) -> Vec<u8> {
        let data_len = (frames * ch as usize * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&ch.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
        b.extend_from_slice(&(ch * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for f in 0..frames {
            for c in 0..ch as usize { b.extend_from_slice(&sample(f, c).to_le_bytes()); }
        }
        b
    }

    #[test]
    fn wav_parses_formats_and_chunks() {
        let b = wav16(2, 48_000, 4, |f, c| if c == 0 { (f as i16 - 2) * 10_000 } else { 0 });
        let d = parse_wav(&b).unwrap();
        assert_eq!((d.rate, d.chans.len(), d.chans[0].len()), (48_000, 2, 4));
        assert!((d.chans[0][0] + 20000.0 / 32768.0).abs() < 1e-6 && d.chans[1][0] == 0.0);

        // Extra odd-sized chunk before data plus 24-bit and extensible headers.
        let mut extra = b[..12].to_vec();
        extra.extend_from_slice(b"LIST\x05\0\0\0abcde\0");
        extra.extend_from_slice(&b[12..]);
        assert!(parse_wav(&extra).is_some(), "odd chunk padding skipped");
        assert!(parse_wav(b"not a wave file at all").is_none());
        assert!(parse_wav(&b[..30]).is_none());
    }

    #[test]
    fn wav_24_float_and_extensible() {
        // 24-bit mono with WAVE_FORMAT_EXTENSIBLE header (SubFormat = PCM GUID).
        let samples: [i32; 2] = [-8_388_608, 4_194_304];
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()[..3].to_vec()).collect();
        let mut c = Vec::new(); // 40-byte fmt body
        c.extend_from_slice(&0xfffeu16.to_le_bytes()); // format tag = EXTENSIBLE
        c.extend_from_slice(&1u16.to_le_bytes()); // channels
        c.extend_from_slice(&22050u32.to_le_bytes()); // sample rate
        c.extend_from_slice(&66150u32.to_le_bytes()); // byte rate
        c.extend_from_slice(&3u16.to_le_bytes()); // block align
        c.extend_from_slice(&24u16.to_le_bytes()); // bits per sample
        c.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        c.extend_from_slice(&24u16.to_le_bytes()); // valid bits
        c.extend_from_slice(&0u32.to_le_bytes()); // channel mask
        c.extend_from_slice(&[1, 0, 0, 0]); // SubFormat = PCM (1) GUID first 4 bytes
        c.extend_from_slice(&[0; 12]); // rest of GUID
        assert_eq!(c.len(), 40);
        let mut full = Vec::new();
        full.extend_from_slice(b"RIFF");
        full.extend_from_slice(&(4 + 8 + c.len() as u32 + 8 + data.len() as u32).to_le_bytes());
        full.extend_from_slice(b"WAVEfmt ");
        full.extend_from_slice(&(c.len() as u32).to_le_bytes());
        full.extend_from_slice(&c);
        full.extend_from_slice(b"data");
        full.extend_from_slice(&(data.len() as u32).to_le_bytes());
        full.extend_from_slice(&data);
        let d = parse_wav(&full).unwrap();
        assert_eq!((d.rate, d.chans.len(), d.chans[0].len()), (22050, 1, 2));
        assert!((d.chans[0][0] + 1.0).abs() < 1e-6 && (d.chans[0][1] - 0.5).abs() < 1e-6);

        // Float32 mono
        let mut fdata = Vec::new();
        for v in [0.25f32, -0.5, 0.75] { fdata.extend_from_slice(&v.to_le_bytes()); }
        let mut fb = Vec::new();
        fb.extend_from_slice(b"RIFF"); fb.extend_from_slice(&(36 + fdata.len() as u32).to_le_bytes()); fb.extend_from_slice(b"WAVEfmt ");
        fb.extend_from_slice(&16u32.to_le_bytes()); fb.extend_from_slice(&3u16.to_le_bytes()); fb.extend_from_slice(&1u16.to_le_bytes());
        fb.extend_from_slice(&48000u32.to_le_bytes()); fb.extend_from_slice(&(48000 * 4u32).to_le_bytes()); fb.extend_from_slice(&4u16.to_le_bytes()); fb.extend_from_slice(&32u16.to_le_bytes());
        fb.extend_from_slice(b"data"); fb.extend_from_slice(&(fdata.len() as u32).to_le_bytes()); fb.extend_from_slice(&fdata);
        let fd = parse_wav(&fb).unwrap();
        assert!((fd.chans[0][0] - 0.25).abs() < 1e-6 && (fd.chans[0][1] + 0.5).abs() < 1e-6);

        // Resampling 2x rate
        let r = resample(Decoded { rate: 24000, chans: vec![vec![0.0, 1.0, 0.0, 1.0]] }, 48000);
        assert_eq!(r.chans[0].len(), 8);
    }

    #[test]
    fn param_ramps_exact_and_monotonic() {
        let mut p = Param::new(1.0, -10.0, 10.0);
        assert_eq!(p.value_at(0.0), 1.0);
        p.sched(1, 0.0, 2.0, 0.0); // linear 1 -> 0 at t=2
        assert_eq!(p.value_at(0.0), 1.0);
        assert!((p.value_at(0.5) - 0.75).abs() < 1e-12);
        assert!((p.value_at(2.0) - 0.0).abs() < 1e-12);
        assert_eq!(p.value_at(5.0), 0.0);
        for k in 0..200 {
            let a = p.value_at(k as f64 * 0.01);
            let b = p.value_at((k + 1) as f64 * 0.01);
            assert!(a + 1e-12 >= b);
        }

        let mut e = Param::new(1.0, 0.0, 10.0);
        e.sched(0, 0.25, 0.5, 0.0); // setValueAtTime 0.25 @ 0.5
        e.sched(2, 4.0, 2.5, 0.0); // exp -> 4 at 2.5
        assert_eq!(e.value_at(0.1), 1.0);
        assert_eq!(e.value_at(0.5), 0.25);
        assert!((e.value_at(1.5) - 1.0).abs() < 1e-12);
        assert!((e.value_at(2.5) - 4.0).abs() < 1e-12);
        assert_eq!(e.value_at(9.0), 4.0);

        // setTargetAtTime: starts at current value, approaches target asymptotically.
        let mut t = Param::new(0.0, 0.0, 2.0);
        t.sched(3, 1.0, 1.0, 0.5); // target 1 from t=1, tau=0.5
        assert!((t.value_at(0.5) - 0.0).abs() < 1e-12);
        assert!((t.value_at(1.0) - 0.0).abs() < 1e-12);
        assert!((t.value_at(1.5) - (1.0 - (-1.0f64).exp())).abs() < 1e-12);
        assert!((t.value_at(20.0) - 1.0).abs() < 1e-6);

        t.sched(4, 0.0, 2.0, 0.0); // cancel >= 2.0 keeps events < 2.0 (the target at 1.0 remains)
        assert!(t.events.len() == 1);
        t.sched(5, 0.0, 2.0, 0.0); // cancelAndHold at 2.0 freezes curve
        assert!(t.events.iter().any(|e| matches!(e, PEv::Set { t, v } if (*t - 2.0).abs() < 1e-12 && (*v - (1.0 - (-2.0f64).exp())).abs() < 1e-9)));
        let held = t.value_at(2.0);
        assert_eq!(t.value_at(4.0), held);

        t.set_base(0.75, 4.0);
        assert_eq!(t.value_at(4.1), 0.75);
    }

    #[test]
    fn glide_and_pan_and_loop_math() {
        let mut g = Glide::new(1.0);
        let mut prev = g.cur;
        for i in 0..200 {
            let v = g.tick(if i < 5 { 1.0 } else { 0.0 }, 96);
            let d = (v - prev).abs();
            assert!(d <= 1.0 / 96.0 + 1e-6, "step too large: {d}");
            prev = v;
        }
        assert_eq!(prev, 0.0);

        let (l, r) = pan_gains(0.0, 1);
        assert!((l - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6 && (r - l).abs() < 1e-6);
        assert_eq!(pan_gains(-1.0, 1), (1.0, 0.0));
        let (l1, r1) = pan_gains(1.0, 1);
        assert!(l1.abs() < 1e-6 && (r1 - 1.0).abs() < 1e-6);

        let ch: Vec<f32> = (0..10).map(|i| i as f32).collect();
        assert_eq!(sample_linear(&ch, 2.5, 0.0, 10.0, false), 2.5);
        // pos = 9.5 in loop 0..10 interpolates sample 9 and wrapped sample 0 -> 4.5.
        assert!((sample_linear(&ch, 9.5, 0.0, 10.0, true) - 4.5).abs() < 1e-6);
        // Fractional loop span and start: wrap is continuous with tiny second-difference residual.
        let ls = 177.6;
        let span = 70.0 * 48000.0 / 440.0;
        let sine: Vec<f32> = (0..20000).map(|i| (i as f64 * 440.0 * 2.0 * PI / 48000.0).sin() as f32).collect();
        let mut prev_p = ls;
        let mut max_step_jump = 0.0f32;
        for j in 0..(3 * span as usize) {
            let p = ls + ((j as f64 * 1.0) % span);
            let s = sample_linear(&sine, p, ls, ls + span, true);
            if p >= ls + span - 1.5 || prev_p >= ls + span - 1.5 {
                max_step_jump = max_step_jump.max((s - sample_linear(&sine, prev_p, ls, ls + span, true)).abs());
            }
            prev_p = p;
        }
        // Sine max adjacent slope is ~0.058; wrap must never jump by more than that.
        assert!(max_step_jump < 0.065, "fractional loop wrap step too large: {max_step_jump}");
    }

    #[test]
    fn mix_sum_loop_and_click_free_source_lifecycle() {
        let mut g = Graph::new(48_000);
        // Source 1 -> Gain -> Dest; loop of a 440 Hz tone.
        let hz = 48_000;
        let n = 4800; // 100 ms
        let tone: Vec<f32> = (0..n).map(|i| (i as f32 * 440.0 * 2.0 * PI as f32 / hz as f32).sin() * 0.4).collect();
        // Create source & gain nodes via internal node builder logic.
        let mk_node = |g: &mut Graph, kind: u32| -> u32 {
            let id = g.next_id; g.next_id += 1;
            match kind {
                2 => g.nodes.push(Node { id, inputs: 1, outputs: 1, kind: NodeKind::Gain { p: Param::new(1.0, F32_MIN, F32_MAX), gl: Glide::new(1.0) }, out: vec![[0.0; 2]; BLOCK], ch: 2, incoming: Vec::new() }),
                _ => g.nodes.push(Node { id, inputs: 0, outputs: 1, kind: NodeKind::Source(Src { buf: None, loop_on: false, loop_start: 0.0, loop_end: 0.0, rate: Param::new(1.0, F32_MIN, F32_MAX), rgl: Glide::new(1.0), started: false, done: false, start_frame: 0, offset_sec: 0.0, stop_frame: None, dur_frames: None, pos: 0.0, inited: false }), out: vec![[0.0; 2]; BLOCK], ch: 2, incoming: Vec::new() }),
            }
            let len = g.nodes.len() - 1;
            g.by_id.insert(id, len);
            g.topo_dirty = true;
            id
        };
        let s1 = mk_node(&mut g, 5);
        let gn = mk_node(&mut g, 2);
        let bytes: Vec<u8> = tone.iter().flat_map(|v| v.to_le_bytes()).collect();
        for (id, _) in [(s1, 0)] {
            let chans = vec![bytes.clone()];
            let chans_f: Vec<Vec<f32>> = chans.into_iter().map(|b| b.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect()).collect();
            let idx = g.by_id[&id];
            if let NodeKind::Source(s) = &mut g.nodes[idx].kind { s.buf = Some(Arc::new(BufData { chans: chans_f, rate: 48_000 })); }
        }
        g.edges.push((s1, gn, 0, 0));
        g.edges.push((gn, 1, 0, 0));
        g.rebuild_links();
        assert_eq!(g.edges[0], (s1, gn, 0, 0));
        // Start source at frame 0, loop on
        if let NodeKind::Source(s) = &mut g.nodes[g.by_id[&s1]].kind {
            s.loop_on = true;
            s.started = true;
            s.start_frame = 0;
        }
        let mut out = Vec::new();
        mix_block(&mut g, &mut out);
        assert!(out.iter().any(|p| p[0].abs() > 0.05), "tone reaches destination");
        // Mid-tone gain jump to 0 through smoothing + stop must not click.
        let gf_now = g.frames as f64 / hz as f64;
        g.param_mut(gn, 0).unwrap().set_base(0.0, gf_now);
        if let NodeKind::Source(s) = &mut g.nodes[g.by_id[&s1]].kind {
            s.stop_frame = Some(g.frames + 2400);
        }
        for _ in 0..20 { mix_block(&mut g, &mut out); }
        // Past stop_frame output is completely silent.
        assert_eq!(out[out.len() - BLOCK], [0.0, 0.0]);
        assert_eq!(g.finished, vec![s1]);
        assert!(ended_count_once(&g));

        // Mid-stop envelope residual on pure tone must stay tiny (click-free).
        let mut g2 = Graph::new(48_000);
        let sid = mk_node(&mut g2, 5);
        let f32s: Vec<f32> = (0..48_000).map(|i| (i as f32 * 440.0 * 2.0 * PI as f32 / 48000.0).sin() * 0.5).collect();
        if let NodeKind::Source(s) = &mut g2.nodes[g2.by_id[&sid]].kind { s.buf = Some(Arc::new(BufData { chans: vec![f32s], rate: 48000 })); }
        g2.edges.push((sid, 1, 0, 0));
        g2.rebuild_links();
        if let NodeKind::Source(s) = &mut g2.nodes[g2.by_id[&sid]].kind { s.started = true; s.start_frame = 0; }
        let mut o2 = Vec::new();
        for _ in 0..40 { mix_block(&mut g2, &mut o2); }
        let stop_now = g2.frames;
        g2.nodes[g2.by_id[&sid]].kind.stop_for_test(stop_now + 240);
        for _ in 0..20 { mix_block(&mut g2, &mut o2); }
        let l: Vec<f32> = o2.iter().map(|p| p[0]).collect();
        let k: f32 = 2.0 * (2.0 * PI * 440.0 / 48000.0).cos() as f32;
        let mut maxr = 0.0f32;
        for i in 2..l.len() {
            if i as u64 >= stop_now.saturating_sub(BLOCK as u64) {
                let r = (l[i] - k * l[i - 1] + l[i - 2]).abs();
                maxr = maxr.max(r);
            }
        }
        assert!(maxr < 0.004, "residual too high on stop fade: {maxr}");
        assert!(l[l.len() - 1].abs() < 1e-4, "stopped to zero");
    }

    fn ended_count_once(g: &Graph) -> bool {
        g.finished.len() == 1 && g.nodes[g.by_id[&g.finished[0]]].kind.kind_src_done()
    }

    trait SrcDone {
        fn kind_src_done(&self) -> bool;
    }
    impl SrcDone for NodeKind {
        fn kind_src_done(&self) -> bool { matches!(self, NodeKind::Source(s) if s.done) }
    }

    trait StopTest {
        fn stop_for_test(&mut self, f: u64);
    }
    impl StopTest for NodeKind {
        fn stop_for_test(&mut self, f: u64) {
            if let NodeKind::Source(s) = self { s.stop_frame = Some(f); }
        }
    }

    #[test]
    fn stop_and_natural_end_fade_reach_destination() {
        for use_stop in [true, false] {
            let mut g = Graph::new(48_000);
            let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 440.0 * 2.0 * PI as f32 / 48_000.0).sin() * 0.45).collect();
            g.nodes.push(Node { id: 2, inputs: 0, outputs: 1, kind: NodeKind::Source(Src { buf: Some(Arc::new(BufData { chans: vec![tone], rate: 48_000 })), loop_on: use_stop, loop_start: 0.0, loop_end: 0.0, rate: Param::new(1.0, F32_MIN, F32_MAX), rgl: Glide::new(1.0), started: false, done: false, start_frame: 0, offset_sec: 0.0, stop_frame: None, dur_frames: None, pos: 0.0, inited: false }), out: vec![[0.0; 2]; BLOCK], ch: 2, incoming: Vec::new() });
            g.by_id.insert(2, 1);
            g.edges.push((2, 1, 0, 0));
            g.rebuild_links();
            let mut out = Vec::new();
            for _ in 0..19 { mix_block(&mut g, &mut out); }
            let start_frame = g.frames;
            if let NodeKind::Source(s) = &mut g.nodes[1].kind { s.started = true; s.start_frame = start_frame; }
            let end_frame = if use_stop {
                for _ in 0..40 { mix_block(&mut g, &mut out); }
                let ef = g.frames + 240;
                if let NodeKind::Source(s) = &mut g.nodes[1].kind { s.stop_frame = Some(ef); }
                ef
            } else {
                start_frame + 48_000
            };
            for _ in 0..(if use_stop { 10 } else { 220 }) { mix_block(&mut g, &mut out); }
            let l: Vec<i32> = out.iter().map(|p| (p[0] * 32767.0).round() as i32).collect();
            let k = 2.0 * (2.0 * PI * 440.0 / 48000.0).cos();
            let lo = (end_frame as usize).saturating_sub(2000);
            let hi = (end_frame as usize + 200).min(l.len());
            let mut maxr = 0i32;
            for i in lo.max(2)..hi { maxr = maxr.max(((l[i] as f64 - k * l[i - 1] as f64 + l[i - 2] as f64).abs()) as i32); }
            assert!(maxr < 150, "click residual {maxr} around end_frame {end_frame} (stop={use_stop})");
            assert_eq!(l[hi - 1], 0, "silent after end (stop={use_stop})");
        }
    }

    #[test]
    fn decode_wav_resample_pack_and_biquad() {
        let b = wav16(2, 24_000, 100, |_, c| if c == 0 { 1000 } else { -1000 });
        let d = decode_to_rate(&b, 48_000).unwrap();
        assert_eq!((d.rate, d.chans.len(), d.chans[0].len()), (48_000, 2, 200));
        assert!((d.chans[0][50] - 1000.0 / 32768.0).abs() < 1e-5 && (d.chans[1][50] + 1000.0 / 32768.0).abs() < 1e-5);
        let packed = pack_decoded(Ok(d));
        assert_eq!(u32::from_le_bytes([packed[0], packed[1], packed[2], packed[3]]), 1);
        assert_eq!(u32::from_le_bytes([packed[4], packed[5], packed[6], packed[7]]), 2);
        assert_eq!(u32::from_le_bytes([packed[8], packed[9], packed[10], packed[11]]), 200);
        assert_eq!(pack_decoded(Err(())).len(), 16);

        let c = biquad_coeffs(0, 2000.0, 0.707, 0.0, 48000.0);
        let mut m = BqMem::default();
        let mut last = 0.0;
        for _ in 0..2000 { last = biquad_run(&c, &mut m, 1.0); }
        assert!((last - 1.0).abs() < 0.02, "lowpass passes DC: {last}");
        let ch = biquad_coeffs(1, 2000.0, 0.707, 0.0, 48000.0);
        let mut mh = BqMem::default();
        for _ in 0..2000 { last = biquad_run(&ch, &mut mh, 1.0); }
        assert!(last.abs() < 0.01, "highpass blocks DC: {last}");
    }

    /// Hosts that ask under the same number each get their own sound, and nobody gets that of another.
    #[test]
    fn decoded_for_the_host_that_asked() {
        let (a, b, c) = (usize::MAX - 1, usize::MAX - 2, usize::MAX - 3);
        let me = std::thread::current().id();
        for (host, frames) in [(a, 8), (b, 4), (c, 2)] {
            decode_start_for(host, 1, wav16(1, 48_000, frames, |_, _| 1000), 48_000);
        }
        // This one goes away while it waits.
        close_host_key(c);
        let there = |host: usize| dec_results().lock().unwrap().get(&(me, host, 1)).is_some_and(|e| e.2.is_some());
        for _ in 0..4000 {
            if there(a) && there(b) { break; }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(std::thread::spawn(move || decode_poll_for(a, 1)).join().unwrap().is_none());
        let frames = |host: usize| decode_poll_for(host, 1).map(|v| v[8]);
        assert_eq!((frames(a), frames(b), frames(c), decode_poll(1).is_some()), (Some(8), Some(4), None, false));
        assert_eq!(frames(a), None);
    }
}
