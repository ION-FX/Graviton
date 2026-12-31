//! Native side of `CanvasRenderingContext2D`.
use crate::css::parse::{tokenize, trim, Tok};
use crate::css::style::*;
use crate::css::values::*;
use crate::gfx::font::{Fonts, Glyph, GlyphBm};
use crate::gfx::shape::{cursive, places};
use crate::gfx::*;
use std::sync::Arc;

pub struct Ctx2d {
    pub c: Canvas,
    /// The path is kept in device space, so later transforms do not move it.
    path: Path,
    /// The one of the context, while that of an object is in use.
    held: Option<Path>,
    /// Made without transparency.
    opaque: bool,
    pub tainted: bool,
    pub dirty: bool,
}

/// Paint parameters that travel with every drawing call.
pub struct Params<'a> {
    pub nums: &'a [f64],
    pub strs: &'a [String],
}
impl Params<'_> {
    fn n(&self, i: usize) -> f32 {
        self.nums.get(i).copied().unwrap_or(0.) as f32
    }
    fn s(&self, i: usize) -> &str {
        self.strs.get(i).map_or("", |s| s)
    }
}
pub enum Source<'a> {
    Flat(&'a str),
    Grad(u32, &'a [f64], &'a [f64], &'a [String]),
    Pattern(Option<Arc<Bitmap>>, &'a str, &'a [f64]),
}

pub fn css_color(s: &str) -> Option<Rgba> {
    let t = tokenize(s);
    let cx = cx_for(&Style::default(), 16., 0., 0., false);
    match trim(&t) {
        [t] => color(t, &cx),
        _ => None,
    }
}

/// Sets a property on a default style. Whether the value was valid is also said.
fn styled(mut s: Style, k: &str, v: &str) -> (Style, bool) {
    let t: Vec<Tok> = tokenize(v);
    let cx = cx_for(&s, 16., 0., 0., false);
    let ok = s.set(crate::dom::Atom::new(k), trim(&t), &Style::default(), &cx);
    (s, ok)
}
/// The style of text: the `font` shorthand and the spaces after letters and words.
pub fn text_style(font: &str, letters: &str, words: &str) -> Style {
    let mut s = styled(Style { font_size: 10., ..Style::default() }, "font", font).0;
    for (k, v) in [("letter-spacing", letters), ("word-spacing", words)] {
        if !matches!(v, "" | "0px") {
            s = styled(s, k, v).0;
        }
    }
    s
}
/// A `font` as browsers write it, if it is one.
pub fn font_text(f: &str) -> Option<String> {
    let t = tokenize(f);
    if matches!(trim(&t), [Tok::Ident(_)]) {
        return None;
    }
    let (s, ok) = styled(Style { font_size: 10., ..Style::default() }, "font", f);
    let mut o = String::new();
    let caps = t.iter().any(|t| t.is_ident("small-caps"));
    for (yes, w) in [(s.italic, "italic"), (s.font_weight == 700, "bold"), (caps, "small-caps")] {
        if yes {
            o = o + w + " ";
        }
    }
    if !matches!(s.font_weight, 400 | 700) {
        o = format!("{o}{} ", s.font_weight);
    }
    let bare = |n: &str| n.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
    let names: Vec<String> = s.font_family.iter().map(|n| if bare(n) { n.to_string() } else { format!("\"{n}\"") }).collect();
    ok.then(|| format!("{o}{}px {}", num(s.font_size), names.join(", ")))
}
/// What the `filter` of a canvas does.
pub fn filter_ops(f: &str) -> Vec<FOp> {
    if matches!(f, "" | "none") { vec![] } else { styled(Style::default(), "filter", f).0.filter.to_vec() }
}

/// A piece of text ready to be drawn or measured.
pub struct Line {
    s: Style,
    /// With where they are.
    g: Vec<(Glyph, f32, f32)>,
    pub w: f32,
    pub asc: f32,
    pub desc: f32,
    /// How far the letters stand below the given position.
    pub down: f32,
    /// How much of the size is above and below the line that they stand on.
    pub em: (f32, f32),
}
impl Line {
    pub fn new(fonts: &mut Fonts, font: &str, letters: &str, words: &str, baseline: &str, text: &str, rtl: bool) -> Line {
        let s = text_style(font, letters, words);
        let set = fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
        let text = text.replace(|c: char| c.is_ascii_whitespace(), " ");
        // Letters that join stay together.
        let letters = if text.contains(cursive) { 0. } else { s.letter_spacing };
        let gap = |g: &Glyph| letters + if text.as_bytes().get(g.cl as usize) == Some(&b' ') { s.word_spacing } else { 0. };
        let mut g = vec![];
        let w = places(&fonts.line(&set, s.font_size, &text, rtl), gap, |q, x, y| g.push((*q, x, y)));
        let m = fonts.metrics(&set, s.font_size);
        let (up, below) = fonts.em_box(&set);
        let down = match baseline {
            "top" => up * s.font_size,
            "hanging" => m.asc * 0.8,
            "middle" => (up - below) / 2. * s.font_size,
            "bottom" => -below * s.font_size,
            "ideographic" => -m.desc,
            _ => 0.,
        };
        Line { g, w, asc: m.asc, desc: m.desc, down, em: (up * s.font_size, below * s.font_size), s }
    }
    /// The letters as an outline, and those that are pictures.
    fn shapes(&self, fonts: &mut Fonts, px: f32) -> (Path, Vec<(Arc<Bitmap>, Rect)>) {
        let (mut p, mut v) = (Path::new(), vec![]);
        for (g, x, y) in &self.g {
            let Some(face) = fonts.insts.get(g.face as usize) else { continue };
            if !face.picture(g.id) {
                p.extend(&face.outline(g.id, self.s.font_size).transform(&Mat::translate(*x, *y)));
            } else if let GlyphBm::Color(b, l, t) = &*fonts.raster(g.face, g.id, px.clamp(1., 512.), 0) {
                let k = self.s.font_size / px.clamp(1., 512.);
                v.push((b.clone(), Rect::new(x + *l as f32 * k, y + *t as f32 * k, b.w as f32 * k, b.h as f32 * k)));
            }
        }
        (p, v)
    }
    /// Left, top, right and bottom of the ink.
    pub fn ink(&self, fonts: &mut Fonts) -> [f32; 4] {
        let (p, v) = self.shapes(fonts, self.s.font_size);
        let all = v.iter().map(|v| v.1).chain((!p.is_empty()).then(|| p.bounds()));
        all.map(|r| [r.x, r.y, r.right(), r.bottom()]).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]).unwrap_or_default()
    }
}

