//! Software graphics: paths, rasterizer, fonts and image decoding.
pub mod canvas;
pub mod colr;
pub mod damage;
#[cfg(windows)]
mod dwrite;
pub mod emoji;
pub mod filter;
pub mod font;
pub mod forms;
mod hint;
pub mod image;
mod ink;
pub mod list;
pub mod moving;
pub mod path;
pub mod px;
pub mod row;
pub mod shape;
pub mod tone;
pub mod woff;

pub use canvas::*;
pub use filter::{apply_filters, blur_bitmap};
pub use list::{By, Clip, Fx};
pub use path::*;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect { x, y, w: (self.right().min(o.right()) - x).max(0.), h: (self.bottom().min(o.bottom()) - y).max(0.) }
    }
    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect { x, y, w: self.right().max(o.right()) - x, h: self.bottom().max(o.bottom()) - y }
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0. || self.h <= 0.
    }
    pub fn inflate(&self, d: f32) -> Rect {
        Rect { x: self.x - d, y: self.y - d, w: (self.w + 2. * d).max(0.), h: (self.h + 2. * d).max(0.) }
    }
    /// Shrinks by per-side widths (top, right, bottom, left).
    pub fn inset(&self, s: [f32; 4]) -> Rect {
        Rect { x: self.x + s[3], y: self.y + s[0], w: (self.w - s[1] - s[3]).max(0.), h: (self.h - s[0] - s[2]).max(0.) }
    }
    pub fn shift(&self, dx: f32, dy: f32) -> Rect {
        Rect { x: self.x + dx, y: self.y + dy, ..*self }
    }
}

/// 2D affine matrix `[a b c d e f]` as in CSS `matrix()`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat(pub [f32; 6]);
impl Mat {
    pub const ID: Mat = Mat([1., 0., 0., 1., 0., 0.]);
    pub fn translate(x: f32, y: f32) -> Mat {
        Mat([1., 0., 0., 1., x, y])
    }
    pub fn scale(x: f32, y: f32) -> Mat {
        Mat([x, 0., 0., y, 0., 0.])
    }
    pub fn rotate(deg: f32) -> Mat {
        let (s, c) = deg.to_radians().sin_cos();
        Mat([c, s, -s, c, 0., 0.])
    }
    /// `self` applied after `o`.
    pub fn mul(&self, o: &Mat) -> Mat {
        let (a, b) = (&self.0, &o.0);
        Mat([
            a[0] * b[0] + a[2] * b[1],
            a[1] * b[0] + a[3] * b[1],
            a[0] * b[2] + a[2] * b[3],
            a[1] * b[2] + a[3] * b[3],
            a[0] * b[4] + a[2] * b[5] + a[4],
            a[1] * b[4] + a[3] * b[5] + a[5],
        ])
    }
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let m = &self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
    pub fn invert(&self) -> Option<Mat> {
        let m = &self.0;
        let d = m[0] * m[3] - m[1] * m[2];
        if d.abs() < 1e-9 || !d.is_finite() {
            return None;
        }
        Some(Mat([m[3] / d, -m[1] / d, -m[2] / d, m[0] / d, (m[2] * m[5] - m[3] * m[4]) / d, (m[1] * m[4] - m[0] * m[5]) / d]))
    }
    pub fn axis_aligned(&self) -> bool {
        self.0[1].abs() < 1e-6 && self.0[2].abs() < 1e-6 && self.0[0] > 0. && self.0[3] > 0.
    }
    pub fn mean_scale(&self) -> f32 {
        let m = &self.0;
        (m[0] * m[3] - m[1] * m[2]).abs().sqrt()
    }
    pub fn map_rect(&self, r: &Rect) -> Rect {
        if self.0[1] == 0. && self.0[2] == 0. && self.0[0] > 0. && self.0[3] > 0. {
            let (a, b) = (self.apply(r.x, r.y), self.apply(r.right(), r.bottom()));
            return Rect { x: a.0, y: a.1, w: b.0 - a.0, h: b.1 - a.1 };
        }
        let p = [self.apply(r.x, r.y), self.apply(r.right(), r.y), self.apply(r.x, r.bottom()), self.apply(r.right(), r.bottom())];
        let f = |g: fn(f32, f32) -> f32, i: usize, s: f32| p.iter().fold(s, |a, q| g(a, if i == 0 { q.0 } else { q.1 }));
        let (x0, y0) = (f(f32::min, 0, f32::MAX), f(f32::min, 1, f32::MAX));
        Rect { x: x0, y: y0, w: f(f32::max, 0, f32::MIN) - x0, h: f(f32::max, 1, f32::MIN) - y0 }
    }
}
