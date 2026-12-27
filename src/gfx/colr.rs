//! Letters made of coloured layers (the `COLR` table), like the emojis of Windows.
use super::canvas::{Bitmap, Canvas, GradPaint, GradShape, IRect, Paint};
use super::font::Trace;
use super::path::Path;
use super::{Mat, Rect};
use crate::css::style::Blend;
use crate::css::values::Rgba;
use std::sync::Arc;
use ttf_parser::colr::{self, CompositeMode, GradientExtend};
use ttf_parser::{Face, GlyphId, RgbaColor};

/// The picture of a letter and where it is, seen from the pen on the baseline.
pub fn draw(face: &Face<'static>, id: u16, size: f32) -> Option<(Bitmap, i32, i32)> {
    let k = size / face.units_per_em() as f32;
    let m = Mat([k, 0., 0., -k, 0., 0.]);
    // It is painted twice: the first time only to learn how large it is.
    let mut p = Painter { face, m: vec![m], path: None, reach: Rect::default(), on: None, modes: vec![] };
    let ink = RgbaColor::new(0, 0, 0, 255);
    face.paint_color_glyph(GlyphId(id), 0, ink, &mut p)?;
    let most = size * 4.;
    let r = IRect::outer(&p.reach.intersect(&Rect::new(-most, -most, 2. * most, 2. * most)));
    if r.is_empty() {
        return None;
    }
    p.on = Some(Canvas::part(r, 0));
    p.m.truncate(1);
    face.paint_color_glyph(GlyphId(id), 0, ink, &mut p)?;
    Some((p.on?.bm, r.x0, r.y0))
}

struct Painter<'f> {
    face: &'f Face<'static>,
    m: Vec<Mat>,
    /// The last outline, in pixels.
    path: Option<Path>,
    /// Everything that was drawn is in here.
    reach: Rect,
    on: Option<Canvas>,
    modes: Vec<CompositeMode>,
}

fn color(c: RgbaColor) -> Rgba {
    Rgba::u8(c.red, c.green, c.blue, c.alpha as f32 / 255.)
}

/// Stops as they are drawn, from 0 to 1, and which part of the way between both ends of the gradient that is.
fn stops(l: impl Iterator<Item = colr::ColorStop>, extend: GradientExtend) -> Option<(Vec<(f32, Rgba)>, f32, f32)> {
    let mut l: Vec<(f32, Rgba)> = l.map(|s| (s.stop_offset, color(s.color))).collect();
    l.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (from, to) = (l.first()?.0, l.last()?.0);
    let way = to - from;
    if way < 1e-6 {
        l.iter_mut().for_each(|s| s.0 = 0.);
        return Some((l, from, from + 1.));
    }
    l.iter_mut().for_each(|s| s.0 = (s.0 - from) / way);
    if let GradientExtend::Reflect = extend {
        // There and back again.
        let back: Vec<_> = l.iter().rev().map(|s| (1. - s.0 / 2., s.1)).collect();
        l.iter_mut().for_each(|s| s.0 /= 2.);
        l.extend(back);
        return Some((l, from, to + way));
    }
    Some((l, from, to))
}

impl Painter<'_> {
    fn now(&self) -> Mat {
        *self.m.last().unwrap()
    }
    fn gradient(&self, kind: GradShape, own: &Mat, l: &[(f32, Rgba)], extend: GradientExtend) -> Option<Paint> {
        Some(Paint::Grad(Arc::new(GradPaint::new(kind, self.now().mul(own).invert()?, l, !matches!(extend, GradientExtend::Pad)))))
    }
    fn paint_of(&self, p: colr::Paint<'static>) -> Option<Paint> {
        match p {
            colr::Paint::Solid(c) => Some(Paint::color(color(c))),
            colr::Paint::LinearGradient(g) => {
                let (l, from, to) = stops(g.stops(0, &[]), g.extend)?;
                // The colours change along the line to the first point, but across that to the second one.
                let (dx, dy) = (g.x1 - g.x0, g.y1 - g.y0);
                let (ax, ay) = (g.y2 - g.y0, g.x0 - g.x2);
                let len = ax * ax + ay * ay;
                let (dx, dy) = if len > 0. { ((dx * ax + dy * ay) / len * ax, (dx * ax + dy * ay) / len * ay) } else { (dx, dy) };
                let (x0, y0, dx, dy) = (g.x0 + dx * from, g.y0 + dy * from, dx * (to - from), dy * (to - from));
                let len = dx * dx + dy * dy;
                if len <= 0. {
                    return None;
                }
                self.gradient(GradShape::Linear { x0, y0, dx: dx / len, dy: dy / len }, &Mat::ID, &l, g.extend)
            }
            colr::Paint::RadialGradient(g) => {
                let (l, from, to) = stops(g.stops(0, &[]), g.extend)?;
                let at = |t: f32| (g.x0 + (g.x1 - g.x0) * t, g.y0 + (g.y1 - g.y0) * t, (g.r0 + (g.r1 - g.r0) * t).max(0.));
                let (kind, own) = GradShape::circles(at(from), at(to), 1.);
                self.gradient(kind, &own, &l, g.extend)
            }
            colr::Paint::SweepGradient(g) => {
                let (l, from, to) = stops(g.stops(0, &[]), g.extend)?;
                // Half turns against the clock, and -1 is where they start.
                let at = |t: f32| (g.start_angle + (g.end_angle - g.start_angle) * t + 1.) / 2.;
                let (from, to) = (at(from), at(to));
                if to <= from {
                    return None;
                }
                self.gradient(GradShape::Conic { from, n: 1. / (to - from) }, &Mat([0., 1., -1., 0., g.center_x, g.center_y]), &l, g.extend)
            }
        }
    }
}

