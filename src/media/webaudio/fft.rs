//! Splits sound into its frequencies and puts it together again.
use std::f64::consts::PI;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct C {
    pub re: f32,
    pub im: f32,
}
impl C {
    pub fn new(re: f32, im: f32) -> C {
        C { re, im }
    }
}

/// For `1 << n` values.
pub struct Fft {
    turns: Vec<C>,
}
impl Fft {
    /// One for each length is made once.
    pub fn of(n: u32) -> Arc<Fft> {
        static ALL: [OnceLock<Arc<Fft>>; 17] = [const { OnceLock::new() }; 17];
        ALL[n as usize].get_or_init(|| {
            let l = 1usize << n;
            let turn = |i: usize| (-2. * PI * i as f64 / l as f64).sin_cos();
            Arc::new(Fft { turns: (0..l / 2).map(turn).map(|(s, c)| C::new(c as f32, s as f32)).collect() })
        }).clone()
    }
    /// In place. The way back is not divided by the length.
    pub fn run(&self, a: &mut [C], back: bool) {
        let n = a.len();
        assert_eq!(n, self.turns.len() * 2);
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                a.swap(i, j);
            }
        }
        let sign = if back { -1. } else { 1. };
        let mut half = 1;
        while half < n {
            let step = n / 2 / half;
            for part in a.chunks_exact_mut(2 * half) {
                let (lo, hi) = part.split_at_mut(half);
                for (k, (x, y)) in lo.iter_mut().zip(hi).enumerate() {
                    let t = self.turns[k * step];
                    let (c, s) = (t.re, t.im * sign);
                    let v = C::new(y.re * c - y.im * s, y.re * s + y.im * c);
                    *y = C::new(x.re - v.re, x.im - v.im);
                    *x = C::new(x.re + v.re, x.im + v.im);
                }
            }
            half *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for n in [1, 3, 8] {
            let l = 1usize << n;
            let f = Fft::of(n);
            let a: Vec<C> = (0..l).map(|i| C::new((i * i % 7) as f32, (i % 3) as f32)).collect();
            let mut b = a.clone();
            f.run(&mut b, false);
            // The same as adding it all up.
            for (k, x) in b.iter().enumerate() {
                let (mut re, mut im) = (0f64, 0f64);
                for (i, v) in a.iter().enumerate() {
                    let (s, c) = (-2. * PI * (i * k % l) as f64 / l as f64).sin_cos();
                    re += v.re as f64 * c - v.im as f64 * s;
                    im += v.re as f64 * s + v.im as f64 * c;
                }
                assert!((re - x.re as f64).abs() < 1e-3 && (im - x.im as f64).abs() < 1e-3, "{n} {k}");
            }
            f.run(&mut b, true);
            assert!(a.iter().zip(&b).all(|(x, y)| (x.re - y.re / l as f32).abs() < 1e-5 && (x.im - y.im / l as f32).abs() < 1e-5));
        }
    }
}
