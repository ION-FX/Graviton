//! The shapes that an oscillator plays. One is kept as tables of a single period. Each has fewer overtones
//! than the one before, so that none is above what the sampling rate can carry.
use super::fft::{Fft, C};
use std::f64::consts::PI;
use std::sync::OnceLock;

const BITS: u32 = 13;
const LEN: usize = 1 << BITS;
/// As many overtones as the first table can have.
pub const MOST: usize = LEN / 4;
/// The tables of an octave.
const EACH: f64 = 3.;

pub struct Wave {
    /// How much there is of the cosine and the sine of each overtone; the first pair is for the tone itself.
    parts: Vec<(f32, f32)>,
    scale: f32,
    tables: Vec<OnceLock<Box<[f32]>>>,
}
impl Wave {
    /// `parts` begins with the tone itself. With `even`, nothing in the shape is louder than 1.
    pub fn new(mut parts: Vec<(f32, f32)>, even: bool) -> Wave {
        parts.truncate(MOST);
        let n = (EACH * (MOST as f64).log2()).ceil() as usize + 2;
        let mut w = Wave { parts, scale: 1., tables: (0..n).map(|_| OnceLock::new()).collect() };
        if even {
            let top = w.make(0).iter().fold(0f32, |m, v| m.max(v.abs()));
            if top > 0. && top.is_finite() {
                w.scale = 1. / top;
            }
        }
        w
    }
    /// 1 square, 2 sawtooth, 3 triangle.
    pub fn known(kind: u32) -> Wave {
        let part = |n: usize| {
            let (x, odd) = (n as f64 * PI, n % 2 == 1);
            match kind {
                1 => if odd { 4. / x } else { 0. },
                2 => if odd { 2. / x } else { -2. / x },
                _ => if odd { 8. / (x * x) * if n % 4 == 1 { 1. } else { -1. } } else { 0. },
            }
        };
        Wave::new((1..=MOST).map(|n| (0., part(n) as f32)).collect(), true)
    }
    /// How many overtones a table has.
    fn many(k: usize) -> usize {
        (MOST as f64 * (-(k as f64) / EACH).exp2()) as usize
    }
    fn make(&self, k: usize) -> Box<[f32]> {
        let mut a = vec![C::default(); LEN];
        for (i, &(c, s)) in self.parts.iter().take(Wave::many(k)).enumerate() {
            a[i + 1] = C::new(c, -s);
        }
        Fft::of(BITS).run(&mut a, true);
        a.iter().map(|v| v.re * self.scale).collect()
    }
    fn table(&self, k: usize) -> &[f32] {
        self.tables[k].get_or_init(|| self.make(k))
    }
    /// Which tables to play for a tone, given by how much of a period goes by in a sample, and how much of the second.
    pub fn pick(&self, step: f64) -> (&[f32], &[f32], f32) {
        // Half a period in a sample is the most.
        let k = EACH * (step.abs() * 2. * MOST as f64).max(1e-9).log2() + 1.;
        let k = k.clamp(0., (self.tables.len() - 1) as f64);
        let i = k as usize;
        (self.table(i), self.table((i + 1).min(self.tables.len() - 1)), (k - i as f64) as f32)
    }
    /// `at` is within 0 and 1.
    pub fn play(t: &[f32], at: f64) -> f32 {
        let x = at * LEN as f64;
        let i = x as usize;
        let f = (x - i as f64) as f32;
        let v = |k: usize| t[(i + LEN + k - 1) % LEN];
        let (a, b, c, d) = (v(0), v(1), v(2), v(3));
        // Through four points, as the highest overtones have few of them.
        let (p, q, r) = ((d - a) / 6. + (b - c) / 2., (a + c) / 2. - b, c - a / 3. - b / 2. - d / 6.);
        ((p * f + q) * f + r) * f + b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same as adding up all the overtones that there is room for.
    #[test]
    fn overtones_end_where_they_must() {
        let w = Wave::known(2);
        for hz in [30., 440., 3000., 15_000.] {
            let step = hz / 48_000.;
            let (a, b, x) = w.pick(step);
            let most = |t: &[f32]| {
                let mut c: Vec<C> = t.iter().map(|v| C::new(*v, 0.)).collect();
                Fft::of(BITS).run(&mut c, false);
                c[1..LEN / 2].iter().rposition(|v| v.re.abs() + v.im.abs() > 0.02).map_or(0, |i| i + 1)
            };
            let (a, b) = (most(a), most(b));
            assert!((0. ..=1.).contains(&x) && b <= a && b as f64 * hz <= 24_000., "{hz}: {a} {b}");
            assert!(a as f64 * hz < 24_000. * 1.27 && a >= MOST.min((24_000. / hz * 0.79) as usize), "{hz}: {a}");
        }
        // As loud as it may be, and no louder.
        for k in 1..4 {
            let w = Wave::known(k);
            let top = w.table(0).iter().fold(0f32, |m, v| m.max(v.abs()));
            assert!((top - 1.).abs() < 1e-6);
        }
    }

    #[test]
    fn a_sine_from_its_parts() {
        let w = Wave::new(vec![(0., 1.), (0.5, 0.)], false);
        let (a, _, _) = w.pick(0.001);
        for i in 0..1000 {
            let x = i as f64 / 1000.;
            let want = (2. * PI * x).sin() + 0.5 * (4. * PI * x).cos();
            assert!((Wave::play(a, x) as f64 - want).abs() < 1e-5, "{x}");
        }
    }
}
