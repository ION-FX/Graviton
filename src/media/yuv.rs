//! Decoded pictures as pixels, at the size at which they are shown.
use super::av::{Layout, Picture};
use crate::gfx::list::share;
use crate::gfx::Bitmap;
use std::sync::Mutex;

/// Factors in 64ths for one kind of colours.
#[derive(Clone, Copy)]
struct Mix {
    /// Black, and the factor for brightness in 16384ths.
    black: i32,
    y: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}
fn factors(l: &Layout, hd: bool) -> Mix {
    let (kr, kb) = if hd { (0.2126, 0.0722) } else { (0.299, 0.114) };
    let (sy, sc) = if l.full { (1., 1.) } else { (255. / 219., 255. / 224.) };
    let kg: f64 = 1. - kr - kb;
    let q = |v: f64| (v * 16384.).round() as i32;
    Mix { black: if l.full { 0 } else { 16 }, y: q(sy), rv: q(2. * (1. - kr) * sc), gu: q(2. * (1. - kb) * kb / kg * sc), gv: q(2. * (1. - kr) * kr / kg * sc), bu: q(2. * (1. - kb) * sc) }
}

// The iterators in here have to be simple ones: calls for every pixel cost ten times as much as
// all the arithmetic, and builds with several units of code do not get rid of all of them.
macro_rules! wide {
    ($(#[$d:meta])* fn $n:ident($($a:ident: $t:ty),*) $b:block) => {
        $(#[$d])*
        fn $n($($a: $t),*) {
            #[inline(always)]
            fn body($($a: $t),*) $b
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                unsafe fn wide($($a: $t),*) {
                    body($($a),*)
                }
                if std::is_x86_feature_detected!("avx2") {
                    // SAFETY: the processor was just asked for the feature.
                    return unsafe { wide($($a),*) };
                }
            }
            body($($a),*)
        }
    };
}

wide! {
    /// One row; there is one colour for every pixel.
    fn convert(out: &mut [u32], y: &[u8], u: &[u8], v: &[u8], m: Mix) {
        for (((o, y), u), v) in out.iter_mut().zip(y).zip(u).zip(v) {
            let l = (*y as i32 - m.black) * m.y + 8192;
            let (u, v) = (*u as i32 - 128, *v as i32 - 128);
            let r = (l + v * m.rv >> 14).clamp(0, 255);
            let g = (l - u * m.gu - v * m.gv >> 14).clamp(0, 255);
            let b = (l + u * m.bu >> 14).clamp(0, 255);
            *o = 0xff00_0000 | (r << 16 | g << 8 | b) as u32;
        }
    }
}
wide! {
    /// Makes pixels as transparent as the other picture says.
    fn fade(out: &mut [u32], a: &[u8]) {
        for (o, a) in out.iter_mut().zip(a) {
            let a = *a as u32;
            let two = |v: u32| {
                let v = (v & 0xff00ff) * a + 0x80_0080;
                (v + (v >> 8 & 0xff00ff)) >> 8 & 0xff00ff
            };
            *o = a << 24 | two(*o) & 0xffffff | (two(*o >> 8) & 0xff) << 8;
        }
    }
}
wide! {
    /// Twice as many. Colours lie between two pixels, so each of these also gets a quarter from the
    /// neighbour on its side.
    fn double(out: &mut [u8], s: &[u8]) {
        let two = |l: u8, m: u8, r: u8| [(3 * m as u16 + l as u16 + 2 >> 2) as u8, (3 * m as u16 + r as u16 + 2 >> 2) as u8];
        let out = &mut out.as_chunks_mut::<2>().0[..s.len()];
        for (((o, l), m), r) in out[1..].iter_mut().zip(s).zip(&s[1..]).zip(&s[2.min(s.len())..]) {
            *o = two(*l, *m, *r);
        }
        let n = s.len() - 1;
        out[0] = two(s[0], s[0], s[1.min(n)]);
        out[n] = two(s[n.saturating_sub(1)], s[n], s[n]);
    }
}
wide! {
    /// Ten bits in two bytes become eight.
    fn narrow(out: &mut [u8], s: &[u8]) {
        for (o, s) in out.iter_mut().zip(s.as_chunks::<2>().0) {
            *o = (u16::from_le_bytes(*s) >> 2).min(255) as u8;
        }
    }
}
wide! {
    fn every_other(out: &mut [u8], s: &[u8], at: usize) {
        for (o, s) in out.iter_mut().zip(s.as_chunks::<2>().0) {
            *o = s[at & 1];
        }
    }
}

wide! {
    /// Mixes two rows; `t` of 256 parts come from the second one.
    fn mix(out: &mut [u8], a: &[u8], b: &[u8], t: u16) {
        for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
            *o = (*a as u16 * (256 - t) + *b as u16 * t + 128 >> 8) as u8;
        }
    }
}

