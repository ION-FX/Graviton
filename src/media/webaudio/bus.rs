//! The sound that goes from one node to another: a short piece of each channel.
/// So many frames are worked out at a time.
pub const Q: usize = 128;
/// So many channels are the most that a page may ask for.
pub const MOST: usize = 32;
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Clone)]
pub struct Bus {
    /// Has room for `n` at least.
    pub ch: Vec<[f32; Q]>,
    pub n: usize,
    /// There is nothing to hear, and one channel.
    pub quiet: bool,
}
impl Default for Bus {
    fn default() -> Bus {
        Bus::new()
    }
}
impl Bus {
    pub fn new() -> Bus {
        Bus { ch: vec![[0.; Q]], n: 1, quiet: true }
    }
    pub fn ch(&self, i: usize) -> &[f32; Q] {
        &self.ch[i]
    }
    pub fn hush(&mut self) {
        if !self.quiet || self.n != 1 {
            self.ch[0] = [0.; Q];
            (self.n, self.quiet) = (1, true);
        }
    }
    /// For `n` channels, which the caller fills.
    pub fn shape(&mut self, n: usize) {
        if self.ch.len() < n {
            self.ch.resize(n, [0.; Q]);
        }
        (self.n, self.quiet) = (n, false);
    }
    pub fn clear(&mut self, n: usize) {
        self.shape(n);
        self.ch[..n].fill([0.; Q]);
    }
    pub fn copy(&mut self, from: &Bus) {
        self.shape(from.n);
        self.ch[..from.n].copy_from_slice(&from.ch[..from.n]);
        self.quiet = from.quiet;
    }
    /// Adds sound that may have another number of channels. Speakers have places; otherwise the first channel is
    /// the first, and so on.
    pub fn add(&mut self, from: &Bus, speakers: bool) {
        if from.quiet {
            return;
        }
        let (a, b, n) = (&from.ch, &mut self.ch, from.n);
        let mut to = |i: usize, parts: &[(usize, f32)]| {
            for &(k, much) in parts {
                if much == 1. {
                    b[i].iter_mut().zip(&a[k]).for_each(|(o, v)| *o += v);
                } else {
                    b[i].iter_mut().zip(&a[k]).for_each(|(o, v)| *o += v * much);
                }
            }
        };
        match (n, self.n) {
            _ if !speakers => (0..n.min(self.n)).for_each(|i| to(i, &[(i, 1.)])),
            // Left, right, center, bass, left behind, right behind.
            (1, 2 | 4) => (0..2).for_each(|i| to(i, &[(0, 1.)])),
            (1, 6) => to(2, &[(0, 1.)]),
            (4, 6) => [0, 1, 4, 5].into_iter().enumerate().for_each(|(k, i)| to(i, &[(k, 1.)])),
            (2, 1) => to(0, &[(0, 0.5), (1, 0.5)]),
            (4, 1) => to(0, &[(0, 0.25), (1, 0.25), (2, 0.25), (3, 0.25)]),
            (6, 1) => to(0, &[(0, HALF), (1, HALF), (2, 1.), (4, 0.5), (5, 0.5)]),
            (4, 2) => (0..2).for_each(|i| to(i, &[(i, 0.5), (i + 2, 0.5)])),
            (6, 2) => (0..2).for_each(|i| to(i, &[(i, 1.), (2, HALF), (i + 4, HALF)])),
            (6, 4) => (0..2).for_each(|i| {
                to(i, &[(i, 1.), (2, HALF)]);
                to(i + 2, &[(i + 4, 1.)]);
            }),
            (n, m) => (0..n.min(m)).for_each(|i| to(i, &[(i, 1.)])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed(l: &[f32], n: usize, speakers: bool) -> Vec<f32> {
        let (mut a, mut b) = (Bus::new(), Bus::new());
        a.shape(l.len());
        l.iter().enumerate().for_each(|(i, v)| a.ch[i] = [*v; Q]);
        b.clear(n);
        b.add(&a, speakers);
        (0..n).map(|i| b.ch(i)[Q - 1]).collect()
    }

    #[test]
    fn more_and_fewer_channels() {
        let up = |n| mixed(&[1.], n, true);
        assert_eq!((up(1), up(2), up(4), up(6)), (vec![1.], vec![1., 1.], vec![1., 1., 0., 0.], vec![0., 0., 1., 0., 0., 0.]));
        assert_eq!(up(3), [1., 0., 0.]);
        assert_eq!(mixed(&[1., 2.], 4, true), [1., 2., 0., 0.]);
        assert_eq!(mixed(&[1., 2., 3., 4.], 6, true), [1., 2., 0., 0., 3., 4.]);
        let six = [1., 2., 4., 8., 16., 32.];
        assert_eq!(mixed(&[1., 2.], 1, true), [1.5]);
        assert_eq!(mixed(&[1., 2., 4., 8.], 1, true), [3.75]);
        assert_eq!(mixed(&six, 1, true), [HALF * 3. + 4. + 24.]);
        assert_eq!(mixed(&[1., 2., 4., 8.], 2, true), [2.5, 5.]);
        assert_eq!(mixed(&six, 2, true), [1. + 4. * HALF + 16. * HALF, 2. + 4. * HALF + 32. * HALF]);
        assert_eq!(mixed(&six, 4, true), [1. + 4. * HALF, 2. + 4. * HALF, 16., 32.]);
        // Without places.
        assert_eq!((mixed(&[1.], 2, false), mixed(&six, 2, false)), (vec![1., 0.], vec![1., 2.]));
    }
}
