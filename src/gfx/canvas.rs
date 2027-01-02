//! Anti-aliased software canvas over premultiplied ARGB pixels. It draws right away, or records
//! what it is told for later.
use super::damage::{self, mix};
use super::filter::*;
use super::font::GlyphBm;
use super::ink;
use super::list::*;
use super::path::{Path, Poly};
pub use super::row::{over, scale_px};
use super::row::{self, ceil, cov, floor};
use super::{Mat, Rect};
use crate::css::style::{Blend, FOp};
use crate::css::values::Rgba;
use crate::util::HashMap;
use super::px::Px;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Px,
    /// All pixels are known to be opaque.
    pub solid: bool,
}
impl Bitmap {
    pub fn new(w: i32, h: i32) -> Bitmap {
        let (w, h) = (w.max(0), h.max(0));
        Bitmap { w, h, px: vec![0; w as usize * h as usize].into(), solid: false }
    }
    /// A copy of what is in `r`, which may go beyond the edges.
    pub fn part(&self, r: &IRect) -> Bitmap {
        let mut out = Bitmap::new(r.w(), r.h());
        let i = r.and(&IRect { x0: 0, y0: 0, x1: self.w, y1: self.h }).or_empty();
        for y in i.y0..i.y1 {
            let (a, b, n) = ((y * self.w + i.x0) as usize, ((y - r.y0) * out.w + i.x0 - r.x0) as usize, i.w() as usize);
            out.px[b..b + n].copy_from_slice(&self.px[a..a + n]);
        }
        out.solid = self.solid && (i.w(), i.h()) == (r.w(), r.h());
        out
    }
    pub fn is_empty(&self) -> bool {
        self.px.is_empty()
    }
    #[inline]
    pub fn at(&self, x: i32, y: i32) -> u32 {
        self.px[(y * self.w + x) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}
impl IRect {
    pub fn w(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }
    pub fn h(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }
    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn and(&self, o: &IRect) -> IRect {
        IRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    pub fn or(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        IRect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    pub fn grow(&self, n: i32) -> IRect {
        IRect { x0: self.x0 - n, y0: self.y0 - n, x1: self.x1 + n, y1: self.y1 + n }
    }
    /// The same, but all empty rectangles are equal.
    pub fn or_empty(self) -> IRect {
        if self.is_empty() { IRect::default() } else { self }
    }
    /// Outwards to a grid of 16 pixels.
    pub fn snap(&self) -> IRect {
        IRect { x0: self.x0 & !15, y0: self.y0 & !15, x1: (self.x1 + 15) & !15, y1: (self.y1 + 15) & !15 }
    }
    /// Smallest pixel rectangle covering `r`.
    pub fn outer(r: &Rect) -> IRect {
        let c = |v: f32| v.clamp(-1e6, 1e6);
        IRect { x0: floor(c(r.x + 1e-3)), y0: floor(c(r.y + 1e-3)), x1: ceil(c(r.right() - 1e-3)), y1: ceil(c(r.bottom() - 1e-3)) }
    }
    pub fn shift(&self, x: i32, y: i32) -> IRect {
        IRect { x0: self.x0 + x, y0: self.y0 + y, x1: self.x1 + x, y1: self.y1 + y }
    }
    /// What is left without `o`, in up to four pieces.
    pub fn minus(&self, o: &IRect) -> [IRect; 4] {
        let i = self.and(o);
        if i.is_empty() {
            return [*self, IRect::default(), IRect::default(), IRect::default()];
        }
        [IRect { y1: i.y0, ..*self }, IRect { y0: i.y1, ..*self }, IRect { y0: i.y0, y1: i.y1, x1: i.x0, ..*self }, IRect { y0: i.y0, y1: i.y1, x0: i.x1, ..*self }]
    }
}

/// 8-bit coverage over a pixel rectangle.
#[derive(Clone, Debug)]
pub struct Mask {
    pub r: IRect,
    pub a: Vec<u8>,
    /// Rows known to be covered completely.
    pub solid: (i32, i32),
}
impl Mask {
    pub fn new(r: IRect, a: Vec<u8>) -> Mask {
        Mask { r, a, solid: (0, 0) }
    }
    #[inline]
    pub fn row(&self, y: i32) -> &[u8] {
        let w = self.r.w() as usize;
        let o = (y - self.r.y0) as usize * w;
        &self.a[o..o + w]
    }
    fn row_mut(&mut self, y: i32) -> &mut [u8] {
        let w = self.r.w() as usize;
        let o = (y - self.r.y0) as usize * w;
        &mut self.a[o..o + w]
    }
    /// Replaces the area `r` by what is in `k`; the rest of it is not covered.
    pub fn put(&mut self, r: &IRect, k: Option<&Mask>) {
        let r = r.and(&self.r);
        let i = k.map_or(IRect::default(), |k| k.r.and(&r).or_empty());
        for y in r.y0..r.y1 {
            let x0 = self.r.x0;
            let row = &mut self.row_mut(y)[(r.x0 - x0) as usize..(r.x1 - x0) as usize];
            row.fill(0);
            if let Some(k) = k.filter(|_| y >= i.y0 && y < i.y1) {
                row[(i.x0 - r.x0) as usize..(i.x1 - r.x0) as usize].copy_from_slice(&k.row(y)[(i.x0 - k.r.x0) as usize..(i.x1 - k.r.x0) as usize]);
            }
        }
    }
    /// Multiplies by a mask of the same area.
    pub fn intersect(&mut self, o: &Mask) {
        for y in self.r.y0..self.r.y1 {
            if y < o.solid.0 || y >= o.solid.1 {
                row::cover_cover(self.row_mut(y), o.row(y));
            }
        }
        self.solid = (self.solid.0.max(o.solid.0), self.solid.1.min(o.solid.1));
    }
}

#[derive(Clone)]
pub enum Paint {
    Solid(u32),
    Grad(Arc<GradPaint>),
    /// `alpha` of 256 parts of the picture show.
    Image { bm: Arc<Bitmap>, inv: Mat, repeat: (bool, bool), smooth: bool, alpha: u32 },
}

#[derive(Clone)]
pub struct GradPaint {
    kind: GradShape,
    inv: Mat,
    lut: Arc<[u32]>,
    /// Describes the colours.
    key: u64,
    repeat: bool,
}
#[derive(Clone, Copy)]
pub enum GradShape {
    /// Gradient line from p0 along (dx, dy)/len².
    Linear { x0: f32, y0: f32, dx: f32, dy: f32 },
    /// Unit circle after `inv`. `r0` is the inner radius fraction.
    Radial { r0: f32 },
    /// From a circle at `x`, `y` with the radius `r` to one displaced by `dx`, `dy` and larger by `dr`.
    Cone { x: f32, y: f32, r: f32, dx: f32, dy: f32, dr: f32 },
    /// Angle around the origin after `inv`, starting upwards. The colours begin at `from` of a
    /// turn, and there are `n` times as many of them as fit in one.
    Conic { from: f32, n: f32 },
}

impl GradShape {
    /// Between two circles (x, y, radius), going on for `far` times their distance; with its matrix.
    pub fn circles(a: (f32, f32, f32), b: (f32, f32, f32), far: f32) -> (GradShape, Mat) {
        let (dx, dy, dr) = ((b.0 - a.0) * far, (b.1 - a.1) * far, (b.2 - a.2) * far);
        if dx == 0. && dy == 0. && dr > 0. {
            let r = a.2 + dr;
            return (GradShape::Radial { r0: (a.2 / r).min(0.999) }, Mat([r, 0., 0., r, a.0, a.1]));
        }
        (GradShape::Cone { x: a.0, y: a.1, r: a.2, dx, dy, dr }, Mat::ID)
    }
}

/// Drawings and canvases mix the colours of a gradient apart from their transparency, unlike CSS.
pub fn apart(stops: &[(f32, Rgba)]) -> Vec<(f32, Rgba)> {
    let mut out: Vec<(f32, Rgba)> = vec![];
    for &(at, c) in stops {
        if let Some(&(was, b)) = out.last().filter(|l| l.1.a != c.a && at > l.0) {
            out.extend((1..16).map(|i| {
                let f = |a: f32, b: f32| a + (b - a) * i as f32 / 16.;
                (f(was, at), Rgba { r: f(b.r, c.r), g: f(b.g, c.g), b: f(b.b, c.b), a: f(b.a, c.a) })
            }));
        }
        out.push((at, c));
    }
    out
}

impl GradPaint {
    pub fn new(kind: GradShape, inv: Mat, stops: &[(f32, Rgba)], repeat: bool) -> GradPaint {
        thread_local!(static LUTS: std::cell::RefCell<Vec<(u64, Arc<[u32]>)>> = const { std::cell::RefCell::new(vec![]) });
        let key = stops.iter().fold(stops.len() as u64, |h, (at, c)| damage::floats(h, &[*at, c.r, c.g, c.b, c.a]));
        let lut = LUTS.with_borrow_mut(|v| {
            let at = v.iter().position(|l| l.0 == key);
            let l = at.map_or_else(|| (key, gradient_lut(stops).into()), |i| v.remove(i));
            v.truncate(31);
            v.insert(0, l.clone());
            l.1
        });
        GradPaint { kind, inv, lut, key, repeat }
    }
}

fn gradient_lut(stops: &[(f32, Rgba)]) -> Vec<u32> {
    const N: usize = 512;
    let mut out = Vec::with_capacity(N + 1);
    let mut k = 0;
    for i in 0..=N {
        let t = i as f32 / N as f32;
        while k + 1 < stops.len() && stops[k + 1].0 <= t {
            k += 1;
        }
        let c = if t < stops[0].0 {
            stops[0].1
        } else if k + 1 >= stops.len() {
            stops[stops.len() - 1].1
        } else {
            let (a, b) = (stops[k], stops[k + 1]);
            a.1.lerp(b.1, ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0., 1.))
        };
        out.push(c.premul());
    }
    out
}

/// One row of a paint.
pub enum Src<'a> {
    Color(u32),
    Px(&'a [u32]),
    /// Opaque pixels.
    Solid(&'a [u32]),
}
/// Produces the rows of a paint for a rectangle.
pub struct Rows<'a> {
    p: &'a Paint,
    r: IRect,
    buf: Vec<u32>,
    tmp: Vec<u32>,
    how: How,
}
enum How {
    /// The first position in a gradient, and its change per row.
    Column(f32, f32),
    /// All rows are the same and in `buf`.
    Same,
    /// The picture's own rows, displaced by this much.
    Direct(i32, i32),
    Each,
    None,
}

impl Paint {
    pub fn color(c: Rgba) -> Paint {
        Paint::Solid(c.premul())
    }
    /// Whether every pixel in `r` becomes opaque.
    pub fn solid(&self, r: &IRect) -> bool {
        match self {
            Paint::Solid(c) => c >> 24 == 255,
            Paint::Grad(_) => false,
            Paint::Image { bm, inv, alpha, .. } => bm.solid && *alpha == 256 && inv.0[..4] == [1., 0., 0., 1.] && {
                let s = r.shift(inv.0[4] as i32, inv.0[5] as i32);
                inv.0[4].fract() == 0. && inv.0[5].fract() == 0. && s.and(&IRect { x0: 0, y0: 0, x1: bm.w, y1: bm.h }) == s
            },
        }
    }
    /// The same for a canvas on which `m` leads back to this one, if nothing gets lost there.
    pub fn seen(&self, m: &Mat) -> Option<Paint> {
        match self {
            Paint::Solid(c) => Some(Paint::Solid(*c)),
            Paint::Grad(g) if !g.repeat => Some(Paint::Grad(Arc::new(GradPaint { inv: g.inv.mul(m), ..(**g).clone() }))),
            _ => None,
        }
    }
    /// Describes the paint as seen from a point.
    pub fn hash(&self, at: (i32, i32)) -> u64 {
        // Positions count to a fraction of a pixel, so that rounding does not matter.
        let place = |h: u64, m: &Mat| {
            let k = m.0[..4].iter().fold(1e-9f32, |a, v| a.max(v.abs()));
            let (u, v) = m.apply(at.0 as f32, at.1 as f32);
            mix(damage::floats(h, &m.0[..4]), damage::point(((u / k * 64.).round() as i32, (v / k * 64.).round() as i32)))
        };
        match self {
            Paint::Solid(c) => mix(1, *c as u64),
            Paint::Grad(g) => {
                let h = mix(mix(2, g.key), g.repeat as u64);
                let h = match g.kind {
                    GradShape::Linear { x0, y0, dx, dy } => damage::floats(h, &[x0, y0, dx, dy]),
                    GradShape::Radial { r0 } => damage::floats(h, &[r0]),
                    GradShape::Cone { x, y, r, dx, dy, dr } => damage::floats(h, &[x, y, r, dx, dy, dr]),
                    GradShape::Conic { from, n } => damage::floats(h, &[from, n]),
                };
                place(h, &g.inv)
            }
            Paint::Image { bm, inv, repeat, smooth, alpha } => {
                let h = mix(mix(3, Arc::as_ptr(bm) as u64), (bm.w as u64) << 32 | bm.h as u64);
                // An address can be used again, so a few pixels are looked at as well.
                let h = bm.px.iter().step_by((bm.px.len() / 61).max(1)).fold(h, |h, p| mix(h, *p as u64));
                place(mix(h, repeat.0 as u64 | (repeat.1 as u64) << 1 | (*smooth as u64) << 2 | (*alpha as u64) << 3), inv)
            }
        }
    }
    pub fn rows(&self, r: &IRect) -> Rows<'_> {
        let mut o = Rows { p: self, r: *r, buf: vec![], tmp: vec![], how: How::Each };
        match self {
            Paint::Solid(_) => {}
            Paint::Grad(g) => {
                if let (GradShape::Linear { x0, y0, dx, dy }, false) = (&g.kind, g.repeat) {
                    let m = &g.inv.0;
                    let (px, py) = g.inv.apply(r.x0 as f32 + 0.5, r.y0 as f32 + 0.5);
                    let (t, dt, down) = ((px - x0) * dx + (py - y0) * dy, m[0] * dx + m[1] * dy, m[2] * dx + m[3] * dy);
                    if dt.abs() * r.w() as f32 * 512. < 0.01 {
                        o.how = How::Column(t, down);
                    } else if down.abs() * r.h() as f32 * 512. < 0.01 {
                        o.buf = vec![0; r.w() as usize];
                        g.row(r.x0, r.y0, &mut o.buf);
                        o.how = How::Same;
                    }
                }
            }
            Paint::Image { bm, inv, repeat, alpha, .. } => {
                let m = &inv.0;
                if bm.px.is_empty() {
                    o.how = How::None;
                } else if m[..4] == [1., 0., 0., 1.] && m[4].fract() == 0. && m[5].fract() == 0. && *alpha == 256 && *repeat == (false, false) {
                    let d = (m[4] as i32, m[5] as i32);
                    let all = IRect { x0: 0, y0: 0, x1: bm.w, y1: bm.h };
                    let s = r.shift(d.0, d.1);
                    if s.and(&all) == s {
                        o.how = How::Direct(d.0, d.1);
                    }
                }
            }
        }
        if matches!(o.how, How::Each) && !matches!(self, Paint::Solid(_)) {
            o.buf = vec![0; r.w() as usize];
        }
        o
    }
}

impl Rows<'_> {
    pub fn at(&mut self, y: i32) -> Src<'_> {
        match (self.p, &self.how) {
            (Paint::Solid(c), _) => return Src::Color(*c),
            (Paint::Grad(g), How::Column(t, d)) => return Src::Color(g.lut[((t + (y - self.r.y0) as f32 * d).clamp(0., 1.) * (g.lut.len() - 1) as f32 + 0.5) as usize]),
            (Paint::Image { bm, .. }, How::Direct(dx, dy)) => {
                let o = ((y + dy) * bm.w + self.r.x0 + dx) as usize;
                let px = &bm.px[o..o + self.r.w() as usize];
                return if bm.solid { Src::Solid(px) } else { Src::Px(px) };
            }
            (_, How::None) => return Src::Color(0),
            (_, How::Same) => {}
            (Paint::Grad(g), _) => g.row(self.r.x0, y, &mut self.buf),
            (Paint::Image { bm, inv, repeat, smooth, alpha }, _) => {
                image_row(bm, inv, *repeat, *smooth, (self.r.x0, y), &mut self.buf, &mut self.tmp);
                if *alpha < 256 {
                    row::scale(&mut self.buf, *alpha);
                }
            }
        }
        Src::Px(&self.buf)
    }
}

