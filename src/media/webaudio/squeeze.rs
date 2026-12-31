//! Makes loud parts of the sound less loud (`DynamicsCompressorNode`). The standard says how the level is
//! followed and leaves the curves open; here they are the ones that all browsers have, as music and games
//! are mixed with them.
use super::{Bus, Q};
use std::f32::consts::FRAC_PI_2;

fn to_db(v: f32) -> f32 {
    if v > 0. { 20. * v.log10() } else { -1000. }
}
fn from_db(v: f32) -> f32 {
    10f32.powf(v / 20.)
}

/// Up to the threshold everything stays as it is. After that comes a bend, and then a straight line.
#[derive(Clone, Copy, PartialEq)]
struct Curve {
    set: [f32; 3],
    from: f32,
    bend: f32,
    to: f32,
    to_db: f32,
    out_db: f32,
    slope: f32,
}
impl Curve {
    fn new(from_at: f32, knee: f32, ratio: f32) -> Curve {
        let slope = 1. / ratio;
        let (from, to_at) = (from_db(from_at), from_at + knee);
        let to = from_db(to_at);
        let mut c = Curve { set: [from_at, knee, ratio], from, bend: 5., to, to_db: to_at, out_db: 0., slope };
        // The bend has to end as steep as the line begins.
        let (mut low, mut high) = (0.1f32, 10_000f32);
        for _ in 0..15 {
            if c.steep(to) < slope { high = c.bend } else { low = c.bend }
            c.bend = (low * high).sqrt();
        }
        c.out_db = to_db(c.bent(to));
        c
    }
    fn bent(&self, x: f32) -> f32 {
        if x < self.from { x } else { self.from + (1. - (-self.bend * (x - self.from)).exp()) / self.bend }
    }
    fn steep(&self, x: f32) -> f32 {
        if x < self.from {
            return 1.;
        }
        let y = x * 1.001;
        (to_db(self.bent(y)) - to_db(self.bent(x))) / (to_db(y) - to_db(x))
    }
    fn out(&self, x: f32) -> f32 {
        if x < self.to { self.bent(x) } else { from_db(self.out_db + self.slope * (to_db(x) - self.to_db)) }
    }
}

