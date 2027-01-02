//! Loops over rows of premultiplied ARGB pixels. Written so that the compiler can work on
//! several pixels at a time, and compiled a second time for processors with wider registers.

#[inline(always)]
pub fn scale_px(c: u32, a: u32) -> u32 {
    // a in 0..=256
    let rb = ((c & 0xff00ff) * a >> 8) & 0xff00ff;
    let ag = ((c >> 8 & 0xff00ff) * a) & 0xff00ff00;
    rb | ag
}
/// `t` of 256 parts of `b` and the rest of `a`, rounded: two that are the same stay as they are, and what is opaque stays
/// opaque.
#[inline(always)]
pub fn mix_px(a: u32, b: u32, t: u32) -> u32 {
    let two = |a: u32, b: u32| (a & 0xff00ff) * (256 - t) + (b & 0xff00ff) * t + 0x80_0080;
    (two(a, b) >> 8 & 0xff00ff) | (two(a >> 8, b >> 8) & 0xff00_ff00)
}
/// Two channels that were added up, each no more than full.
#[inline(always)]
fn full(s: u32) -> u32 {
    let o = s & 0x100_0100;
    (s | (o - (o >> 8))) & 0xff00ff
}
#[inline(always)]
pub fn over(d: u32, s: u32) -> u32 {
    // Rounds so that opaque pixels stay opaque. What WebGL draws can be brighter than its alpha has it.
    let (k, two) = (256 - (s >> 24), 0xff00ff);
    full((s & two) + ((d & two) * k >> 8 & two)) | full((s >> 8 & two) + ((d >> 8 & two) * k >> 8 & two)) << 8
}
/// Puts a colour on pixels of which the red, green and blue thirds are covered by `a`. The tables are those of `ink` for
/// the colour and for its channels.
pub fn stripes(dst: &mut [u32], color: u32, a: &[u8], clip: Option<&[u8]>, all: &[u8; 256], each: [&[u8; 256]; 3]) {
    let alpha = color >> 24;
    for (i, (d, a)) in dst.iter_mut().zip(a.chunks_exact(3)).enumerate() {
        let k = clip.map_or(256, |c| cov(c[i]));
        if a == [0; 3] || k == 0 {
            continue;
        }
        if *d >> 24 != 255 {
            let m = (a[0] as u32 + a[1] as u32 + a[2] as u32) / 3;
            *d = over(*d, scale_px(color, cov(all[m as usize]) * k >> 8));
            continue;
        }
        let mut o = 0xff00_0000;
        for (c, shift) in [16, 8, 0].into_iter().enumerate() {
            let m = each[c][a[c] as usize] as u32 * k >> 8;
            let (was, new) = (*d >> shift & 255, color >> shift & 255);
            // The colour has been multiplied with its opacity before.
            let v = was * (255 * 255 - alpha * m) + new * m * 255;
            o |= ((v + 255 * 127) / (255 * 255)).min(255) << shift;
        }
        *d = o;
    }
}
/// Coverage as a factor for `scale_px`.
#[inline(always)]
pub fn cov(a: u8) -> u32 {
    a as u32 + (a as u32 >> 7)
}
/// `floor` that does not need a library call on old processors.
#[inline(always)]
pub fn floor(v: f32) -> i32 {
    let i = v as i32;
    i - (v < i as f32) as i32
}
#[inline(always)]
pub fn ceil(v: f32) -> i32 {
    let i = v as i32;
    i + (v > i as f32) as i32
}

#[inline(always)]
fn bytes(p: &[u32]) -> &[u8] {
    // SAFETY: the same memory, and bytes have no alignment.
    unsafe { std::slice::from_raw_parts(p.as_ptr().cast(), p.len() * 4) }
}
#[inline(always)]
fn bytes_mut(p: &mut [u32]) -> &mut [u8] {
    // SAFETY: as above, and any bytes are good pixels.
    unsafe { std::slice::from_raw_parts_mut(p.as_mut_ptr().cast(), p.len() * 4) }
}