impl GradPaint {
    fn row(&self, x: i32, y: i32, out: &mut [u32]) {
        let m = &self.inv.0;
        let (px, py) = self.inv.apply(x as f32 + 0.5, y as f32 + 0.5);
        let n = (self.lut.len() - 1) as f32;
        match self.kind {
            GradShape::Linear { x0, y0, dx, dy } if !self.repeat => row::ramp(out, (px - x0) * dx + (py - y0) * dy, m[0] * dx + m[1] * dy, n),
            GradShape::Radial { r0 } if !self.repeat => row::ramp_radial(out, (px, py), (m[0], m[1]), r0, n),
            GradShape::Cone { x, y, r, dx, dy, dr } => {
                let a = dx * dx + dy * dy - dr * dr;
                for (i, o) in out.iter_mut().enumerate() {
                    let (px, py) = (px + i as f32 * m[0] - x, py + i as f32 * m[1] - y);
                    // The largest circle that goes through the point and has a radius.
                    let (b, c) = (px * dx + py * dy + r * dr, px * px + py * py - r * r);
                    let root = (b * b - a * c).sqrt();
                    let two = if a.abs() < 1e-6 { [c / (2. * b); 2] } else { [(b + root) / a, (b - root) / a] };
                    let t = two.into_iter().filter(|t| r + t * dr >= 0.).fold(f32::NAN, f32::max);
                    let u = if self.repeat { t - floor(t) as f32 } else { t.clamp(0., 1.) };
                    *o = if t.is_nan() { 0 } else { self.lut[(u * n + 0.5) as usize] };
                }
                return;
            }
            _ => {
                for (i, o) in out.iter_mut().enumerate() {
                    let (px, py) = (px + i as f32 * m[0], py + i as f32 * m[1]);
                    let t = match self.kind {
                        GradShape::Linear { x0, y0, dx, dy } => (px - x0) * dx + (py - y0) * dy,
                        GradShape::Radial { r0 } => ((px * px + py * py).sqrt() - r0) / (1. - r0),
                        GradShape::Conic { from, n } => {
                            let t = px.atan2(-py) / std::f32::consts::TAU + 1.;
                            (t - floor(t) as f32 - from) * n
                        }
                        GradShape::Cone { .. } => 0.,
                    };
                    let t = if self.repeat { t - floor(t) as f32 } else { t.clamp(0., 1.) };
                    *o = (t * n + 0.5) as i32 as u32;
                }
            }
        }
        for o in out {
            *o = self.lut[(*o as usize).min(self.lut.len() - 1)];
        }
    }
}

/// A row of a picture seen through a matrix.
fn image_row(bm: &Bitmap, inv: &Mat, repeat: (bool, bool), smooth: bool, at: (i32, i32), out: &mut [u32], tmp: &mut Vec<u32>) {
    let m = &inv.0;
    let (w, h) = (bm.w, bm.h);
    let (u, v) = inv.apply(at.0 as f32 + 0.5, at.1 as f32 + 0.5);
    let line = |y: i32| &bm.px[(y * w) as usize..][..w as usize];
    let fx = |i: i32| if repeat.0 { i.rem_euclid(w) } else { i.clamp(0, w - 1) };
    let fy = |i: i32| if repeat.1 { i.rem_euclid(h) } else { i.clamp(0, h - 1) };
    // Positions along the row, in 65536ths of a pixel.
    let fixed = |v: f32| (v as f64 * 65536.) as i64;
    let end = (w as i64) << 16;
    if m[1] == 0. && m[0] > 0. {
        if !repeat.1 && (v < 0. || v >= h as f32) {
            return out.fill(0);
        }
        let whole = |v: f32| (v - 0.5 - (v - 0.5).round()).abs() < 1e-3;
        if m[0] == 1. && whole(u) && whole(v) {
            let src = line(fy(floor(v)));
            let (n, x) = (out.len() as i32, floor(u));
            if repeat.0 {
                let (mut i, mut s) = (0, x.rem_euclid(w) as usize);
                while i < out.len() {
                    let k = (w as usize - s).min(out.len() - i);
                    out[i..i + k].copy_from_slice(&src[s..s + k]);
                    (i, s) = (i + k, 0);
                }
                return;
            }
            let (a, b) = ((-x).clamp(0, n), (w - x).clamp(0, n));
            out[..a as usize].fill(0);
            out[b.max(a) as usize..].fill(0);
            if a < b {
                out[a as usize..b as usize].copy_from_slice(&src[(a + x) as usize..(b + x) as usize]);
            }
            return;
        }
        let (step, mut p) = (fixed(m[0]), fixed(u));
        if !smooth {
            let src = line(fy(floor(v)));
            for o in out {
                *o = if repeat.0 || p >= 0 && p < end { src[fx((p >> 16) as i32) as usize] } else { 0 };
                p += step;
            }
            return;
        }
        // Mixes the two source rows once, then only steps along x.
        let y0 = floor(v - 0.5);
        let ty = ((v - 0.5 - y0 as f32) * 256.) as u32;
        let (over, under) = (line(fy(y0)), line(fy(y0 + 1)));
        if repeat.0 {
            tmp.resize(w as usize + 1, 0);
            row::mix(&mut tmp[..w as usize], over, under, ty);
            tmp[w as usize] = tmp[0];
            // One copy of the picture after the other.
            let mut out = out;
            while !out.is_empty() {
                let f = (p - 32768).rem_euclid(end);
                let n = ((end - f + step - 1) / step.max(1)).clamp(1, out.len() as i64);
                let (a, b) = std::mem::take(&mut out).split_at_mut(n as usize);
                row::stretch(a, tmp, f, step);
                (out, p) = (b, p + n * step);
            }
            return;
        }
        // The part of the row that shows the picture.
        let n = out.len() as i64;
        let first = |to: i64| ((to - p + step - 1).max(0) / step.max(1)).min(n);
        let (a, b) = (first(0), first(end));
        out[..a as usize].fill(0);
        out[b as usize..].fill(0);
        if a == b {
            return;
        }
        let f = p + a * step - 32768;
        let (i0, i1) = (f >> 16, (p + (b - 1) * step - 32768 >> 16) + 1);
        // Clamped at the edges, so that scaled pictures keep crisp borders.
        let (lo, hi) = (i0.max(0), i1.min(w as i64 - 1));
        tmp.resize((i1 - i0 + 1) as usize, 0);
        row::mix(&mut tmp[(lo - i0) as usize..=(hi - i0) as usize], &over[lo as usize..=hi as usize], &under[lo as usize..=hi as usize], ty);
        if i0 < lo {
            tmp[0] = tmp[1];
        }
        if i1 > hi {
            tmp[(i1 - i0) as usize] = tmp[(hi - i0) as usize];
        }
        row::stretch(&mut out[a as usize..b as usize], tmp, f - (i0 << 16), step);
        return;
    }
    let (mut u, mut v) = (fixed(u), fixed(v));
    let (du, dv) = (fixed(m[0]), fixed(m[1]));
    let down = (h as i64) << 16;
    for o in out {
        // Clamped at the edges, so that scaled pictures keep crisp borders.
        *o = if !((repeat.0 || u >= 0 && u < end) && (repeat.1 || v >= 0 && v < down)) {
            0
        } else if !smooth {
            bm.at(fx((u >> 16) as i32), fy((v >> 16) as i32))
        } else {
            let (fu, fv) = (u - 32768, v - 32768);
            let (iu, iv) = ((fu >> 16) as i32, (fv >> 16) as i32);
            let (tx, ty) = ((fu >> 8 & 255) as u32, (fv >> 8 & 255) as u32);
            let (x0, x1, y0, y1) = (fx(iu), fx(iu + 1), fy(iv), fy(iv + 1));
            row::mix_px(row::mix_px(bm.at(x0, y0), bm.at(x1, y0), tx), row::mix_px(bm.at(x0, y1), bm.at(x1, y1), tx), ty)
        };
        u += du;
        v += dv;
    }
}

