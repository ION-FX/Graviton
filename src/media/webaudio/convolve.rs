//! Lets sound ring as it does in a room (`ConvolverNode`), given what the room makes of a single click.
use super::fft::{Fft, C};
use super::{Bus, Q};
use std::sync::Arc;

/// Later parts of the room are worked out in longer pieces, which is far less work.
const LONG: usize = 2048;

/// What a room does, ready for use, one for each channel.
pub struct Room {
    near: Vec<Vec<Box<[C]>>>,
    far: Vec<Vec<Box<[C]>>>,
    len: usize,
}
impl Room {
    pub fn new(ch: &[Vec<f32>], hz: f64, even: bool) -> Room {
        let len = ch.first().map_or(0, Vec::len);
        let scale = if even { loud(ch, hz) } else { 1. };
        let parts = |c: &Vec<f32>, from: usize, to: usize, size: usize| -> Vec<Box<[C]>> {
            let f = Fft::of((2 * size).trailing_zeros());
            c[from.min(len)..to.min(len)].chunks(size).map(|p| {
                let mut a = vec![C::default(); 2 * size];
                p.iter().zip(&mut a).for_each(|(v, o)| o.re = v * scale);
                f.run(&mut a, false);
                a.into()
            }).collect()
        };
        Room { near: ch.iter().map(|c| parts(c, 0, LONG, Q)).collect(), far: ch.iter().map(|c| parts(c, LONG, len, LONG)).collect(), len }
    }
}
/// How much louder or less loud a room has to be made to sound as loud as others.
fn loud(ch: &[Vec<f32>], hz: f64) -> f32 {
    let n: usize = ch.iter().map(Vec::len).sum();
    let all: f64 = ch.iter().flatten().map(|v| *v as f64 * *v as f64).sum();
    let power = (all / n as f64).sqrt();
    let power = if power.is_finite() { power.max(0.000_125) } else { 0.000_125 };
    let four = if ch.len() == 4 { 0.5 } else { 1. };
    (0.00125 / power * 44_100. / hz * four) as f32
}

/// The last pieces of what has come in, by their frequencies.
#[derive(Clone)]
struct Line {
    fft: Arc<Fft>,
    past: Vec<Box<[C]>>,
    at: usize,
}
impl Line {
    fn new(size: usize, n: usize) -> Line {
        Line { fft: Fft::of((2 * size).trailing_zeros()), past: vec![vec![C::default(); 2 * size].into(); n], at: 0 }
    }
    fn push(&mut self, v: &[f32]) {
        if self.past.is_empty() {
            return;
        }
        self.at = (self.at + self.past.len() - 1) % self.past.len();
        let a = &mut self.past[self.at];
        a.fill(C::default());
        v.iter().zip(a.iter_mut()).for_each(|(v, o)| o.re = *v);
        self.fft.run(a, false);
    }
    /// Adds what the parts of a room make of it.
    fn sum(&self, room: &[Box<[C]>], to: &mut [C]) {
        let n = self.past.len();
        for (k, h) in room.iter().enumerate() {
            for ((o, a), b) in to.iter_mut().zip(self.past[(self.at + k) % n].iter()).zip(h.iter()) {
                o.re += a.re * b.re - a.im * b.im;
                o.im += a.re * b.im + a.im * b.re;
            }
        }
    }
}

/// One channel that comes in.
#[derive(Clone)]
struct In {
    near: Line,
    far: Line,
    wait: Vec<f32>,
}
/// One that goes out: the second half of the last near piece, and the far piece that is being played with the
/// half that belongs to the next one.
#[derive(Clone)]
struct Out {
    near: [f32; Q],
    far: Vec<f32>,
    next: Vec<f32>,
}