/// Where in a row the samples of a stretched one come from.
#[derive(Default)]
struct Steps {
    from: u32,
    to: u32,
    /// The first of two neighbours and how many of 256 parts come from the second one.
    at: Vec<(u16, u16)>,
    /// The same for eight samples at a time, unless they are too far apart.
    eight: Vec<Eight>,
}
/// Two times 16 bytes of the row, the places of eight pairs of neighbours in them, and factors.
struct Eight {
    at: [u16; 2],
    pick: [[u8; 16]; 2],
    by: [i8; 16],
}
impl Steps {
    fn set(&mut self, from: u32, to: u32) {
        if (self.from, self.to) == (from, to) {
            return;
        }
        (self.from, self.to) = (from, to);
        self.at = (0..to).map(|i| place(i, from, to)).map(|(a, t)| (a as u16, t as u16)).collect();
        self.eight = self.at.chunks(8).map(|l| Eight::new(l, from + 1)).collect::<Option<_>>().unwrap_or_default();
    }
    /// `s` has one sample more than `from`, and `out` room for a multiple of eight.
    fn stretch(&self, out: &mut [u8], s: &[u8]) {
        let s = &s[..self.from as usize + 1];
        #[cfg(target_arch = "x86_64")]
        if !self.eight.is_empty() && std::is_x86_feature_detected!("ssse3") {
            // SAFETY: the processor was just asked for the feature.
            return unsafe { stretch_eight(out, s, &self.eight) };
        }
        for (o, (i, t)) in out.iter_mut().zip(&self.at) {
            let (a, b) = (s[*i as usize] as u32, s[*i as usize + 1] as u32);
            *o = (a * (256 - *t as u32) + b * *t as u32 + 128 >> 8) as u8;
        }
    }
}
impl Eight {
    /// `n` is the length of the row.
    fn new(l: &[(u16, u16)], n: u32) -> Option<Eight> {
        let mut e = Eight { at: [0; 2], pick: [[128; 16]; 2], by: [0; 16] };
        let last = u16::try_from(n.checked_sub(16)?).ok()?;
        for i in 0..8 {
            let half = i / 4;
            let (a, t) = l[i.min(l.len() - 1)];
            if i % 4 == 0 {
                e.at[half] = a.min(last);
            }
            let k = a - e.at[half];
            if k > 14 {
                return None;
            }
            (e.pick[half][2 * i], e.pick[half][2 * i + 1]) = (k as u8, k as u8 + 1);
            let t = (t + 2 >> 2) as i8;
            (e.by[2 * i], e.by[2 * i + 1]) = (64 - t, t);
        }
        Some(e)
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn stretch_eight(out: &mut [u8], s: &[u8], l: &[Eight]) {
    use std::arch::x86_64::*;
    for (o, e) in out.as_chunks_mut::<8>().0.iter_mut().zip(l) {
        let (a, b): (&[u8; 16], &[u8; 16]) = (s[e.at[0] as usize..][..16].try_into().unwrap(), s[e.at[1] as usize..][..16].try_into().unwrap());
        // SAFETY: all of these are 16 bytes long, and `o` has the 8 that are written.
        unsafe {
            let get = |b: *const u8| _mm_loadu_si128(b.cast());
            let two = _mm_or_si128(_mm_shuffle_epi8(get(a.as_ptr()), get(e.pick[0].as_ptr())), _mm_shuffle_epi8(get(b.as_ptr()), get(e.pick[1].as_ptr())));
            let sum = _mm_maddubs_epi16(two, get(e.by.as_ptr().cast()));
            let r = _mm_srli_epi16::<6>(_mm_add_epi16(sum, _mm_set1_epi16(32)));
            _mm_storel_epi64(o.as_mut_ptr().cast(), _mm_packus_epi16(r, r));
        }
    }
}
/// Sample `i` of `to` lies between this one of `from` and the next, by so many of 256 parts.
fn place(i: u32, from: u32, to: u32) -> (u32, u32) {
    let step = ((from as i64) << 16) / to as i64;
    let p = (i as i64 * step + step / 2 - 32768).max(0);
    let a = (p >> 16) as u32;
    if a + 1 >= from { (from - 1, 0) } else { (a, (p >> 8 & 255) as u32) }
}

/// Space for one thread.
#[derive(Default)]
struct Rows {
    /// Brightness, the two colours and how much of it is seen, at the width at which they are shown.
    row: [Vec<u8>; 4],
    /// Two rows of a plane if they need work, and their mixture.
    raw: [Vec<u8>; 2],
    mixed: Vec<u8>,
}
/// What is used again for every picture.
#[derive(Default)]
pub struct Work {
    /// For brightness and for colours.
    steps: [Steps; 2],
    /// Before it is turned.
    flat: Bitmap,
}
/// Turns a picture by quarters, clockwise.
fn turned(b: &Bitmap, by: u8, to: &mut Bitmap) {
    let (bw, bh) = (b.w as usize, b.h as usize);
    let (w, h) = if by % 2 == 1 { (bh, bw) } else { (bw, bh) };
    if to.px.len() != w * h {
        *to = crate::apart::shared::picture(w as i32, h as i32);
    }
    (to.w, to.h, to.solid) = (w as i32, h as i32, b.solid);
    // Where the first pixel comes from, and how far apart the next ones to the right and below are.
    let (a, right, down) = match by % 4 {
        1 => ((bh - 1) * bw, -(bw as isize), 1),
        2 => (bw * bh - 1, -1, -(bw as isize)),
        3 => (bw - 1, bw as isize, -1),
        _ => (0, 1, bw as isize),
    };
    let from = &b.px[..];
    for (y, row) in to.px.chunks_exact_mut(w).enumerate() {
        let a = a as isize + y as isize * down;
        for (x, o) in row.iter_mut().enumerate() {
            *o = from[(a + x as isize * right) as usize];
        }
    }
}

/// Row `y` of brightness or a colour with one byte per sample.
fn samples<'a>(p: &'a Picture, i: usize, y: u32, n: usize, room: &'a mut Vec<u8>) -> &'a [u8] {
    let l = &p.layout;
    if l.grey && i > 0 {
        room.clear();
        room.resize(n, 128);
        return room;
    }
    let s = p.row(if l.mixed { i.min(1) } else { i }, y);
    if l.bits <= 8 && !(l.mixed && i > 0) {
        return s;
    }
    room.resize(n, 0);
    if l.bits > 8 { narrow(room, s) } else { every_other(room, s, i - 1) }
    room
}

impl Work {
    /// Draws the picture `w` × `h` pixels large into `to`.
    pub fn draw(&mut self, p: &Picture, w: i32, h: i32, to: &mut Bitmap) {
        if p.turn % 4 == 0 {
            return self.flat(p, w, h, to);
        }
        let mut b = std::mem::take(&mut self.flat);
        let (a, z) = if p.turn % 2 == 1 { (h, w) } else { (w, h) };
        self.flat(p, a, z, &mut b);
        turned(&b, p.turn, to);
        self.flat = b;
    }
    fn flat(&mut self, p: &Picture, w: i32, h: i32, to: &mut Bitmap) {
        let (sw, sh) = p.raw.size();
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        let n = w as usize * h as usize;
        if to.px.len() != n {
            *to = crate::apart::shared::picture(w, h);
        }
        (to.w, to.h, to.solid) = (w, h, p.veil.is_none());
        let (w, h) = (w as u32, h as u32);
        let m = factors(&p.layout, p.hd);
        let sub = p.layout.sub;
        // Colours are often stored for two pixels at a time.
        let size = |i: usize| if i % 3 == 0 { (sw, sh) } else { (sw + (1 << sub.0) - 1 >> sub.0, sh + (1 << sub.1) - 1 >> sub.1) };
        let twice = sub.0 == 1 && w == sw;
        self.steps[0].set(sw, w);
        self.steps[1].set(size(1).0, w);
        let steps = &self.steps;
        // Large pictures are drawn in bands by several threads.
        let rows = (60_000 / w).max(16);
        let bands: Vec<_> = to.px.chunks_mut((w * rows) as usize).map(Mutex::new).collect();
        share(bands.len(), n, |k| {
            let mut o = bands[k].lock().unwrap();
            let mut l = Rows::default();
            for (y, o) in o.chunks_exact_mut(w as usize).enumerate() {
                let y = k as u32 * rows + y as u32;
                for i in 0..3 + p.veil.is_some() as usize {
                    let (p, at) = p.veil.as_deref().filter(|_| i == 3).map_or((p, i), |v| (v, 0));
                    let (sw, sh) = size(i);
                    let twice = twice && at > 0;
                    let n = sw as usize;
                    let (a, t) = place(y, sh, h);
                    let [r0, r1] = &mut l.raw;
                    let mut s = samples(p, at, a, n, r0);
                    if t > 0 || sw != w && !twice {
                        l.mixed.resize(n + 1, 0);
                        if t > 0 { mix(&mut l.mixed, s, samples(p, at, a + 1, n, r1), t as u16) } else { l.mixed[..n].copy_from_slice(&s[..n]) }
                        l.mixed[n] = l.mixed[n - 1];
                        s = &l.mixed;
                    }
                    let out = &mut l.row[i];
                    out.resize(w.next_multiple_of(8) as usize, 0);
                    if sw == w {
                        out[..n].copy_from_slice(&s[..n]);
                    } else if twice {
                        double(out, &s[..n]);
                    } else {
                        steps[at.min(1)].stretch(out, s);
                    }
                }
                convert(o, &l.row[0], &l.row[1], &l.row[2], m);
                if p.veil.is_some() {
                    fade(o, &l.row[3]);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stretching() {
        for (from, to) in [(1, 9), (15, 30), (16, 16), (40, 33), (640, 967), (960, 967), (1920, 641), (1920, 501), (1920, 100), (3, 1), (853, 1707)] {
            let s: Vec<u8> = (0..=from).map(|i| (i.min(from - 1) * 97 % 256) as u8).collect();
            let mut k = Steps::default();
            k.set(from, to);
            let mut a = vec![0; to.next_multiple_of(8) as usize];
            let mut b = a.clone();
            k.stretch(&mut a, &s);
            // The ordinary way for all sizes and processors.
            assert_eq!(k.eight.is_empty(), from < 15 || from / to > 3, "{from} {to}");
            k.eight.clear();
            k.stretch(&mut b, &s);
            assert!(a.iter().zip(&b).take(to as usize).all(|(a, b)| a.abs_diff(*b) <= 2), "{from} {to}");
            let flat = vec![200; s.len()];
            k.set(from, to + 1);
            k.stretch(&mut b, &flat);
            assert!(b.iter().take(to as usize).all(|v| *v == 200));
        }
        assert_eq!((place(0, 100, 100), place(99, 100, 100), place(1, 100, 50), place(0, 50, 100), place(99, 50, 100)), ((0, 0), (99, 0), (2, 128), (0, 0), (49, 0)));
    }
    #[test]
    fn fading() {
        let mut o = [0xffff_8001u32; 4];
        fade(&mut o, &[255, 128, 1, 0]);
        assert_eq!(o, [0xffff_8001, 0x8080_4001, 0x0101_0100, 0]);
    }
    #[test]
    fn turning() {
        // 1 2 3 above 4 5 6.
        let b = Bitmap { w: 3, h: 2, px: vec![1, 2, 3, 4, 5, 6].into(), solid: true };
        for (by, w, want) in [(1, 2, [4, 1, 5, 2, 6, 3]), (2, 3, [6, 5, 4, 3, 2, 1]), (3, 2, [3, 6, 2, 5, 1, 4])] {
            let mut o = Bitmap::default();
            turned(&b, by, &mut o);
            assert_eq!((o.w, &o.px[..]), (w, &want[..]), "{by}");
        }
    }
    #[test]
    fn colours_between_pixels() {
        let mut o = [0; 40];
        let s: Vec<u8> = (0..19).map(|i| i * 8).collect();
        double(&mut o, &s);
        assert!((1..18).all(|i| o[2 * i..][..2] == [s[i] - 2, s[i] + 2]));
        assert_eq!((&o[..2], &o[36..]), (&[0, 2][..], &[142, 144, 0, 0][..]));
        double(&mut o[..4], &[8, 16]);
        assert_eq!(o[..4], [8, 10, 14, 16]);
        double(&mut o[..2], &[7]);
        assert_eq!(o[..2], [7, 7]);
    }
    #[test]
    fn colours() {
        let studio = Layout { sub: (1, 1), bits: 8, mixed: false, grey: false, full: false };
        let one = |l: &Layout, hd, y, u, v| {
            let mut o = [0; 17];
            convert(&mut o, &[y; 17], &[u; 17], &[v; 17], factors(l, hd));
            assert!(o.iter().all(|p| *p == o[0]));
            o[0]
        };
        let near = |a: u32, b: u32| (0..4).all(|i| ((a >> (8 * i) & 255) as i32 - (b >> (8 * i) & 255) as i32).abs() <= 2);
        assert_eq!((one(&studio, true, 16, 128, 128), one(&studio, true, 235, 128, 128), one(&studio, false, 255, 128, 128)), (0xff00_0000, 0xffff_ffff, 0xffff_ffff));
        assert_eq!(one(&Layout { full: true, ..studio }, false, 200, 128, 128), 0xffc8_c8c8);
        // Pure red, green and blue in both matrices.
        for (hd, c, rgb) in [(true, (63, 102, 240), 0xffff_0000), (true, (173, 42, 26), 0xff00_ff00), (true, (32, 240, 118), 0xff00_00ff), (false, (81, 90, 240), 0xffff_0000), (false, (145, 54, 34), 0xff00_ff00), (false, (41, 240, 110), 0xff00_00ff)] {
            let p = one(&studio, hd, c.0, c.1, c.2);
            assert!(near(p, rgb), "{p:08x} {rgb:08x}");
        }
    }
}