/// Exact-area coverage of polygons, clipped to `clip`.
pub fn rasterize(polys: &[Poly], evenodd: bool, clip: &IRect) -> Option<Mask> {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (p, _) in polys {
        for &(x, y) in p {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x0 > x1 {
        return None;
    }
    let r = IRect::outer(&Rect::new(x0, y0, x1 - x0, y1 - y0)).and(clip);
    if r.is_empty() {
        return None;
    }
    let (w, h) = (r.w() as usize, r.h() as usize);
    let mut acc = vec![0f32; (w + 2) * h];
    let stride = w + 2;
    let (ox, oy) = (r.x0 as f32, r.y0 as f32);
    for (p, _) in polys {
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            line(&mut acc, stride, w as f32, h as f32, (a.0 - ox, a.1 - oy), (b.0 - ox, b.1 - oy));
        }
    }
    let mut a = vec![0u8; w * h];
    for y in 0..h {
        let mut s = 0f32;
        let row = &acc[y * stride..y * stride + w];
        for (o, v) in a[y * w..(y + 1) * w].iter_mut().zip(row) {
            s += v;
            let c = s.abs();
            let c = if evenodd { 1. - (1. - (c - 2. * (c * 0.5) as i32 as f32)).abs() } else { c.min(1.) };
            *o = (c * 255. + 0.5) as i32 as u8;
        }
    }
    Some(Mask::new(r, a))
}

/// Adds the signed area contribution of one edge (after font-rs).
fn line(acc: &mut [f32], stride: usize, w: f32, h: f32, p0: (f32, f32), p1: (f32, f32)) {
    if p0.1 == p1.1 {
        return;
    }
    let (dir, p0, p1) = if p0.1 < p1.1 { (1., p0, p1) } else { (-1., p1, p0) };
    if p1.1 <= 0. || p0.1 >= h {
        return;
    }
    let dxdy = (p1.0 - p0.0) / (p1.1 - p0.1);
    let mut x = p0.0;
    if p0.1 < 0. {
        x -= p0.1 * dxdy;
    }
    let yend = p1.1.min(h);
    for y in p0.1.max(0.) as usize..ceil(yend) as usize {
        let base = y * stride;
        let dy = ((y + 1) as f32).min(yend) - (y as f32).max(p0.1);
        let xnext = x + dxdy * dy;
        let d = dy * dir;
        let (xa, xb) = if x < xnext { (x, xnext) } else { (xnext, x) };
        x = xnext;
        if xb <= 0. {
            acc[base] += d;
            continue;
        }
        if xa >= w {
            continue;
        }
        // What lies to the left still counts for the whole row, what lies to the right does not.
        let (mut xa, mut xb, mut d) = (xa, xb, d);
        if xa < 0. {
            let part = d * -xa / (xb - xa);
            acc[base] += part;
            (xa, d) = (0., d - part);
        }
        if xb > w {
            (xb, d) = (w, d * (w - xa) / (xb - xa));
        }
        let x0i = xa as usize;
        let x0f = x0i as f32;
        let x1i = ceil(xb) as usize;
        if x1i <= x0i + 1 {
            let xm = 0.5 * (xa + xb) - x0f;
            acc[base + x0i] += d - d * xm;
            acc[base + x0i + 1] += d * xm;
        } else {
            let s = 1. / (xb - xa);
            let x0r = xa - x0f;
            let a0 = 0.5 * s * (1. - x0r) * (1. - x0r);
            let x1f = xb - x1i as f32 + 1.;
            let am = 0.5 * s * x1f * x1f;
            acc[base + x0i] += d * a0;
            if x1i == x0i + 2 {
                acc[base + x0i + 1] += d * (1. - a0 - am);
            } else {
                let a1 = s * (1.5 - x0r);
                acc[base + x0i + 1] += d * (a1 - a0);
                for xi in x0i + 2..x1i - 1 {
                    acc[base + xi] += d * s;
                }
                let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                acc[base + x1i - 1] += d * (1. - a2 - am);
            }
            acc[base + x1i] += d * am;
        }
    }
}

struct Layer {
    bm: Bitmap,
    org: (i32, i32),
}

/// Shapes of pictures within the page, with a mark for those in use: by what they were read from,
/// and as they were drawn.
#[derive(Default)]
pub struct Figures {
    pub paths: HashMap<u64, (Arc<Figure>, bool)>,
    polys: HashMap<u64, ((Polys, IRect), bool)>,
}
impl Figures {
    /// Forgets those that the last frame did not need.
    pub fn trim(&mut self) {
        self.paths.retain(|_, f| std::mem::take(&mut f.1));
        self.polys.retain(|_, f| std::mem::take(&mut f.1));
    }
}
pub struct Figure {
    pub path: Path,
    pub key: u64,
    bounds: std::sync::OnceLock<Rect>,
}
impl Figure {
    pub fn new(path: Path, key: u64) -> Figure {
        Figure { path, key, bounds: Default::default() }
    }
    pub fn bounds(&self) -> Rect {
        *self.bounds.get_or_init(|| self.path.bounds())
    }
}

/// Blurred masks of box shadows, with a mark for those in use.
pub type Shadows = HashMap<u64, (Arc<Mask>, bool)>;

pub struct Canvas {
    pub bm: Bitmap,
    /// Device position of `bm`'s top-left pixel (non-zero inside layers).
    pub org: (i32, i32),
    pub m: Mat,
    pub clip: Clip,
    saved: Vec<(Mat, Clip)>,
    layers: Vec<Layer>,
    /// Worth keeping between frames.
    pub shadows: Shadows,
    pub figures: Figures,
    /// Set when operations are recorded instead of drawn.
    pub rec: Option<Rec>,
    /// Coverage of clips that were used last.
    masks: Vec<(Arc<Shape>, Arc<Mask>)>,
    pub kept: Arc<Kept>,
    /// Colours are being turned into those of a dark page, see `tone`.
    pub dark: bool,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Canvas {
        Canvas::part(IRect { x0: 0, y0: 0, x1: w, y1: h }, 0)
    }
    /// A canvas for the part `r` of a larger one, filled with a colour.
    pub fn part(r: IRect, base: u32) -> Canvas {
        Canvas::part_in(vec![], r, base)
    }
    /// The same in memory that is there already.
    pub fn part_in(mut px: Vec<u32>, r: IRect, base: u32) -> Canvas {
        px.clear();
        px.resize(r.w() as usize * r.h() as usize, base);
        let bm = Bitmap { w: r.w(), h: r.h(), px: px.into(), solid: false };
        Canvas { bm, org: (r.x0, r.y0), m: Mat::ID, clip: Clip::rect(r), saved: vec![], layers: vec![], shadows: HashMap::default(), figures: Figures::default(), rec: None, masks: vec![], kept: Arc::default(), dark: false }
    }
    /// A canvas that only notes what is drawn.
    pub fn recorder(w: i32, h: i32) -> Canvas {
        let mut c = Canvas::new(0, 0);
        c.clip.r = IRect { x0: 0, y0: 0, x1: w, y1: h };
        c.rec = Some(Rec { open: vec![vec![]], ..Rec::default() });
        c
    }

    pub fn save(&mut self) {
        self.saved.push((self.m, self.clip.clone()));
    }
    pub fn restore(&mut self) {
        if let Some((m, c)) = self.saved.pop() {
            (self.m, self.clip) = (m, c);
        }
    }
    pub fn translate(&mut self, x: f32, y: f32) {
        self.m = self.m.mul(&Mat::translate(x, y));
    }
    /// Whether anything inside `r` (user space) could be visible.
    pub fn visible(&self, r: &Rect) -> bool {
        !IRect::outer(&self.m.map_rect(r)).and(&self.clip.r).is_empty()
    }
    /// Notes that what is drawn next, inside the clip, moves with a scroll position.
    pub fn scrolls(&mut self, id: u32, x: f32, y: f32) {
        let (m, r) = (&self.m.0, self.clip.r);
        let at = (m[0] * x + m[2] * y, m[1] * x + m[3] * y);
        if let Some(rec) = self.rec.as_mut().filter(|r| r.open.len() == 1 && !r.scrolls.iter().any(|s| s.id == id)) {
            rec.scrolls.push(Scroll { id, r, at });
        }
    }

    // ---- clips ----

    /// Nearest pixels of a box.
    fn near(&self, r: &Rect) -> IRect {
        let d = self.m.map_rect(r);
        let n = |v: f32| floor(v.clamp(-1e6, 1e6) + 0.5);
        IRect { x0: n(d.x), y0: n(d.y), x1: n(d.right()), y1: n(d.bottom()) }
    }
    /// A rounded box with its edges moved to whole pixels, if that is possible.
    fn round(&self, r: &Rect, rad: &[(f32, f32); 4]) -> Option<Round> {
        let (sx, sy) = (self.m.0[0], self.m.0[3]);
        let q = Round { r: self.near(r), rad: rad.map(|r| if r.0 <= 0. || r.1 <= 0. { (0., 0.) } else { (r.0 * sx, r.1 * sy) }) };
        (self.m.axis_aligned() && q.r.w() > 2 && q.r.h() > 2).then_some(q)
    }
    fn path(r: &Rect, rad: &[(f32, f32); 4]) -> Path {
        let mut p = Path::new();
        if square(rad) {
            p.rect(r.x, r.y, r.w, r.h);
        } else {
            p.rrect(r.x, r.y, r.w, r.h, *rad);
        }
        p
    }
    pub fn clip_rect(&mut self, r: &Rect) {
        if self.m.axis_aligned() {
            self.clip.r = self.clip.r.and(&self.near(r));
        } else {
            self.clip_path(&Self::path(r, &[(0., 0.); 4]), false);
        }
    }
    pub fn clip_rrect(&mut self, r: &Rect, rad: [(f32, f32); 4]) {
        if square(&rad) {
            return self.clip_rect(r);
        }
        match self.round(r, &rad) {
            Some(q) => self.clip_shape(q.r, Outline::Round(q)),
            None => self.clip_path(&Self::path(r, &rad), false),
        }
    }
    pub fn clip_path(&mut self, p: &Path, evenodd: bool) {
        let polys = p.flatten(&self.m);
        self.clip_shape(bounds(&polys), Outline::Polys(polys, evenodd));
    }
    fn clip_shape(&mut self, r: IRect, k: Outline) {
        self.clip.r = self.clip.r.and(&r).or_empty();
        self.clip.shape = Some(Arc::new(Shape::new(k, self.clip.shape.take())));
    }
    /// Coverage of `r`, which lies inside the clip, or `None` if all of it is covered.
    fn mask(&mut self, r: &IRect) -> Option<Arc<Mask>> {
        let s = self.clip.cutting(r)?.clone();
        let holds = |m: &Mask| m.r.and(r) == *r;
        if let Some(m) = self.masks.iter().find(|(k, m)| Arc::ptr_eq(k, &s) && holds(m)) {
            return Some(m.1.clone());
        }
        // Something small is hardly alone, so the mask is made for its surroundings as well.
        let all = self.clip.r.and(&self.top());
        let m = Arc::new(s.cover(&r.grow(32).and(&all)));
        if self.masks.len() >= 4 {
            self.masks.remove(0);
        }
        self.masks.push((s, m.clone()));
        Some(m)
    }

    // ---- drawing ----

    fn emit(&mut self, full: IRect, k: Kind) {
        let r = full.and(&self.clip.r);
        if r.is_empty() {
            return;
        }
        let Some(rec) = &mut self.rec else { return self.exec(&k, &r) };
        let clip = Clip { r: self.clip.r, shape: self.clip.cutting(&r).cloned() };
        let at = (full.x0, full.y0);
        let h = mix(k.hash(at), clip.hash(&r, at));
        rec.open.last_mut().unwrap().push(Op { full, r, clip, h, k });
    }

    /// Draws an operation where it is visible.
    pub fn exec(&mut self, k: &Kind, vis: &IRect) {
        let vis = vis.and(&self.top());
        if vis.is_empty() {
            return;
        }
        match k {
            Kind::Fill(p) => self.fill(&vis, None, p),
            Kind::Round(q, p) => {
                let c = q.corners();
                self.boxed(&vis, &q.r, c, &|| q.polys(), false, p);
            }
            Kind::Ring(q, p) => {
                let (o, i) = (q[0].corners(), q[1].corners());
                let (a, b) = (&q[0].r, &q[1].r);
                // Each corner reaches as far as the outer or the inner curve does.
                let c = [
                    IRect { x1: o[0].x1.max(i[0].x1), y1: o[0].y1.max(i[0].y1), ..*a },
                    IRect { x0: o[1].x0.min(i[1].x0), y1: o[1].y1.max(i[1].y1), ..*a },
                    IRect { x0: o[2].x0.min(i[2].x0), y0: o[2].y0.min(i[2].y0), ..*a },
                    IRect { x1: o[3].x1.max(i[3].x1), y0: o[3].y0.min(i[3].y0), ..*a },
                ];
                let polys = || without_hole(q[0].polys(), q[1].polys());
                if c[0].x1 > c[1].x0 || c[3].x1 > c[2].x0 || c[0].y1 > c[3].y0 || c[1].y1 > c[2].y0 {
                    return self.cover(&polys(), false, &vis, p);
                }
                for e in [
                    IRect { x0: c[0].x1, x1: c[1].x0, y0: a.y0, y1: b.y0 },
                    IRect { x0: c[3].x1, x1: c[2].x0, y0: b.y1, y1: a.y1 },
                    IRect { x0: a.x0, x1: b.x0, y0: c[0].y1, y1: c[3].y0 },
                    IRect { x0: b.x1, x1: a.x1, y0: c[1].y1, y1: c[2].y0 },
                ] {
                    self.fill(&e.and(&vis), None, p);
                }
                let hit: Vec<IRect> = c.iter().map(|c| c.and(&vis)).filter(|c| !c.is_empty()).collect();
                if !hit.is_empty() {
                    let v = polys();
                    hit.iter().for_each(|c| self.cover(&v, false, c, p));
                }
            }
            Kind::Polys(q, p) => {
                if let Some(k) = rasterize(&q.v, q.even, &vis.shift(-q.at.0, -q.at.1)) {
                    self.fill(&k.r.shift(q.at.0, q.at.1), Some((&k, q.at)), p);
                }
            }
            Kind::Glyphs(v, _, p) => {
                let clip = self.mask(&vis);
                // What is not of one colour is taken for grey.
                let own = if let Paint::Solid(c) = p { *c } else { 0xff80_8080 };
                let rgb = [16, 8, 0].map(|i| ((own >> i & 255) * 255 / (own >> 24).max(1)).min(255) as u8);
                let (all, each) = (ink::table(ink::light(rgb)), rgb.map(ink::table));
                for (g, x, y) in v {
                    match &**g {
                        GlyphBm::Mask(m) => self.fill_at(&m.r.shift(*x, *y).and(&vis), Some((m, (*x, *y))), p, clip.as_deref(), Some(all)),
                        GlyphBm::Fine(r, a) => match p {
                            Paint::Solid(c) => self.stripes(&r.shift(*x, *y), a, &vis, *c, clip.as_deref(), (all, each)),
                            _ => {
                                let m = Mask::new(*r, a.chunks(3).map(|a| (a.iter().map(|a| *a as u32).sum::<u32>() / 3) as u8).collect());
                                self.fill_at(&r.shift(*x, *y).and(&vis), Some((&m, (*x, *y))), p, clip.as_deref(), Some(all));
                            }
                        },
                        GlyphBm::Color(b, l, t) => {
                            let (x, y) = (x + l, y + t);
                            let p = Paint::Image { bm: b.clone(), inv: Mat::translate(-x as f32, -y as f32), repeat: (false, false), smooth: false, alpha: 256 };
                            self.fill_at(&IRect { x0: x, y0: y, x1: x + b.w, y1: y + b.h }.and(&vis), None, &p, clip.as_deref(), None);
                        }
                        GlyphBm::Empty => {}
                    }
                }
            }
            Kind::Shade(s) => self.shade(s, &vis),
            Kind::Group(g) => self.group(g, &vis),
            Kind::Back(b) => self.back(b, &vis),
            Kind::Mask(v, by) => {
                let clip = self.clip.clone();
                self.open(&self.top());
                self.play(v);
                let (m, _) = self.close();
                self.clip = clip;
                self.multiply(&m, *by);
            }
        }
    }

    /// Fills a box whose corners `c` need coverage, while the rest of it is plain.
    fn boxed(&mut self, vis: &IRect, r: &IRect, c: [IRect; 4], polys: &dyn Fn() -> Vec<Poly>, evenodd: bool, p: &Paint) {
        let (top, bot) = (c[0].y1.max(c[1].y1), c[2].y0.min(c[3].y0));
        if top > bot || c[0].x1 > c[1].x0 || c[3].x1 > c[2].x0 {
            return self.cover(&polys(), evenodd, vis, p);
        }
        for m in [IRect { y0: top, y1: bot, ..*r }, IRect { x0: c[0].x1, x1: c[1].x0, y0: r.y0, y1: top }, IRect { x0: c[3].x1, x1: c[2].x0, y0: bot, y1: r.y1 }] {
            self.fill(&m.and(vis), None, p);
        }
        let c = [IRect { y1: top, ..c[0] }, IRect { y1: top, ..c[1] }, IRect { y0: bot, ..c[2] }, IRect { y0: bot, ..c[3] }];
        let hit: Vec<IRect> = c.iter().map(|c| c.and(vis)).filter(|c| !c.is_empty()).collect();
        if !hit.is_empty() {
            let v = polys();
            hit.iter().for_each(|c| self.cover(&v, evenodd, c, p));
        }
    }
    fn cover(&mut self, polys: &[Poly], evenodd: bool, r: &IRect, p: &Paint) {
        if let Some(k) = rasterize(polys, evenodd, r) {
            let r = k.r;
            self.fill(&r, Some((&k, (0, 0))), p);
        }
    }

    pub fn fill(&mut self, r: &IRect, cover: Option<(&Mask, (i32, i32))>, paint: &Paint) {
        let r = r.and(&self.top());
        if !r.is_empty() {
            let clip = self.mask(&r);
            self.fill_at(&r, cover, paint, clip.as_deref(), None);
        }
    }
    /// Fills pixels through optional coverage, which may be displaced, and the mask of a clip.
    /// Fills a part of a letter for which the thirds of each pixel are known. They only can have colours of their own
    /// over something opaque.
    fn stripes(&mut self, at: &IRect, a: &[u8], vis: &IRect, color: u32, clip: Option<&Mask>, (all, each): (&ink::Table, [&ink::Table; 3])) {
        let r = at.and(vis).and(&self.top());
        if r.is_empty() {
            return;
        }
        let w = r.w() as usize;
        for y in r.y0..r.y1 {
            let o = ((y - self.org.1) * self.bm.w + r.x0 - self.org.0) as usize;
            let a = &a[((y - at.y0) * at.w() + r.x0 - at.x0) as usize * 3..][..w * 3];
            let clip = clip.filter(|m| y < m.solid.0 || y >= m.solid.1).map(|m| &m.row(y)[(r.x0 - m.r.x0) as usize..][..w]);
            row::stripes(&mut self.bm.px[o..o + w], color, a, clip, all, each);
        }
    }

    /// `ink` says what coverage comes to for the colour.
    fn fill_at(&mut self, r: &IRect, cover: Option<(&Mask, (i32, i32))>, paint: &Paint, clip: Option<&Mask>, ink: Option<&ink::Table>) {
        let r = r.and(&self.top());
        if r.is_empty() || matches!(paint, Paint::Solid(0)) {
            return;
        }
        let w = r.w() as usize;
        let mut rows = paint.rows(&r);
        let mut both = vec![0u8; if cover.is_some() && (clip.is_some() || ink.is_some()) { w } else { 0 }];
        for y in r.y0..r.y1 {
            let o = ((y - self.org.1) * self.bm.w + r.x0 - self.org.0) as usize;
            let dst = &mut self.bm.px[o..o + w];
            let a = cover.map(|(m, d)| &m.row(y - d.1)[(r.x0 - d.0 - m.r.x0) as usize..][..w]);
            let (a, b) = (a, clip.filter(|m| y < m.solid.0 || y >= m.solid.1).map(|m| &m.row(y)[(r.x0 - m.r.x0) as usize..][..w]));
            let k = match (a, b) {
                (Some(a), b) if b.is_some() || ink.is_some() => {
                    match ink {
                        Some(t) => both.iter_mut().zip(a).for_each(|(o, a)| *o = t[*a as usize]),
                        None => both.copy_from_slice(a),
                    }
                    if let Some(b) = b {
                        row::cover_cover(&mut both, b);
                    }
                    Some(&both[..])
                }
                (a, b) => a.or(b),
            };
            match (rows.at(y), k) {
                (Src::Color(c), None) if c >> 24 == 255 => dst.fill(c),
                (Src::Color(c), None) => row::blend_color(dst, c),
                (Src::Color(c), Some(k)) => row::blend_color_cover(dst, c, k),
                (Src::Solid(s), None) => dst.copy_from_slice(s),
                (Src::Px(s), None) => row::blend(dst, s),
                (Src::Px(s) | Src::Solid(s), Some(k)) => row::blend_cover(dst, s, k),
            }
        }
    }

    fn shade(&mut self, s: &Shade, vis: &IRect) {
        let (m, full) = (&s.mask, s.full);
        let clip = self.mask(vis);
        let hole = s.hole.map(|q| {
            let (c, polys) = (q.corners(), q.polys());
            let cut = c.map(|c| Some(c.and(vis)).filter(|c| !c.is_empty()).and_then(|c| rasterize(&polys, false, &c)));
            (q.r, c, cut)
        });
        let (half, tail) = (m.r.w() / 2, m.r.w() - m.r.w() / 2 - 1);
        let mut k = vec![0u8; vis.w() as usize];
        let mut parts: Vec<(i32, i32)> = vec![];
        for y in vis.y0..vis.y1 {
            let src = m.row(slice9(y - full.y0, full.h(), m.r.h()));
            parts.clear();
            parts.push((vis.x0, vis.x1));
            if full.w() > m.r.w() && src[half as usize] == 0 {
                without(&mut parts, full.x0 + half, full.x1 - tail);
            }
            let inside = hole.as_ref().filter(|(r, ..)| y >= r.y0 && y < r.y1);
            if let Some((r, c, _)) = inside {
                let l = if y < c[0].y1 { c[0].x1 } else if y >= c[3].y0 { c[3].x1 } else { r.x0 };
                let e = if y < c[1].y1 { c[1].x0 } else if y >= c[2].y0 { c[2].x0 } else { r.x1 };
                without(&mut parts, l, e);
            }
            for &(a, b) in &parts {
                let k = &mut k[..(b - a) as usize];
                slice_row(k, src, a - full.x0, full.w());
                for cut in inside.iter().flat_map(|i| i.2.iter().flatten()).filter(|c| y >= c.r.y0 && y < c.r.y1) {
                    let (x0, x1) = (cut.r.x0.max(a), cut.r.x1.min(b));
                    for x in x0..x1 {
                        let v = &mut k[(x - a) as usize];
                        *v = (*v as u32 * (255 - cut.row(y)[(x - cut.r.x0) as usize] as u32) / 255) as u8;
                    }
                }
                if let Some(m) = clip.as_ref().filter(|m| y < m.solid.0 || y >= m.solid.1) {
                    row::cover_cover(k, &m.row(y)[(a - m.r.x0) as usize..]);
                }
                let o = ((y - self.org.1) * self.bm.w + a - self.org.0) as usize;
                row::blend_color_cover(&mut self.bm.px[o..o + k.len()], s.color, k);
            }
        }
    }

    /// Copies a bitmap to device position (x, y).
    fn blit(&mut self, bm: &Arc<Bitmap>, x: i32, y: i32) {
        let r = IRect { x0: x, y0: y, x1: x + bm.w, y1: y + bm.h };
        self.emit(r, Kind::Fill(Paint::Image { bm: bm.clone(), inv: Mat::translate(-x as f32, -y as f32), repeat: (false, false), smooth: false, alpha: 256 }));
    }

    pub fn fill_rect(&mut self, r: &Rect, paint: &Paint) {
        if r.is_empty() || matches!(paint, Paint::Solid(0)) {
            return;
        }
        if self.m.axis_aligned() {
            let (d, i) = (self.m.map_rect(r), self.near(r));
            // Box edges snap to pixels like every browser does; hairlines keep at least one.
            let i = IRect { x1: i.x1.max(i.x0 + (d.w > 0.3) as i32), y1: i.y1.max(i.y0 + (d.h > 0.3) as i32), ..i };
            return self.emit(i, Kind::Fill(paint.clone()));
        }
        self.fill_path(&Self::path(r, &[(0., 0.); 4]), false, paint);
    }

    pub fn fill_path(&mut self, p: &Path, evenodd: bool, paint: &Paint) {
        self.fill_polys(p.flatten(&self.m), evenodd, paint);
    }
    pub fn fill_polys(&mut self, polys: Vec<Poly>, evenodd: bool, paint: &Paint) {
        if !matches!(paint, Paint::Solid(0)) {
            let (q, b) = Polys::new(polys, evenodd);
            self.emit(b, Kind::Polys(q, paint.clone()));
        }
    }
    /// Fills what `make` returns for the current matrix. It is only called if that has not been
    /// drawn in the last frame; `key` tells the shapes apart.
    pub fn fill_figure(&mut self, key: u64, evenodd: bool, paint: &Paint, make: impl FnOnce(&Mat) -> Vec<Poly>) {
        if self.rec.is_none() || matches!(paint, Paint::Solid(0)) {
            let v = make(&self.m);
            return self.fill_polys(v, evenodd, paint);
        }
        // Whole pixels do not matter.
        let m = &self.m.0;
        let at = (floor(m[4]), floor(m[5]));
        let near = Mat([m[0], m[1], m[2], m[3], m[4] - at.0 as f32, m[5] - at.1 as f32]);
        let q = |v: f32| (v * 64.).round() as i32;
        let key = mix(damage::floats(mix(key, evenodd as u64), &m[..4]), damage::point((q(near.0[4]), q(near.0[5]))));
        let e = self.figures.polys.entry(key).or_insert_with(|| (Polys::new(make(&near), evenodd), true));
        e.1 = true;
        let (q, b) = (Polys { at, ..e.0.0.clone() }, e.0.1);
        self.emit(b.shift(at.0, at.1), Kind::Polys(q, paint.clone()));
    }

    pub fn fill_rrect(&mut self, r: &Rect, rad: [(f32, f32); 4], paint: &Paint) {
        if square(&rad) {
            return self.fill_rect(r, paint);
        }
        match self.round(r, &rad) {
            Some(_) if matches!(paint, Paint::Solid(0)) => {}
            Some(q) => self.emit(q.r, Kind::Round(Box::new(q), paint.clone())),
            None => self.fill_path(&Self::path(r, &rad), false, paint),
        }
    }
    /// Fills the area between two rounded boxes.
    pub fn ring(&mut self, o: &Rect, or: &[(f32, f32); 4], i: &Rect, ir: &[(f32, f32); 4], paint: &Paint) {
        if i.is_empty() {
            return self.fill_rrect(o, *or, paint);
        }
        match (self.round(o, or), self.round(i, ir)) {
            (Some(a), Some(b)) => self.emit(a.r, Kind::Ring(Box::new([a, b]), paint.clone())),
            _ => {
                let v = without_hole(Self::path(o, or).flatten(&self.m), Self::path(i, ir).flatten(&self.m));
                self.fill_polys(v, false, paint);
            }
        }
    }
    /// Draws glyphs at device positions; `key` tells which ones.
    pub fn glyphs(&mut self, v: Vec<(Arc<GlyphBm>, i32, i32)>, key: u64, paint: &Paint) {
        let r = v.iter().fold(IRect::default(), |a, (g, x, y)| match &**g {
            GlyphBm::Mask(Mask { r, .. }) | GlyphBm::Fine(r, _) => a.or(&r.shift(*x, *y)),
            GlyphBm::Color(b, l, t) => a.or(&IRect { x0: x + l, y0: y + t, x1: x + l + b.w, y1: y + t + b.h }),
            GlyphBm::Empty => a,
        });
        if !matches!(paint, Paint::Solid(0)) {
            self.emit(r, Kind::Glyphs(v, key, paint.clone()));
        }
    }

    /// Box shadow outside `hole` (the border box). Blurred masks are nine-sliced and cached.
    pub fn shadow(&mut self, r: &Rect, rad: [(f32, f32); 4], blur: f32, color: Rgba, hole: Option<(&Rect, [(f32, f32); 4])>) {
        let k = self.m.mean_scale();
        let sigma = (blur * k / 2.).min(MAX_BLUR);
        let bounds = IRect::outer(&self.m.map_rect(r).inflate(sigma * 3. + 1.));
        if r.is_empty() || color.a <= 0. || bounds.and(&self.clip.r).is_empty() {
            return;
        }
        let paint = Paint::color(color);
        let round = hole.map(|(h, hr)| self.round(h, &hr));
        let rmax = rad.iter().fold(0f32, |a, r| a.max(r.0).max(r.1)) * k;
        // Then it is cheaper to draw only what one sees of it.
        let large = [r.w, r.h].iter().map(|v| (v * k).min(2. * rmax + sigma * 6.) + sigma * 6.).product::<f32>() > 3e7;
        if sigma < 0.4 || !self.m.axis_aligned() || round == Some(None) || large {
            self.save();
            if let Some((h, hr)) = hole {
                let mut p = Path::new();
                let o = r.union(h).inflate(blur * 2. + 4.);
                p.rect(o.x, o.y, o.w, o.h);
                p.extend(&Self::path(h, &hr));
                // Box and hole are wound alike, so even-odd leaves the ring.
                self.clip_path(&p, true);
            }
            if sigma < 0.4 {
                self.fill_rrect(r, rad, &paint);
            } else {
                let fx = Fx::filter(vec![FOp::Blur(sigma)], 1.);
                self.push_layer_for(Some(&bounds), fx.reach);
                self.fill_rrect(r, rad, &paint);
                self.pop_layer(fx);
            }
            return self.restore();
        }
        let d = self.near(r);
        let (w, h) = (d.w().max(1), d.h().max(1));
        let e = ceil(sigma * 3.);
        // Beyond this inset the blurred profile is constant along an edge.
        let c = ceil(rmax) + e;
        let (sw, sh) = (w.min(2 * c + 1), h.min(2 * c + 1));
        let small = Round { r: IRect { x0: e, y0: e, x1: e + sw, y1: e + sh }, rad: rad.map(|r| (r.0 * k, r.1 * k)) };
        let key = small.rad.iter().fold(mix((sw as u64) << 32 | sh as u64, (sigma * 16.) as u64), |h, r| mix(h, damage::point(((r.0 * 8.) as i32, (r.1 * 8.) as i32))));
        let mask = self.kept_mask(key, || {
            let full = IRect { x0: 0, y0: 0, x1: sw + 2 * e, y1: sh + 2 * e };
            let mut m = Mask::new(full, vec![0; (full.w() * full.h()) as usize]);
            m.put(&full, rasterize(&small.polys(), false, &full).as_ref());
            blur_mask(&mut m, sigma);
            m
        });
        let full = IRect { x0: d.x0, y0: d.y0, x1: d.x0 + w, y1: d.y0 + h }.grow(e);
        self.emit(full, Kind::Shade(Box::new(Shade { full, mask, key, color: color.premul(), hole: round.flatten() })));
    }
    fn kept_mask(&mut self, key: u64, make: impl FnOnce() -> Mask) -> Arc<Mask> {
        let e = self.shadows.entry(key).or_insert_with(|| (Arc::new(make()), true));
        e.1 = true;
        e.0.clone()
    }

    pub fn inset_shadow(&mut self, r: &Rect, rad: [(f32, f32); 4], inner: &Rect, irad: [(f32, f32); 4], blur: f32, color: Rgba) {
        let k = self.m.mean_scale();
        let sigma = (blur * k / 2.).min(MAX_BLUR);
        let Some(q) = self.round(r, &rad).filter(|_| color.a > 0.) else {
            if color.a <= 0. || r.is_empty() {
                return;
            }
            self.save();
            self.clip_rrect(r, rad);
            let fx = Fx::filter(vec![FOp::Blur(sigma)], 1.);
            self.push_layer_for(None, fx.reach);
            let mut p = Path::new();
            let o = r.union(inner).inflate(blur * 3. + 8.);
            p.rect(o.x, o.y, o.w, o.h);
            if !inner.is_empty() {
                p.extend(&Self::path(inner, &irad));
            }
            self.fill_path(&p, true, &Paint::color(color));
            self.pop_layer(fx);
            return self.restore();
        };
        if q.r.and(&self.clip.r).is_empty() {
            return;
        }
        // Drawn at the smallest size that has all the corners, and stretched from there.
        let i = self.m.map_rect(inner);
        let side = [i.y - q.r.y0 as f32, q.r.x1 as f32 - i.right(), q.r.y1 as f32 - i.bottom(), i.x - q.r.x0 as f32];
        let most = |v: &[(f32, f32); 4], s: f32| v.iter().fold(0f32, |a, r| a.max(r.0).max(r.1)) * s;
        let e = ceil(sigma * 3.) + 1;
        let c = ceil(most(&q.rad, 1.).max(most(&irad, k) + side.iter().fold(0f32, |a, s| a.max(*s))).min(1e6)) + e + 1;
        let (sw, sh) = (q.r.w().min(2 * c + 1), q.r.h().min(2 * c + 1));
        let key = q.rad.iter().chain(&irad).fold(damage::floats(mix(9, (sw as u64) << 32 | sh as u64), &side), |h, r| damage::floats(h, &[r.0, r.1]));
        let key = damage::floats(key, &[sigma, k]);
        let mask = self.kept_mask(key, || {
            let own = IRect { x0: 0, y0: 0, x1: sw, y1: sh };
            let mut p = Path::new();
            let far = (c + e) as f32 * 2.;
            p.rect(-far, -far, sw as f32 + 2. * far, sh as f32 + 2. * far);
            let hole = Rect::new(side[3], side[0], sw as f32 - side[1] - side[3], sh as f32 - side[0] - side[2]);
            if hole.w > 0. && hole.h > 0. && !inner.is_empty() {
                p.extend(&Self::path(&hole, &irad.map(|r| (r.0 * k, r.1 * k))));
            }
            let mut m = Mask::new(own, vec![0; (sw * sh) as usize]);
            if let Some(mut b) = rasterize(&p.flatten(&Mat::ID), true, &own.grow(e)) {
                if sigma >= 0.4 {
                    blur_mask(&mut b, sigma);
                }
                m.put(&own, Some(&b));
            }
            m.intersect(&Shape::new(Outline::Round(Round { r: own, rad: q.rad }), None).cover(&own));
            m
        });
        self.emit(q.r, Kind::Shade(Box::new(Shade { full: q.r, mask, key, color: color.premul(), hole: None })));
    }

    pub fn draw_bitmap(&mut self, bm: &Arc<Bitmap>, dst: &Rect, smooth: bool) {
        if bm.w == 0 || bm.h == 0 || dst.is_empty() {
            return;
        }
        let m = self.m.mul(&Mat::translate(dst.x, dst.y)).mul(&Mat::scale(dst.w / bm.w as f32, dst.h / bm.h as f32));
        // A bitmap already rendered at device size is copied without resampling.
        let near = |a: f32, b: f32| (a - b).abs() * (bm.w.max(bm.h) as f32) < 1.;
        if self.m.axis_aligned() && near(m.0[0], 1.) && near(m.0[3], 1.) {
            return self.blit(bm, floor(m.0[4] + 0.5), floor(m.0[5] + 0.5));
        }
        if let Some(inv) = m.invert() {
            self.fill_rect(dst, &Paint::Image { bm: bm.clone(), inv, repeat: (false, false), smooth, alpha: 256 });
        }
    }

    // ---- layers ----

    /// Redirects drawing to a transparent layer covering the clip ∩ `bounds` (device space).
    pub fn push_layer(&mut self, bounds: Option<&IRect>) {
        self.push_layer_for(bounds, 0)
    }
    /// The same for filters that read `reach` pixels around each one: the layer is larger than
    /// the clip by that much.
    pub fn push_layer_for(&mut self, bounds: Option<&IRect>, reach: i32) {
        let c = if reach > 0 && !self.clip.r.is_empty() { self.clip.r.grow(reach).snap() } else { self.clip.r };
        let r = bounds.map_or(c, |b| if reach > 0 { c.and(&b.snap()) } else { c.and(b) }).or_empty();
        self.save();
        if let Some(rec) = &mut self.rec {
            rec.open.push(vec![]);
        } else {
            self.open(&r);
        }
        self.clip = Clip::rect(r);
    }
    /// Puts the layer on top of what is below it.
    pub fn pop_layer(&mut self, fx: Fx) {
        let all = self.clip.r;
        let Some(rec) = &mut self.rec else {
            let (bm, org) = self.take_layer();
            let r = self.clip.r;
            return self.finish(bm, org, &fx, &r);
        };
        let mut ops = rec.open.pop().unwrap_or_default();
        self.restore();
        if fx.fades() && ops.len() == 1 && (ops[0].clip.shape.is_none() || self.clip.shape.is_none()) && ops[0].k.fade(fx.alpha()) {
            // One operation does not need a layer for being transparent.
            let o = ops.pop().unwrap();
            let old = self.clip.clone();
            self.clip = Clip { r: o.clip.r.and(&old.r).or_empty(), shape: o.clip.shape.or(old.shape.clone()) };
            self.emit(o.full, o.k);
            self.clip = old;
            return;
        }
        let r = if fx.custom.is_some() { all } else { inner(&ops) };
        if !r.is_empty() {
            let full = fx.over(&r);
            self.emit(full, Kind::Group(Box::new(Group::new(ops, r, fx))));
        }
    }
    /// Multiplies the layer below by the alpha channel, what is missing in it, or the brightness of this one.
    pub fn pop_mask(&mut self, by: By) {
        if let Some(rec) = &mut self.rec {
            let ops = rec.open.pop().unwrap_or_default();
            self.restore();
            let r = self.clip.r;
            return self.emit(r, Kind::Mask(ops, by));
        }
        let (m, _) = self.take_layer();
        self.multiply(&m, by);
    }
    /// Clips to what is opaque in the layer.
    pub fn pop_clip(&mut self) {
        let all = self.clip.r;
        if let Some(rec) = &mut self.rec {
            let ops = rec.open.pop().unwrap_or_default();
            self.restore();
            return self.clip_shape(inner(&ops), Outline::Ops(ops));
        }
        let (bm, _) = self.take_layer();
        self.clip_shape(all, Outline::Mask(Mask::new(all, bm.px.iter().map(|p| (p >> 24) as u8).collect())));
    }
    /// Ends the layer and returns its pixels.
    pub fn take_layer(&mut self) -> (Bitmap, (i32, i32)) {
        self.restore();
        self.close()
    }
    pub fn composite(&mut self, bm: Bitmap, org: (i32, i32), blend: Blend) {
        let r = self.clip.r;
        self.finish(bm, org, &Fx::new(1., blend), &r);
    }

    pub fn open(&mut self, r: &IRect) {
        let bm = std::mem::replace(&mut self.bm, Bitmap::new(r.w(), r.h()));
        self.layers.push(Layer { bm, org: self.org });
        self.org = (r.x0, r.y0);
    }
    pub fn close(&mut self) -> (Bitmap, (i32, i32)) {
        let l = self.layers.pop().expect("layer");
        (std::mem::replace(&mut self.bm, l.bm), std::mem::replace(&mut self.org, l.org))
    }
    /// Filters a layer and draws what is visible of it.
    pub fn finish(&mut self, mut bm: Bitmap, org: (i32, i32), fx: &Fx, vis: &IRect) {
        if let Some((_, f)) = &fx.custom {
            bm = f(bm);
        }
        apply_filters(&mut bm, &fx.filters, fx.scale, false);
        let r = IRect { x0: org.0, y0: org.1, x1: org.0 + bm.w, y1: org.1 + bm.h };
        let mut alpha = fx.alpha();
        if fx.blend != Blend::Normal {
            row::scale(&mut bm.px, alpha);
            alpha = 256;
            let back = self.snapshot(&r);
            for (s, d) in bm.px.iter_mut().zip(&back.px) {
                *s = blend_px(*d, *s, fx.blend);
            }
        }
        let p = Paint::Image { bm: Arc::new(bm), inv: Mat::translate(-org.0 as f32, -org.1 as f32), repeat: (false, false), smooth: false, alpha };
        self.fill(&r.and(vis), None, &p);
    }
    fn multiply(&mut self, m: &Bitmap, by: By) {
        for (p, q) in self.bm.px.iter_mut().zip(&m.px) {
            let a = match by {
                By::Alpha => q >> 24,
                By::Hole => 255 - (q >> 24),
                By::Light => ((q >> 16 & 255) * 54 + (q >> 8 & 255) * 183 + (q & 255) * 19) >> 8,
            };
            *p = scale_px(*p, cov(a as u8));
        }
    }

    /// Clears pixels by coverage.
    pub fn erase(&mut self, k: &Mask) {
        let w = k.r.w();
        let clip = self.mask(&k.r.and(&self.clip.r));
        for y in k.r.y0..k.r.y1 {
            for x in k.r.x0..k.r.x1 {
                let mut a = k.a[((y - k.r.y0) * w + x - k.r.x0) as usize] as u32;
                if let Some(m) = &clip {
                    let inside = x >= m.r.x0 && x < m.r.x1 && y >= m.r.y0 && y < m.r.y1;
                    a = if inside { a * m.a[((y - m.r.y0) * m.r.w() + x - m.r.x0) as usize] as u32 / 255 } else { 0 };
                }
                let (px, py) = (x - self.org.0, y - self.org.1);
                if a > 0 && px >= 0 && py >= 0 && px < self.bm.w && py < self.bm.h {
                    let p = &mut self.bm.px[(py * self.bm.w + px) as usize];
                    *p = scale_px(*p, 256 - a - (a >> 7));
                }
            }
        }
    }

    /// Porter-Duff operators other than source-over, applied inside the clip.
    pub fn porter_duff(&mut self, src: &Bitmap, org: (i32, i32), op: &str) {
        let r = self.clip.r.and(&IRect { x0: self.org.0, y0: self.org.1, x1: self.org.0 + self.bm.w, y1: self.org.1 + self.bm.h });
        let all = matches!(op, "source-in" | "source-out" | "destination-in" | "destination-atop" | "copy");
        let r = if all { r } else { r.and(&IRect { x0: org.0, y0: org.1, x1: org.0 + src.w, y1: org.1 + src.h }) };
        let clip = self.mask(&r);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let (sx, sy) = (x - org.0, y - org.1);
                let s = if sx >= 0 && sy >= 0 && sx < src.w && sy < src.h { src.px[(sy * src.w + sx) as usize] } else { 0 };
                let d = &mut self.bm.px[((y - self.org.1) * self.bm.w + x - self.org.0) as usize];
                let up = |a: u32| a + (a >> 7);
                let (sa, da) = (up(s >> 24), up(*d >> 24));
                let (fs, fd) = match op {
                    "destination-over" => (256 - da, 256),
                    "source-in" => (da, 0),
                    "destination-in" => (0, sa),
                    "source-out" => (256 - da, 0),
                    "destination-out" => (0, 256 - sa),
                    "source-atop" => (da, 256 - sa),
                    "destination-atop" => (256 - da, sa),
                    "xor" => (256 - da, 256 - sa),
                    "copy" => (256, 0),
                    "lighter" => (256, 256),
                    _ => (256, 256 - sa),
                };
                let (a, b) = (scale_px(s, fs), scale_px(*d, fd));
                let mut o = 0;
                for sh in [0, 8, 16, 24] {
                    o |= ((a >> sh & 255) + (b >> sh & 255)).min(255) << sh;
                }
                *d = match &clip {
                    Some(m) if x >= m.r.x0 && x < m.r.x1 && y >= m.r.y0 && y < m.r.y1 => {
                        let k = row::cov(m.a[((y - m.r.y0) * m.r.w() + x - m.r.x0) as usize]);
                        scale_px(o, k) + scale_px(*d, 256 - k)
                    }
                    Some(_) => *d,
                    None => o,
                };
            }
        }
    }

    /// The pixels of the current layer.
    pub fn top(&self) -> IRect {
        IRect { x0: self.org.0, y0: self.org.1, x1: self.org.0 + self.bm.w, y1: self.org.1 + self.bm.h }
    }
    /// The pixels this canvas has in all.
    pub fn extent(&self) -> IRect {
        let (o, b) = self.layers.first().map_or((self.org, &self.bm), |l| (l.org, &l.bm));
        IRect { x0: o.0, y0: o.1, x1: o.0 + b.w, y1: o.1 + b.h }
    }
    /// Filters what has been drawn so far inside the clip.
    pub fn filter_below(&mut self, f: &[FOp], opacity: f32) {
        let scale = self.m.mean_scale();
        let reach = damage::reach(f, scale).min(96);
        // Colour operations after a large blur work just as well on its small copy.
        let sigma = match f {
            [FOp::Blur(r), rest @ ..] if r * scale >= 6. && !rest.iter().any(|f| matches!(f, FOp::Blur(_) | FOp::Drop(_))) => r * scale,
            _ => 0.,
        };
        let r = self.clip.r;
        // Only what lies right behind the element counts, not what surrounds it.
        let area = r;
        self.emit(r, Kind::Back(Box::new(Back { f: f.to_vec(), scale, sigma, reach, area, key: 0, alpha: (opacity.clamp(0., 1.) * 256.) as u32 })));
    }

    /// Copies pixels (device rect) out of the current target.
    pub fn snapshot(&self, r: &IRect) -> Bitmap {
        let mut out = Bitmap::new(r.w(), r.h());
        let have = IRect { x0: self.org.0, y0: self.org.1, x1: self.org.0 + self.bm.w, y1: self.org.1 + self.bm.h };
        let i = r.and(&have).or_empty();
        for y in i.y0..i.y1 {
            let s = ((y - self.org.1) * self.bm.w + i.x0 - self.org.0) as usize;
            let d = ((y - r.y0) * out.w + i.x0 - r.x0) as usize;
            out.px[d..d + i.w().max(0) as usize].copy_from_slice(&self.bm.px[s..s + i.w().max(0) as usize]);
        }
        out
    }

    /// Everything painted so far below this layer, flattened (for backdrop filters).
    pub fn backdrop(&self, r: &IRect) -> Bitmap {
        let mut out = Bitmap::new(r.w(), r.h());
        for (bm, org) in self.layers.iter().map(|l| (&l.bm, l.org)).chain([(&self.bm, self.org)]) {
            let i = r.and(&IRect { x0: org.0, y0: org.1, x1: org.0 + bm.w, y1: org.1 + bm.h }).or_empty();
            for y in i.y0..i.y1 {
                let s = ((y - org.1) * bm.w + i.x0 - org.0) as usize;
                let d = ((y - r.y0) * r.w() + i.x0 - r.x0) as usize;
                let n = i.w() as usize;
                row::blend(&mut out.px[d..d + n], &bm.px[s..s + n]);
            }
        }
        out
    }
}