pub struct Convolve {
    room: Arc<Room>,
    ins: Vec<In>,
    outs: Vec<Out>,
    /// How far into a long piece it is.
    at: usize,
    still: usize,
}
impl Convolve {
    pub fn new(room: Arc<Room>) -> Convolve {
        let line = |_| In { near: Line::new(Q, room.near[0].len()), far: Line::new(LONG, room.far[0].len()), wait: vec![0.; LONG] };
        let out = |_| Out { near: [0.; Q], far: vec![0.; LONG], next: vec![0.; LONG] };
        // A second one is there only once it can be another than the first.
        let outs = if room.near.len() == 1 { 1 } else { 2 };
        Convolve { ins: (0..1).map(line).collect(), outs: (0..outs).map(out).collect(), room, at: 0, still: usize::MAX / 2 }
    }
    pub fn rests(&self) -> bool {
        self.still > self.room.len + 2 * LONG
    }
    pub fn run(&mut self, from: &Bus, to: &mut Bus) {
        self.still = if from.quiet { self.still.saturating_add(Q) } else { 0 };
        if self.rests() {
            if self.still < self.room.len + 3 * LONG {
                *self = Convolve::new(self.room.clone());
            }
            return to.hush();
        }
        let room = self.room.clone();
        let many = room.near.len();
        if from.n > 1 && self.ins.len() == 1 {
            self.ins.push(self.ins[0].clone());
            if self.outs.len() == 1 {
                self.outs.push(self.outs[0].clone());
            }
        }
        let last = self.ins.len() - 1;
        to.shape(self.outs.len());
        let none = [0.; Q];
        for (i, l) in self.ins.iter_mut().enumerate() {
            let v = if from.quiet { &none } else { from.ch(i.min(from.n - 1)) };
            l.near.push(v);
            l.wait[self.at..self.at + Q].copy_from_slice(v);
        }
        // Which channel goes through which part of the room.
        let ways = |o: usize| -> &[(usize, usize)] {
            match (many, o) {
                (1, 0) | (2, 0) => &[(0, 0)],
                (1, _) => &[(1, 0)],
                (2, _) => &[(1, 1)],
                (_, 0) => &[(0, 0), (1, 2)],
                _ => &[(0, 1), (1, 3)],
            }
        };
        for (o, out) in self.outs.iter_mut().enumerate() {
            let mut a = [C::default(); 2 * Q];
            ways(o).iter().for_each(|&(i, r)| self.ins[i.min(last)].near.sum(&room.near[r], &mut a));
            self.ins[0].near.fft.run(&mut a, true);
            let scale = 1. / (2 * Q) as f32;
            for i in 0..Q {
                to.ch[o][i] = a[i].re * scale + out.near[i] + out.far[self.at + i];
                out.near[i] = a[Q + i].re * scale;
            }
        }
        self.at += Q;
        if self.at < LONG {
            return;
        }
        self.at = 0;
        if room.far[0].is_empty() {
            return;
        }
        for l in &mut self.ins {
            let In { far, wait, .. } = l;
            far.push(wait);
        }
        for (o, out) in self.outs.iter_mut().enumerate() {
            let mut a = vec![C::default(); 2 * LONG];
            ways(o).iter().for_each(|&(i, r)| self.ins[i.min(last)].far.sum(&room.far[r], &mut a));
            self.ins[0].far.fft.run(&mut a, true);
            let scale = 1. / (2 * LONG) as f32;
            for i in 0..LONG {
                out.far[i] = a[i].re * scale + out.next[i];
                out.next[i] = a[LONG + i].re * scale;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against adding everything up, which is slow but simple.
    #[test]
    fn a_room_rings() {
        let mut no = 1u32;
        let mut dice = || {
            no = no.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (no >> 8) as f32 / (1 << 23) as f32 - 1.
        };
        for (many, len) in [(1, 5), (2, 300), (4, 2048), (1, 7000), (4, 9001)] {
            let room: Vec<Vec<f32>> = (0..many).map(|_| (0..len).map(|_| dice()).collect()).collect();
            let blocks = 120;
            let ins: Vec<Vec<f32>> = (0..2).map(|_| (0..Q * 10).map(|_| dice()).chain(std::iter::repeat(0.)).take(Q * blocks).collect()).collect();
            let mut c = Convolve::new(Arc::new(Room::new(&room, 44_100., false)));
            let (mut from, mut to, mut out) = (Bus::new(), Bus::new(), [vec![], vec![]]);
            for b in 0..blocks {
                if b < 10 { from.shape(2) } else { from.hush() }
                for i in 0..from.n {
                    from.ch[i].copy_from_slice(&ins[i][b * Q..][..Q]);
                }
                c.run(&from, &mut to);
                assert!(to.quiet || b * Q < 10 * Q + len + 3 * LONG);
                (0..2).for_each(|i| out[i].extend_from_slice(to.ch(i.min(to.n - 1))));
            }
            for (o, ways) in [[(0, 0), (1, 2)], [(0, 1), (1, 3)]].iter().enumerate() {
                let ways: Vec<(usize, usize)> = match many { 1 => vec![(o, 0)], 2 => vec![(o, o)], _ => ways.to_vec() };
                for t in (0..blocks * Q).step_by(97) {
                    let want: f64 = ways.iter().map(|&(i, r)| (0..len.min(t + 1)).map(|k| room[r][k] as f64 * ins[i][t - k] as f64).sum::<f64>()).sum();
                    assert!((want - out[o][t] as f64).abs() < 1e-3, "{many} {len} {o} {t}: {want} {}", out[o][t]);
                }
            }
        }
    }

    #[test]
    fn as_loud_as_others() {
        let l = loud(&[vec![0.5; 100]], 44_100.);
        assert!((l - 0.0025).abs() < 1e-9 && loud(&[vec![0.; 9]], 44_100.) == 10.);
        assert!((loud(&vec![vec![0.5; 100]; 4], 88_200.) - 0.0025 / 4.).abs() < 1e-9);
    }
}
