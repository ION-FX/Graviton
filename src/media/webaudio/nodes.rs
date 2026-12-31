//! What each kind of sound node does with a short piece of sound.
use super::convolve::Convolve;
use super::fft::{Fft, C};
use super::squeeze::Squeeze;
use super::wave::Wave;
use super::{Bus, Pcm, Q};
use crate::media::player::live::{Ear, Feed, Piece, Tap};
use std::collections::VecDeque;
use std::sync::atomic::Ordering::Relaxed;
use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::{Arc, OnceLock};

/// The values of a parameter over a piece, and whether all of them are the same.
#[derive(Clone)]
pub struct Vals(pub [f32; Q], pub bool);

pub enum Kind {
    Dest,
    Listener,
    Gain,
    Pan,
    Space(Box<Space>),
    Biquad(Biquad),
    Iir(Box<Iir>),
    Sound(Box<Sound>),
    Tone(Box<Tone>),
    Steady(When),
    Squeeze(Box<Squeeze>),
    Look(Box<Look>),
    Late(Box<Late>),
    Convolve(Option<Box<Convolve>>),
    Bend(Box<Bend>),
    Split,
    Merge,
    /// Tracks: what comes from one, and what goes out as one.
    Hear(Box<Hear>),
    Tell(Box<Tell>),
}

// ---------------------------------------------------------------- tracks

/// What a track brings, at the speed of this context.
pub struct Hear {
    ear: Arc<Ear>,
    hz: f64,
    l: VecDeque<[f32; 2]>,
    /// How far into the first two of them it has come.
    at: f64,
    /// So many seconds are kept in reserve: more each time that it was not enough.
    spare: f64,
    runs: bool,
}
impl Hear {
    pub fn new(tap: &Arc<Tap>) -> Hear {
        Hear { ear: Ear::new(tap, || {}), hz: 48_000., l: VecDeque::new(), at: 0., spare: 0.05, runs: false }
    }
    pub fn over(&self) -> bool {
        self.ear.tap.over.load(Relaxed)
    }
    pub fn run(&mut self, hz: f64, to: &mut Bus) {
        while let Some(Piece::Sound(f, l)) = self.ear.take() {
            if f as f64 != self.hz {
                (self.hz, self.at, self.runs) = (f as f64, 0., false);
                self.l.clear();
            }
            self.l.extend(l.iter());
        }
        let step = self.hz / hz;
        let (have, need) = (self.l.len() as f64, Q as f64 * step + 4.);
        if self.runs && have < need {
            self.runs = false;
            self.spare = (self.spare + 0.02).min(0.3);
        } else if !self.runs && have >= (self.spare * self.hz).max(need) {
            self.runs = true;
        }
        // What waits for too long is left out.
        let most = (self.spare + 0.25) * self.hz;
        if have > most {
            self.l.drain(..(have - self.spare * self.hz) as usize);
        }
        if !self.runs {
            return to.hush();
        }
        to.shape(2);
        for i in 0..Q {
            let k = self.at as usize;
            let t = (self.at - k as f64) as f32;
            for c in 0..2 {
                let [a, b, d, e] = [0, 1, 2, 3].map(|j| self.l[k + j][c]);
                // A curve through all four, of which the part between the inner two is wanted.
                to.ch[c][i] = if t == 0. { b } else { b + 0.5 * t * (d - a + t * (2. * a - 5. * b + 4. * d - e + t * (3. * (b - d) + e - a))) };
            }
            self.at += step;
        }
        let k = self.at as usize;
        self.l.drain(..k);
        self.at -= k as f64;
    }
}
/// Makes a track of what comes in.
pub struct Tell {
    feed: Arc<Feed>,
    l: Vec<[f32; 2]>,
}
impl Tell {
    pub fn new(feed: Arc<Feed>) -> Tell {
        Tell { feed, l: vec![] }
    }
    pub fn run(&mut self, hz: f64, from: &Bus) {
        let r = from.ch(from.n.min(2) - 1);
        self.l.extend(from.ch(0).iter().zip(r).map(|(a, b)| [*a, *b].map(|v| if v.is_nan() { 0. } else { v.clamp(-1., 1.) })));
        if self.l.len() as f64 >= hz / 100. {
            self.feed.push(Piece::Sound(hz as u32, Arc::new(std::mem::take(&mut self.l))));
        }
    }
}

// ---------------------------------------------------------------- when something plays

/// From when until when, in seconds.
#[derive(Clone, Copy)]
pub struct When {
    pub start: Option<f64>,
    pub stop: f64,
    pub done: bool,
}
impl Default for When {
    fn default() -> When {
        When { start: None, stop: f64::INFINITY, done: false }
    }
}
/// A time in frames. What only misses a whole one as numbers have an end is a whole one, and half of one is just that.
fn frames(t: f64, hz: f64) -> f64 {
    const FINE: f64 = (1u64 << 30) as f64;
    let (x, r) = (t * hz, (t * hz).round());
    if (x - r).abs() < 1e-5 { r } else { (x * FINE).round() / FINE }
}
impl When {
    /// The part of this piece in which it plays, and how far into that the first frame is.
    fn span(&mut self, frame: u64, hz: f64) -> (usize, usize, f64) {
        let Some(s) = self.start.filter(|_| !self.done) else { return (0, 0, 0.) };
        let start = frames(s, hz);
        let at = |x: f64| (x.ceil() - frame as f64).clamp(0., Q as f64) as usize;
        let (a, b) = (at(start), at(frames(self.stop, hz)));
        self.done = b < Q;
        (a.min(b), b, frame as f64 + a as f64 - start)
    }
}

/// How many times as fast so many cents are.
fn cents(v: f32) -> f64 {
    if v == 0. { 1. } else { (v as f64 / 1200.).exp2() }
}

// ---------------------------------------------------------------- sources

