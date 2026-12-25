//! Blurs, colour filters and blend modes.
use super::canvas::{Bitmap, IRect, Mask, Paint, Src};
use super::row::{self, cov, scale_px};
use super::Mat;
use crate::css::style::{Blend, FOp};
use std::sync::Arc;

/// The blend modes that are not a matter of simple sums; `b` is what is behind.
fn mix(b: [f32; 3], s: [f32; 3], how: Blend) -> [f32; 3] {
    let each = |f: fn(f32, f32) -> f32| std::array::from_fn(|i| f(b[i], s[i]));
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let ends = |c: [f32; 3]| (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let sat = |c: [f32; 3]| ends(c).1 - ends(c).0;
    let set_sat = |c: [f32; 3], s: f32| {
        let (n, x) = ends(c);
        c.map(|v| if x > n { (v - n) * s / (x - n) } else { 0. })
    };
    let set_lum = |c: [f32; 3], l: f32| {
        let c = c.map(|v| v + l - lum(c));
        let (n, x) = ends(c);
        let c = if n < 0. { c.map(|v| l + (v - l) * l / (l - n)) } else { c };
        if x > 1. { c.map(|v| l + (v - l) * (1. - l) / (x - l)) } else { c }
    };
    let c = match how {
        Blend::ColorDodge => each(|b, s| if b == 0. { 0. } else if s >= 1. { 1. } else { b / (1. - s) }),
        Blend::ColorBurn => each(|b, s| if b >= 1. { 1. } else if s <= 0. { 0. } else { 1. - (1. - b) / s }),
        Blend::SoftLight => each(|b, s| {
            let d = if b <= 0.25 { ((16. * b - 12.) * b + 4.) * b } else { b.sqrt() };
            if s <= 0.5 { b - (1. - 2. * s) * b * (1. - b) } else { b + (2. * s - 1.) * (d - b) }
        }),
        Blend::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        Blend::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        Blend::Color => set_lum(s, lum(b)),
        _ => set_lum(b, lum(s)),
    };
    c.map(|v| v.clamp(0., 1.))
}

pub fn blend_px(d: u32, s: u32, b: Blend) -> u32 {
    let (sa, da) = (s >> 24, d >> 24);
    if sa == 0 {
        return 0;
    }
    let mut out = sa << 24;
    let part = |p: u32, a: u32, sh: u32| if a == 0 { 0. } else { ((p >> sh & 255) as f32 / a as f32).min(1.) };
    let fine = matches!(b, Blend::SoftLight | Blend::ColorDodge | Blend::ColorBurn | Blend::Hue | Blend::Saturation | Blend::Color | Blend::Luminosity);
    let fine = if fine { mix([16, 8, 0].map(|i| part(d, da, i)), [16, 8, 0].map(|i| part(s, sa, i)), b) } else { [0.; 3] };
    for sh in [0, 8, 16] {
        let cs = ((s >> sh & 255) * 255 / sa).min(255);
        let cb = if da == 0 { 0 } else { ((d >> sh & 255) * 255 / da).min(255) };
        let r = match b {
            Blend::Multiply => cs * cb / 255,
            Blend::Screen => cs + cb - cs * cb / 255,
            Blend::Overlay => {
                if cb < 128 {
                    2 * cs * cb / 255
                } else {
                    255 - 2 * (255 - cs) * (255 - cb) / 255
                }
            }
            Blend::HardLight => {
                if cs < 128 {
                    2 * cs * cb / 255
                } else {
                    255 - 2 * (255 - cs) * (255 - cb) / 255
                }
            }
            Blend::Darken => cs.min(cb),
            Blend::Lighten => cs.max(cb),
            Blend::Difference => cs.abs_diff(cb),
            Blend::Exclusion => cs + cb - 2 * cs * cb / 255,
            Blend::Normal => cs,
            _ => (fine[2 - sh as usize / 8] * 255.).round() as u32,
        };
        // Where the backdrop is transparent the source shows unblended.
        let c = (r * da + cs * (255 - da)) / 255;
        out |= (c * sa / 255) << sh;
    }
    out
}

/// Three box passes approximate a Gaussian; returns the radii.
fn boxes(sigma: f32) -> [i32; 3] {
    let ideal = (12. * sigma * sigma / 3. + 1.).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let m = ((12. * sigma * sigma - (3 * wl * wl + 12 * wl + 9) as f32) / (-4 * wl - 4) as f32).round() as i32;
    std::array::from_fn(|i| ((if (i as i32) < m { wl } else { wl + 2 }) - 1) / 2)
}

pub fn blur_mask(m: &mut Mask, sigma: f32) {
    let (w, h) = (m.r.w() as usize, m.r.h() as usize);
    let mut tmp = vec![0u8; w * h];
    for r in boxes(sigma) {
        if r < 1 {
            continue;
        }
        let r = r as usize;
        let div = (2 * r + 1) as u32;
        let k = (1 << 16) / div + 1;
        // Horizontal pass writes transposed, so running it twice blurs both axes.
        let pass = |src: &[u8], dst: &mut [u8], w: usize, h: usize| {
            for y in 0..h {
                let row = &src[y * w..(y + 1) * w];
                let mut s: u32 = row[..r.min(w)].iter().map(|&v| v as u32).sum();
                for x in 0..w {
                    if x + r < w {
                        s += row[x + r] as u32;
                    }
                    if x > r {
                        s -= row[x - r - 1] as u32;
                    }
                    dst[x * h + y] = ((s * k) >> 16).min(255) as u8;
                }
            }
        };
        pass(&m.a, &mut tmp, w, h);
        pass(&tmp, &mut m.a, h, w);
    }
}

/// Three box blurs one after the other in each direction. They go down the columns, where many of
/// them can be worked on at the same time; for the other direction the picture is turned.
pub fn blur_full(b: &mut Bitmap, sigma: f32, clamp: bool) {
    // Sums of more pixels than this would not fit.
    let radii = boxes(sigma).map(|r| r.min(127));
    if radii.iter().all(|r| *r < 1) {
        return;
    }
    let (w, h) = (b.w as usize, b.h as usize);
    let mut tmp = vec![0u32; w * h];
    down(&mut b.px, &mut tmp, w, h, &radii, clamp);
    turn(&b.px, &mut tmp, w);
    down(&mut tmp, &mut b.px, h, w, &radii, clamp);
    turn(&tmp, &mut b.px, h);
}
/// Blurs the columns of `px`; `tmp` has the same size.
fn down(px: &mut [u32], tmp: &mut [u32], w: usize, h: usize, radii: &[i32; 3], clamp: bool) {
    let mut sums = vec![0u16; w * 4];
    let none = vec![0u32; w];
    for &r in radii.iter().filter(|r| **r > 0) {
        {
            let src = &*px;
            let row = |y: i32| -> &[u32] {
                let n = h as i32;
                let y = match y {
                    y if y >= 0 && y < n => y,
                    // Mirrored.
                    y if clamp => y.rem_euclid(2 * n).min(2 * n - 1 - y.rem_euclid(2 * n)),
                    _ => return &none,
                };
                &src[y as usize * w..][..w]
            };
            sums.fill(0);
            (-r..r).for_each(|y| row::add(&mut sums, row(y)));
            let k = ((1 << 16) / (2 * r + 1) + 1) as u16;
            for (y, out) in tmp.chunks_exact_mut(w).enumerate() {
                row::slide(out, &mut sums, row(y as i32 + r), row(y as i32 - r), k);
            }
        }
        px.copy_from_slice(tmp);
    }
}
/// Swaps rows and columns; `w` is the length of the rows in `src`.
fn turn(src: &[u32], out: &mut [u32], w: usize) {
    let h = src.len() / w;
    // In blocks, so that memory is not visited in long jumps.
    for y0 in (0..h).step_by(16) {
        for x0 in (0..w).step_by(16) {
            for y in y0..(y0 + 16).min(h) {
                let row = &src[y * w..][..w];
                for x in x0..(x0 + 16).min(w) {
                    out[x * h + y] = row[x];
                }
            }
        }
    }
}

/// Others do not blur more than this either.
pub const MAX_BLUR: f32 = 532.;

/// How much smaller a copy can be blurred without a visible difference.
pub fn blur_factor(w: i32, h: i32, sigma: f32) -> i32 {
    let mut f = 1;
    while sigma / f as f32 > 6. && f < 16 && w / (f * 2) > 4 && h / (f * 2) > 4 {
        f *= 2;
    }
    f
}

/// A copy that is `f` times smaller, 16 at most: the average of every `f` by `f` pixels. Those at
/// the edges fade out unless `clamp` is set.
pub fn shrunk(b: &Bitmap, f: i32, clamp: bool) -> Bitmap {
    let mut s = Bitmap::new((b.w + f - 1) / f, (b.h + f - 1) / f);
    shrink(&b.px, b.w as usize, &mut s.px, f as usize, clamp);
    s
}
fn shrink(px: &[u32], w: usize, out: &mut [u32], f: usize, clamp: bool) {
    if w == 0 {
        return;
    }
    // Two channels each, with 16 bits. That is enough for 256 pixels.
    let (mut rb, mut ag) = (vec![0u32; w], vec![0u32; w]);
    for (rows, out) in px.chunks(w * f).zip(out.chunks_mut(w.div_ceil(f))) {
        rb.fill(0);
        ag.fill(0);
        rows.chunks_exact(w).for_each(|r| row::add_split(&mut rb, &mut ag, r));
        let high = rows.len() / w;
        for ((o, rb), ag) in out.iter_mut().zip(rb.chunks(f)).zip(ag.chunks(f)) {
            let n = if clamp { high * rb.len() } else { f * f } as u32;
            let (rb, ag) = (rb.iter().sum::<u32>(), ag.iter().sum::<u32>());
            *o = if n.is_power_of_two() {
                let s = n.trailing_zeros();
                (rb & 0xffff) >> s | (rb >> 16 >> s) << 16 | (ag & 0xffff) >> s << 8 | (ag >> 16 >> s) << 24
            } else {
                (rb & 0xffff) / n | (rb >> 16) / n << 16 | (ag & 0xffff) / n << 8 | (ag >> 16) / n << 24
            };
        }
    }
}

/// Gaussian blur. Large radii run on a downscaled copy, which is visually identical and far cheaper.
pub fn blur_bitmap(b: &mut Bitmap, sigma: f32, clamp: bool) {
    if sigma < 0.3 || b.w == 0 || b.h == 0 {
        return;
    }
    let f = blur_factor(b.w, b.h, sigma);
    if f == 1 {
        return blur_full(b, sigma, clamp);
    }
    let mut s = shrunk(b, f, clamp);
    blur_full(&mut s, sigma / f as f32, clamp);
    let k = 1. / f as f32;
    let p = Paint::Image { bm: Arc::new(s), inv: Mat::scale(k, k), repeat: (false, false), smooth: true, alpha: 256 };
    let mut rows = p.rows(&IRect { x0: 0, y0: 0, x1: b.w, y1: b.h });
    for (y, row) in b.px.chunks_mut(b.w as usize).enumerate() {
        match rows.at(y as i32) {
            Src::Color(c) => row.fill(c),
            Src::Px(p) | Src::Solid(p) => row.copy_from_slice(p),
        }
    }
}

pub fn apply_filters(b: &mut Bitmap, f: &[FOp], scale: f32, clamp: bool) {
    for op in f {
        match *op {
            FOp::Blur(r) => blur_bitmap(b, r * scale, clamp),
            FOp::Svg(_) => {}
            FOp::Opacity(o) => {
                let a = (o * 256.) as u32;
                row::scale(&mut b.px, a);
            }
            FOp::Drop(s) => {
                let mut sh = Bitmap::new(b.w, b.h);
                let (dx, dy) = ((s.x * scale).round() as i32, (s.y * scale).round() as i32);
                let c = s.color.premul();
                for y in 0..b.h {
                    for x in 0..b.w {
                        let (sx, sy) = (x - dx, y - dy);
                        if sx >= 0 && sy >= 0 && sx < b.w && sy < b.h {
                            sh.px[(y * b.w + x) as usize] = scale_px(c, cov((b.at(sx, sy) >> 24) as u8));
                        }
                    }
                }
                blur_bitmap(&mut sh, s.blur * scale / 2., false);
                row::blend(&mut sh.px, &b.px);
                b.px = sh.px;
            }
            op => {
                let m = color_matrix(op);
                for p in b.px.iter_mut() {
                    let a = *p >> 24;
                    if a == 0 {
                        continue;
                    }
                    let af = a as f32;
                    let c = [(*p >> 16 & 255) as f32, (*p >> 8 & 255) as f32, (*p & 255) as f32];
                    let g = |r: usize| (m[r][0] * c[0] + m[r][1] * c[1] + m[r][2] * c[2] + m[r][3] * af).clamp(0., af) as u32;
                    *p = a << 24 | g(0) << 16 | g(1) << 8 | g(2);
                }
            }
        }
    }
}

pub fn color_matrix(op: FOp) -> [[f32; 4]; 3] {
    let sat = |s: f32| {
        let l = [0.213, 0.715, 0.072];
        std::array::from_fn(|r| std::array::from_fn(|c| if c == 3 { 0. } else { l[c] * (1. - s) + if r == c { s } else { 0. } }))
    };
    let diag = |k: f32, o: f32| std::array::from_fn(|r| std::array::from_fn(|c| if c == 3 { o } else if r == c { k } else { 0. }));
    match op {
        FOp::Brightness(b) => diag(b, 0.),
        FOp::Contrast(c) => diag(c, 0.5 - 0.5 * c),
        FOp::Invert(i) => diag(1. - 2. * i, i),
        FOp::Saturate(s) => sat(s),
        FOp::Grayscale(g) => sat(1. - g),
        FOp::Sepia(s) => {
            let m = [[0.393, 0.769, 0.189], [0.349, 0.686, 0.168], [0.272, 0.534, 0.131]];
            std::array::from_fn(|r| std::array::from_fn(|c| if c == 3 { 0. } else { m[r][c] * s + if r == c { 1. - s } else { 0. } }))
        }
        FOp::Hue(d) => {
            let (s, c) = d.to_radians().sin_cos();
            [
                [0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928, 0.],
                [0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283, 0.],
                [0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072, 0.],
            ]
        }
        _ => diag(1., 0.),
    }
}