pub struct Squeeze {
    /// The sound is this much late, so that the gain is there in time.
    line: [Vec<f32>; 2],
    at: usize,
    level: f32,
    gain: f32,
    /// How far it has been from where it goes since the attack began.
    most: Option<f32>,
    /// What the meter says, in dB.
    pub meter: f32,
    curve: Curve,
    still: usize,
    /// How many frames are still under way that have two channels.
    two: usize,
}
impl Squeeze {
    pub fn new(hz: f64) -> Squeeze {
        let late = ((hz * 0.006) as usize).clamp(1, 1023);
        Squeeze { line: [vec![0.; late], vec![0.; late]], at: 0, level: 0., gain: 1., most: None, meter: 0., curve: Curve::new(-24., 30., 12.), still: usize::MAX / 2, two: 0 }
    }
    pub fn rests(&self) -> bool {
        self.still > self.line[0].len() + Q
    }
    /// `set` is threshold, knee, ratio, attack and release.
    pub fn run(&mut self, hz: f32, set: [f32; 5], from: &Bus, to: &mut Bus) {
        // Once nothing comes any more and all is as in the beginning, there is nothing to do.
        self.still = if from.quiet { self.still.saturating_add(Q) } else { 0 };
        if self.rests() && self.gain >= 1. {
            self.meter = 0.;
            return to.hush();
        }
        self.two = if from.n > 1 && !from.quiet { self.line[0].len() + Q } else { self.two.saturating_sub(Q) };
        let n = if self.two > 0 { 2 } else { 1 };
        to.shape(n);
        let [at, knee, ratio, attack, release] = set;
        if self.curve.set != [at, knee, ratio] {
            self.curve = Curve::new(at, knee, ratio);
        }
        let c = self.curve;
        let up = c.out(1.).recip().powf(0.6);
        let attack = attack.max(0.001) * hz;
        let release = release * hz;
        // How long it takes to let go depends on how much there is to let go of.
        let y = [0.09 * release, 0.16 * release, 0.42 * release, 0.98 * release];
        let k = [
            y[0],
            -1.578_832 * y[0] + 2.330_583_7 * y[1] - 0.914_119_4 * y[2] + 0.162_367_75 * y[3],
            0.533_414_3 * y[0] - 1.272_736_8 * y[1] + 0.925_885_6 * y[2] - 0.186_563_1 * y[3],
            0.087_834_63 * y[0] - 0.169_416_3 * y[1] + 0.085_880_58 * y[2] - 0.004_298_914 * y[3],
            -0.042_416_883 * y[0] + 0.111_569_38 * y[1] - 0.097_646_765 * y[2] + 0.028_494_263 * y[3],
        ];
        let meter = 1. - (-1. / (0.325 * hz)).exp();
        for part in (0..Q).step_by(32) {
            if !self.level.is_finite() {
                self.level = 1.;
            }
            let goal = self.level.clamp(-1., 1.).asin() / FRAC_PI_2;
            let apart = to_db(self.gain / goal);
            let (rate, frees) = if goal > self.gain {
                self.most = None;
                let far = if apart.is_finite() { apart } else { -1. };
                let x = 0.25 * (far.clamp(-12., 0.) + 12.);
                let frames = k[0] + x * (k[1] + x * (k[2] + x * (k[3] + x * k[4])));
                (from_db(5. / frames), true)
            } else {
                let far = if apart.is_finite() { apart } else { 1. };
                let far = self.most.map_or(far, |m| m.max(far));
                self.most = Some(far);
                (1. - (0.25 / far.max(0.5)).powf(1. / attack), false)
            };
            for i in part..part + 32 {
                let mut loud = 0f32;
                let mut late = [0.; 2];
                for (ch, l) in late.iter_mut().enumerate().take(n) {
                    let v = if from.quiet { 0. } else { from.ch(ch.min(from.n - 1))[i] };
                    *l = std::mem::replace(&mut self.line[ch][self.at], v);
                    loud = loud.max(v.abs());
                }
                self.at = (self.at + 1) % self.line[0].len();
                let want = if loud <= 0.0001 { 1. } else { c.out(loud) / loud };
                let slow = from_db((-to_db(want)).max(2.) / (0.0025 * hz)) - 1.;
                self.level += (want - self.level) * if want > self.level { slow } else { 1. };
                self.level = self.level.min(1.);
                if !self.level.is_finite() {
                    self.level = 1.;
                }
                if frees {
                    self.gain = (self.gain * rate).min(1.);
                } else {
                    self.gain += (goal - self.gain) * rate;
                }
                let gain = (FRAC_PI_2 * self.gain).sin();
                let db = to_db(gain);
                self.meter = if db < self.meter { db } else { self.meter + (db - self.meter) * meter };
                for (ch, l) in late.iter().enumerate().take(n) {
                    to.ch[ch][i] = l * up * gain;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_without_corners() {
        for (at, knee, ratio) in [(-24., 30., 12.), (-50., 0., 4.), (-10., 40., 20.), (0., 0., 1.), (-100., 40., 1.)] {
            let c = Curve::new(at, knee, ratio);
            let mut was = 0.;
            for i in 1..20_000 {
                let x = i as f32 / 5000.;
                let y = c.out(x);
                assert!(y.is_finite() && y >= was * 0.9999 && y <= x * 1.001, "{at} {knee} {ratio}: {x} {y}");
                was = y;
            }
        }
        let c = Curve::new(-24., 0., 4.);
        // 12 dB more become 3 dB more.
        assert!((to_db(c.out(from_db(-12.))) + 21.).abs() < 0.1);
    }

    #[test]
    fn loud_sound_gets_less_loud_and_comes_late() {
        let hz = 48_000.;
        let set = [-24., 30., 12., 0.003, 0.25];
        let run = |loud: f32, blocks: usize| {
            let mut s = Squeeze::new(hz as f64);
            let (mut from, mut to, mut all) = (Bus::new(), Bus::new(), vec![]);
            from.shape(1);
            for b in 0..blocks {
                for i in 0..Q {
                    from.ch[0][i] = loud * ((b * Q + i) as f32 * 0.1).sin();
                }
                s.run(hz, set, &from, &mut to);
                all.extend_from_slice(to.ch(0));
            }
            (all, s.meter)
        };
        let (quiet, m) = run(0.01, 700);
        // 6 ms of nothing. In the end quiet sound is only made louder, by the same everywhere.
        assert!(quiet[..288].iter().all(|v| *v == 0.) && m.abs() < 0.1, "{m}");
        let up = Curve::new(-24., 30., 12.).out(1.).recip().powf(0.6);
        assert!((80_000..89_600).all(|i| (quiet[i] - up * 0.01 * ((i - 288) as f32 * 0.1).sin()).abs() < 2e-5));
        let (loud, m) = run(1., 400);
        let top = loud[40_000..].iter().fold(0f32, |t, v| t.max(v.abs()));
        assert!(m < -5. && top < up * 0.6 && top > 0.2, "{m} {top}");
        // What cannot be a number does not stay.
        let mut s = Squeeze::new(hz as f64);
        let (mut from, mut to) = (Bus::new(), Bus::new());
        from.shape(2);
        from.ch[1][5] = f32::NAN;
        from.ch[0][7] = f32::INFINITY;
        s.run(hz, set, &from, &mut to);
        for _ in 0..10 {
            from.shape(2);
            from.ch[0].fill(0.1);
            from.ch[1].fill(0.1);
            s.run(hz, set, &from, &mut to);
        }
        assert!(to.ch(0).iter().chain(to.ch(1)).all(|v| v.is_finite()) && s.meter.is_finite());
    }
}