impl colr::Painter<'static> for Painter<'_> {
    fn outline_glyph(&mut self, id: GlyphId) {
        let mut t = Trace(Path::new());
        self.face.outline_glyph(id, &mut t);
        let p = t.0.transform(&self.now());
        if self.on.is_none() && !p.is_empty() {
            self.reach = self.reach.union(&p.bounds());
        }
        self.path = Some(p);
    }
    fn paint(&mut self, paint: colr::Paint<'static>) {
        let how = self.paint_of(paint);
        let path = self.path.take();
        let (Some(c), Some(how)) = (&mut self.on, how) else { return };
        match path {
            Some(p) => c.fill_path(&p, false, &how),
            // The outline is what everything is clipped to.
            None => {
                let r = c.clip.r;
                c.fill(&r, None, &how)
            }
        }
    }
    fn push_clip(&mut self) {
        let path = self.path.take().unwrap_or_default();
        if let Some(c) = &mut self.on {
            c.save();
            c.clip_path(&path, false);
        }
    }
    fn push_clip_box(&mut self, b: colr::ClipBox) {
        let mut p = Path::new();
        p.rect(b.x_min, b.y_min, b.x_max - b.x_min, b.y_max - b.y_min);
        self.path = Some(p.transform(&self.now()));
        self.push_clip();
    }
    fn pop_clip(&mut self) {
        if let Some(c) = &mut self.on {
            c.restore();
        }
    }
    fn push_layer(&mut self, mode: CompositeMode) {
        self.modes.push(mode);
        if let Some(c) = &mut self.on {
            c.push_layer(None);
        }
    }
    fn pop_layer(&mut self) {
        use CompositeMode as M;
        let (Some(mode), Some(c)) = (self.modes.pop(), &mut self.on) else { return };
        let (mut bm, org) = c.take_layer();
        let blend = match mode {
            M::SourceOver => Blend::Normal,
            M::Screen => Blend::Screen,
            M::Overlay => Blend::Overlay,
            M::Darken => Blend::Darken,
            M::Lighten => Blend::Lighten,
            M::ColorDodge => Blend::ColorDodge,
            M::ColorBurn => Blend::ColorBurn,
            M::HardLight => Blend::HardLight,
            M::SoftLight => Blend::SoftLight,
            M::Difference => Blend::Difference,
            M::Exclusion => Blend::Exclusion,
            M::Multiply => Blend::Multiply,
            M::Hue => Blend::Hue,
            M::Saturation => Blend::Saturation,
            M::Color => Blend::Color,
            M::Luminosity => Blend::Luminosity,
            M::Destination => return,
            _ => {
                let op = match mode {
                    M::DestinationOver => "destination-over",
                    M::SourceIn => "source-in",
                    M::DestinationIn => "destination-in",
                    M::SourceOut => "source-out",
                    M::DestinationOut => "destination-out",
                    M::SourceAtop => "source-atop",
                    M::DestinationAtop => "destination-atop",
                    M::Xor => "xor",
                    M::Plus => "lighter",
                    _ => "copy",
                };
                if let M::Clear = mode {
                    bm = Bitmap::new(bm.w, bm.h);
                }
                return c.porter_duff(&bm, org, op);
            }
        };
        c.composite(bm, org, blend);
    }
    fn push_transform(&mut self, t: ttf_parser::Transform) {
        self.m.push(self.now().mul(&Mat([t.a, t.b, t.c, t.d, t.e, t.f])));
    }
    fn pop_transform(&mut self) {
        self.m.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stops_fill_the_whole_way() {
        let s = |at: f32, red: u8| colr::ColorStop { stop_offset: at, color: RgbaColor::new(red, 0, 0, 255) };
        let (l, from, to) = stops([s(0.75, 255), s(0.25, 0)].into_iter(), GradientExtend::Pad).unwrap();
        assert_eq!((l.iter().map(|s| (s.0, s.1.r)).collect::<Vec<_>>(), from, to), (vec![(0., 0.), (1., 1.)], 0.25, 0.75));
        let (l, from, to) = stops([s(0., 0), s(1., 255)].into_iter(), GradientExtend::Reflect).unwrap();
        assert_eq!((l.iter().map(|s| (s.0, s.1.r)).collect::<Vec<_>>(), from, to), (vec![(0., 0.), (0.5, 1.), (0.5, 1.), (1., 0.)], 0., 2.));
        assert!(stops([].into_iter(), GradientExtend::Pad).is_none());
    }
}