/// Pixels touched by polygons.
pub fn bounds(polys: &[Poly]) -> IRect {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in polys.iter().flat_map(|p| &p.0) {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    if x0 > x1 || !(x1 - x0 + y1 - y0).is_finite() {
        return IRect::default();
    }
    let c = |v: f32| v.clamp(-1e6, 1e6);
    IRect { x0: floor(c(x0)), y0: floor(c(y0)), x1: ceil(c(x1)), y1: ceil(c(y1)) }
}

/// The hole is wound the other way round. So where both have the same edge nothing is left, which
/// the even-odd rule does not manage with pixels that are covered in part.
fn without_hole(mut v: Vec<Poly>, hole: Vec<Poly>) -> Vec<Poly> {
    v.extend(hole.into_iter().map(|(p, closed)| (p.into_iter().rev().collect(), closed)));
    v
}

fn square(rad: &[(f32, f32); 4]) -> bool {
    rad.iter().all(|r| r.0 <= 0. || r.1 <= 0.)
}
/// Takes `a..b` out of ranges.
fn without(v: &mut Vec<(i32, i32)>, a: i32, b: i32) {
    if a >= b {
        return;
    }
    for i in 0..v.len() {
        let (x, y) = v[i];
        if a < y && b > x {
            v[i] = (x, a.max(x));
            v.push((b.min(y), y));
        }
    }
    v.retain(|p| p.0 < p.1);
}
/// Index into a nine-sliced axis: ends are copied, the middle texel repeats.
fn slice9(i: i32, full: i32, small: i32) -> i32 {
    let half = small / 2;
    if full == small || i < half {
        i
    } else if i >= full - (small - half - 1) {
        i - (full - small)
    } else {
        half
    }
}
/// A row of a nine-sliced mask, from position `at` on.
fn slice_row(out: &mut [u8], src: &[u8], at: i32, full: i32) {
    let (small, n) = (src.len() as i32, out.len() as i32);
    let half = small / 2;
    // The middle repeats from `half` to `end`.
    let end = full - (small - half - 1);
    let (a, b) = ((half - at).clamp(0, n), (end - at).clamp(0, n));
    out[..a as usize].copy_from_slice(&src[at.min(half) as usize..][..a as usize]);
    out[a as usize..b.max(a) as usize].fill(src[half as usize]);
    if b < n {
        let from = at + b - (full - small);
        out[b as usize..].copy_from_slice(&src[from as usize..][..(n - b) as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn red() -> Paint {
        Paint::color(Rgba { r: 1., g: 0., b: 0., a: 1. })
    }
    #[test]
    fn rect_and_clip() {
        let mut c = Canvas::new(10, 10);
        c.save();
        c.clip_rect(&Rect::new(2., 2., 4., 4.));
        c.fill_rect(&Rect::new(0., 0., 10., 10.), &red());
        c.restore();
        assert_eq!(c.bm.px.iter().filter(|p| **p == 0xffff0000).count(), 16);
    }
    #[test]
    fn circle_area_and_strokes() {
        let mut c = Canvas::new(100, 100);
        let mut p = Path::new();
        p.ellipse(50., 50., 40., 40.);
        c.fill_path(&p, false, &red());
        let area: u32 = c.bm.px.iter().map(|p| p >> 24).sum::<u32>() / 255;
        assert!((area as f32 - 5026.).abs() < 15., "{area}");
        // A stroked line covers length × width, joints included only once.
        let mut c = Canvas::new(100, 100);
        let mut p = Path::new();
        p.move_to(10., 50.);
        p.line_to(50., 50.);
        p.line_to(90., 50.);
        c.fill_polys(crate::gfx::path::stroke(&p, &crate::gfx::path::Stroke::new(4.), &Mat::ID), false, &red());
        assert_eq!(c.bm.px.iter().filter(|p| **p == 0xffff0000).count(), 320);
    }
    #[test]
    fn offscreen_winding_is_kept() {
        let mut c = Canvas::new(10, 10);
        let mut p = Path::new();
        p.rect(-50., -50., 200., 200.);
        c.m = Mat::rotate(1.);
        c.fill_path(&p, false, &red());
        assert!(c.bm.px.iter().all(|p| *p == 0xffff0000));
    }
    #[test]
    fn rrect_matches_path() {
        let r = Rect::new(3., 3., 80., 80.);
        let (mut a, mut b) = (Canvas::new(90, 90), Canvas::new(90, 90));
        a.fill_rrect(&r, [(12., 12.); 4], &red());
        let mut p = Path::new();
        p.rrect(r.x, r.y, r.w, r.h, [(12., 12.); 4]);
        b.fill_path(&p, false, &red());
        assert_eq!(a.bm.px, b.bm.px);
    }
    /// A line on one side only, with round corners and edges between two pixels.
    #[test]
    fn rings_without_a_side() {
        let mut c = Canvas::new(60, 60);
        c.ring(&Rect::new(5.4, 5.4, 40.2, 40.2), &[(8., 8.); 4], &Rect::new(9.4, 5.4, 36.2, 40.2), &[(4., 8.), (8., 8.), (8., 8.), (4., 8.)], &red());
        assert!((40..50).all(|x| c.bm.at(x, 25) == 0) && c.bm.at(7, 25) == 0xffff0000);
    }
    #[test]
    fn masks_and_repeated_angles() {
        let mut c = Canvas::new(8, 8);
        c.push_layer(None);
        c.fill_rect(&Rect::new(0., 0., 8., 8.), &red());
        c.push_layer(None);
        c.fill_rect(&Rect::new(2., 2., 4., 4.), &red());
        c.pop_mask(By::Hole);
        c.pop_layer(Fx::new(1., Blend::Normal));
        assert_eq!((c.bm.at(1, 1), c.bm.at(3, 3)), (0xffff0000, 0));
        // Four turns of red and blue around the centre: every quarter looks the same.
        let (r, b) = (Rgba::u8(255, 0, 0, 1.), Rgba::u8(0, 0, 255, 1.));
        let g = GradPaint::new(GradShape::Conic { from: 0., n: 4. }, Mat::translate(-20., -20.), &[(0., r), (0.5, r), (0.5, b), (1., b)], true);
        let mut c = Canvas::new(40, 40);
        c.fill_rect(&Rect::new(0., 0., 40., 40.), &Paint::Grad(Arc::new(g)));
        assert_eq!([(25, 4), (35, 14), (35, 25), (25, 35), (14, 35), (4, 25), (4, 14), (14, 4)].map(|(x, y)| c.bm.at(x, y) & 255), [0, 255, 0, 255, 0, 255, 0, 255]);
    }
    #[test]
    fn blur_preserves_mass_and_shadow_slices() {
        let mut b = Bitmap::new(200, 200);
        b.px[100 * 200 + 100] = 0xffffffff;
        for y in 90..110 {
            for x in 90..110 {
                b.px[y * 200 + x] = 0xffffffff;
            }
        }
        let before: u64 = b.px.iter().map(|p| (p >> 24) as u64).sum();
        blur_bitmap(&mut b, 5., false);
        let after: u64 = b.px.iter().map(|p| (p >> 24) as u64).sum();
        assert!((before as f64 - after as f64).abs() / (before as f64) < 0.03, "{before} {after}");
        // A large sliced shadow is symmetric and fully opaque in its centre.
        let mut c = Canvas::new(400, 300);
        c.shadow(&Rect::new(50., 50., 300., 200.), [(10., 10.); 4], 20., Rgba::BLACK, None);
        let a = |x: i32, y: i32| c.bm.at(x, y) >> 24;
        assert_eq!(a(200, 150), 255);
        assert!((a(50, 150) as i32 - 127).abs() < 6 && (a(349, 150) as i32 - 127).abs() < 10, "{} {}", a(50, 150), a(349, 150));
        assert!((a(48, 48) as i32 - a(351, 251) as i32).abs() < 4);
    }
    #[test]
    fn layers_compose() {
        let mut c = Canvas::new(4, 4);
        c.fill_rect(&Rect::new(0., 0., 4., 4.), &Paint::color(Rgba::WHITE));
        c.push_layer(None);
        c.fill_rect(&Rect::new(0., 0., 4., 4.), &Paint::color(Rgba::BLACK));
        c.pop_layer(Fx::new(0.5, Blend::Normal));
        assert!(((c.bm.px[0] & 255) as i32 - 127).abs() <= 2);
    }

    /// A bit of everything, for comparing ways to draw it.
    fn scene(c: &mut Canvas) {
        let grad = |g: GradShape, inv: Mat| Paint::Grad(Arc::new(GradPaint::new(g, inv, &[(0., Rgba::u8(255, 0, 0, 1.)), (1., Rgba::u8(0, 60, 255, 0.5))], false)));
        c.fill_rect(&Rect::new(0., 0., 400., 300.), &grad(GradShape::Linear { x0: 0., y0: 0., dx: 0., dy: 1. / 300. }, Mat::ID));
        c.fill_rect(&Rect::new(5., 5., 90., 40.), &grad(GradShape::Linear { x0: 0., y0: 0., dx: 0.004, dy: 0.003 }, Mat::ID));
        c.fill_rrect(&Rect::new(100., 5., 90., 40.), [(8., 12.); 4], &grad(GradShape::Radial { r0: 0. }, Mat([0.02, 0., 0., 0.03, -2.8, -0.7])));
        let hole = Rect::new(30., 60., 200., 120.);
        c.shadow(&Rect::new(30., 66., 200., 120.), [(14., 14.); 4], 18., Rgba::BLACK, Some((&hole, [(14., 14.), (0., 0.), (30., 20.), (4., 4.)])));
        c.ring(&hole, &[(14., 14.), (0., 0.), (30., 20.), (4., 4.)], &hole.inflate(-3.), &[(11., 11.), (0., 0.), (27., 17.), (1., 1.)], &Paint::color(Rgba::u8(0, 120, 0, 0.7)));
        c.inset_shadow(&Rect::new(240., 60., 140., 100.), [(9., 9.); 4], &Rect::new(243., 66., 140., 100.), [(9., 9.); 4], 10., Rgba::u8(200, 0, 0, 0.8));
        c.save();
        c.clip_rrect(&Rect::new(40., 70., 120., 90.), [(25., 25.); 4]);
        c.fill_rect(&Rect::new(20., 100., 300., 90.), &Paint::color(Rgba::u8(250, 250, 0, 0.8)));
        c.push_layer(None);
        c.fill_rect(&Rect::new(60., 80., 60., 60.), &Paint::color(Rgba::BLACK));
        c.fill_rect(&Rect::new(90., 90., 60., 60.), &Paint::color(Rgba::WHITE));
        c.pop_layer(Fx::new(0.4, Blend::Normal));
        c.restore();
        c.save();
        c.m = Mat::translate(300., 220.).mul(&Mat::rotate(20.));
        c.clip_rect(&Rect::new(-60., -40., 120., 80.));
        let mut bm = Bitmap::new(20, 10);
        bm.px.iter_mut().enumerate().for_each(|(i, p)| *p = if i % 3 == 0 { 0xff00_ff00 } else { 0x8000_0080 });
        c.draw_bitmap(&Arc::new(bm.clone()), &Rect::new(-70., -30., 140., 60.), true);
        c.restore();
        c.draw_bitmap(&Arc::new(bm), &Rect::new(20.4, 200., 130., 70.), true);
        c.push_layer_for(None, 18);
        c.fill_rrect(&Rect::new(180., 200., 70., 50.), [(10., 10.); 4], &Paint::color(Rgba::BLACK));
        c.pop_layer(Fx::filter(vec![FOp::Blur(6.)], 1.));
        c.save();
        c.clip_rect(&Rect::new(150., 30., 90., 60.));
        c.filter_below(&[FOp::Blur(4.), FOp::Invert(1.)], 0.7);
        c.restore();
    }
    fn worst(a: &Bitmap, b: &Bitmap) -> u32 {
        assert_eq!((a.w, a.h), (b.w, b.h));
        a.px.iter().zip(&b.px).map(|(a, b)| (0..4).map(|i| (a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255)).max().unwrap()).max().unwrap()
    }
    #[test]
    fn recorded_pieces_match() {
        let mut now = Canvas::part(IRect { x0: 0, y0: 0, x1: 400, y1: 300 }, 0xffff_ffff);
        scene(&mut now);
        let mut c = Canvas::recorder(400, 300);
        scene(&mut c);
        let mut kept = Arc::default();
        let mut list = List::new(&mut c, 0xffff_ffff, &kept, &[]);
        let (view, mut seen) = (IRect { x0: 0, y0: 0, x1: 400, y1: 300 }, Default::default());
        for round in 0..3 {
            list.prepare(&[view], &mut kept, &mut seen);
            let mut whole = Bitmap::new(400, 300);
            // Strips, and pieces of odd sizes.
            let areas = if round < 2 { vec![view] } else { (0..12).map(|i| IRect { x0: i % 4 * 100, y0: i / 4 * 100, x1: i % 4 * 100 + 100, y1: i / 4 * 100 + 100 }).collect() };
            for (r, b) in list.draw(&areas, &kept, &[], &mut vec![]) {
                for y in 0..b.h {
                    let (d, s) = (((r.y0 + y) * 400 + r.x0) as usize, (y * b.w) as usize);
                    whole.px[d..d + b.w as usize].copy_from_slice(&b.px[s..s + b.w as usize]);
                }
            }
            // Where a turned picture is read differs a little with where a piece begins, and its colours are far apart.
            assert!(worst(&whole, &now.bm) <= 4, "{round}: {}", worst(&whole, &now.bm));
        }
    }
    /// Blurs of simple shapes are made from a small drawing.
    #[test]
    fn large_blurs_match() {
        let view = IRect { x0: 0, y0: 0, x1: 500, y1: 400 };
        let frame = |sigma: f32, simple: bool| {
            let c = &mut Canvas::recorder(500, 400);
            c.fill_rect(&Rect::new(0., 0., 500., 400.), &Paint::color(Rgba::WHITE));
            c.push_layer_for(None, (sigma * 3.) as i32);
            c.save();
            c.clip_rect(&Rect::new(0., 0., 333., 401.));
            c.fill_rrect(&Rect::new(151., 83., 211., 173.), [(80., 60.); 4], &red());
            c.restore();
            let g = GradPaint::new(GradShape::Radial { r0: 0. }, Mat([0.01, 0., 0., 0.01, -1., -2.]), &[(0., Rgba::u8(0, 90, 255, 1.)), (1., Rgba::u8(0, 60, 255, 0.))], false);
            c.fill_rect(&Rect::new(3., 105., 190., 190.), &Paint::Grad(Arc::new(g)));
            if !simple {
                // Invisible, but no plain shape.
                c.draw_bitmap(&Arc::new(Bitmap::new(9, 9)), &Rect::new(200., 200., 9., 9.), false);
            }
            c.pop_layer(Fx::filter(vec![FOp::Blur(sigma)], 1.));
            let (mut kept, mut list) = (Arc::default(), List::new(c, 0xffff_ffff, &Arc::default(), &[]));
            list.prepare(&[view], &mut kept, &mut Default::default());
            list.draw(&[view], &kept, &[], &mut vec![]).remove(0).1
        };
        for sigma in [13., 26., 50., 100.] {
            let (a, b) = (frame(sigma, true), frame(sigma, false));
            assert!(worst(&a, &b) <= 3, "sigma {sigma}: {}", worst(&a, &b));
        }
    }
    #[test]
    fn glass_follows_what_moves_below() {
        let view = IRect { x0: 0, y0: 0, x1: 640, y1: 480 };
        let frame = |i: i32| {
            let mut c = Canvas::recorder(640, 480);
            c.fill_rect(&Rect::new(0., 0., 300., 480.), &red());
            c.fill_rrect(&Rect::new(40. + 13. * i as f32, 90. + 7. * i as f32, 90., 60.), [(20., 20.); 4], &Paint::color(Rgba::BLACK));
            c.save();
            c.clip_rrect(&Rect::new(33., 57., 500., 333.), [(16., 16.); 4]);
            c.filter_below(&[FOp::Blur(17.)], 1.);
            c.restore();
            c.fill_rect(&Rect::new(200. + i as f32, 100., 50., 50.), &red());
            c
        };
        let (mut kept, mut seen, mut whole) = (Arc::default(), Default::default(), Bitmap::new(640, 480));
        let mut old: Option<Vec<super::damage::Item>> = None;
        for i in 0..8 {
            // The last one jumps.
            let i = if i == 7 { 20 } else { i };
            let mut l = List::new(&mut frame(i), 0xffff_ffff, &kept, &[]);
            let areas = old.map_or(vec![view], |o| super::damage::compare(&o, &l.items)).iter().map(|r| r.and(&view)).collect::<Vec<_>>();
            l.prepare(&areas, &mut kept, &mut seen);
            for (r, b) in l.draw(&areas, &kept, &[], &mut vec![]) {
                for y in 0..b.h {
                    let (d, s) = (((r.y0 + y) * 640 + r.x0) as usize, (y * b.w) as usize);
                    whole.px[d..d + b.w as usize].copy_from_slice(&b.px[s..s + b.w as usize]);
                }
            }
            let (mut fresh, mut l) = (Arc::default(), List::new(&mut frame(i), 0xffff_ffff, &Arc::default(), &[]));
            old = Some(l.items.clone());
            l.prepare(&[view], &mut fresh, &mut Default::default());
            let all = l.draw(&[view], &fresh, &[], &mut vec![]).remove(0).1;
            assert!(worst(&whole, &all) <= 1, "{i}: {}", worst(&whole, &all));
        }
    }
}