/// Whether a point is inside of a shape.
fn inside(polys: &[Poly], x: f32, y: f32, evenodd: bool) -> bool {
    let mut w = 0;
    for (q, _) in polys {
        for i in 0..q.len() {
            let (a, b) = (q[i], q[(i + 1) % q.len()]);
            if (a.1 <= y) != (b.1 <= y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                w += if b.1 > a.1 { 1 } else { -1 };
            }
        }
    }
    if evenodd { w % 2 != 0 } else { w != 0 }
}

fn faded(b: &Bitmap, al: f32) -> Arc<Bitmap> {
    let mut o = b.clone();
    let a = (al.max(0.) * 256.) as u32;
    o.px.iter_mut().for_each(|p| *p = scale_px(*p, a));
    Arc::new(o)
}

impl Ctx2d {
    pub fn new(w: i32, h: i32, opaque: bool) -> Ctx2d {
        let mut c = Canvas::new(w.clamp(1, 8192), h.clamp(1, 8192));
        c.save();
        if opaque {
            c.bm.px.fill(0xff00_0000);
        }
        Ctx2d { c, path: Path::new(), held: None, opaque, tainted: false, dirty: true }
    }

    fn pt(&self, x: f64, y: f64) -> (f32, f32) {
        self.c.m.apply(x as f32, y as f32)
    }
    fn add(&mut self, p: Path) {
        let m = self.c.m;
        self.path.extend(&p.transform(&m));
    }
    pub fn svg(&mut self, d: &str) {
        self.add(Path::parse(d));
    }