#[derive(Default)]
pub struct Tone {
    pub when: When,
    /// Nothing is a sine.
    pub wave: Option<Arc<Wave>>,
    at: f64,
}
/// 1 square, 2 sawtooth, 3 triangle.
pub fn known(kind: u32) -> Option<Arc<Wave>> {
    static ALL: [OnceLock<Arc<Wave>>; 3] = [const { OnceLock::new() }; 3];
    Some(ALL.get((kind as usize).checked_sub(1)?)?.get_or_init(|| Arc::new(Wave::known(kind))).clone())
}
impl Tone {
    pub fn run(&mut self, frame: u64, hz: f64, v: &[Vals], to: &mut Bus) {
        let fresh = self.when.start.is_some_and(|s| s * hz >= frame as f64);
        let (a, b, into) = self.when.span(frame, hz);
        if a >= b {
            return to.hush();
        }
        to.clear(1);
        let step = |i: usize| {
            let s = v[0].0[i] as f64 * cents(v[1].0[i]) / hz;
            if s.is_nan() { 0. } else { s.clamp(-0.5, 0.5) }
        };
        // There is no such sound.
        let too_high = |s: f64| s.abs() >= 0.5;
        let same = v[0].1 && v[1].1;
        let mut s = step(a);
        if fresh {
            self.at = (into * s).rem_euclid(1.);
        }
        let mut t = self.wave.as_ref().map(|w| w.pick(s));
        for i in a..b {
            if !same {
                s = step(i);
                t = self.wave.as_ref().map(|w| w.pick(s));
            }
            to.ch[0][i] = match t {
                _ if too_high(s) => 0.,
                None => (2. * PI * self.at).sin() as f32,
                Some((x, _, 0.)) => Wave::play(x, self.at),
                Some((x, y, f)) => Wave::play(x, self.at) * (1. - f) + Wave::play(y, self.at) * f,
            };
            self.at += s;
            self.at -= self.at.floor();
        }
    }
}

pub fn steady(w: &mut When, frame: u64, hz: f64, v: &Vals, to: &mut Bus) {
    let (a, b, _) = w.span(frame, hz);
    if a >= b {
        return to.hush();
    }
    to.clear(1);
    to.ch[0][a..b].copy_from_slice(&v.0[a..b]);
}

/// Plays a buffer.
#[derive(Default)]
pub struct Sound {
    pub when: When,
    pub pcm: Option<Arc<Pcm>>,
    /// In seconds of the buffer.
    pub offset: f64,
    pub length: Option<f64>,
    pub looped: bool,
    pub from: f64,
    pub to: f64,
    /// In frames of the buffer.
    at: f64,
    used: f64,
    begun: bool,
    /// It has come to the part that is played again and again.
    inside: bool,
}
impl Sound {
    pub fn run(&mut self, frame: u64, hz: f64, v: &[Vals], to: &mut Bus) {
        let Some(pcm) = self.pcm.clone().filter(|p| p.len() > 0) else {
            self.when.done |= self.when.start.is_some();
            return to.hush();
        };
        let (a, b, into) = self.when.span(frame, hz);
        if a >= b {
            return to.hush();
        }
        let (len, rate) = (pcm.len() as f64, pcm.rate);
        let step = v[0].0[0] as f64 * cents(v[1].0[0]) * rate / hz;
        let step = if step.is_nan() { 0. } else { step.clamp(-1e6, 1e6) };
        let (mut lo, mut hi) = (0., len);
        if self.looped && self.to > 0. && self.from < self.to {
            (lo, hi) = (frames(self.from.max(0.), rate), frames(self.to, rate).min(len));
            if lo >= hi {
                (lo, hi) = (0., len);
            }
        }
        if !self.begun {
            self.begun = true;
            let from = frames(self.offset, rate).min(len);
            let from = if self.looped && step >= 0. { from.min(hi) } else if self.looped { from.max(lo) } else { from };
            self.at = from + into * step;
            self.used = into * step.abs();
        }
        let most = self.length.map_or(f64::INFINITY, |l| frames(l, rate));
        to.clear(pcm.ch.len());
        if !self.looped {
            self.inside = false;
        }
        let mut i = a;
        while i < b {
            if self.used >= most {
                break;
            }
            if self.looped {
                self.inside |= if step >= 0. { self.at >= lo } else { self.at < hi };
                if self.inside && (self.at < lo || self.at >= hi) {
                    self.at = lo + (self.at - lo).rem_euclid(hi - lo);
                }
            }
            if self.at >= len || self.at < 0. {
                if !self.looped && (step >= 0. || self.at < 0.) {
                    break;
                }
            } else if step == 1. && self.at.fract() == 0. {
                // The most common of all: as it is.
                let end = if self.inside { hi.ceil() } else if self.looped && self.at < lo { lo.ceil() } else { len };
                let n = (b - i).min((end - self.at) as usize).min((most - self.used).ceil() as usize);
                let k = self.at as usize;
                for (o, c) in to.ch.iter_mut().zip(&pcm.ch) {
                    o[i..i + n].copy_from_slice(&c[k..k + n]);
                }
                (self.at, self.used, i) = (self.at + n as f64, self.used + n as f64, i + n);
                continue;
            } else {
                self.between(&pcm, i, lo, hi, to);
            }
            self.at += step;
            self.used += step.abs();
            i += 1;
        }
        self.when.done |= i < b;
    }
    /// One frame from between two.
    fn between(&self, pcm: &Pcm, i: usize, lo: f64, hi: f64, to: &mut Bus) {
        let k = self.at as usize;
        let f = self.at - k as f64;
        let next = (k + 1) as f64;
        for (o, c) in to.ch.iter_mut().zip(&pcm.ch) {
            let s = if f == 0. {
                0.
            } else if self.inside && next >= hi {
                // The one after the last is within the beginning, maybe between two as well.
                let x = (lo + next - hi).min(hi);
                let (j, g) = (x as usize, x.fract());
                let v = |j: usize| c.get(j).copied().unwrap_or(0.) as f64;
                if g == 0. { v(j) } else { v(j) * (1. - g) + v(j + 1) * g }
            } else if let Some(v) = c.get(k + 1) {
                *v as f64
            } else {
                // It goes on as it has come so far.
                2. * c[k] as f64 - c[k.saturating_sub(1)] as f64
            };
            o[i] = (c[k] as f64 * (1. - f) + s * f) as f32;
        }
    }
}