macro_rules! rows {
    ($($(#[$d:meta])* fn $n:ident($($a:ident: $t:ty),*) $b:block)*) => {$(
        $(#[$d])*
        pub fn $n($($a: $t),*) {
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
    )*};
}

rows! {
    /// Reads `src` in steps of `step` 65536ths from `at` on, mixing neighbours.
    fn stretch(out: &mut [u32], src: &[u32], at: i64, step: i64) {
        let mut p = at;
        for o in out.chunks_mut(8) {
            let (mut a, mut b, mut t) = ([0; 8], [0; 8], [0; 8]);
            for i in 0..o.len() {
                let s = &src[(p >> 16) as usize..][..2];
                (a[i], b[i], t[i]) = (s[0], s[1], (p >> 8 & 255) as u32);
                p += step;
            }
            let mut r = [0; 8];
            for i in 0..8 {
                r[i] = mix_px(a[i], b[i], t[i]);
            }
            o.copy_from_slice(&r[..o.len()]);
        }
    }
    /// Puts pixels over others.
    fn blend(dst: &mut [u32], src: &[u32]) {
        for (d, s) in dst.iter_mut().zip(src) {
            *d = over(*d, *s);
        }
    }
    fn blend_color(dst: &mut [u32], c: u32) {
        let k = 256 - (c >> 24);
        for d in dst {
            *d = c.wrapping_add(scale_px(*d, k));
        }
    }
    /// Puts pixels over others where `k` covers them.
    fn blend_cover(dst: &mut [u32], src: &[u32], k: &[u8]) {
        for ((d, s), k) in dst.iter_mut().zip(src).zip(k) {
            *d = over(*d, scale_px(*s, cov(*k)));
        }
    }
    fn blend_color_cover(dst: &mut [u32], c: u32, k: &[u8]) {
        for (d, k) in dst.iter_mut().zip(k) {
            *d = over(*d, scale_px(c, cov(*k)));
        }
    }
    /// Multiplies pixels by a factor of up to 256.
    fn scale(dst: &mut [u32], a: u32) {
        for d in dst {
            *d = scale_px(*d, a);
        }
    }
    /// Multiplies two rows of coverage.
    fn cover_cover(dst: &mut [u8], k: &[u8]) {
        for (d, k) in dst.iter_mut().zip(k) {
            *d = (*d as u16 * (*k as u16 + (*k as u16 >> 7)) >> 8) as u8;
        }
    }
    /// Positions `t`, `t + dt`, … as steps of a table that ends at `n`.
    fn ramp(out: &mut [u32], t: f32, dt: f32, n: f32) {
        for (i, o) in out.iter_mut().enumerate() {
            *o = ((t + i as f32 * dt).clamp(0., 1.) * n + 0.5) as i32 as u32;
        }
    }
    /// The same for the distance from the origin along the line from `p` in steps of `s`.
    fn ramp_radial(out: &mut [u32], p: (f32, f32), s: (f32, f32), r0: f32, n: f32) {
        let k = 1. / (1. - r0);
        for (i, o) in out.iter_mut().enumerate() {
            let (x, y) = (p.0 + i as f32 * s.0, p.1 + i as f32 * s.1);
            *o = ((((x * x + y * y).sqrt() - r0) * k).clamp(0., 1.) * n + 0.5) as i32 as u32;
        }
    }
    /// Adds the channels of pixels to sums, four per pixel.
    fn add(sums: &mut [u16], px: &[u32]) {
        for (s, p) in sums.iter_mut().zip(bytes(px)) {
            *s += *p as u16;
        }
    }
    /// A step of a box blur along the columns: takes in the pixels `new`, puts the sums divided
    /// by the size of the box (`k` is 65536 / size) into `out` and gives away `old`.
    fn slide(out: &mut [u32], sums: &mut [u16], new: &[u32], old: &[u32], k: u16) {
        for (((o, s), new), old) in bytes_mut(out).iter_mut().zip(sums).zip(bytes(new)).zip(bytes(old)) {
            let v = *s + *new as u16;
            *o = (v as u32 * k as u32 >> 16) as u8;
            *s = v - *old as u16;
        }
    }
    /// Adds pixels to sums that hold two channels each.
    fn add_split(rb: &mut [u32], ag: &mut [u32], px: &[u32]) {
        for ((rb, ag), p) in rb.iter_mut().zip(ag).zip(px) {
            *rb += p & 0xff00ff;
            *ag += p >> 8 & 0xff00ff;
        }
    }
    /// The channels of pixels that are sums of others: where those begin, and how much each counts.
    fn gather(out: &mut [[f32; 4]], src: &[u32], from: &[(i32, Vec<f32>)]) {
        let ch = |p: u32| [(p & 255) as i32 as f32, (p >> 8 & 255) as i32 as f32, (p >> 16 & 255) as i32 as f32, (p >> 24) as i32 as f32];
        for (o, (at, v)) in out.iter_mut().zip(from) {
            let mut s = [0f32; 4];
            for (p, f) in src[*at as usize..].iter().zip(v) {
                let c = ch(*p);
                for i in 0..4 {
                    s[i] += c[i] * f;
                }
            }
            *o = s;
        }
    }
    fn add_times(sums: &mut [[f32; 4]], row: &[[f32; 4]], f: f32) {
        for (s, r) in sums.iter_mut().zip(row) {
            for i in 0..4 {
                s[i] += r[i] * f;
            }
        }
    }
    /// Pixels from channels between 0 and 255.
    fn pack(out: &mut [u32], sums: &[[f32; 4]]) {
        for (o, s) in out.iter_mut().zip(sums) {
            let c = |i: usize| s[i] as i32 as u32;
            *o = c(3) << 24 | c(2) << 16 | c(1) << 8 | c(0);
        }
    }
    /// Mixes two rows; `t` of 256 parts come from the second one.
    fn mix(out: &mut [u32], a: &[u32], b: &[u32], t: u32) {
        for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
            *o = mix_px(*a, *b, t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn floor_and_ceil() {
        for i in -400..400 {
            let v = i as f32 / 16.;
            assert_eq!((floor(v), ceil(v)), (v.floor() as i32, v.ceil() as i32));
        }
    }
    #[test]
    fn mixing_keeps_what_is_the_same() {
        for c in [0xffff_ffff, 0xff40_80c0, 0x8001_7f80, 0] {
            assert!((0..=256).all(|t| mix_px(c, c, t) == c));
        }
        assert_eq!(mix_px(0xff00_0000, 0xffff_ffff, 128), 0xff80_8080);
        assert_eq!((mix_px(1, 2, 0), mix_px(1, 2, 256)), (1, 2));
        let mut o = [0; 9];
        stretch(&mut o, &[0xff40_80c0; 11], 1234, 65000);
        assert_eq!(o, [0xff40_80c0; 9]);
    }
    #[test]
    fn blending_keeps_and_replaces() {
        let mut d = vec![0xff10_2030; 40];
        blend(&mut d, &[0; 40]);
        assert!(d.iter().all(|p| *p == 0xff10_2030));
        blend_cover(&mut d, &[0xff01_0203; 40], &[255; 40]);
        assert!(d.iter().all(|p| *p == 0xff01_0203));
        blend(&mut d, &[0x0004_ff00; 40]);
        assert!(d.iter().all(|p| *p == 0xff05_ff03));
        blend_color(&mut d, 0x8080_8080);
        assert!(d.iter().all(|p| p >> 24 == 255));
    }
}