    pub fn op(&mut self, k: u32, a: &[f64]) -> Vec<f64> {
        let v = |i: usize| a.get(i).copied().unwrap_or(0.);
        let f = |i: usize| v(i) as f32;
        if a.iter().any(|x| !x.is_finite()) {
            return vec![];
        }
        match k {
            0 => self.path = Path::new(),
            1 => {
                let p = self.pt(v(0), v(1));
                self.path.move_to(p.0, p.1);
            }
            2 => {
                let p = self.pt(v(0), v(1));
                if self.path.is_empty() { self.path.move_to(p.0, p.1) } else { self.path.line_to(p.0, p.1) }
            }
            3 => {
                let (c, p) = (self.pt(v(0), v(1)), self.pt(v(2), v(3)));
                self.path.quad_to(c.0, c.1, p.0, p.1);
            }
            4 => {
                let (c, d, p) = (self.pt(v(0), v(1)), self.pt(v(2), v(3)), self.pt(v(4), v(5)));
                self.path.cubic_to(c.0, c.1, d.0, d.1, p.0, p.1);
            }
            5 if self.path.is_empty() => {}
            5 => self.path.close(),
            6 => {
                let mut p = Path::new();
                p.rect(f(0), f(1), f(2), f(3));
                self.add(p);
            }
            7 | 8 => {
                let (x, y, rx, ry, rot, a0, a1, ccw) = if k == 7 { (f(0), f(1), f(2), f(2), 0., f(3), f(4), v(5) != 0.) } else { (f(0), f(1), f(2), f(3), f(4), f(5), f(6), v(7) != 0.) };
                let mut p = Path::new();
                p.arc(x, y, rx.abs(), ry.abs(), rot, a0, a1, ccw);
                self.join(&p);
            }
            9 => {
                let Some(p0) = self.c.m.invert().filter(|_| !self.path.is_empty()).map(|m| m.apply(self.path.cur.0, self.path.cur.1)) else {
                    return self.op(2, &a[..2]);
                };
                let (p1, p2, r) = ((f(0), f(1)), (f(2), f(3)), f(4));
                let n = |a: (f32, f32), b: (f32, f32)| {
                    let l = (a.0 - b.0).hypot(a.1 - b.1).max(1e-6);
                    ((a.0 - b.0) / l, (a.1 - b.1) / l)
                };
                let (u, w) = (n(p0, p1), n(p2, p1));
                let cr = u.0 * w.1 - u.1 * w.0;
                if cr.abs() < 1e-5 || r == 0. {
                    self.op(2, &a[..2]);
                    return vec![];
                }
                let t = r * (1. + u.0 * w.0 + u.1 * w.1) / cr.abs();
                let (s, e) = ((p1.0 + u.0 * t, p1.1 + u.1 * t), (p1.0 + w.0 * t, p1.1 + w.1 * t));
                let c = (s.0 - u.1 * r * cr.signum(), s.1 + u.0 * r * cr.signum());
                self.op(2, &[s.0 as f64, s.1 as f64]);
                let mut p = Path::new();
                p.arc(c.0, c.1, r, r, 0., (s.1 - c.1).atan2(s.0 - c.0), (e.1 - c.1).atan2(e.0 - c.0), cr > 0.);
                self.join(&p);
            }
            10 => {
                let (mut x, mut y, mut w, mut h) = (f(0), f(1), f(2), f(3));
                let mut r: [(f32, f32); 4] = std::array::from_fn(|i| (f(4 + 2 * i), f(5 + 2 * i)));
                if w < 0. {
                    (x, w) = (x + w, -w);
                    r = [r[1], r[0], r[3], r[2]];
                }
                if h < 0. {
                    (y, h) = (y + h, -h);
                    r = [r[3], r[2], r[1], r[0]];
                }
                // Radii that do not fit shrink together.
                let k = |side: f32, a: f32, b: f32| if a + b > side { side / (a + b) } else { 1. };
                let k = k(w, r[0].0, r[1].0).min(k(w, r[3].0, r[2].0)).min(k(h, r[0].1, r[3].1)).min(k(h, r[1].1, r[2].1));
                let mut p = Path::new();
                p.rrect(x, y, w, h, r.map(|r| (r.0 * k, r.1 * k)));
                p.move_to(x, y);
                self.add(p);
            }
            22 => {
                let mut p = Path::new();
                p.rect(f(0), f(1), f(2), f(3));
                let poly = p.flatten(&self.c.m);
                if let Some(k) = rasterize(&poly, false, &self.c.clip.r) {
                    self.c.erase(&k);
                }
                if self.opaque {
                    self.c.fill_polys(poly, false, &Paint::Solid(0xff00_0000));
                }
                self.dirty = true;
            }
            30 => self.c.m = self.c.m.mul(&Mat::scale(f(0), f(1))),
            31 => self.c.m = self.c.m.mul(&Mat::rotate(f(0).to_degrees())),
            32 => self.c.m = self.c.m.mul(&Mat::translate(f(0), f(1))),
            33 => self.c.m = self.c.m.mul(&Mat([f(0), f(1), f(2), f(3), f(4), f(5)])),
            34 => self.c.m = Mat([f(0), f(1), f(2), f(3), f(4), f(5)]),
            35 => return self.c.m.0.iter().map(|v| *v as f64).collect(),
            40 => self.c.save(),
            41 => self.c.restore(),
            42 => {
                let m = std::mem::replace(&mut self.c.m, Mat::ID);
                let p = self.path.clone();
                self.c.clip_path(&p, v(0) != 0.);
                self.c.m = m;
            }
            44 => self.held = Some(std::mem::take(&mut self.path)),
            45 => self.path = self.held.take().unwrap_or_default(),
            43 => {
                // The outline itself counts as inside.
                let (p, on) = (self.path.flatten(&Mat::ID), Stroke { width: 0.01, cap: 0, join: 2, miter: 1., dash: vec![], offset: 0. });
                let hit = inside(&p, f(0), f(1), v(2) != 0.) || inside(&stroke(&self.path, &on, &Mat::ID), f(0), f(1), false);
                return vec![hit as u8 as f64];
            }
            46 => {
                let st = Stroke { width: f(2), miter: f(3), offset: f(4), cap: v(5) as u8, join: v(6) as u8, dash: a.get(7..).unwrap_or(&[]).iter().map(|v| *v as f32).collect() };
                return vec![inside(&self.outline(&st), f(0), f(1), false) as u8 as f64];
            }
            _ => {}
        }
        vec![]
    }
    fn join(&mut self, p: &Path) {
        let m = self.c.m;
        let q = p.transform(&m);
        if !self.path.is_empty() { self.path.append_open(&q) } else { self.path.extend(&q) }
    }
    /// The current path as a line of a pen that is transformed as well.
    fn outline(&self, st: &Stroke) -> Vec<Poly> {
        let m = &self.c.m;
        let Some(inv) = m.invert() else { return vec![] };
        stroke(&self.path.transform(&inv), st, m)
    }