// ---------------------------------------------------------------- left and right

/// How much of the left goes to the left and to the right. `x` is within -1 and 1.
fn sides(x: f64, wide: bool) -> (f32, f32) {
    let x = if !wide { (x + 1.) / 2. } else if x <= 0. { x + 1. } else { x };
    let (s, c) = (x * FRAC_PI_2).sin_cos();
    (c as f32, s as f32)
}
fn aside(from: &Bus, i: usize, x: f64) -> (f32, f32) {
    let (l, r) = sides(x, from.n > 1);
    let a = from.ch[0][i];
    if from.n < 2 {
        return (a * l, a * r);
    }
    let b = from.ch[1][i];
    if x <= 0. { (a + b * l, b * r) } else { (a * l, b + a * r) }
}
pub fn pan(from: &Bus, v: &Vals, to: &mut Bus) {
    if from.quiet {
        return to.hush();
    }
    to.shape(2);
    for i in 0..Q {
        (to.ch[0][i], to.ch[1][i]) = aside(from, i, v.0[i] as f64);
    }
}

type V3 = [f64; 3];
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn less(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
/// As long as 1, if it has a direction.
fn unit(a: V3) -> Option<V3> {
    let l = dot(a, a).sqrt();
    (l > 0. && l.is_finite()).then(|| a.map(|v| v / l))
}
/// The angle between two that are as long as 1, in degrees.
fn angle(a: V3, b: V3) -> f64 {
    dot(a, b).clamp(-1., 1.).acos().to_degrees()
}

/// A place in a room (`PannerNode`).
pub struct Space {
    /// 0 linear, 1 inverse, 2 exponential.
    pub model: u32,
    /// refDistance, maxDistance, rolloffFactor, coneInnerAngle, coneOuterAngle, coneOuterGain
    pub set: [f64; 6],
}
impl Space {
    /// How far to the side it is, and how loud. The listener has a place, a direction and an up.
    fn heard(&self, at: V3, faces: V3, ear: [V3; 3]) -> (f64, f64) {
        let way = less(at, ear[0]);
        let far = dot(way, way).sqrt();
        let [near, most, roll, inner, outer, beyond] = self.set;
        let loud = match self.model {
            0 => {
                let (lo, hi, f) = (near.min(most), near.max(most), roll.clamp(0., 1.));
                if lo == hi { 1. - f } else { 1. - f * (far.clamp(lo, hi) - lo) / (hi - lo) }
            }
            _ if near == 0. => 0.,
            1 => near / (near + roll * (far.max(near) - near)),
            _ => (far.max(near) / near).powf(-roll),
        };
        let cone = match (unit(faces), unit(way)) {
            (Some(f), Some(w)) if inner != 360. || outer != 360. => {
                let (a, i, o) = (angle(w.map(|v| -v), f), inner.abs() / 2., outer.abs() / 2.);
                if a <= i { 1. } else if a >= o { beyond } else { 1. + (beyond - 1.) * (a - i) / (o - i) }
            }
            _ => 1.,
        };
        let side = || {
            let (way, ahead, right) = (unit(way)?, unit(ear[1])?, unit(cross(ear[1], ear[2]))?);
            let up = cross(right, ahead);
            let high = dot(way, up);
            let flat = unit(less(way, up.map(|v| v * high)))?;
            let a = angle(flat, right);
            let a = if dot(flat, ahead) < 0. { 360. - a } else { a };
            let a = if a <= 270. { 90. - a } else { 450. - a };
            // Behind sounds as in front.
            Some(if a < -90. { -180. - a } else if a > 90. { 180. - a } else { a })
        };
        let loud = loud * cone;
        (side().unwrap_or(0.) / 90., if loud.is_finite() { loud } else { 0. })
    }
    pub fn run(&mut self, from: &Bus, v: &[Vals], ear: &[Vals], to: &mut Bus) {
        if from.quiet {
            return to.hush();
        }
        to.shape(2);
        let same = v.iter().chain(ear).all(|v| v.1);
        let get = |l: &[Vals], k: usize, i: usize| [0, 1, 2].map(|d| l[k * 3 + d].0[i] as f64);
        let at = |i: usize| self.heard(get(v, 0, i), get(v, 1, i), [get(ear, 0, i), get(ear, 1, i), get(ear, 2, i)]);
        let mut now = at(0);
        for i in 0..Q {
            if !same {
                now = at(i);
            }
            let (l, r) = aside(from, i, now.0);
            (to.ch[0][i], to.ch[1][i]) = (l * now.1 as f32, r * now.1 as f32);
        }
    }
}

// ---------------------------------------------------------------- filters

/// b0 b1 b2 a1 a2
type Five = [f64; 5];

/// Two poles and two zeros.
#[derive(Default)]
pub struct Biquad {
    /// lowpass highpass bandpass lowshelf highshelf peaking notch allpass
    pub kind: u32,
    /// The last two that came in and that went out, by channel.
    past: Vec<[f64; 4]>,
}
/// `f` is 1 at half the sampling rate; `q` and `gain` as script gives them.
fn five(kind: u32, f: f64, q: f64, gain: f64) -> Five {
    let f = f.clamp(0., 1.);
    let (s, c) = (PI * f).sin_cos();
    let a = 10f64.powf(gain / 40.);
    let end = f <= 0. || f >= 1.;
    let all = |v: f64| [v, 0., 0., 0., 0.];
    let norm = |b: V3, a: V3| [b[0] / a[0], b[1] / a[0], b[2] / a[0], a[1] / a[0], a[2] / a[0]];
    match kind {
        0 | 1 => {
            if end {
                return all(if (f >= 1.) == (kind == 0) { 1. } else { 0. });
            }
            let w = s / 2. * 10f64.powf(-q / 20.);
            let (k, m) = if kind == 0 { ((1. - c) / 2., 1. - c) } else { ((1. + c) / 2., -1. - c) };
            norm([k, m, k], [1. + w, -2. * c, 1. - w])
        }
        3 | 4 => {
            if end {
                return all(if (f >= 1.) == (kind == 3) { a * a } else { 1. });
            }
            let r = s * std::f64::consts::SQRT_2 * a.sqrt();
            // One is the other in a mirror.
            let d = if kind == 3 { c } else { -c };
            let m = if kind == 3 { 1. } else { -1. };
            let (p, n) = (a + 1., a - 1.);
            norm([a * (p - n * d + r), m * 2. * a * (n - p * d), a * (p - n * d - r)], [p + n * d + r, m * -2. * (n + p * d), p + n * d - r])
        }
        _ => {
            if end {
                return all(if kind == 2 { 0. } else { 1. });
            }
            if q <= 0. {
                return all(match kind {
                    2 => 1.,
                    5 => a * a,
                    6 => 0.,
                    _ => -1.,
                });
            }
            let w = s / (2. * q);
            let (b, over) = match kind {
                2 => ([w, 0., -w], w),
                5 => ([1. + w * a, -2. * c, 1. - w * a], w / a),
                6 => ([1., -2. * c, 1.], w),
                _ => ([1. - w, -2. * c, 1. + w], w),
            };
            norm(b, [1. + over, -2. * c, 1. - over])
        }
    }
}
/// What is too quiet to matter would only make the work slow.
fn tiny(v: f64) -> f64 {
    if v.abs() < 1e-30 { 0. } else { v }
}
impl Biquad {
    fn at(&self, hz: f64, v: &[Vals], i: usize) -> Five {
        five(self.kind, v[0].0[i] as f64 * cents(v[1].0[i]) / (hz / 2.), v[2].0[i] as f64, v[3].0[i] as f64)
    }
    pub fn run(&mut self, hz: f64, from: &Bus, v: &[Vals], to: &mut Bus) {
        if from.quiet && self.past.iter().flatten().all(|v| v.abs() < 1e-20) {
            self.past.clear();
            return to.hush();
        }
        if !from.quiet {
            self.past.resize(from.n, [0.; 4]);
        }
        let n = self.past.len();
        to.shape(n);
        let mut k = [[0.; 5]; Q];
        if v.iter().all(|v| v.1) {
            k = [self.at(hz, v, 0); Q];
        } else {
            k.iter_mut().enumerate().for_each(|(i, k)| *k = self.at(hz, v, i));
        }
        for (ch, m) in self.past.iter_mut().enumerate() {
            for i in 0..Q {
                let x = if from.quiet { 0. } else { from.ch[ch][i] as f64 };
                let y = k[i][0] * x + k[i][1] * m[0] + k[i][2] * m[1] - k[i][3] * m[2] - k[i][4] * m[3];
                let y = if y.is_finite() { tiny(y) } else { 0. };
                *m = [x, m[0], y, m[2]];
                to.ch[ch][i] = y as f32;
            }
        }
    }
    /// How loud a tone comes out, and how much it is turned.
    pub fn answer(&self, hz: f64, set: [f64; 4], tones: &[f32]) -> (Vec<f32>, Vec<f32>) {
        let c = five(self.kind, set[0] * (set[1] / 1200.).exp2() / (hz / 2.), set[2], set[3]);
        answer(&[c[0], c[1], c[2]], &[1., c[3], c[4]], hz, tones)
    }
}
fn answer(b: &[f64], a: &[f64], hz: f64, tones: &[f32]) -> (Vec<f32>, Vec<f32>) {
    tones.iter().map(|t| {
        let f = *t as f64 / (hz / 2.);
        if !(0. ..=1.).contains(&f) {
            return (f32::NAN, f32::NAN);
        }
        let sum = |l: &[f64]| l.iter().enumerate().fold((0., 0.), |(re, im), (k, v)| {
            let (s, c) = (-PI * f * k as f64).sin_cos();
            (re + v * c, im + v * s)
        });
        let ((p, q), (r, s)) = (sum(b), sum(a));
        let d = r * r + s * s;
        let (re, im) = ((p * r + q * s) / d, (q * r - p * s) / d);
        (re.hypot(im) as f32, im.atan2(re) as f32)
    }).unzip()
}

/// Any number of them, which never change.
pub struct Iir {
    b: Vec<f64>,
    a: Vec<f64>,
    past: Vec<Vec<f64>>,
}
impl Iir {
    /// Both begin with the newest, and the first of `a` is not 0.
    pub fn new(mut b: Vec<f64>, mut a: Vec<f64>) -> Iir {
        let (n, first) = (b.len().max(a.len()), a[0]);
        (b.resize(n, 0.), a.resize(n, 0.));
        a.iter_mut().chain(&mut b).for_each(|v| *v /= first);
        Iir { b, a, past: vec![] }
    }
    pub fn run(&mut self, from: &Bus, to: &mut Bus) {
        if from.quiet && self.past.iter().flatten().all(|v| v.abs() < 1e-20) {
            self.past.clear();
            return to.hush();
        }
        let n = self.b.len();
        if !from.quiet {
            self.past.resize(from.n, vec![0.; n]);
        }
        to.shape(self.past.len());
        for (ch, m) in self.past.iter_mut().enumerate() {
            for i in 0..Q {
                let x = if from.quiet { 0. } else { from.ch[ch][i] as f64 };
                let y = self.b[0] * x + m[0];
                let y = if y.is_finite() { y } else { 0. };
                for k in 1..n {
                    let v = self.b[k] * x - self.a[k] * y + m.get(k).copied().unwrap_or(0.);
                    m[k - 1] = if v.is_finite() { tiny(v) } else { 0. };
                }
                to.ch[ch][i] = y as f32;
            }
        }
    }
    pub fn answer(&self, hz: f64, tones: &[f32]) -> (Vec<f32>, Vec<f32>) {
        answer(&self.b, &self.a, hz, tones)
    }
}

// ---------------------------------------------------------------- later

pub struct Late {
    line: Vec<Vec<f32>>,
    len: usize,
    most: f64,
    still: usize,
    /// Its own sound comes back to it, so it is a piece late at least.
    pub round: bool,
}
impl Late {
    /// At most so many frames late.
    pub fn new(most: f64) -> Late {
        let len = most.ceil() as usize + Q + 2;
        Late { line: vec![vec![0.; len]], len, most, still: usize::MAX / 2, round: false }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn rests(&self) -> bool {
        self.still > self.len + Q
    }
    pub fn write(&mut self, frame: u64, from: &Bus) {
        self.still = if from.quiet { self.still.saturating_add(Q) } else { 0 };
        if self.still > self.len + 2 * Q {
            // All of it is silent by now.
            self.line.truncate(1);
            return;
        }
        if !from.quiet && from.n > self.line.len() {
            // What is there already is heard as before.
            let (mut old, mut new) = (Bus::new(), Bus::new());
            let was = std::mem::take(&mut self.line);
            self.line = vec![vec![0.; self.len]; from.n];
            for at in (0..self.len).step_by(Q) {
                let n = Q.min(self.len - at);
                old.shape(was.len());
                old.ch.iter_mut().zip(&was).for_each(|(o, w)| o[..n].copy_from_slice(&w[at..at + n]));
                new.clear(from.n);
                new.add(&old, true);
                self.line.iter_mut().zip(&new.ch).for_each(|(l, v)| l[at..at + n].copy_from_slice(&v[..n]));
            }
        }
        let mut now = Bus::new();
        now.clear(self.line.len());
        now.add(from, true);
        let at = (frame % self.len as u64) as usize;
        let n = Q.min(self.len - at);
        for (l, v) in self.line.iter_mut().zip(&now.ch) {
            l[at..at + n].copy_from_slice(&v[..n]);
            l[..Q - n].copy_from_slice(&v[n..]);
        }
    }
    pub fn read(&self, frame: u64, hz: f64, v: &Vals, to: &mut Bus) {
        if self.rests() {
            return to.hush();
        }
        to.shape(self.line.len());
        let least = if self.round { Q as f64 } else { 0. };
        // The time is not known more exactly than this.
        let whole = |x: f64| if (x - x.round()).abs() < 1e-5 + x * 1e-7 { x.round() } else { x };
        for i in 0..Q {
            let late = whole(v.0[i] as f64 * hz).min(self.most).max(least);
            let at = (frame + i as u64) as f64 - late;
            let k = at.floor();
            let f = (at - k) as f32;
            for (l, o) in self.line.iter().zip(&mut to.ch) {
                let get = |k: f64| if k < 0. { 0. } else { l[(k as u64 % self.len as u64) as usize] };
                o[i] = if f == 0. { get(k) } else { get(k) * (1. - f) + get(k + 1.) * f };
            }
        }
    }
}

// ---------------------------------------------------------------- other shapes

const TAPS: usize = 64;
/// What is between two values, from those around them.
fn taps() -> &'static [f32; TAPS] {
    static T: OnceLock<[f32; TAPS]> = OnceLock::new();
    T.get_or_init(|| {
        let t: [f64; TAPS] = std::array::from_fn(|k| {
            let x = k as f64 - TAPS as f64 / 2. + 0.5;
            let w = 2. * PI * (k as f64 + 0.5) / TAPS as f64;
            (PI * x).sin() / (PI * x) * (0.42 - 0.5 * w.cos() + 0.08 * (2. * w).cos())
        });
        let all: f64 = t.iter().sum();
        t.map(|v| (v / all) as f32)
    })
}
fn blend(past: &[f32]) -> f32 {
    past.iter().rev().zip(taps()).map(|(v, t)| v * t).sum()
}
/// Twice as many values, and half as many. Each keeps the last ones for the next time.
#[derive(Clone)]
struct Twice {
    up: Vec<f32>,
    even: Vec<f32>,
    odd: Vec<f32>,
}
impl Twice {
    fn new() -> Twice {
        Twice { up: vec![0.; TAPS], even: vec![0.; TAPS], odd: vec![0.; TAPS] }
    }
    fn keep(l: &mut Vec<f32>) {
        l.drain(..l.len() - TAPS);
    }
    fn up(&mut self, v: &[f32]) -> Vec<f32> {
        self.up.extend_from_slice(v);
        let l = &self.up;
        let r = (0..v.len()).flat_map(|n| [l[TAPS + n - TAPS / 2], blend(&l[n + 1..n + 1 + TAPS])]).collect();
        Twice::keep(&mut self.up);
        r
    }
    fn down(&mut self, v: &[f32]) -> Vec<f32> {
        v.chunks_exact(2).for_each(|p| (self.even.push(p[0]), self.odd.push(p[1])).0);
        let r = (0..v.len() / 2).map(|n| (self.even[TAPS + n + 1 - TAPS / 2] + blend(&self.odd[n + 1..n + 1 + TAPS])) / 2.).collect();
        (Twice::keep(&mut self.even), Twice::keep(&mut self.odd));
        r
    }
}
/// Every value becomes another one (`WaveShaperNode`).
#[derive(Default)]
pub struct Bend {
    pub curve: Option<Arc<[f32]>>,
    /// How many times as many values it is done for: 1, 2 or 4.
    pub times: u32,
    mem: Vec<[Twice; 2]>,
    still: usize,
}
fn bent(c: &[f32], x: f32) -> f32 {
    let last = c.len() - 1;
    let v = last as f32 * 0.5 * (x + 1.);
    if v.is_nan() || v <= 0. {
        return c[0];
    }
    if v >= last as f32 {
        return c[last];
    }
    let k = v as usize;
    let f = v - k as f32;
    (1. - f) * c[k] + f * c[k + 1]
}
impl Bend {
    pub fn rests(&self) -> bool {
        self.curve.as_ref().is_none_or(|c| c.is_empty() || bent(c, 0.) == 0.) && (self.times < 2 || self.still > 4 * TAPS)
    }
    pub fn run(&mut self, from: &Bus, to: &mut Bus) {
        let Some(c) = self.curve.clone().filter(|c| c.len() > 0) else { return to.copy(from) };
        self.still = if from.quiet { self.still.saturating_add(Q) } else { 0 };
        if from.quiet && self.rests() {
            self.mem.clear();
            return to.hush();
        }
        // Silence may become something else.
        let n = if from.quiet { self.mem.len().max(1) } else { from.n };
        to.shape(n);
        let none = [0.; Q];
        for (ch, o) in to.ch[..n].iter_mut().enumerate() {
            let x = if from.quiet { &none } else { &from.ch[ch] };
            if self.times < 2 {
                o.iter_mut().zip(x).for_each(|(o, x)| *o = bent(&c, *x));
                continue;
            }
            if self.mem.len() <= ch {
                self.mem.push([Twice::new(), Twice::new()]);
            }
            let [a, b] = &mut self.mem[ch];
            let mut v = a.up(x);
            if self.times > 2 {
                v = b.up(&v);
            }
            v.iter_mut().for_each(|x| *x = bent(&c, *x));
            if self.times > 2 {
                v = b.down(&v);
            }
            o.copy_from_slice(&a.down(&v));
        }
    }
}

// ---------------------------------------------------------------- a look at the sound

/// The most values that script can look at.
const SEEN: usize = 32_768;
/// Script can see what goes through (`AnalyserNode`).
pub struct Look {
    past: Box<[f32]>,
    at: usize,
    /// How loud each frequency was the last time, and when that was.
    was: Vec<f32>,
    seen: u64,
}
impl Default for Look {
    fn default() -> Look {
        Look { past: vec![0.; SEEN].into(), at: 0, was: vec![], seen: u64::MAX }
    }
}
impl Look {
    pub fn run(&mut self, from: &Bus, to: &mut Bus) {
        let mut one = Bus::new();
        one.clear(1);
        one.add(from, true);
        self.past[self.at..self.at + Q].copy_from_slice(&one.ch[0]);
        self.at = (self.at + Q) % SEEN;
        if from.quiet { to.hush() } else { to.copy(from) }
    }
    /// The last `n` values, the oldest first.
    pub fn time(&self, n: usize) -> Vec<f32> {
        let n = n.min(SEEN);
        (0..n).map(|i| self.past[(self.at + SEEN - n + i) % SEEN]).collect()
    }
    /// How loud half as many frequencies are in the last `n` values, in dB.
    pub fn tones(&mut self, n: usize, smooth: f64, frame: u64) -> Vec<f32> {
        let n = n.clamp(32, SEEN).next_power_of_two();
        if self.was.len() != n / 2 {
            self.was = vec![0.; n / 2];
            self.seen = u64::MAX;
        }
        // Within the same piece of sound it is the same.
        if self.seen != frame {
            self.seen = frame;
            let mut a: Vec<C> = self.time(n).into_iter().enumerate().map(|(i, v)| {
                let x = 2. * PI * i as f64 / n as f64;
                C::new((v as f64 * (0.42 - 0.5 * x.cos() + 0.08 * (2. * x).cos())) as f32, 0.)
            }).collect();
            Fft::of(n.trailing_zeros()).run(&mut a, false);
            for (w, v) in self.was.iter_mut().zip(&a) {
                let now = (v.re as f64).hypot(v.im as f64) / n as f64;
                let x = smooth * *w as f64 + (1. - smooth) * now;
                *w = if x.is_finite() { x as f32 } else { 0. };
            }
        }
        self.was.iter().map(|v| 20. * v.log10()).collect()
    }
    /// The frequencies count from new.
    pub fn forget(&mut self) {
        self.was.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: f64 = 48_000.;
    fn fixed(l: &[f32]) -> Vec<Vals> {
        l.iter().map(|v| Vals([*v; Q], true)).collect()
    }
    fn play(s: &mut Sound, rate: f32, blocks: u64) -> Vec<f32> {
        let (v, mut to) = (fixed(&[rate, 0.]), Bus::new());
        (0..blocks).flat_map(|b| {
            s.run(b * Q as u64, HZ, &v, &mut to);
            *to.ch(0)
        }).collect()
    }
    fn count(n: usize) -> Option<Arc<Pcm>> {
        Some(Arc::new(Pcm { ch: vec![(0..n).map(|i| i as f32 + 1.).collect()], rate: HZ }))
    }
    fn from(t: f64) -> When {
        When { start: Some(t / HZ), ..Default::default() }
    }

    #[test]
    fn a_buffer_plays_exactly_as_it_is() {
        // Two that follow each other leave nothing between them.
        let mut a = Sound { pcm: count(200), when: from(100.), ..Default::default() };
        let l = play(&mut a, 1., 4);
        assert!((0..512).all(|i| l[i] == if (100..300).contains(&i) { i as f32 - 99. } else { 0. }) && a.when.done);
        // A part of it, and until it is told to stop.
        let mut a = Sound { pcm: count(200), when: from(0.), offset: 10. / HZ, length: Some(5. / HZ), ..Default::default() };
        assert_eq!(play(&mut a, 1., 1)[..7], [11., 12., 13., 14., 15., 0., 0.]);
        let mut a = Sound { pcm: count(200), when: When { stop: 3. / HZ, ..from(0.) }, ..Default::default() };
        assert_eq!(play(&mut a, 1., 1)[..5], [1., 2., 3., 0., 0.]);
        assert!(a.when.done);
        // Between the frames.
        let mut a = Sound { pcm: count(4), when: from(0.5), ..Default::default() };
        assert_eq!(play(&mut a, 1., 1)[..6], [0., 1.5, 2.5, 3.5, 4.5, 0.]);
        // Slower, faster and backwards.
        let mut a = Sound { pcm: count(3), when: from(0.), ..Default::default() };
        assert_eq!(play(&mut a, 0.5, 1)[..7], [1., 1.5, 2., 2.5, 3., 3.5, 0.]);
        let mut a = Sound { pcm: count(9), when: from(0.), ..Default::default() };
        assert_eq!(play(&mut a, 3., 1)[..4], [1., 4., 7., 0.]);
        let mut a = Sound { pcm: count(9), when: from(0.), offset: 3. / HZ, ..Default::default() };
        assert_eq!(play(&mut a, -1., 1)[..6], [4., 3., 2., 1., 0., 0.]);
        // Without anything to play it is over at once.
        let mut a = Sound { when: from(0.), ..Default::default() };
        assert!(play(&mut a, 1., 1) == [0.; Q] && a.when.done);
    }

    #[test]
    fn a_buffer_goes_round() {
        let round = |n: usize, lo: f64, hi: f64| Sound { pcm: count(n), when: from(0.), looped: true, from: lo / HZ, to: hi / HZ, ..Default::default() };
        assert_eq!(play(&mut round(3, 0., 0.), 1., 1)[..8], [1., 2., 3., 1., 2., 3., 1., 2.]);
        // It gets to the part first.
        assert_eq!(play(&mut round(9, 2., 4.), 1., 1)[..8], [1., 2., 3., 4., 3., 4., 3., 4.]);
        assert_eq!(play(&mut round(3, 0., 0.), 0.5, 1)[..8], [1., 1.5, 2., 2.5, 3., 2., 1., 1.5]);
        assert_eq!(play(&mut round(9, 2., 4.), -1., 1)[..4], [3., 4., 3., 4.]);
        // Parts of frames do not make it jump.
        let l = play(&mut round(9, 1., 3.5), 1., 2);
        assert_eq!(l[..9], [1., 2., 3., 4., 2.5, 3.5, 2., 3., 4.]);
        assert!(l.iter().all(|v| (1. ..=4.).contains(v)));
        assert_eq!(play(&mut round(4, -3., 2.), 1., 1)[..5], [1., 2., 1., 2., 1.]);
        // Bounds that make no sense are none.
        assert_eq!(play(&mut round(2, 5., 7.), 1., 1)[..5], [1., 2., 1., 2., 1.]);
        assert_eq!(play(&mut round(2, 1., 0.5), 1., 1)[..5], [1., 2., 1., 2., 1.]);
    }

    #[test]
    fn a_tone() {
        let run = |t: &mut Tone, hz: f32, n: u64| -> Vec<f32> {
            let (v, mut to) = (fixed(&[hz, 0.]), Bus::new());
            (0..n).flat_map(|b| {
                t.run(b * Q as u64, HZ, &v, &mut to);
                *to.ch(0)
            }).collect()
        };
        let mut t = Tone { when: When { stop: 1000. / HZ, ..from(10.) }, ..Default::default() };
        let l = run(&mut t, 440., 10);
        for (i, v) in l.iter().enumerate() {
            let want = if (10..1000).contains(&i) { (2. * PI * 440. * (i as f64 - 10.) / HZ).sin() } else { 0. };
            assert!((*v as f64 - want).abs() < 1e-6, "{i}");
        }
        assert!(t.when.done);
        // A sawtooth is a sum of sines, of which the highest may be a little weaker.
        let mut t = Tone { when: from(0.), wave: known(2), ..Default::default() };
        let l = run(&mut t, 200., 3);
        let sum = |i: usize| (1..=120).map(|k| (if k % 2 == 1 { 2. } else { -2. }) / (PI * k as f64) * (2. * PI * 200. * (k * i) as f64 / HZ).sin()).sum::<f64>();
        let k = l[60] as f64 / sum(60);
        assert!((0.8..0.9).contains(&k) && (0..90).all(|i| (l[i] as f64 - k * sum(i)).abs() < 0.03), "{k}");
        // Of 24 kHz and more nothing is left.
        for (hz, wave) in [(60_000., 1), (24_000., 2), (24_000., 0)] {
            let mut t = Tone { when: from(0.3), wave: known(wave), ..Default::default() };
            assert!(run(&mut t, hz, 1).iter().all(|v| *v == 0.));
        }
    }

    #[test]
    fn filters_let_through_what_they_say() {
        for kind in 0..8 {
            let mut f = Biquad { kind, ..Default::default() };
            let (_, _) = f.answer(HZ, [1000., 0., 1., 6.], &[1000.]);
            let tone = 1500f32;
            let (loud, _) = f.answer(HZ, [1000., 100., 3., 6.], &[tone, -1., 24_001.]);
            assert!(loud[1].is_nan() && loud[2].is_nan());
            let v = fixed(&[1000., 100., 3., 6.]);
            let (mut a, mut to, mut all) = (Bus::new(), Bus::new(), 0f32);
            for b in 0..200 {
                a.shape(1);
                (0..Q).for_each(|i| a.ch[0][i] = (2. * PI * tone as f64 * (b * Q + i) as f64 / HZ).sin() as f32);
                f.run(HZ, &a, &v, &mut to);
                if b >= 100 {
                    all += to.ch(0).iter().map(|v| v * v).sum::<f32>();
                }
            }
            let top = (all / (100 * Q) as f32 * 2.).sqrt();
            assert!((top - loud[0]).abs() < 0.002, "{kind}: {top} {}", loud[0]);
            // It rings a little, and then it is quiet.
            a.hush();
            (0..2000).for_each(|_| f.run(HZ, &a, &v, &mut to));
            assert!(to.quiet, "{kind}");
        }
        let at = |kind, f, q, g| five(kind, f, q, g)[0];
        assert_eq!([at(0, 1., 1., 0.), at(0, 0., 1., 0.), at(1, 1., 1., 0.), at(1, 0., 1., 0.)], [1., 0., 0., 1.]);
        // The same filter, given by its numbers.
        let c = five(5, 0.1, 2., 6.);
        let mut l = [Kind::Biquad(Biquad { kind: 5, ..Default::default() }), Kind::Iir(Box::new(Iir::new(vec![c[0] * 2., c[1] * 2., c[2] * 2.], vec![2., c[3] * 2., c[4] * 2.])))];
        let mut a = Bus::new();
        a.clear(2);
        (a.ch[0][0], a.ch[1][3]) = (1., 0.5);
        let out = l.each_mut().map(|k| {
            let mut to = Bus::new();
            match k {
                Kind::Biquad(b) => b.run(HZ, &a, &fixed(&[2400., 0., 2., 6.]), &mut to),
                Kind::Iir(b) => b.run(&a, &mut to),
                _ => {}
            }
            to
        });
        assert!((0..2).all(|c| (0..Q).all(|i| (out[0].ch(c)[i] - out[1].ch(c)[i]).abs() < 1e-6)));
    }

    #[test]
    fn a_delay_is_as_late_as_it_says() {
        let mut d = Late::new(1000.);
        let (mut a, mut to, mut l) = (Bus::new(), Bus::new(), vec![]);
        for b in 0..40u64 {
            a.hush();
            if b == 1 {
                a.clear(1);
                a.ch[0][5] = 1.;
            }
            d.write(b * Q as u64, &a);
            d.read(b * Q as u64, HZ, &fixed(&[(300.25 / HZ) as f32])[0], &mut to);
            l.extend_from_slice(to.ch(0));
        }
        let at: Vec<(usize, f32)> = l.iter().copied().enumerate().filter(|v| v.1 != 0.).collect();
        assert!(at.len() == 2 && at[0].0 == 433 && (at[0].1 - 0.75).abs() < 1e-3 && (at[1].1 - 0.25).abs() < 1e-3 && to.quiet, "{at:?}");
    }

    #[test]
    fn values_become_others() {
        let c = [-1., 0., 0.5];
        assert_eq!([-2., -1., -0.5, 0., 0.5, 1., 3., f32::NAN].map(|x| bent(&c, x)), [-1., -1., -0.5, 0., 0.25, 0.5, 0.5, -1.]);
        // With more values in between a straight line is still one, a little later.
        for times in [2, 4] {
            let mut b = Bend { curve: Some([-1., 1.].into()), times, ..Default::default() };
            let (mut a, mut to, mut l) = (Bus::new(), Bus::new(), vec![]);
            let x = |i: usize| (i as f32 * 0.2).sin() * 0.5;
            for n in 0..20 {
                a.shape(1);
                (0..Q).for_each(|i| a.ch[0][i] = x(n * Q + i));
                b.run(&a, &mut to);
                l.extend_from_slice(to.ch(0));
            }
            let late = (0..200).min_by_key(|k| ((500..700).map(|i| (l[i] - x(i - k)).abs()).sum::<f32>() * 1e6) as u64).unwrap();
            assert!((500..700).all(|i| (l[i] - x(i - late)).abs() < 2e-2), "{times} {late}");
        }
    }

    #[test]
    fn places_in_a_room() {
        let ear = [[0.; 3], [0., 0., -1.], [0., 1., 0.]];
        let s = |model| Space { model, set: [1., 10., 1., 360., 360., 0.] };
        let near = |a: (f64, f64), b: (f64, f64)| assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9, "{a:?} {b:?}");
        near(s(1).heard([0.; 3], [1., 0., 0.], ear), (0., 1.));
        near(s(1).heard([4., 0., 0.], [1., 0., 0.], ear), (1., 0.25));
        near(s(1).heard([-4., 0., 0.], [1., 0., 0.], ear), (-1., 0.25));
        near(s(0).heard([5.5, 0., 0.], [1., 0., 0.], ear), (1., 0.5));
        near(s(2).heard([0., 0., 4.], [1., 0., 0.], ear), (0., 0.25));
        near(s(1).heard([1., 0., -1.], [1., 0., 0.], ear), (0.5, 1. / 2f64.sqrt()));
        let mut c = s(1);
        c.set = [1., 10., 0., 60., 120., 0.5];
        near(c.heard([0., 0., -1.], [0., 0., 1.], ear), (0., 1.));
        near(c.heard([0., 0., -1.], [0., 0., -1.], ear), (0., 0.5));
        near(c.heard([0., 0., -1.], [1., 0., 1.], ear), (0., 0.75));
        // To one side it is as loud as in the middle.
        for x in [-1., -0.3, 0., 0.7] {
            let (l, r) = sides(x, false);
            assert!((l * l + r * r - 1.).abs() < 1e-6);
        }
    }

    #[test]
    fn a_look() {
        let mut l = Look::default();
        let (mut a, mut to) = (Bus::new(), Bus::new());
        for b in 0..40 {
            a.shape(1);
            (0..Q).for_each(|i| a.ch[0][i] = (2. * PI * 32. * (b * Q + i) as f64 / 1024.).cos() as f32);
            l.run(&a, &mut to);
        }
        let t = l.time(1024);
        assert!((0..1024).all(|i| (t[i] as f64 - (2. * PI * 32. * i as f64 / 1024.).cos()).abs() < 1e-6));
        let f = l.tones(1024, 0., 1);
        // Half of what the window leaves.
        assert!((f[32] as f64 - 20. * (0.42f64 / 2.).log10()).abs() < 0.01 && f[40] < -100., "{} {}", f[32], f[40]);
        // The next time only a part of it is new, but not within the same piece.
        for _ in 0..300 {
            l.run(&Bus::new(), &mut to);
        }
        assert_eq!(l.tones(1024, 0.8, 1), f);
        assert!((l.tones(1024, 0.8, 2)[32] - (f[32] + 20. * 0.8f32.log10())).abs() < 0.01);
    }
}
