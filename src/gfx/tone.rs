//! Turns the colours of a light page into those of a dark one while it is painted. What scripts
//! and stylesheets see stays the same. Only lightness changes much, so links stay blue; colours
//! that already suit a dark page are left alone.
use super::Bitmap;
use crate::css::values::{oklab_to_rgb, rgb_to_oklab, Rgba};
use std::sync::Arc;

fn with(c: Rgba, l: f32, [_, a, b]: [f32; 3], k: f32) -> Rgba {
    let q = oklab_to_rgb(l, a * k, b * k).map(|v| v.clamp(0., 1.));
    Rgba { r: q[0], g: q[1], b: q[2], a: c.a }
}

pub fn light(c: Rgba) -> f32 {
    rgb_to_oklab(c)[0]
}
/// Backgrounds: what is light gets dark. White ends up darkest, so shades keep their distance.
pub fn ground(c: Rgba) -> Rgba {
    let o = rgb_to_oklab(c);
    if o[0] <= 0.55 {
        return c;
    }
    let l = 0.2 + (1. - o[0]) * 0.78;
    with(c, l, o, (l / o[0]).sqrt())
}
/// Text: what is dark gets light.
pub fn ink(c: Rgba) -> Rgba {
    let o = rgb_to_oklab(c);
    if o[0] >= 0.7 {
        return c;
    }
    let l = 0.92 - o[0] * 0.29;
    with(c, l, o, ((1. - l) / (1. - o[0]) * 1.2).min(1.))
}
/// Lines between areas: neither as light as text nor as dark as what is around them.
pub fn line(c: Rgba) -> Rgba {
    let o = rgb_to_oklab(c);
    let l = if o[0] > 0.55 { 0.31 + (1. - o[0]) * 0.53 } else { 0.62 - o[0] * 0.13 };
    with(c, l, o, 0.8)
}
/// Shadows darken what is below them on dark pages too; only light ones have to change.
pub fn shadow(c: Rgba) -> Rgba {
    if light(c) > 0.55 { ground(c) } else { c }
}

/// A lighter version of a picture that is a dark drawing on nothing, such as an icon or a logo.
/// Everything else, above all photos, stays as it is.
pub fn picture(b: &Bitmap) -> Option<Arc<Bitmap>> {
    let n = b.px.len();
    if n == 0 || n > 512 * 512 {
        return None;
    }
    let (mut clear, mut solid, mut dark, mut bright) = (0, 0, 0, 0);
    for p in &b.px {
        let a = p >> 24;
        if a < 16 {
            clear += 1;
        } else if a > 128 {
            solid += 1;
            let q = [p >> 16 & 255, p >> 8 & 255, p & 255].map(|v| v * 255 / a);
            let (lo, hi) = (q.iter().min().unwrap(), q.iter().max().unwrap());
            // Black, grey and what is just as hard to see: navy, but not a strong red.
            dark += (*hi < 110 && hi - lo < 50 || q[0] * 2 + q[1] * 5 + q[2] < 45 * 8) as usize;
            bright += (*lo > 180) as usize;
        }
    }
    if clear * 6 < n || solid == 0 || dark * 2 < solid || bright * 12 > solid {
        return None;
    }
    let mut out = b.clone();
    let mut last = (0u32, 0u32);
    for p in out.px.iter_mut().filter(|p| **p >> 24 != 0) {
        if last.0 != *p {
            let a = (*p >> 24) as f32 / 255.;
            let ch = |s: u32| ((*p >> s & 255) as f32 / 255. / a).min(1.);
            last = (*p, ink(Rgba { r: ch(16), g: ch(8), b: ch(0), a }).premul());
        }
        *p = last.1;
    }
    Some(Arc::new(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tones() {
        let c = |v: u32| Rgba::u8((v >> 16) as u8, (v >> 8) as u8, v as u8, 1.);
        // Readable: text on each background, with every pair that was readable before.
        for (bg, fg) in [(0xffffff, 0x000000), (0xf6f8fa, 0x59636e), (0xffffff, 0x0969da), (0xffd700, 0x111111), (0x1f883d, 0xffffff), (0xddf4ff, 0x0550ae), (0x111111, 0xeeeeee)] {
            let d = light(ink(c(fg))) - light(ground(c(bg)));
            assert!(d > 0.33, "{bg:06x} {fg:06x}: {d}");
        }
        assert!(light(ground(c(0xffffff))) < light(ground(c(0xf0f0f0))));
        assert_eq!(ground(c(0x202020)), c(0x202020));
        assert_eq!(ink(c(0xffffff)), c(0xffffff));
        let (b, i) = (light(ground(c(0xffffff))), ink(c(0x0000ee)));
        assert!(i.b > i.r && light(line(c(0xd0d7de))) > b + 0.1);
        let mut icon = Bitmap::new(8, 8);
        icon.px[..32].fill(0xff10_1010);
        assert!(picture(&icon).unwrap().px[0] & 255 > 180);
        icon.px[..32].fill(0xff05_2962);
        assert!(picture(&icon).unwrap().px[0] & 255 > 180);
        icon.px[..32].fill(0xffff_0000);
        assert!(picture(&icon).is_none());
        icon.px.fill(0xff10_1010);
        assert!(picture(&icon).is_none());
    }
}