    fn paint(&self, s: &Source, p: &Params) -> Option<Paint> {
        let al = p.n(3);
        Some(match s {
            Source::Flat(c) => Paint::color(css_color(c)?.mul_alpha(al)),
            Source::Grad(k, a, at, cols) => {
                let g = |i: usize| a.get(i).copied().unwrap_or(0.) as f32;
                let mut st: Vec<(f32, Rgba)> = at.iter().zip(cols.iter()).filter_map(|(o, c)| Some((*o as f32, css_color(c)?.mul_alpha(al)))).collect();
                st.sort_by(|a, b| a.0.total_cmp(&b.0));
                if st.is_empty() {
                    return None;
                }
                let (kind, local) = match k {
                    // Nothing is between two equal points or circles.
                    1 if (g(0), g(1)) == (g(2), g(3)) => return None,
                    2 if (g(0), g(1), g(2)) == (g(3), g(4), g(5)) => return None,
                    1 => {
                        let (dx, dy) = (g(2) - g(0), g(3) - g(1));
                        let l = (dx * dx + dy * dy).max(1e-9);
                        (GradShape::Linear { x0: g(0), y0: g(1), dx: dx / l, dy: dy / l }, Mat::ID)
                    }
                    2 => GradShape::circles((g(0), g(1), g(2)), (g(3), g(4), g(5)), 1.),
                    _ => (GradShape::Conic { from: 0., n: 1. }, Mat::translate(g(1), g(2)).mul(&Mat::rotate(g(0).to_degrees() + 90.))),
                };
                Paint::Grad(Arc::new(GradPaint::new(kind, self.c.m.mul(&local).invert()?, &apart(&st), false)))
            }
            Source::Pattern(b, how, m) => {
                let b = b.clone()?;
                let b = if al < 1. { faded(&b, al) } else { b };
                let own = if let [a, b, c, d, e, f] = m[..] { Mat([a, b, c, d, e, f].map(|v| v as f32)) } else { Mat::ID };
                Paint::Image { bm: b, inv: self.c.m.mul(&own).invert()?, repeat: (!matches!(*how, "repeat-y" | "no-repeat"), !matches!(*how, "repeat-x" | "no-repeat")), smooth: true, alpha: 256 }
            }
        })
    }

    /// Runs `f` directly, or through a layer when shadows, filters or blending need one. It draws
    /// within `near`, seen from the screen.
    fn with(&mut self, p: &Params, near: IRect, f: impl Fn(&mut Canvas)) {
        self.dirty = true;
        let op = p.s(2);
        let blend = match op {
            "multiply" => Blend::Multiply,
            "screen" => Blend::Screen,
            "overlay" => Blend::Overlay,
            "darken" => Blend::Darken,
            "lighten" => Blend::Lighten,
            "difference" => Blend::Difference,
            "exclusion" => Blend::Exclusion,
            "soft-light" => Blend::SoftLight,
            "hard-light" => Blend::HardLight,
            "color-dodge" => Blend::ColorDodge,
            "color-burn" => Blend::ColorBurn,
            "hue" => Blend::Hue,
            "saturation" => Blend::Saturation,
            "color" => Blend::Color,
            "luminosity" => Blend::Luminosity,
            _ => Blend::Normal,
        };
        let sh = css_color(p.s(3)).filter(|c| c.a > 0. && (p.n(4) > 0. || p.n(5) != 0. || p.n(6) != 0.));
        let fx = Fx::filter(filter_ops(p.s(7)), 1.);
        let plain = blend == Blend::Normal && matches!(op, "source-over" | "");
        let put = |c: &mut Canvas, bm: Bitmap, org: (i32, i32)| if plain || blend != Blend::Normal { c.composite(bm, org, blend) } else { c.porter_duff(&bm, org, op) };
        // Only some operators change what is around.
        let all = matches!(op, "source-in" | "source-out" | "destination-in" | "destination-atop" | "copy");
        if let Some(col) = sh.filter(|_| op != "copy") {
            // What throws a shadow can itself be out of sight.
            let (dx, dy, far) = (p.n(5).round().clamp(-1e6, 1e6) as i32, p.n(6).round().clamp(-1e6, 1e6) as i32, (p.n(4) * 1.5).min(900.).ceil() as i32 + 1);
            let see = self.c.clip.r.shift(-dx, -dy).grow(far);
            let r = if all { see } else { near.grow(far).and(&see) };
            if !r.is_empty() {
                self.c.save();
                self.c.clip = Clip::rect(r);
                self.c.open(&r);
                f(&mut self.c);
                let (mut bm, org) = self.c.close();
                self.c.restore();
                let col = col.premul();
                bm.px.iter_mut().for_each(|q| *q = scale_px(col, row::cov((*q >> 24) as u8)));
                blur_bitmap(&mut bm, p.n(4).min(600.) / 2., false);
                put(&mut self.c, bm, (org.0 + dx, org.1 + dy));
            }
        }
        if plain && fx.filters.is_empty() {
            return f(&mut self.c);
        }
        let near = near.grow(fx.reach);
        self.c.push_layer_for(if all { None } else { Some(&near) }, fx.reach);
        f(&mut self.c);
        let (mut bm, org) = self.c.take_layer();
        apply_filters(&mut bm, &fx.filters, 1., false);
        put(&mut self.c, bm, org);
    }

    pub fn draw(&mut self, kind: u32, a: &[f64], text: &str, p: &Params, src: &Source, fonts: &mut Fonts) {
        let f = |i: usize| a.get(i).copied().unwrap_or(0.) as f32;
        if a.iter().any(|x| !x.is_finite()) {
            return;
        }
        let Some(paint) = self.paint(src, p) else { return };
        let m = self.c.m;
        let stroke = Stroke {
            width: p.n(0),
            cap: match p.s(0) { "round" => 1, "square" => 2, _ => 0 },
            join: match p.s(1) { "round" => 1, "bevel" => 2, _ => 0 },
            miter: p.n(1),
            dash: p.nums.get(8..).unwrap_or(&[]).iter().map(|v| *v as f32).collect(),
            offset: p.n(2),
        };
        match kind {
            0 | 1 => {
                let polys = if kind == 0 { self.path.flatten(&Mat::ID) } else { self.outline(&stroke) };
                self.with(p, bounds(&polys), |c| c.fill_polys(polys.clone(), kind == 0 && f(0) != 0., &paint));
            }
            2 | 3 => {
                let mut q = Path::new();
                q.rect(f(0), f(1), f(2), f(3));
                let polys = if kind == 2 { q.flatten(&m) } else { crate::gfx::stroke(&q, &stroke, &m) };
                self.with(p, bounds(&polys), |c| c.fill_polys(polys.clone(), false, &paint));
            }
            _ => {
                let rtl = p.s(10) == "rtl";
                let l = Line::new(fonts, p.s(4), p.s(8), p.s(9), p.s(6), text, rtl);
                let k = if f(2) > 0. && l.w > f(2) { f(2) / l.w } else { 1. };
                let x = f(0) - l.w * k * match p.s(5) { "center" => 0.5, "right" => 1., "start" if rtl => 1., "end" if !rtl => 1., _ => 0. };
                let (q, pics) = l.shapes(fonts, l.s.font_size * m.mean_scale());
                let m = m.mul(&Mat([k, 0., 0., 1., x, f(1) + l.down]));
                let polys = if kind == 4 { q.flatten(&m) } else { crate::gfx::stroke(&q, &stroke, &m) };
                let near = pics.iter().map(|b| IRect::outer(&m.map_rect(&b.1)).grow(1)).chain((!polys.is_empty()).then(|| bounds(&polys)));
                let near = near.reduce(|a, b| IRect { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }).unwrap_or_default();
                let al = p.n(3);
                self.with(p, near, |c| {
                    c.fill_polys(polys.clone(), false, &paint);
                    let old = std::mem::replace(&mut c.m, m);
                    for (b, r) in &pics {
                        c.draw_bitmap(&if al < 1. { faded(b, al) } else { b.clone() }, r, true);
                    }
                    c.m = old;
                });
            }
        }
    }

    /// Draws the part of a picture that the first half of `r` describes where the second half says.
    pub fn image(&mut self, b: &Arc<Bitmap>, r: &[f64; 8], p: &Params) {
        if r.iter().any(|v| !v.is_finite()) || r[2] == 0. || r[3] == 0. {
            return;
        }
        let side = |a: f64, l: f64| (a.min(a + l), a.max(a + l));
        let ((x0, x1), (y0, y1)) = (side(r[0], r[2]), side(r[1], r[3]));
        let ((dx, dx1), (dy, dy1)) = (side(r[4], r[6]), side(r[5], r[7]));
        let (kx, ky) = ((dx1 - dx) / (x1 - x0), (dy1 - dy) / (y1 - y0));
        // Only what lies inside of the picture is drawn.
        let (sx0, sy0, sx1, sy1) = (x0.max(0.), y0.max(0.), x1.min(b.w as f64), y1.min(b.h as f64));
        if sx1 <= sx0 || sy1 <= sy0 || kx <= 0. || ky <= 0. {
            return;
        }
        let d = Rect::new((dx + (sx0 - x0) * kx) as f32, (dy + (sy0 - y0) * ky) as f32, ((sx1 - sx0) * kx) as f32, ((sy1 - sy0) * ky) as f32);
        let (px, py, qx, qy) = (sx0.floor(), sy0.floor(), sx1.ceil(), sy1.ceil());
        let (w, h) = ((qx - px) as i32, (qy - py) as i32);
        let part = if (w, h) == (b.w, b.h) {
            b.clone()
        } else {
            // Its neighbours must not shine through at the edges.
            let mut o = Bitmap::new(w, h);
            for y in 0..h {
                let at = ((py as i32 + y) * b.w + px as i32) as usize;
                o.px[(y * w) as usize..][..w as usize].copy_from_slice(&b.px[at..at + w as usize]);
            }
            Arc::new(o)
        };
        let al = p.n(3);
        let part = if al < 1. { faded(&part, al) } else { part };
        let (smooth, near) = (p.n(7) != 0., IRect::outer(&self.c.m.map_rect(&d)).grow(1));
        if (px, py, qx, qy) == (sx0, sy0, sx1, sy1) {
            return self.with(p, near, |c| c.draw_bitmap(&part, &d, smooth));
        }
        let own = Mat([kx as f32, 0., 0., ky as f32, (dx + (px - x0) * kx) as f32, (dy + (py - y0) * ky) as f32]);
        let Some(inv) = self.c.m.mul(&own).invert() else { return };
        self.with(p, near, |c| c.fill_rect(&d, &Paint::Image { bm: part.clone(), inv, repeat: (false, false), smooth, alpha: 256 }));
    }

    pub fn get(&self, x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
        let b = &self.c.bm;
        let mut o = Vec::with_capacity((w * h * 4).max(0) as usize);
        for j in y..y + h {
            for i in x..x + w {
                let p = if i >= 0 && j >= 0 && i < b.w && j < b.h { b.px[(j * b.w + i) as usize] } else { 0 };
                let a = p >> 24;
                let u = |s: u32| if a == 0 { 0 } else { (((p >> s & 255) * 255 + a / 2) / a).min(255) as u8 };
                o.extend([u(16), u(8), u(0), a as u8]);
            }
        }
        o
    }
    /// Copies the part `[l, t, r, b]` of the data for a picture that is `w` wide and belongs at `x`, `y`.
    pub fn put(&mut self, d: &[u8], w: i32, [x, y, l, t, r, b]: [i32; 6]) {
        if w <= 0 {
            return;
        }
        let (l, r) = (l.max(0).max(x.saturating_neg()), r.min(w).min(self.c.bm.w.saturating_sub(x)));
        let (t, b) = (t.max(0).max(y.saturating_neg()), b.min((d.len() / 4) as i32 / w).min(self.c.bm.h.saturating_sub(y)));
        for j in t..b {
            for i in l..r {
                let k = (j as usize * w as usize + i as usize) * 4;
                let a = d[k + 3] as u32;
                let m = |v: u8| (v as u32 * a + 127) / 255;
                self.c.bm.px[((y + j) * self.c.bm.w + x + i) as usize] = a << 24 | m(d[k]) << 16 | m(d[k + 1]) << 8 | m(d[k + 2]);
            }
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drawing() {
        let mut c = Ctx2d::new(20, 20, false);
        let mut fo = Fonts::default();
        let s: Vec<String> = ["butt", "miter", "source-over", "transparent", "10px sans-serif", "start", "alphabetic"].map(String::from).to_vec();
        let n = [2., 10., 0., 1., 0., 0., 0., 1.];
        let p = Params { nums: &n, strs: &s };
        c.op(32, &[5., 5.]);
        c.draw(2, &[0., 0., 10., 10.], "", &p, &Source::Flat("#f00"), &mut fo);
        assert_eq!((c.c.bm.px[5 * 20 + 5], c.c.bm.px[4 * 20 + 4]), (0xffff0000, 0));
        c.op(22, &[0., 0., 5., 5.]);
        assert_eq!((c.c.bm.px[5 * 20 + 5], c.c.bm.px[12 * 20 + 12]), (0, 0xffff0000));
        c.op(0, &[]);
        c.op(7, &[5., 5., 5., 0., std::f64::consts::TAU]);
        c.draw(0, &[0.], "", &p, &Source::Flat("rgb(0 0 255 / 50%)"), &mut fo);
        assert_eq!(c.get(6, 9, 1, 1), [0, 0, 255, 128]);
        assert_eq!(c.op(43, &[10., 10.]), [1.]);
    }
}
