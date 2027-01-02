//! Paints a laid-out document, following CSS stacking order.
use crate::css::cascade::Stylist;
use crate::css::edge::EdgeImage;
use crate::css::select::Pseudo;
use crate::css::style::*;
use crate::css::values::*;
use crate::dom::*;
use crate::gfx::font::{Fonts, Glyph, GlyphBm, Metrics};
use crate::gfx::shape::places;
use crate::gfx::*;
use crate::layout::{Kind, *};
use crate::page::media::Film;
use crate::util::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub type Radii = [(f32, f32); 4];

/// Supplies decoded pictures at the size they will be drawn.
pub trait Pics {
    fn node(&mut self, n: NodeId, w: i32, h: i32) -> Option<Arc<Bitmap>>;
    fn url(&mut self, url: &str, w: i32, h: i32) -> Option<Arc<Bitmap>>;
    fn url_size(&self, url: &str) -> Option<(f32, f32)>;
    /// The same for an `<image>`.
    fn image_size(&self, url: &str) -> Option<(f32, f32)> {
        self.url_size(url)
    }
    /// Lends a drawing from which another one uses a part. It has to be given back.
    fn sheet(&mut self, _url: &str) -> Option<Box<crate::svg::SvgImage>> {
        None
    }
    fn done(&mut self, _url: &str, _s: Box<crate::svg::SvgImage>) {}
    /// The picture has a shape but no size, and takes the room there is.
    fn fills(&self, _url: &str) -> bool {
        false
    }
    /// What a `<video>` or `<audio>` shows.
    fn film(&mut self, _: NodeId) -> Option<&mut Film> {
        None
    }
    /// What the page in an `<iframe>` shows.
    fn frame(&self, _: NodeId) -> Option<Arc<Bitmap>> {
        None
    }
}

/// Repeated gradients, with a mark for those in use.
pub type Tiles = HashMap<u64, (Arc<Bitmap>, bool)>;
/// Pictures by address, with what stands in for them on darkened pages, and a mark for those in use.
pub type Icons = HashMap<usize, (Arc<Bitmap>, Option<Arc<Bitmap>>, bool)>;

/// What it takes to paint the boxes inside of a drawing, which come between its shapes.
pub struct Inner<'a> {
    pub l: &'a Layout,
    caret: (bool, bool),
    sel: Vec<(BoxId, u32, u32)>,
    marks: HashMap<BoxId, Vec<Mark>>,
    tiles: Tiles,
    icons: Icons,
}
impl<'a> Inner<'a> {
    pub fn new(l: &'a Layout) -> Self {
        Inner { l, caret: (false, false), sel: vec![], marks: HashMap::default(), tiles: Tiles::default(), icons: Icons::default() }
    }
    /// Paints what is in the `<foreignObject>` `n`, which starts at `at` in the units of the drawing.
    pub fn draw(&mut self, d: &Dom, st: &mut Stylist, fonts: &mut Fonts, pics: &mut dyn Pics, c: &mut Canvas, n: NodeId, at: (f32, f32)) {
        let b = self.l.box_of(n);
        if b == 0 || !self.l.in_drawing(b) {
            return;
        }
        let mut p = Painter::new(d, st, self.l, fonts, pics, std::mem::replace(c, Canvas::new(0, 0)));
        p.trade(self);
        p.troot = b;
        p.c.save();
        p.c.translate(at.0, at.1);
        p.layer_content(b, 0., 0.);
        p.c.restore();
        p.trade(self);
        *c = p.c;
    }
}

/// A part of a text with a look of its own, in rendered text offsets.
#[derive(Clone, Copy)]
pub struct Mark {
    pub from: u32,
    pub to: u32,
    pub behind: Rgba,
    pub ink: Option<Rgba>,
}

pub struct Painter<'a> {
    pub d: &'a Dom,
    pub st: &'a mut Stylist,
    pub l: &'a Layout,
    pub fonts: &'a mut Fonts,
    pub pics: &'a mut dyn Pics,
    pub c: Canvas,
    /// Whether the focused text field shows what is selected, and whether the caret is not just blinking.
    pub caret: (bool, bool),
    /// Selected range per text box: (box, start, end) in rendered text offsets.
    pub sel: Vec<(BoxId, u32, u32)>,
    /// What script has marked, by text box. What comes later is above the others.
    pub marks: HashMap<BoxId, Vec<Mark>>,
    /// Box that anchors the current matrix, and where it sits in that space.
    troot: BoxId,
    torg: (f32, f32),
    base: Clip,
    pub tiles: Tiles,
    pub icons: Icons,
}

pub fn radii(s: &Style, w: f32, h: f32) -> Radii {
    let mut r: Radii = std::array::from_fn(|i| (s.radius[i].0.px(w).max(0.), s.radius[i].1.px(h).max(0.)));
    for q in &mut r {
        if q.0 == 0. || q.1 == 0. {
            *q = (0., 0.);
        }
    }
    let f = |a: f32, m: f32| if a > m && a > 0. { m / a } else { 1. };
    let k = f(r[0].0 + r[1].0, w).min(f(r[3].0 + r[2].0, w)).min(f(r[0].1 + r[3].1, h)).min(f(r[1].1 + r[2].1, h));
    r.map(|q| (q.0 * k, q.1 * k))
}
/// Radii of an edge inset by per-side widths (top, right, bottom, left).
/// Whether a `<select>` shows its options right away.
fn is_list(d: &Dom, n: NodeId) -> bool {
    crate::page::forms::list_rows(d, n).is_some()
}
fn inner_radii(r: &Radii, b: [f32; 4]) -> Radii {
    let f = |q: (f32, f32), dx: f32, dy: f32| {
        let v = ((q.0 - dx).max(0.), (q.1 - dy).max(0.));
        if v.0 == 0. || v.1 == 0. { (0., 0.) } else { v }
    };
    [f(r[0], b[3], b[0]), f(r[1], b[1], b[0]), f(r[2], b[1], b[2]), f(r[3], b[3], b[2])]
}

pub fn gradient_paint(g: &Gradient, r: &Rect, m: &Mat) -> Option<Paint> {
    let (w, h) = (r.w.max(1e-3), r.h.max(1e-3));
    let (kind, stops, space): (GradShape, Vec<(f32, Rgba)>, Mat);
    match &g.kind {
        GradKind::Linear(_) | GradKind::Corner(..) => {
            let (dx, dy) = match g.kind {
                GradKind::Linear(a) => a.to_radians().sin_cos(),
                // Corner gradients run perpendicular to the other diagonal.
                GradKind::Corner(x, y) => {
                    let l = (h * h + w * w).sqrt();
                    (x * h / l, -y * w / l)
                }
                _ => unreachable!(),
            };
            let dy = -dy;
            let len = (w * dx.abs() + h * dy.abs()).max(1e-3);
            stops = g.resolve(len);
            space = Mat::translate(r.x, r.y);
            let (cx, cy) = (w / 2. - dx * len / 2., h / 2. - dy * len / 2.);
            kind = GradShape::Linear { x0: cx, y0: cy, dx: dx / len, dy: dy / len };
        }
        GradKind::Radial { circle, size, pos } => {
            let (cx, cy) = (pos.0.px(w), pos.1.px(h));
            let (l, rr, t, b) = (cx.abs(), (w - cx).abs(), cy.abs(), (h - cy).abs());
            let (mut rx, mut ry) = match size {
                RadSize::ClosestSide => (l.min(rr), t.min(b)),
                RadSize::FarthestSide => (l.max(rr), t.max(b)),
                RadSize::ClosestCorner | RadSize::FarthestCorner => {
                    let far = *size == RadSize::FarthestCorner;
                    let (a, c) = if far { (l.max(rr), t.max(b)) } else { (l.min(rr), t.min(b)) };
                    if *circle { (a.hypot(c), a.hypot(c)) } else { (a * std::f32::consts::SQRT_2, c * std::f32::consts::SQRT_2) }
                }
                RadSize::Fixed(a, c) => (a.px(w), c.px(h)),
            };
            if *circle && matches!(size, RadSize::ClosestSide | RadSize::FarthestSide) {
                let v = if *size == RadSize::ClosestSide { rx.min(ry) } else { rx.max(ry) };
                (rx, ry) = (v, v);
            }
            (rx, ry) = (rx.max(1e-3), ry.max(1e-3));
            stops = g.resolve(rx);
            space = Mat::translate(r.x + cx, r.y + cy).mul(&Mat::scale(rx, ry));
            kind = GradShape::Radial { r0: 0. };
        }
        GradKind::Conic { from, pos } => {
            stops = g.resolve(360.);
            space = Mat::translate(r.x + pos.0.px(w), r.y + pos.1.px(h)).mul(&Mat::rotate(*from));
            kind = GradShape::Conic { from: 0., n: 1. };
        }
    }
    let inv = m.mul(&space).invert()?;
    // Stops outside 0..1 (or repeating spans) are remapped onto the lookup table.
    let (a, z) = (stops[0].0, stops[stops.len() - 1].0);
    let (lo, hi) = if g.repeat { (a, z.max(a + 1e-4)) } else { (a.min(0.), z.max(1.)) };
    let k = 1. / (hi - lo);
    let mapped: Vec<(f32, Rgba)> = stops.iter().map(|s| ((s.0 - lo) * k, s.1)).collect();
    let (kind, inv) = if lo == 0. && hi == 1. {
        (kind, inv)
    } else {
        match kind {
            GradShape::Linear { x0, y0, dx, dy } => {
                let l2 = dx * dx + dy * dy;
                (GradShape::Linear { x0: x0 + dx / l2 * lo, y0: y0 + dy / l2 * lo, dx: dx * k, dy: dy * k }, inv)
            }
            GradShape::Radial { .. } | GradShape::Cone { .. } => (GradShape::Radial { r0: lo / hi }, Mat::scale(1. / hi, 1. / hi).mul(&inv)),
            GradShape::Conic { .. } => (GradShape::Conic { from: lo, n: k }, inv),
        }
    };
    Some(Paint::Grad(Arc::new(GradPaint::new(kind, inv, &mapped, g.repeat))))
}

fn inset_clip(i: &[Len; 4], rad: &Len, r: &Rect) -> (Rect, Radii) {
    let q = r.inset([i[0].px(r.h), i[1].px(r.w), i[2].px(r.h), i[3].px(r.w)]);
    let (a, b) = (rad.px(r.w).max(1e-3), rad.px(r.h).max(1e-3));
    let k = (q.w / 2. / a).min(q.h / 2. / b).min(1.);
    (q, [(a * k, b * k); 4])
}

/// The shape that `clip-path` leaves of the box `r`, unless another element describes it.
pub fn clip_outline(cp: &ClipPath, r: &Rect) -> Option<Path> {
    let mut p = Path::new();
    match cp {
        ClipPath::None | ClipPath::Url(_) => return None,
        ClipPath::Inset(i, rad) => {
            let (q, k) = inset_clip(i, rad, r);
            if !q.is_empty() {
                p.rrect(q.x, q.y, q.w, q.h, k);
            }
        }
        ClipPath::Circle(rad, c) => {
            let (cx, cy) = (c.0.px(r.w), c.1.px(r.h));
            let k = rad.as_ref().map_or_else(|| cx.min(cy).min(r.w - cx).min(r.h - cy), |l| l.px((r.w * r.w + r.h * r.h).sqrt() / std::f32::consts::SQRT_2)).max(0.);
            p.ellipse(r.x + cx, r.y + cy, k, k);
        }
        ClipPath::Ellipse(a, b, c) => p.ellipse(r.x + c.0.px(r.w), r.y + c.1.px(r.h), a.px(r.w), b.px(r.h)),
        ClipPath::Polygon(v) => {
            for (i, (x, y)) in v.iter().enumerate() {
                let (x, y) = (r.x + x.px(r.w), r.y + y.px(r.h));
                if i == 0 { p.move_to(x, y) } else { p.line_to(x, y) }
            }
            p.close();
        }
        ClipPath::Path(d) => p = Path::parse(d).transform(&Mat::translate(r.x, r.y)),
    }
    Some(p)
}

impl<'a> Painter<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(d: &'a Dom, st: &'a mut Stylist, l: &'a Layout, fonts: &'a mut Fonts, pics: &'a mut dyn Pics, c: Canvas) -> Self {
        let base = c.clip.clone();
        Painter { d, st, l, fonts, pics, c, caret: (false, false), sel: vec![], marks: HashMap::default(), troot: 0, torg: (0., 0.), base, tiles: Tiles::default(), icons: Icons::default() }
    }

    /// Hands over what is the same for the boxes inside of a drawing, or takes it back.
    fn trade(&mut self, i: &mut Inner) {
        std::mem::swap(&mut self.caret, &mut i.caret);
        std::mem::swap(&mut self.sel, &mut i.sel);
        std::mem::swap(&mut self.marks, &mut i.marks);
        std::mem::swap(&mut self.tiles, &mut i.tiles);
        std::mem::swap(&mut self.icons, &mut i.icons);
    }

    // Every colour goes through one of these, depending on what it is used for.
    fn ground(&self, c: Rgba) -> Paint {
        Paint::color(if self.c.dark { tone::ground(c) } else { c })
    }
    fn ink(&self, c: Rgba) -> Paint {
        Paint::color(if self.c.dark { tone::ink(c) } else { c })
    }
    fn line(&self, c: Rgba) -> Paint {
        Paint::color(if self.c.dark { tone::line(c) } else { c })
    }
    fn shade(&self, c: Rgba) -> Rgba {
        if self.c.dark { tone::shadow(c) } else { c }
    }
    fn picture(&mut self, b: Arc<Bitmap>) -> Arc<Bitmap> {
        if !self.c.dark {
            return b;
        }
        // The entry holds on to the picture, so its address stays its own.
        let e = self.icons.entry(Arc::as_ptr(&b) as usize).or_insert_with(|| (b.clone(), tone::picture(&b), true));
        e.2 = true;
        e.1.clone().unwrap_or(b)
    }
    fn gradient(&self, g: &Gradient, r: &Rect, m: &Mat, text: bool) -> Option<Paint> {
        if !self.c.dark {
            return gradient_paint(g, r, m);
        }
        let mut g = g.clone();
        g.stops.iter_mut().for_each(|s| s.0 = if text { tone::ink(s.0) } else { tone::ground(s.0) });
        gradient_paint(&g, r, m)
    }

    pub fn run(&mut self, scale: f32) {
        self.c.m = Mat::scale(scale, scale);
        self.fonts.on(scale);
        let (w, h) = (self.l.vw, self.l.vh);
        let root = self.l.root;
        let view = Rect::new(0., 0., w, h);
        let at = self.l.scroll_of(self.d, 0);
        self.c.scrolls(0, at.0, at.1);
        let source = self.bg_source();
        if let Some(c) = source.map(|n| self.l.b[n as usize].style.bg_color).filter(|c| c.a > 0.5) {
            // It is dark already.
            self.c.dark &= tone::light(c) > 0.45;
        }
        // The root (or body) background covers the whole canvas.
        if let Some(n) = source {
            let s = self.l.b[n as usize].style.clone();
            if s.bg_color.a > 0. {
                let p = self.ground(s.bg_color);
                self.c.fill_rect(&view, &p);
            }
            let (sx, sy) = self.l.scroll_of(self.d, 0);
            let (dw, dh) = (self.l.b[0].sw, self.l.b[0].sh);
            let far = if self.l.rtl(0) { view.w - dw } else { 0. };
            let area = if s.bg_fixed { view } else { Rect::new(far - sx, -sy, dw, dh) };
            self.bg_images(&s, &area, &area, &[(0., 0.); 4], &view, false);
        }
        if root == 0 {
            return;
        }
        let stack = self.l.stacks.get(&0).cloned().unwrap_or_default();
        if let Some(i) = stack.iter().position(|s| s.1 == self.l.covered(self.d)) {
            // Nothing below can be seen.
            self.c.fill_rect(&view, &Paint::color(Rgba::u8(0, 0, 0, 1.)));
            stack[i..].iter().for_each(|s| self.layer(s.1));
            return;
        }
        for &(_, b) in stack.iter().filter(|s| s.0 < 0) {
            self.layer(b);
        }
        self.c.save();
        let (sx, sy) = self.l.scroll_of(self.d, 0);
        let r = &self.l.b[root as usize];
        let (x, y) = (r.x - sx, r.y - sy);
        self.box_content(root, x, y);
        self.c.restore();
        for &(_, b) in stack.iter().filter(|s| s.0 >= 0) {
            self.layer(b);
        }
        self.c.clip = self.base.clone();
        self.scrollbars(0, 0., 0.);
    }

    fn bg_source(&self) -> Option<BoxId> {
        let root = self.l.root;
        if root == 0 {
            return None;
        }
        let has = |b: BoxId| {
            let s = &self.l.b[b as usize].style;
            s.bg_color.a > 0. || !s.bg_image.is_empty()
        };
        if has(root) {
            return Some(root);
        }
        let b = self.l.box_of(self.d.body());
        (b != 0 && has(b)).then_some(b)
    }

    /// Paints an out-of-flow-order layer: positioned box or stacking context.
    fn layer(&mut self, b: BoxId) {
        let l = self.l;
        // What is in a drawing comes when its turn is there.
        if l.away(b) || l.in_drawing(b) {
            return;
        }
        let mut v = vec![b];
        let mut p = l.b[b as usize].cp;
        while p != self.troot && p != 0 {
            v.push(p);
            p = l.b[p as usize].cp;
        }
        let (mut x, mut y) = if p == self.troot { self.torg } else { (0., 0.) };
        let mut clips = vec![];
        for &k in v.iter().rev() {
            let e = &l.b[k as usize];
            let fixed = e.style.position == Position::Fixed && e.cp == 0;
            if !fixed {
                if e.cp != 0 && (l.b[e.cp as usize].style.clips() || l.b[e.cp as usize].style.clip.is_some()) {
                    clips.push((e.cp, x, y));
                }
                let (sx, sy) = l.scroll_of(self.d, e.cp);
                x -= sx;
                y -= sy;
            }
            let (dx, dy) = l.sticky(self.d, k);
            x += e.x + dx;
            y += e.y + dy;
        }
        let e = &l.b[b as usize];
        let inline = matches!(e.kind, Kind::Inline);
        let wide = l.wide.contains(&b);
        // Most layers of a long page are somewhere else.
        if !inline && !wide && !e.style.has_transform() && IRect::outer(&self.c.m.map_rect(&e.ink.shift(x, y))).and(&self.base.r).is_empty() {
            return;
        }
        let s = e.style.clone();
        self.c.save();
        self.c.clip = self.base.clone();
        clips.into_iter().for_each(|(b, x, y)| self.clip_box(b, x, y));
        let old = (self.troot, self.torg, self.base.clone());
        if s.has_transform() && !inline {
            let m = pos_matrix(&s, e.w, e.h);
            self.c.m = self.c.m.mul(&Mat::translate(x, y)).mul(&m).mul(&Mat::translate(-x, -y));
            (self.troot, self.torg) = (b, (x, y));
            self.base = self.c.clip.clone();
        }
        // `ink` includes the box's own transform, so test it in the outer space.
        let ink = if s.has_transform() { Rect::new(-1e5, -1e5, 2e5, 2e5) } else { e.ink.shift(x, y) };
        let vis = wide || self.c.visible(&ink) || (inline && !self.c.clip.r.is_empty());
        if vis && s.opacity > 0. && s.clip_rect(e.w, e.h).is_none_or(|r| r.w > 0. && r.h > 0.) {
            self.effects(b, x, y, &s, |p| p.layer_content(b, x, y));
        }
        (self.troot, self.torg, self.base) = old;
        self.c.restore();
    }

    /// Where `b` draws, relative to itself. An inline box does not know about pictures and blocks in its lines.
    fn drawn_in(&self, b: BoxId) -> Option<Rect> {
        let (l, e) = (self.l, &self.l.b[b as usize]);
        if !matches!(e.kind, Kind::Inline) {
            return Some(e.ink);
        }
        if l.stacks.get(&b).is_some_and(|s| !s.is_empty()) {
            return None;
        }
        let frags = l.b[e.cp as usize].inl.iter().flat_map(|i| &i.lines).flat_map(|n| &n.frags).filter(|f| f.layer == b);
        let of = |f: &Frag| if matches!(f.k, FragKind::Atom) { l.b[f.b as usize].ink } else { Rect::new(0., 0., f.w, f.h).inflate(f.h * 0.3) };
        Some(frags.fold(e.ink, |r, f| r.union(&of(f).shift(f.x - e.x, f.y - e.y))))
    }

    /// Runs `f` inside whatever offscreen layers the style's group effects need.
    fn effects(&mut self, b: BoxId, x: f32, y: f32, s: &Rc<Style>, f: impl FnOnce(&mut Self)) {
        let (w, h) = (self.l.b[b as usize].w, self.l.b[b as usize].h);
        let bx = Rect::new(x, y, w, h);
        let k = self.c.m.mean_scale();
        let outer = self.base.clone();
        if let Some(q) = s.clip_rect(w, h) {
            self.c.clip_rrect(&q.shift(x, y), [(0., 0.); 4]);
            self.base = self.c.clip.clone();
        }
        if s.clip_path != ClipPath::None {
            self.clip_shape(&s.clip_path, &bx);
            // Layers inside start from here.
            self.base = self.c.clip.clone();
        }
        let masked = s.mask_image.iter().any(|m| m.is_some());
        // What is hidden does not change what is below it either.
        if !s.backdrop.is_empty() && s.visible {
            self.c.save();
            self.c.clip_rrect(&bx, radii(s, w, h));
            if masked {
                self.c.push_layer(None);
                self.mask(b, s, &bx);
                self.c.pop_clip();
            }
            self.c.filter_below(&s.backdrop, s.opacity);
            self.c.restore();
        }
        // What blends inside only sees what is inside.
        let alone = self.l.is_ctx(b) && self.l.stacks.get(&b).is_some_and(|v| v.iter().any(|k| self.l.b[k.1 as usize].style.blend != Blend::Normal));
        if s.opacity >= 1. && s.filter.is_empty() && s.blend == Blend::Normal && !masked && !alone {
            f(self);
            self.base = outer;
            return;
        }
        let wide = self.l.wide.contains(&b);
        let ink = self.drawn_in(b).filter(|_| !s.has_transform() && !wide).map(|r| IRect::outer(&self.c.m.map_rect(&r.shift(x, y).inflate(1.))));
        // Shadows fall to the side that the element was turned to, and their blur is meant twice as large as in `box-shadow`.
        let (m, n) = (self.c.m.0, k.max(1e-6));
        let filters = s.filter.iter().map(|f| match f {
            FOp::Drop(q) => FOp::Drop(Shadow { x: (m[0] * q.x + m[2] * q.y) / n, y: (m[1] * q.x + m[3] * q.y) / n, blur: q.blur * 2., ..*q }),
            f => *f,
        });
        let mut fx = Fx { opacity: s.opacity, blend: s.blend, ..Fx::filter(filters.collect(), k) };
        crate::svg::add_filter(self.d, &s.filter, &mut fx);
        // Filters read beyond the clip.
        let own = self.c.clip.clone();
        // What clips `b` need not clip boxes that belong further out.
        let out = wide && !masked;
        if out {
            self.c.clip = self.base.clone();
        }
        self.c.push_layer_for(ink.as_ref(), fx.reach);
        self.base = self.c.clip.clone();
        if out {
            self.c.clip = own;
        }
        f(self);
        self.c.clip = std::mem::replace(&mut self.base, outer);
        if masked {
            self.c.push_layer(None);
            self.mask(b, s, &bx);
            self.c.pop_mask(By::Alpha);
        }
        self.c.pop_layer(fx);
    }

    /// Draws the mask of `b`, whose place is `r`.
    fn mask(&mut self, b: BoxId, s: &Style, r: &Rect) {
        let mut m = Style::default();
        (m.bg_image, m.bg_pos, m.bg_size, m.bg_repeat) = (s.mask_image.clone(), s.mask_pos.clone(), s.mask_size.clone(), s.mask_repeat.clone());
        (m.bg_clip, m.bg_origin) = (s.mask_clip.clone(), s.mask_origin.clone());
        let (rad, e) = (radii(s, r.w, r.h), &self.l.b[b as usize]);
        let all: [f32; 4] = std::array::from_fn(|i| e.bw[i] + e.pad[i]);
        let boxes = [(*r, rad), (r.inset(e.bw), inner_radii(&rad, e.bw)), (r.inset(all), inner_radii(&rad, all))];
        // More than a few would take forever.
        let comp = if s.mask_image.len() > 6 { &[Compose::Add] } else { &s.mask_comp[..] };
        self.mask_from(&m, comp, &boxes, 0);
    }
    /// What the layers from `i` on make together; the first one is on top.
    fn mask_from(&mut self, m: &Style, comp: &[Compose], boxes: &[(Rect, Radii); 3], i: usize) {
        let own = |me: &mut Self| {
            let of = |v: &[BgBox]| match v[i % v.len()] {
                BgBox::Padding => 1,
                BgBox::Content => 2,
                _ => 0,
            };
            let (origin, (area, rad)) = (boxes[of(&m.bg_origin)].0, boxes[of(&m.bg_clip)]);
            me.bg_image(m, i, &origin, &area, &rad, &area, false);
        };
        if i + 1 >= m.bg_image.len() {
            return own(self);
        }
        let rest = |me: &mut Self| me.mask_from(m, comp, boxes, i + 1);
        match comp[i % comp.len()] {
            Compose::Add => {
                rest(self);
                own(self);
            }
            Compose::Intersect => {
                rest(self);
                self.cut(By::Alpha, own);
            }
            Compose::Subtract => {
                own(self);
                self.cut(By::Hole, rest);
            }
            Compose::Exclude => {
                self.c.push_layer(None);
                rest(self);
                self.cut(By::Hole, own);
                self.c.pop_layer(Fx::new(1., Blend::Normal));
                self.c.push_layer(None);
                own(self);
                self.cut(By::Hole, rest);
                self.c.pop_layer(Fx::new(1., Blend::Normal));
            }
        }
    }
    fn cut(&mut self, by: By, f: impl Fn(&mut Self)) {
        self.c.push_layer(None);
        f(self);
        self.c.pop_mask(by);
    }

    fn clip_shape(&mut self, cp: &ClipPath, r: &Rect) {
        let p = match cp {
            ClipPath::Inset(i, rad) => {
                let (q, k) = inset_clip(i, rad, r);
                return self.c.clip_rrect(&q, k);
            }
            ClipPath::Url(id) => {
                let n = self.d.by_id(id.as_str());
                if self.d.tag(n) != "clipPath" {
                    return;
                }
                let (q, odd) = crate::svg::clip_path(self.d, self.st, self.fonts, n, &Rect::new(0., 0., r.w, r.h), r.w, r.h);
                return self.c.clip_path(&q.transform(&Mat::translate(r.x, r.y)), odd);
            }
            cp => match clip_outline(cp, r) {
                Some(p) => p,
                None => return,
            },
        };
        self.c.clip_path(&p, false);
    }

    fn layer_content(&mut self, b: BoxId, x: f32, y: f32) {
        if matches!(self.l.b[b as usize].kind, Kind::Inline) {
            // Fragments live in the container, whose origin is ours minus our offset.
            let e = &self.l.b[b as usize];
            let (cx, cy, c) = (x - e.x, y - e.y, e.cp);
            self.lines(c, cx, cy, b);
            if self.l.is_ctx(b) {
                for (_, k) in self.l.stacks.get(&b).cloned().unwrap_or_default() {
                    self.layer(k);
                }
            }
            return;
        }
        let stack = if self.l.is_ctx(b) { self.l.stacks.get(&b).cloned().unwrap_or_default() } else { vec![] };
        self.decor(b, x, y);
        for &(_, k) in stack.iter().filter(|s| s.0 < 0) {
            self.layer(k);
        }
        self.c.save();
        self.inside(b, x, y);
        self.c.restore();
        self.outline(b, x, y);
        for &(_, k) in stack.iter().filter(|s| s.0 >= 0) {
            self.layer(k);
        }
    }

    /// A box painted atomically: decorations, then contents.
    fn box_content(&mut self, b: BoxId, x: f32, y: f32) {
        self.decor(b, x, y);
        self.c.save();
        self.inside(b, x, y);
        self.c.restore();
        self.outline(b, x, y);
    }

    fn inside(&mut self, b: BoxId, x: f32, y: f32) {
        if self.l.b[b as usize].style.clips() && b != self.l.root {
            self.clip_box(b, x, y);
            if self.c.clip.r.is_empty() {
                return;
            }
        }
        let clip = self.c.clip.clone();
        self.flow(b, x, y, true);
        self.flow(b, x, y, false);
        self.c.clip = clip;
        self.scrollbars(b, x, y);
    }

    /// Clips to the padding box, or the content box for replaced elements.
    fn clip_box(&mut self, b: BoxId, x: f32, y: f32) {
        let e = &self.l.b[b as usize];
        let r = Rect::new(x, y, e.w, e.h);
        let s = &e.style;
        if let Some(q) = s.clip_rect(e.w, e.h) {
            self.c.clip_rrect(&q.shift(x, y), [(0., 0.); 4]);
        }
        if !s.clips() {
            return;
        }
        let mut i = e.bw;
        if matches!(e.kind, Kind::Rep(_)) {
            i = std::array::from_fn(|k| e.bw[k] + e.pad[k]);
        } else if self.d.is_field(e.node) || self.d.tag(e.node) == "select" && !is_list(self.d, e.node) {
            (i[1], i[3]) = (e.bw[1] + e.pad[1], e.bw[3] + e.pad[3]);
            if s.appearance && self.d.is_html(e.node, "select") {
                i[if s.rtl { 3 } else { 1 }] += 16.;
            }
        }
        let rad = inner_radii(&radii(s, e.w, e.h), i);
        let mut q = r.inset(i);
        // An axis that stays visible is not clipped.
        if s.overflow_x == Overflow::Visible && s.held() & hold::PAINT == 0 {
            (q.x, q.w) = (q.x - 1e5, q.w + 2e5);
        }
        if s.overflow_y == Overflow::Visible && s.held() & hold::PAINT == 0 {
            (q.y, q.h) = (q.y - 1e5, q.h + 2e5);
        }
        self.c.clip_rrect(&q, rad);
    }

    /// In-flow descendants: block backgrounds first, then floats, text and replaced content.
    fn flow(&mut self, b: BoxId, x: f32, y: f32, back: bool) {
        let l = self.l;
        let e = &l.b[b as usize];
        let (sx, sy) = if b == l.root { (0., 0.) } else { l.scroll_of(self.d, b) };
        if (sx, sy) != (0., 0.) || back && b != l.root && e.style.clips() {
            self.c.scrolls(e.node, sx, sy);
        }
        let (x, y) = (x - sx, y - sy);
        if let Kind::Rep(r) = e.kind {
            if !back {
                self.replaced(b, r, x, y);
            }
            return;
        }
        if let (false, Some(m), Some(b0)) = (back, &e.marker, e.base) {
            self.marker(b, m, x, if e.node == 0 { y } else { y + b0 });
        }
        if let Some(i) = &e.inl {
            if !back {
                for t in &i.items {
                    if let Item::Float(k) = *t {
                        let c = &l.b[k as usize];
                        if !l.is_layer(k) && self.c.visible(&c.ink.shift(x + c.x, y + c.y)) {
                            self.box_content(k, x + c.x, y + c.y);
                        }
                    }
                }
                self.lines(b, x, y, 0);
            }
            return;
        }
        for &k in &e.kids {
            if l.is_layer(k) {
                continue;
            }
            let c = &l.b[k as usize];
            let (kx, ky) = (x + c.x, y + c.y);
            if !self.c.visible(&c.ink.shift(kx, ky)) || l.away(k) {
                continue;
            }
            // Items are painted one after the other, each with all that is in it.
            if c.style.float != Float::None || matches!(e.kind, Kind::Flex | Kind::Grid) {
                if !back {
                    self.box_content(k, kx, ky);
                }
                continue;
            }
            if back {
                self.decor(k, kx, ky);
            }
            if c.style.clips() {
                self.c.save();
                self.clip_box(k, kx, ky);
                if !self.c.clip.r.is_empty() {
                    self.flow(k, kx, ky, back);
                    if !back {
                        self.scrollbars(k, kx, ky);
                    }
                }
                self.c.restore();
            } else {
                self.flow(k, kx, ky, back);
            }
            if !back {
                self.outline(k, kx, ky);
            }
        }
    }

    /// Line boxes of an inline container. `only` restricts painting to one inline layer.
    fn lines(&mut self, b: BoxId, x: f32, y: f32, only: BoxId) {
        let l = self.l;
        let Some(inl) = &l.b[b as usize].inl else { return };
        for ln in &inl.lines {
            // Tall inline content can poke out of its line, so test generously.
            if !self.c.visible(&Rect::new(x - 1e4, y + ln.y - ln.h * 2. - 20., 2e4, ln.h * 5. + 40.)) {
                continue;
            }
            for f in &ln.frags {
                if f.layer != only {
                    continue;
                }
                let (fx, fy) = (x + f.x, y + f.y);
                match &f.k {
                    FragKind::Atom => {
                        if !l.is_layer(f.b) && self.c.visible(&l.b[f.b as usize].ink.shift(fx, fy)) {
                            self.box_content(f.b, fx, fy);
                        }
                    }
                    FragKind::Box { first, last } => {
                        let s = l.b[f.b as usize].style.clone();
                        if s.visible {
                            let mut bw = s.border_w;
                            if !first {
                                bw[3] = 0.;
                            }
                            if !last {
                                bw[1] = 0.;
                            }
                            let r = Rect::new(fx, fy, f.w, f.h);
                            self.decor_at(f.b, &s, &r, bw, (*first, *last));
                            if s.outlined() > 0. {
                                self.outline_at(&s, &r);
                            }
                        }
                    }
                    FragKind::Text { s, g, base, .. } => self.text(f, *s, g, fx, y + base),
                }
            }
        }
        if self.caret.0 && only == 0 {
            self.draw_caret(b, x, y);
        }
    }

    fn marker(&mut self, b: BoxId, m: &str, x: f32, base: f32) {
        let e = &self.l.b[b as usize];
        let (inside, right) = (e.node == 0, e.w);
        let s = self.st.pseudos.get(&(e.node, Pseudo::Marker)).filter(|_| !inside).unwrap_or(&e.style).clone();
        let (rtl, fs, color) = (e.style.rtl, s.font_size, s.color);
        let set = self.fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
        if !sign(m) {
            let g = self.fonts.line(&set, fs, m, rtl);
            let w: f32 = g.iter().map(|g| g.adv).sum();
            return self.glyphs(&g, if rtl { x + right } else { x - w }, base, fs, &self.ink(color));
        }
        let asc = self.fonts.metrics(&set, fs).asc;
        let ((all, w), third) = (sign_size(m, asc, fs), (asc * 2. / 3.).floor());
        let arrow = m >= "\u{4}";
        let (gap, own, top) = if arrow { (fs * 0.4, 0., base - w) } else { (third + 7., if inside { 1. } else if rtl { 2. } else { 0. }, (base - asc + (3. * (asc - third) / 2.).floor()).round()) };
        let left = match (inside, rtl) {
            (true, true) => x + right - w - 2. * own,
            (true, _) => x,
            (_, true) => x + right + gap - if arrow { 0. } else { all },
            _ => x - gap - if arrow { all } else { 0. },
        } + own;
        let left = if arrow { left } else { left.round() };
        let r = Rect::new(left, top, w, w);
        let mut p = Path::new();
        match m {
            "\u{1}" => p.ellipse(r.x + w / 2., r.y + w / 2., w / 2., w / 2.),
            "\u{2}" => {
                p.ellipse(r.x + w / 2., r.y + w / 2., w / 2., w / 2.);
                let q = stroke(&p, &Stroke::new(1.), &self.c.m);
                return self.c.fill_polys(q, false, &self.ink(color));
            }
            "\u{3}" => return self.c.fill_rect(&r, &self.ink(color)),
            _ => {
                let of = match (m, rtl) {
                    ("\u{5}", _) => [(0., 0.07), (1., 0.07), (0.5, 0.93)],
                    (_, true) => [(1., 0.), (0.14, 0.5), (1., 1.)],
                    _ => [(0., 0.), (0.86, 0.5), (0., 1.)],
                };
                p.move_to(r.x + of[0].0 * w, r.y + of[0].1 * w);
                p.line_to(r.x + of[1].0 * w, r.y + of[1].1 * w);
                p.line_to(r.x + of[2].0 * w, r.y + of[2].1 * w);
                p.close();
            }
        }
        self.c.fill_path(&p, false, &self.ink(color));
    }

    // ---------------------------------------------------------------- text

    pub fn glyphs(&mut self, g: &[Glyph], mut x: f32, base: f32, size: f32, paint: &Paint) {
        let m = self.c.m;
        let k = m.0[0];
        let grown = g.iter().filter(|q| q.id != u16::MAX).map(|q| self.fonts.grown(q.face)).fold(1., f32::max);
        if m.axis_aligned() && (m.0[3] - k).abs() < 1e-4 && size * k * grown < 200. {
            let line = m.apply(0., base).1.round() as i32;
            let mut by = line;
            let mut run = Vec::with_capacity(g.len());
            let (mut key, mut x0) = (size.to_bits() as u64 ^ (k.to_bits() as u64) << 32, None);
            for q in g {
                if q.id != u16::MAX {
                    let dx = k * x + m.0[4];
                    let fx = dx.floor();
                    let mut sub = ((dx - fx) * 4.).round() as i32;
                    let mut px = fx as i32;
                    if sub == 4 {
                        (sub, px) = (0, px + 1);
                    }
                    let bm = self.fonts.raster(q.face, q.id, size * k, sub as u8);
                    if !matches!(*bm, GlyphBm::Empty) {
                        let at = px - *x0.get_or_insert(px);
                        key = damage::mix(key, (q.face as u64) << 48 | (q.id as u64) << 32 | (at as u32 as u64) << 2 | sub as u64);
                        run.push((bm, px, by));
                    }
                } else if q.face != 0 || by != line {
                    // Marks are above or below the letters.
                    by = m.apply(0., base + q.down()).1.round() as i32;
                    key = damage::mix(key, (by - line) as u32 as u64);
                }
                x += q.adv;
            }
            return self.c.glyphs(run, key, paint);
        }
        places(g, |_| 0., |q, dx, dy| {
            if let Some(i) = self.fonts.insts.get(q.face as usize) {
                let p = i.outline(q.id, size);
                let polys = p.flatten(&m.mul(&Mat::translate(x + dx, base + dy)));
                self.c.fill_polys(polys, false, paint);
            }
        });
    }

    /// The outlines of glyphs, for `-webkit-text-stroke`.
    fn glyph_lines(&mut self, g: &[Glyph], x: f32, base: f32, s: &Style) {
        let paint = self.ink(s.ink.text_line_c.unwrap_or(s.color));
        let pen = Stroke { miter: 4., ..Stroke::new(s.ink.text_line) };
        places(g, |_| 0., |q, dx, dy| {
            if let Some(i) = self.fonts.insts.get(q.face as usize) {
                let p = i.outline(q.id, s.font_size).transform(&Mat::translate(x + dx, base + dy));
                self.c.fill_polys(stroke(&p, &pen, &self.c.m), false, &paint);
            }
        });
    }

    fn text(&mut self, f: &Frag, start: u32, g: &[Glyph], x: f32, base: f32) {
        let s = self.l.b[f.b as usize].style.clone();
        if !s.visible || s.font_size < 0.5 {
            return;
        }
        for q in s.ink.text_shadow.iter().rev() {
            if q.blur > 0.3 {
                let r = Rect::new(x + q.x, base + q.y - f.h, f.w, f.h * 1.6).inflate(q.blur * 2.);
                let fx = Fx::filter(vec![FOp::Blur(q.blur / 2.)], self.c.m.mean_scale());
                self.c.push_layer_for(Some(&IRect::outer(&self.c.m.map_rect(&r))), fx.reach);
                self.glyphs(g, x + q.x, base + q.y, s.font_size, &Paint::color(self.shade(q.color)));
                self.c.pop_layer(fx);
            } else {
                self.glyphs(g, x + q.x, base + q.y, s.font_size, &Paint::color(self.shade(q.color)));
            }
        }
        let color = s.ink.text_fill.unwrap_or(s.color);
        // Decorations propagate from every ancestor up to the nearest atomic box.
        let mut deco: Vec<(Rc<Style>, u8)> = vec![];
        let mut p = f.b;
        while p != 0 {
            let e = &self.l.b[p as usize];
            if matches!(e.kind, Kind::Text(_)) {
                // It has the style of the box around it.
                p = e.parent;
                continue;
            }
            if e.style.deco_line != 0 {
                deco.push((e.style.clone(), e.style.deco_line));
            }
            if e.style.float != Float::None || matches!(e.style.position, Position::Absolute | Position::Fixed) || e.style.display == Display::InlineBlock {
                break;
            }
            p = e.parent;
        }
        let sel = self.sel.iter().find(|q| q.0 == f.b).copied();
        // Text alone does not need them.
        let marks = if self.marks.is_empty() { vec![] } else { self.marks.get(&f.b).cloned().unwrap_or_default() };
        let m = if deco.is_empty() && sel.is_none() && marks.is_empty() { Metrics::default() } else {
            let set = self.fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
            self.fonts.metrics(&set, s.font_size)
        };
        // Where the letters reach across the line is a gap.
        let line = |me: &mut Self, st: &Style, y: f32, th: f32, gaps: &[(f32, f32)]| {
            let c = me.ink(st.deco_color.unwrap_or(st.ink.text_fill.unwrap_or(st.color)));
            let wavy = st.kept("text-decoration-style").is_some_and(|v| &**v == "wavy");
            let mut from = x;
            for &(a, z) in gaps.iter().chain([&(x + f.w, x + f.w)]) {
                let to = a.min(x + f.w);
                if to > from && wavy {
                    let (high, half) = ((3. * th + 0.5).round() + 0.5, 1. + (2. * th + 0.5).round());
                    me.c.fill_polys(stroke(&wave((from, to), x, y + th / 2., high, half), &Stroke::new(th), &me.c.m), false, &c);
                } else if to > from && matches!(st.deco_style, BorderStyle::Dashed | BorderStyle::Dotted) {
                    let mut p = Path::new();
                    p.move_to(from, y + th / 2.);
                    p.line_to(to, y + th / 2.);
                    let k = if st.deco_style == BorderStyle::Dotted { 1. } else { 3. };
                    me.c.fill_polys(stroke(&p, &Stroke { dash: vec![th * k, th * k], offset: from - x, ..Stroke::new(th) }, &me.c.m), false, &c);
                } else if to > from {
                    me.c.fill_rect(&Rect::new(from, y, to - from, th), &c);
                    if st.deco_style == BorderStyle::Double {
                        me.c.fill_rect(&Rect::new(from, y + th + 1., to - from, th), &c);
                    }
                }
                from = from.max(z);
            }
        };
        let thick = |st: &Style| {
            let font = || st.kept("text-decoration-thickness").is_some_and(|v| &**v == "from-font");
            st.deco_thick.unwrap_or_else(|| if m.underline.1 > 0. && font() { m.underline.1 } else { st.font_size / 10. }).max(1.).round()
        };
        for (st, l) in deco.iter().rev() {
            let th = thick(st);
            if l & UNDERLINE != 0 {
                let off = match st.kept("text-underline-position") {
                    Some(v) if v.contains("under") => m.desc + st.deco_offset.unwrap_or(0.),
                    Some(v) if v.contains("from-font") => -m.underline.0 - th / 2. + st.deco_offset.unwrap_or(0.),
                    // Near the letters, and further from thicker lines.
                    _ => st.deco_offset.unwrap_or((th / 2.).ceil().max(1.)),
                };
                let mut y = (base + off).round();
                if st.kept("text-decoration-style").is_some_and(|v| &**v == "wavy") {
                    y += th + 1.;
                }
                let gaps = if s.kept("text-decoration-skip-ink").is_some_and(|v| &**v == "none") { vec![] } else { self.dips(g, f.b, start, x, (y - base, if st.deco_style == BorderStyle::Double { 2. * th + 1. } else { th }), s.font_size) };
                line(self, st, y, th, &gaps);
            }
            if l & OVERLINE != 0 {
                line(self, st, (base - m.asc - th).round(), th, &[]);
            }
        }
        let own = if sel.is_none() && marks.is_empty() { 0 } else { self.item_start(f.b) };
        // Behind the glyphs of those parts.
        let behind = marks.iter().filter(|m| m.behind.a > 0.).map(|m| (m.from, m.to, m.behind)).chain(sel.map(|(_, a, z)| (a, z, Rgba::u8(76, 141, 255, 0.45))));
        for (a, z, color) in behind {
            let (mut x0, mut x1, mut cx) = (None, 0., x);
            for q in g {
                let at = start + q.cl - own;
                if at >= a && at < z {
                    x0 = x0.or(Some(cx));
                    x1 = cx + q.adv;
                }
                cx += q.adv;
            }
            if let Some(x0) = x0 {
                self.c.fill_rect(&Rect::new(x0, base - m.asc, x1 - x0, m.asc + m.desc), &Paint::color(color));
            }
        }
        let around = s.ink.text_line > 0.;
        if around && s.ink.line_first {
            self.glyph_lines(g, x, base, &s);
        }
        if marks.iter().any(|m| m.ink.is_some()) {
            let ink = |q: &Glyph| marks.iter().rev().filter(|m| (m.from..m.to).contains(&(start + q.cl - own))).find_map(|m| m.ink);
            let mut at = x;
            for g in g.chunk_by(|a, b| ink(a) == ink(b)) {
                let paint = ink(&g[0]).map_or_else(|| self.ink(color), Paint::color);
                self.glyphs(g, at, base, s.font_size, &paint);
                at += g.iter().map(|q| q.adv).sum::<f32>();
            }
        } else if color.a > 0. {
            self.glyphs(g, x, base, s.font_size, &self.ink(color));
        }
        if around && !s.ink.line_first {
            self.glyph_lines(g, x, base, &s);
        }
        for (st, l) in deco.iter().rev() {
            if l & LINE_THROUGH != 0 {
                let th = thick(st);
                line(self, st, (base - m.asc / 3. - th / 2.).round(), th, &[]);
            }
        }
    }

    /// Where letters reach across a line under them: `at` has how far below it is, and how thick.
    fn dips(&mut self, g: &[Glyph], b: BoxId, start: u32, x: f32, at: (f32, f32), size: f32) -> Vec<(f32, f32)> {
        let mut out: Vec<(f32, f32)> = vec![];
        let (top, end, more) = (at.0 / size, (at.0 + at.1) / size, at.1.min(13.));
        let c = self.l.b[b as usize].cp;
        let text = self.l.b[c as usize].inl.as_ref().map(|i| &*i.text);
        places(g, |_| 0., |q, dx, dy| {
            let low = self.fonts.low(q.face, q.id);
            if low.is_empty() {
                return;
            }
            // Signs as wide as they are high stand on the line.
            if text.and_then(|t| t.get((start + q.cl) as usize..)?.chars().next()).is_some_and(|c| matches!(c, '\u{2e80}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')) {
                return;
            }
            // Those that only just touch it do not count.
            let (top, end) = (top + (0.35 - dy) / size, end - dy / size);
            let (mut l, mut r) = (f32::INFINITY, f32::NEG_INFINITY);
            for &((x0, y0), (x1, y1)) in low.iter() {
                if y0.max(y1) < top || y0.min(y1) > end {
                    continue;
                }
                let at = |y: f32| if y0 == y1 { x0 } else { x0 + (x1 - x0) * ((y - y0) / (y1 - y0)).clamp(0., 1.) };
                for x in [at(top), at(end)].into_iter().chain((y0 == y1).then_some(x1)) {
                    (l, r) = (l.min(x), r.max(x));
                }
            }
            if l <= r {
                let (l, r) = (x + dx + l * size - more, x + dx + r * size + more);
                match out.last_mut() {
                    Some(o) if l <= o.1 => *o = (o.0.min(l), o.1.max(r)),
                    _ => out.push((l, r)),
                }
            }
        });
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Where a text box's own characters start in its container's text.
    fn item_start(&self, b: BoxId) -> u32 {
        let c = self.l.b[b as usize].cp;
        self.l.b[c as usize].inl.iter().flat_map(|i| &i.items).find_map(|i| if let Item::Text { b: k, s, .. } = i { (*k == b).then_some(*s) } else { None }).unwrap_or(0)
    }

    /// Caret and selection of the focused text field.
    fn draw_caret(&mut self, b: BoxId, x: f32, y: f32) {
        let p = self.l.b[b as usize].parent;
        let n = self.l.b[p as usize].node;
        if n == 0 || n != self.d.focus || !crate::css::select::is_text_input(self.d, n) {
            return;
        }
        let Some((a, z)) = self.l.input_sel(self.d, n) else { return };
        let s = self.l.b[b as usize].style.clone();
        let (cx, cy, ch) = self.l.caret(b, z);
        if a == z {
            if self.caret.1 {
                // At the start of a line on the right there is no room behind it.
                let cx = if s.rtl { cx.min(self.l.b[b as usize].w - 1.) } else { cx };
                self.c.fill_rect(&Rect::new((x + cx).round(), y + cy, 1., ch), &self.ink(self.l.b[p as usize].style.kept_color("caret-color").unwrap_or(self.l.b[p as usize].style.color)));
            }
        } else {
            let (a, z) = (a.min(z), a.max(z));
            let sel = Paint::color(Rgba::u8(76, 141, 255, 0.4));
            let Some(inl) = &self.l.b[b as usize].inl else { return };
            for ln in &inl.lines {
                for f in &ln.frags {
                    if let FragKind::Text { s, e, .. } = &f.k {
                        let (x0, x1) = (f.x_of(&inl.text, a.max(*s)), f.x_of(&inl.text, z.min(*e)));
                        if a.max(*s) < z.min(*e) {
                            self.c.fill_rect(&Rect::new(x + f.x + x0.min(x1), y + ln.y, (x1 - x0).abs(), ln.h), &sel);
                        }
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------- boxes

    fn decor(&mut self, b: BoxId, x: f32, y: f32) {
        let e = &self.l.b[b as usize];
        let s = e.style.clone();
        if !s.visible {
            return;
        }
        if let Some(c) = self.l.cuts.get(&b).cloned() {
            // One box, of which each column shows a part.
            for (i, (p, before)) in c.parts.iter().enumerate() {
                let (up, down) = (if i == 0 { 1e5 } else { 0. }, if i + 1 == c.parts.len() { 1e5 } else { 0. });
                self.c.save();
                self.c.clip_rect(&Rect::new(x + p.x - 1e5, y + p.y - up, p.w + 2e5, p.h + up + down));
                self.decor_at(b, &s, &Rect::new(x + p.x, y + p.y - before, p.w, c.h), e.bw, (true, true));
                self.c.restore();
            }
            if !c.parts.is_empty() {
                return;
            }
            self.decor_whole(b, x, y);
            if let Some((st, w, col)) = crate::css::edge::between_columns(&s) {
                for &(at, top, h) in &c.rules {
                    self.edges(&[st; 4], [col; 4], &Rect::new(x + at - w / 2., y + top, w, h), &[(0., 0.); 4], [0., 0., 0., w]);
                }
            }
            return;
        }
        self.decor_whole(b, x, y);
    }
    fn decor_whole(&mut self, b: BoxId, x: f32, y: f32) {
        let e = &self.l.b[b as usize];
        let s = e.style.clone();
        let skip_bg = Some(b) == self.bg_source();
        let mut r = Rect::new(x, y, e.w, e.h);
        if e.kind == Kind::Table {
            let (above, below) = crate::layout::captions(&self.l.b, b);
            (r.y, r.h) = (y + above, e.h - above - below);
        }
        if skip_bg {
            let mut n = (*s).clone();
            n.bg_color = Rgba::CLEAR;
            n.bg_image = Rc::new([]);
            return self.decor_at(b, &Rc::new(n), &r, e.bw, (true, true));
        }
        if let Some(k) = crate::layout::legend(&self.l.b, b) {
            // The border runs through the middle of the legend and stops beside it.
            let k = &self.l.b[k as usize];
            let d = (k.y + (k.h - e.bw[0]) / 2.).max(0.);
            let (r, bw) = (Rect::new(x, y + d, e.w, e.h - d), e.bw);
            let mut n = (*s).clone();
            n.border_c = [Some(Rgba::CLEAR); 4];
            n.own = None;
            self.decor_at(b, &Rc::new(n), &r, bw, (true, true));
            let (x0, x1, y1) = (x + k.x, x + k.x + k.w, y + k.y + k.h);
            for c in [Rect::new(r.x, r.y, x0 - r.x, r.h), Rect::new(x1, r.y, r.right() - x1, r.h), Rect::new(x0, y1, x1 - x0, r.bottom() - y1)] {
                self.c.save();
                self.c.clip_rect(&c);
                self.border(&s, &r, &radii(&s, r.w, r.h), bw);
                self.c.restore();
            }
            return;
        }
        self.decor_at(b, &s, &r, e.bw, (true, true));
        if e.node != 0 && e.pseudo.is_none() && s.appearance && self.d.is_html(e.node, "select") && !is_list(self.d, e.node) {
            let (cx, cy) = (if s.rtl { x + 9. } else { x + e.w - 9. }, y + e.h / 2. - 1.);
            let mut p = Path::new();
            p.move_to(cx - 4., cy - 1.5);
            p.line_to(cx, cy + 2.5);
            p.line_to(cx + 4., cy - 1.5);
            let polys = stroke(&p, &Stroke::new(1.5), &self.c.m);
            self.c.fill_polys(polys, false, &self.ink(s.color));
        }
    }

    /// A field or button that a page has given neither a border nor a background looks like the ones of the system.
    fn look(&self, b: BoxId, s: &Rc<Style>) -> Option<Rc<Style>> {
        let e = &self.l.b[b as usize];
        let tag = if e.pseudo == Some(Pseudo::FileButton) { "button" } else { self.d.tag(e.node) };
        if e.node == 0 || !s.appearance || !matches!(tag, "input" | "button" | "select" | "textarea") || e.pseudo.is_some() && tag != "button" || !self.d.is_html(e.node, self.d.tag(e.node)) {
            return None;
        }
        let gray = |a: f32| Rgba::u8(118, 118, 118, a);
        let c = s.border_c[0].unwrap_or(s.color);
        let plain = match s.border_s[0] {
            BorderStyle::Outset => s.border_w == [2.; 4] && [Rgba::BLACK, Rgba::WHITE, gray(0.3)].contains(&c),
            BorderStyle::Inset => s.border_w == [2.; 4] && [gray(1.), gray(0.3)].contains(&c),
            BorderStyle::Solid => s.border_w == [1.; 4] && (matches!(tag, "select" | "textarea") && [gray(1.), gray(0.3)].contains(&c) || matches!(e.kind, Kind::Rep(Rep::Control)) && [Rgba::BLACK, Rgba::WHITE, gray(0.3)].contains(&c)),
            _ => false,
        };
        let even = (1..4).all(|i| s.border_s[i] == s.border_s[0] && s.border_c[i] == s.border_c[0]);
        let round = radii(s, e.w, e.h).iter().any(|q| q.0 > 0.);
        if !plain || !even || round || !crate::css::values::of_fields(s.bg_color) || s.bg_image.iter().any(|i| i.is_some()) {
            return None;
        }
        let r = Len::Px(if tag == "button" || s.border_s[0] == BorderStyle::Outset || tag == "select" || matches!(e.kind, Kind::Rep(_)) { 3. } else { 2. });
        let c = Some(gray(if c.a < 1. { 0.3 } else { 1. }));
        let mut n = Style { border_w: [1.; 4], border_s: [BorderStyle::Solid; 4], ..(**s).clone() };
        n.border_c = [c; 4];
        n.radius = std::array::from_fn(|_| (r.clone(), r.clone()));
        Some(Rc::new(n))
    }

    fn decor_at(&mut self, b: BoxId, s: &Rc<Style>, r: &Rect, bw: [f32; 4], ends: (bool, bool)) {
        let own = self.look(b, s);
        let (s, bw) = own.as_ref().map_or((s, bw), |s| (s, s.border_w));
        // Also a line without height can throw a shadow.
        let flat = r.w <= 0. || r.h <= 0.;
        if flat && s.shadow.is_empty() {
            return;
        }
        let mut rad = radii(s, r.w, r.h);
        if !ends.0 {
            (rad[0], rad[3]) = ((0., 0.), (0., 0.));
        }
        if !ends.1 {
            (rad[1], rad[2]) = ((0., 0.), (0., 0.));
        }
        for q in s.shadow.iter().rev().filter(|q| !q.inset && q.color.a > 0.) {
            let sr = r.shift(q.x, q.y).inflate(q.spread);
            // A corner that is hardly round stays like that.
            let grow = |v: f32| if v < q.spread { 1. + (v / q.spread - 1.).powi(3) } else { 1. };
            let k = |v: f32| if v > 0. { (v + q.spread * grow(v)).max(0.) } else { 0. };
            self.c.shadow(&sr, rad.map(|v| (k(v.0), k(v.1))), q.blur, self.shade(q.color), (!flat).then_some((r, rad)));
        }
        if flat {
            return;
        }
        let boxes = |k: BgBox, me: &Self| -> (Rect, Radii) {
            match k {
                BgBox::Border => (*r, rad),
                BgBox::Padding | BgBox::Text => (r.inset(bw), inner_radii(&rad, bw)),
                BgBox::Content => {
                    let p = me.l.b[b as usize].pad;
                    let i = std::array::from_fn(|i| bw[i] + p[i]);
                    (r.inset(i), inner_radii(&rad, i))
                }
            }
        };
        // Below an opaque line around round corners the background ends halfway, or it would shine through the outer edge.
        let k = self.c.m.mean_scale();
        let hides = |i: usize| bw[i] * k >= 1.5 && s.border_c[i].unwrap_or(s.color).a >= 1. && !matches!(s.border_s[i], BorderStyle::Dashed | BorderStyle::Dotted);
        let hidden = rad.iter().any(|v| v.0 > 0.) && (0..4).all(hides);
        let below = |k0: BgBox, me: &Self| -> (Rect, Radii) {
            if !hidden || k0 != BgBox::Border {
                return boxes(k0, me);
            }
            let i = std::array::from_fn(|i| (bw[i] * k / if s.border_s[i] == BorderStyle::Double { 6. } else { 2. }).round().max(1.) / k);
            (r.inset(i), inner_radii(&rad, i))
        };
        let text_clip = s.bg_clip.first() == Some(&BgBox::Text);
        if text_clip && (s.bg_color.a > 0. || s.bg_image.iter().any(|i| i.is_some())) {
            // Use the box's own text as a mask over its background.
            self.c.save();
            self.c.push_layer(Some(&IRect::outer(&self.c.m.map_rect(r))));
            self.text_mask(b, r.x, r.y);
            self.c.pop_clip();
            if s.bg_color.a > 0. {
                self.c.fill_rect(r, &self.ink(s.bg_color));
            }
            self.bg_images(s, r, r, &[(0., 0.); 4], r, true);
            self.c.restore();
        } else {
            if s.bg_color.a > 0. {
                let last = s.bg_clip.last().copied().unwrap_or(BgBox::Border);
                let opaque_border = !hidden && (0..4).all(|i| bw[i] > 0. && s.border_c[i].unwrap_or(s.color).a >= 1.);
                // Keep the fill from bleeding past an opaque rounded border.
                // Half a pixel less would be rounded away on two sides, so only the corners are cut a little more.
                let room = rad.iter().fold(r.w.min(r.h) / 2., |a, v| a.min(r.w / 2. - v.0).min(r.h / 2. - v.1)).clamp(0., 1.2 / k.max(1e-6));
                let (q, qr) = if opaque_border && last == BgBox::Border { (*r, rad.map(|v| if v.0 > 0. { (v.0 + room, v.1 + room) } else { v })) } else { below(last, self) };
                let p = self.face(s);
                self.c.fill_rrect(&q, qr, &p);
            }
            if s.bg_image.iter().any(|i| i.is_some()) {
                let nth = |v: &[BgBox], i: usize, d: BgBox| if v.is_empty() { d } else { v[i % v.len()] };
                for i in (0..s.bg_image.len()).rev() {
                    // Fixed to the window, unless something around it is transformed.
                    let origin = if s.bg_fixed && self.troot == 0 { Rect::new(0., 0., self.l.vw, self.l.vh) } else { boxes(nth(&s.bg_origin, i, BgBox::Padding), self).0 };
                    let (q, qr) = below(nth(&s.bg_clip, i, BgBox::Border), self);
                    self.bg_image(s, i, &origin, &q, &qr, &q, false);
                }
            }
        }
        for q in s.shadow.iter().rev().filter(|q| q.inset && q.color.a > 0.) {
            let (pr, pad) = (inner_radii(&rad, bw), r.inset(bw));
            let i = pad.shift(q.x, q.y).inflate(-q.spread);
            let ir = pr.map(|v| ((v.0 - q.spread).max(0.), (v.1 - q.spread).max(0.)));
            self.c.inset_shadow(&pad, pr, &i, ir, q.blur, self.shade(q.color));
        }
        if bw.iter().any(|w| *w > 0.) || s.own.is_some() {
            self.border(s, r, &rad, bw);
        }
    }

    /// A picture in place of the lines around a box. `false`: there is none, or not yet.
    fn border_image(&mut self, s: &Style, r: &Rect, bw: [f32; 4]) -> bool {
        let Some(e) = EdgeImage::of(s) else { return false };
        let area = e.area(r, bw);
        let size = match &e.image {
            Image::Url(u) => match self.pics.url_size(u) {
                Some(_) if self.pics.fills(u) => (area.w, area.h),
                Some(n) => n,
                None => {
                    self.pics.url(u, 1, 1);
                    return false;
                }
            },
            Image::Gradient(_) => (area.w, area.h),
        };
        let v = e.pieces(&area, bw, size, matches!(e.image, Image::Url(_)));
        // Sharp enough for the part that grows the most.
        let k = v.iter().map(|(a, b)| (b.w / a.w).max(b.h / a.h)).fold(0., f32::max) * self.c.m.mean_scale();
        let bm = match &e.image {
            Image::Url(u) => {
                let side = |v: f32| (v * k).round().clamp(1., 4096.) as i32;
                let Some(b) = self.pics.url(u, side(size.0), side(size.1)) else { return true };
                Some(self.picture(b))
            }
            _ => None,
        };
        let mut cut: Option<(Rect, Arc<Bitmap>)> = None;
        for (from, to) in v {
            match (&e.image, &bm) {
                (Image::Gradient(g), _) => {
                    let m = self.c.m.mul(&Mat::translate(to.x, to.y)).mul(&Mat::scale(to.w / from.w, to.h / from.h)).mul(&Mat::translate(-from.x, -from.y));
                    if let Some(p) = self.gradient(g, &Rect::new(0., 0., size.0, size.1), &m, false) {
                        self.c.fill_rect(&to, &p);
                    }
                }
                (_, Some(b)) => {
                    let (kx, ky) = (b.w as f32 / size.0, b.h as f32 / size.1);
                    let q = Rect::new(from.x * kx, from.y * ky, from.w * kx, from.h * ky);
                    if cut.as_ref().is_none_or(|c| c.0 != q) {
                        let i = IRect { x0: q.x.round() as i32, y0: q.y.round() as i32, x1: (q.right().round() as i32).max(q.x.round() as i32 + 1), y1: (q.bottom().round() as i32).max(q.y.round() as i32 + 1) };
                        cut = Some((q, Arc::new(b.part(&i))));
                    }
                    if let Some((_, b)) = &cut {
                        self.c.draw_bitmap(b, &to, true);
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// Draws the text of `b`'s subtree in opaque black.
    fn text_mask(&mut self, b: BoxId, x: f32, y: f32) {
        let l = self.l;
        let e = &l.b[b as usize];
        let black = Paint::color(Rgba::BLACK);
        let paint_lines = |me: &mut Self, inl: &Inl, x: f32, y: f32, only: Option<BoxId>| {
            for f in inl.lines.iter().flat_map(|l| &l.frags) {
                if let FragKind::Text { g, base, .. } = &f.k {
                    let mut p = f.b;
                    if let Some(o) = only {
                        while p != 0 && p != o {
                            p = l.b[p as usize].parent;
                        }
                        if p != o {
                            continue;
                        }
                    }
                    let size = l.b[f.b as usize].style.font_size;
                    me.glyphs(g, x + f.x, y + base, size, &black);
                }
            }
        };
        if matches!(e.kind, Kind::Inline) {
            // The fragment's rectangle was passed in; recover the container origin.
            let c = &l.b[e.cp as usize];
            if let Some(i) = &c.inl {
                if let Some(f) = i.lines.iter().flat_map(|l| &l.frags).find(|f| f.b == b) {
                    paint_lines(self, i, x - f.x, y - f.y, Some(b));
                }
            }
            return;
        }
        if let Some(i) = &e.inl {
            paint_lines(self, i, x, y, None);
        }
        for &k in &e.kids {
            let c = &l.b[k as usize];
            if !matches!(c.kind, Kind::Text(_) | Kind::Br | Kind::Inline) {
                self.text_mask(k, x + c.x, y + c.y);
            }
        }
    }

    fn bg_images(&mut self, s: &Style, origin: &Rect, area: &Rect, rad: &Radii, vis: &Rect, text: bool) {
        (0..s.bg_image.len()).rev().for_each(|i| self.bg_image(s, i, origin, area, rad, vis, text));
    }
    #[allow(clippy::too_many_arguments)]
    fn bg_image(&mut self, s: &Style, i: usize, origin: &Rect, area: &Rect, rad: &Radii, vis: &Rect, text: bool) {
        fn at<T: Clone>(v: &[T], i: usize, d: T) -> T {
            if v.is_empty() { d } else { v[i % v.len()].clone() }
        }
        {
            let Some(img) = &s.bg_image[i] else { return };
            let size = at(&s.bg_size, i, BgSize::Len(Len::Auto, Len::Auto));
            let nat = match img {
                Image::Url(u) => match self.pics.url_size(u) {
                    Some(n) => Some(n),
                    None => {
                        // Asking for the bitmap starts the load.
                        self.pics.url(u, 1, 1);
                        return;
                    }
                },
                Image::Gradient(_) => None,
            };
            let ow = origin.w.max(0.);
            let oh = origin.h.max(0.);
            let (w, h) = match (&size, nat) {
                (BgSize::Len(Len::Auto, Len::Auto), Some((nw, nh))) if matches!(img, Image::Url(u) if self.pics.fills(u)) => {
                    let k = (ow / nw).min(oh / nh);
                    (nw * k, nh * k)
                }
                (BgSize::Cover | BgSize::Contain, Some((nw, nh))) if nw > 0. && nh > 0. => {
                    let (a, b) = (ow / nw, oh / nh);
                    let k = if size == BgSize::Cover { a.max(b) } else { a.min(b) };
                    (nw * k, nh * k)
                }
                (BgSize::Len(a, b), n) => {
                    let (a, b) = (a.resolve(Some(ow)), b.resolve(Some(oh)));
                    match (a, b, n) {
                        (Some(a), Some(b), _) => (a, b),
                        (Some(a), None, Some((nw, nh))) => (a, if nw > 0. { a * nh / nw } else { nh }),
                        (None, Some(b), Some((nw, nh))) => (if nh > 0. { b * nw / nh } else { nw }, b),
                        (None, None, Some((nw, nh))) if nw > 0. && nh > 0. => (nw, nh),
                        (a, b, _) => (a.unwrap_or(ow), b.unwrap_or(oh)),
                    }
                }
                _ => (ow, oh),
            };
            if w < 0.5 || h < 0.5 {
                return;
            }
            let rep = at(&s.bg_repeat, i, (Repeat::Yes, Repeat::Yes));
            // As many as fit best, and the other side follows if nothing says how long it is.
            let fit = |all: f32, one: f32| all / (all / one).round().max(1.);
            let auto = |second: bool| matches!(&size, BgSize::Len(a, b) if (if second { b } else { a }).is_auto());
            let (w, h) = match rep {
                (Repeat::Round, Repeat::Round) => (fit(ow, w), fit(oh, h)),
                (Repeat::Round, _) => (fit(ow, w), if auto(true) && nat.is_some() { h * fit(ow, w) / w } else { h }),
                (_, Repeat::Round) => (if auto(false) && nat.is_some() { w * fit(oh, h) / h } else { w }, fit(oh, h)),
                _ => (w, h),
            };
            let pos = at(&s.bg_pos, i, (Len::Pct(0.), Len::Pct(0.)));
            let (x, y) = (origin.x + pos.0.px(ow - w), origin.y + pos.1.px(oh - h));
            let covers = x <= area.x + 0.5 && y <= area.y + 0.5 && x + w >= area.right() - 0.5 && y + h >= area.bottom() - 0.5;
            let rx = rep.0 != Repeat::No && !(x <= area.x + 0.5 && x + w >= area.right() - 0.5);
            let ry = rep.1 != Repeat::No && !(y <= area.y + 0.5 && y + h >= area.bottom() - 0.5);
            let tile = Rect::new(x, y, w, h);
            let dst = Rect { x: if rx { area.x } else { x }, y: if ry { area.y } else { y }, w: if rx { area.w } else { w }, h: if ry { area.h } else { h } }.intersect(area).intersect(vis);
            if dst.is_empty() || !self.c.visible(&dst) {
                return;
            }
            self.c.save();
            if !covers && rad.iter().any(|r| r.0 > 0.) {
                self.c.clip_rrect(area, *rad);
            }
            let r = if covers { *rad } else { [(0., 0.); 4] };
            match img {
                Image::Gradient(g) if !rx && !ry => {
                    if let Some(p) = self.gradient(g, &tile, &self.c.m, text) {
                        self.c.fill_rrect(&if covers { *area } else { dst }, r, &p);
                    }
                }
                img => {
                    let k = self.c.m.mean_scale();
                    let (dw, dh) = ((w * k).round().max(1.) as i32, (h * k).round().max(1.) as i32);
                    let bm = match img {
                        Image::Url(u) => self.pics.url(u, dw, dh).map(|b| self.picture(b)),
                        Image::Gradient(g) => {
                            let full = Rect::new(0., 0., dw as f32, dh as f32);
                            self.gradient(g, &full, &Mat::ID, text).map(|p| {
                                let key = damage::mix(p.hash((0, 0)), (dw as u64) << 32 | dh as u64);
                                let t = self.tiles.entry(key).or_insert_with(|| {
                                    let mut c = Canvas::new(dw.min(4096), dh.min(4096));
                                    c.fill_rect(&full, &p);
                                    (Arc::new(c.bm), true)
                                });
                                t.1 = true;
                                t.0.clone()
                            })
                        }
                    };
                    if let Some(bm) = bm.filter(|b| b.w > 0 && b.h > 0) {
                        if !rx && !ry && r[0].0 == 0. && r[1].0 == 0. && r[2].0 == 0. && r[3].0 == 0. {
                            self.c.clip_rect(&dst);
                            self.c.draw_bitmap(&bm, &tile, true);
                        } else {
                            let m = self.c.m.mul(&Mat::translate(x, y)).mul(&Mat::scale(w / bm.w as f32, h / bm.h as f32));
                            if let Some(inv) = m.invert() {
                                self.c.fill_rrect(&if covers { *area } else { dst }, r, &Paint::Image { bm, inv, repeat: (rx, ry), smooth: true, alpha: 256 });
                            }
                        }
                    }
                }
            }
            self.c.restore();
        }
    }

    /// The background colour of a box. Icons are often a coloured box behind a mask.
    fn face(&self, s: &Style) -> Paint {
        if s.mask_image.iter().any(|m| m.is_some()) { self.ink(s.bg_color) } else { self.ground(s.bg_color) }
    }

    fn border(&mut self, s: &Style, r: &Rect, rad: &Radii, bw: [f32; 4]) {
        if s.own.is_some() && self.border_image(s, r, bw) || bw.iter().all(|w| *w <= 0.) {
            return;
        }
        // These have always been light grey, unless a page wants another colour.
        let raised = |i: usize| matches!(s.border_s[i], BorderStyle::Inset | BorderStyle::Outset | BorderStyle::Groove | BorderStyle::Ridge);
        let col = std::array::from_fn(|i| s.border_c[i].unwrap_or(if raised(i) { Rgba::u8(238, 238, 238, 1.) } else { s.color }));
        // Lines that cells share have no light and dark side.
        let flat = s.border_collapse && bw.iter().all(|w| *w < 2.);
        self.edges(&std::array::from_fn(|i| if flat && raised(i) { BorderStyle::Solid } else { s.border_s[i] }), col, r, rad, bw)
    }

    /// Lines of any style along the inside of `r`: top, right, bottom, left.
    fn edges(&mut self, style: &[BorderStyle; 4], col: [Rgba; 4], r: &Rect, rad: &Radii, bw: [f32; 4]) {
        let on: Vec<usize> = (0..4).filter(|&i| bw[i] > 0. && col[i].a > 0.).collect();
        let Some(&f) = on.first() else { return };
        let round = rad.iter().any(|q| q.0 > 0.);
        let plain = (0..4).filter(|&i| bw[i] > 0.).all(|i| col[i] == col[f]);
        let same = plain && (0..4).filter(|&i| bw[i] > 0.).all(|i| style[i] == style[f]);
        let (inner, ir) = (r.inset(bw), inner_radii(rad, bw));
        if same && style[f] == BorderStyle::Solid {
            if !round {
                let p = self.line(col[f]);
                // Top and bottom span the corners, so translucent borders do not double up.
                self.c.fill_rect(&Rect::new(r.x, r.y, r.w, bw[0]), &p);
                self.c.fill_rect(&Rect::new(r.x, inner.bottom(), r.w, bw[2]), &p);
                self.c.fill_rect(&Rect::new(r.x, inner.y, bw[3], inner.h), &p);
                self.c.fill_rect(&Rect::new(inner.right(), inner.y, bw[1], inner.h), &p);
                return;
            }
            return self.ring(r, rad, &inner, &ir, &self.line(col[f]));
        }
        let level = (0..4).all(|k| bw[k] == bw[f]);
        // The corners of the hole: top left, top right, bottom right, bottom left. Where it is
        // round, the line between two sides goes on to the chord of the curve.
        let hole: [(f32, f32); 4] = std::array::from_fn(|k| {
            let (left, top) = (k == 0 || k == 3, k < 2);
            let (a, b) = (bw[if left { 3 } else { 1 }], bw[if top { 0 } else { 2 }]);
            let n = if ir[k].0 > 0. && a + b > 0. { 1. / (a / ir[k].0 + b / ir[k].1) } else { 0. };
            (if left { inner.x + a * n } else { inner.right() - a * n }, if top { inner.y + b * n } else { inner.bottom() - b * n })
        });
        for i in on {
            let (w, st) = (bw[i], style[i]);
            // Each side owns the area between the outer and inner corners.
            let ends = [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())];
            let j = (i + 1) % 4;
            let mut own = Path::new();
            own.move_to(ends[i].0, ends[i].1);
            [ends[j], hole[j], hole[i]].iter().for_each(|p| own.line_to(p.0, p.1));
            own.close();
            let straight = !round && (bw[(i + 1) % 4] == 0. && bw[(i + 3) % 4] == 0.);
            self.c.save();
            match st {
                BorderStyle::Dashed | BorderStyle::Dotted => {
                    let paint = self.line(col[i]);
                    let all = round && same && level;
                    if !(all || straight || !round && plain && col[i].a >= 1.) {
                        self.c.clip_path(&own, false);
                    }
                    let dot = st == BorderStyle::Dotted;
                    // Thin dots are squares.
                    let ball = dot && w > 3.;
                    let (d, g) = if dot { (w, w) } else if w >= 3. { (w * 2., w) } else { (w * 3., w * 2.) };
                    if round {
                        // Goes along the middle of the line, all around.
                        let half = bw.map(|w| w / 2.);
                        let (mid, mr) = (r.inset(half), inner_radii(rad, half));
                        let mut p = Path::new();
                        p.rrect(mid.x, mid.y, mid.w, mid.h, mr);
                        let len = p.flatten(&Mat::ID).iter().flat_map(|v| v.0.windows(2)).map(|q| (q[1].0 - q[0].0).hypot(q[1].1 - q[0].1)).sum::<f32>();
                        let g = dash_gap(len, d, g, true).1;
                        let pen = Stroke { cap: ball as u8, dash: if ball { vec![0.01, d + g - 0.01] } else { vec![d, g] }, ..Stroke::new(w) };
                        self.c.fill_polys(stroke(&p, &pen, &self.c.m), false, &paint);
                        if all {
                            return self.c.restore();
                        }
                    } else {
                        let flat = i % 2 == 0;
                        let len = if flat { r.w } else { r.h };
                        let (n, g) = dash_gap(len, d, g, false);
                        let across = match i { 0 => r.y, 1 => r.right() - w, 2 => r.bottom() - w, _ => r.x };
                        let k = self.c.m.0[if flat { 0 } else { 3 }].abs().max(1e-3);
                        let mut p = Path::new();
                        for q in 0..n {
                            let at = q as f32 * (d + g) + if flat { r.x } else { r.y };
                            let (x, y) = if flat { (at, across) } else { (across, at) };
                            if ball {
                                p.ellipse(x + w / 2., y + w / 2., w / 2., w / 2.);
                                continue;
                            }
                            // Sharp ends look better than even gaps.
                            let snap = |v: f32| (v * k).round() / k;
                            let d = d.min(len);
                            if flat { p.rect(snap(x), y, d, w) } else { p.rect(x, snap(y), w, d) }
                        }
                        self.c.fill_path(&p, false, &paint);
                    }
                }
                _ => {
                    if !straight {
                        self.c.clip_path(&own, false);
                    }
                    let first = i == 0 || i == 3;
                    let part = |me: &mut Self, a: [f32; 4], b: [f32; 4], c: Rgba| {
                        let (p, o, t) = (me.line(c), r.inset(a), b[i] - a[i]);
                        if round {
                            return me.ring(&o, &inner_radii(rad, a), &r.inset(b), &inner_radii(rad, b), &p);
                        }
                        let side = match i {
                            0 => Rect { h: t, ..o },
                            1 => Rect { x: o.right() - t, w: t, ..o },
                            2 => Rect { y: o.bottom() - t, h: t, ..o },
                            _ => Rect { w: t, ..o },
                        };
                        me.c.fill_rect(&side, &p);
                    };
                    match st {
                        BorderStyle::Double if w >= 3. => {
                            let t = bw.map(|w| (w / 3.).round().max(w.min(1.)));
                            part(self, [0.; 4], t, col[i]);
                            part(self, std::array::from_fn(|k| bw[k] - t[k]), bw, col[i]);
                        }
                        BorderStyle::Groove | BorderStyle::Ridge if w >= 2. => {
                            let (t, dark) = (bw.map(|w| (w / 2.).round()), first == (st == BorderStyle::Groove));
                            part(self, [0.; 4], t, relief(col[i], dark));
                            part(self, t, bw, relief(col[i], !dark));
                        }
                        BorderStyle::Inset | BorderStyle::Groove => part(self, [0.; 4], bw, relief(col[i], first)),
                        BorderStyle::Outset | BorderStyle::Ridge => part(self, [0.; 4], bw, relief(col[i], !first)),
                        _ => part(self, [0.; 4], bw, col[i]),
                    }
                }
            }
            self.c.restore();
        }
    }

    fn ring(&mut self, o: &Rect, or: &Radii, i: &Rect, ir: &Radii, paint: &Paint) {
        self.c.ring(o, or, i, ir, paint);
    }

    fn outline(&mut self, b: BoxId, x: f32, y: f32) {
        let e = &self.l.b[b as usize];
        if e.style.outlined() > 0. && e.style.visible {
            let s = e.style.clone();
            match self.l.cuts.get(&b).cloned().filter(|c| !c.parts.is_empty()) {
                Some(c) => c.parts.iter().for_each(|p| self.outline_at(&s, &p.0.shift(x, y))),
                None => self.outline_at(&s, &Rect::new(x, y, e.w, e.h)),
            }
        }
    }
    fn outline_at(&mut self, s: &Style, r: &Rect) {
        let (w, off) = (s.outline_w, s.outline_off);
        let o = r.inflate(w + off);
        let k = |v: f32, d: f32| if v > 0. { (v + d).max(0.) } else { 0. };
        let rad = radii(s, r.w, r.h).map(|q| (k(q.0, w + off), k(q.1, w + off)));
        let c = s.outline_c.unwrap_or(s.color);
        match s.outline_s {
            BorderStyle::Solid => self.ring(&o, &rad, &r.inflate(off), &inner_radii(&rad, [w; 4]), &self.line(c)),
            // `auto`: two pixels, half of them on the box.
            BorderStyle::Hidden => {
                let rad = radii(s, r.w, r.h).map(|q| (k(q.0, 1. + off), k(q.1, 1. + off)));
                self.ring(&r.inflate(1. + off), &rad, &r.inflate(off - 1.), &inner_radii(&rad, [2.; 4]), &self.line(c));
            }
            st => self.edges(&[st; 4], [c; 4], &o, &rad, [w; 4]),
        }
    }

    // ---------------------------------------------------------------- replaced content

    fn replaced(&mut self, b: BoxId, r: Rep, x: f32, y: f32) {
        let e = &self.l.b[b as usize];
        let s = e.style.clone();
        if !s.visible {
            return;
        }
        let i = std::array::from_fn(|k| e.bw[k] + e.pad[k]);
        let area = Rect::new(x, y, e.w, e.h).inset(i);
        if area.is_empty() || !self.c.visible(&area) {
            return;
        }
        match r {
            Rep::Video if self.film(e.node, &s, &area) => {}
            Rep::Img | Rep::Canvas | Rep::Video => {
                let k = self.c.m.mean_scale();
                let shown = s.picture().cloned();
                let (nw, nh) = match &shown {
                    Some(u) => self.pics.url_size(u),
                    None => self.pics.node(e.node, 0, 0).map(|n| (n.w as f32, n.h as f32)),
                }.unwrap_or_default();
                if nw <= 0. || nh <= 0. {
                    return;
                }
                let dst = fitted(&s, &area, nw, nh);
                let (w, h) = (dst.w, dst.h);
                let (dw, dh) = if s.ink.pixelated && w > nw { (nw, nh) } else { (w * k, h * k) };
                let (iw, ih) = (dw.round().max(1.) as i32, dh.round().max(1.) as i32);
                let Some(bm) = (match &shown {
                    Some(u) => self.pics.url(u, iw, ih),
                    None => self.pics.node(e.node, iw, ih),
                }) else { return };
                self.c.save();
                if w > area.w + 0.5 || h > area.h + 0.5 {
                    self.c.clip_rect(&area);
                }
                let bm = if r == Rep::Img { self.picture(bm) } else { bm };
                self.c.draw_bitmap(&bm, &dst, !s.ink.pixelated);
                self.c.restore();
            }
            Rep::Svg => {
                let n = e.node;
                self.c.save();
                let mut inner = Inner::new(self.l);
                self.trade(&mut inner);
                crate::svg::draw(self.d, self.st, self.fonts, &mut self.c, self.pics, n, &area, Some(&mut inner));
                self.trade(&mut inner);
                self.c.restore();
            }
            Rep::Frame => {
                let Some(bm) = self.pics.frame(e.node) else { return };
                // Its pixels are those of the screen, unless something scales it.
                let k = self.c.m.mean_scale();
                let snap = |v: f32| (v * k).round() / k;
                let dst = Rect::new(snap(area.x), snap(area.y), area.w, area.h);
                let near = (bm.w as f32 - area.w * k).abs() < 1.5 && (bm.h as f32 - area.h * k).abs() < 1.5;
                let dst = if near { Rect { w: bm.w as f32 / k, h: bm.h as f32 / k, ..dst } } else { area };
                self.c.draw_bitmap(&bm, &dst, true);
            }
            Rep::Control => self.control(e.node, &s, &area),
        }
    }

    /// Draws a playing video, its control bar or a message. False if the poster is still to be
    /// painted, on which there may be a bar as well.
    fn film(&mut self, n: NodeId, s: &Style, area: &Rect) -> bool {
        let audio = self.d.tag(n) == "audio";
        let controls = self.d.attr(n, "controls").is_some();
        let m = self.c.m;
        let Some(f) = self.pics.film(n) else {
            if controls {
                crate::page::media::paint_bar(&mut self.c, self.fonts, area, &Default::default(), audio);
            }
            return audio || controls && self.pics.node(n, 0, 0).is_none();
        };
        f.seen = true;
        if f.msg.is_some() && !controls && self.d.attr(n, "poster").is_some() {
            // Mostly decoration, for which the still picture will do.
            return false;
        }
        if let (Some(msg), false) = (f.msg, audio) {
            crate::page::media::paint_message(&mut self.c, self.fonts, area, msg);
            return true;
        }
        let shows = f.show && f.size.0 > 0. && !audio;
        let mut bar = f.bar.clone();
        if shows {
            let dst = fitted(s, area, f.size.0, f.size.1);
            // Whole device pixels: then the picture only has to be copied.
            let dst = if m.axis_aligned() && m.0[0] > 0. && m.0[3] > 0. {
                let r = m.map_rect(&dst);
                let (x, y) = (r.x.round(), r.y.round());
                let (w, h) = ((r.right().round() - x).max(1.), (r.bottom().round() - y).max(1.));
                f.want = (w as i32, h as i32);
                m.invert().map_or(dst, |i| i.map_rect(&Rect::new(x, y, w, h)))
            } else {
                let k = m.mean_scale();
                f.want = ((dst.w * k).round().max(1.) as i32, (dst.h * k).round().max(1.) as i32);
                dst
            };
            f.drawn = f.newest().map(|n| n.bm);
            if let Some(bm) = f.drawn.clone() {
                self.c.save();
                self.c.clip_rect(area);
                self.c.draw_bitmap(&bm, &dst, true);
                self.c.restore();
            }
        } else if !audio && f.want == (0, 0) {
            // The first picture is on its way.
            let k = m.mean_scale();
            f.want = ((area.w * k).round() as i32, (area.h * k).round() as i32);
            if f.size.0 > 0. {
                let r = fitted(s, area, f.size.0, f.size.1);
                f.want = ((r.w * k).round() as i32, (r.h * k).round() as i32);
            }
        }
        if !controls {
            return shows || audio;
        }
        if !shows && !audio {
            // The bar has to come after the poster.
            if let Some(p) = self.pics.node(n, 0, 0) {
                let r = fitted(s, area, p.w as f32, p.h as f32);
                let k = m.mean_scale();
                if let Some(bm) = self.pics.node(n, (r.w * k).round().max(1.) as i32, (r.h * k).round().max(1.) as i32) {
                    self.c.save();
                    self.c.clip_rect(area);
                    self.c.draw_bitmap(&bm, &r, true);
                    self.c.restore();
                }
            }
        }
        // While it plays, the bar only shows below the pointer.
        if audio || !bar.playing || self.d.hover.contains(&n) {
            bar.now = bar.now.max(0);
            bar.full = self.d.full.last() == Some(&n);
            crate::page::media::paint_bar(&mut self.c, self.fonts, area, &bar, audio);
        }
        true
    }

    fn control(&mut self, n: NodeId, s: &Style, r: &Rect) {
        let accent = s.ink.accent.unwrap_or(Rgba::u8(0, 117, 255, 1.));
        let ty = self.d.attr(n, "type").unwrap_or("").to_ascii_lowercase();
        let gray = Rgba::u8(118, 118, 118, 1.);
        let blank = if s.dark { Paint::color(Rgba::u8(43, 43, 43, 1.)) } else { self.ground(Rgba::WHITE) };
        let num = |a: &str, d: f32| self.d.attr(n, a).and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
        let on = crate::css::select::is_checked(self.d, n);
        let bar = |me: &mut Self, r: &Rect, f: f32, c: Rgba, back: bool| {
            let k = (r.h / 2., r.h / 2.);
            me.c.fill_rrect(r, [k; 4], &Paint::color(Rgba::u8(128, 128, 128, 0.35)));
            if f > 0. {
                let w = r.w * f.min(1.);
                me.c.fill_rrect(&Rect { x: if back { r.right() - w } else { r.x }, w, ..*r }, [k; 4], &Paint::color(c));
            }
        };
        match (self.d.tag(n), ty.as_str()) {
            ("input", "checkbox" | "radio") if !s.appearance => {}
            ("input", "checkbox") => {
                let q = (r.w * 0.2, r.w * 0.2);
                let mixed = crate::css::select::is_mixed(self.d, n);
                if on || mixed {
                    self.c.fill_rrect(r, [q; 4], &Paint::color(accent));
                    let mut p = Path::new();
                    if mixed {
                        p.move_to(r.x + r.w * 0.25, r.y + r.h * 0.5);
                        p.line_to(r.x + r.w * 0.75, r.y + r.h * 0.5);
                    } else {
                        p.move_to(r.x + r.w * 0.22, r.y + r.h * 0.52);
                        p.line_to(r.x + r.w * 0.42, r.y + r.h * 0.72);
                        p.line_to(r.x + r.w * 0.78, r.y + r.h * 0.3);
                    }
                    let polys = stroke(&p, &Stroke { cap: 1, join: 1, ..Stroke::new(r.w * 0.14) }, &self.c.m);
                    self.c.fill_polys(polys, false, &Paint::color(Rgba::WHITE));
                } else {
                    self.c.fill_rrect(r, [q; 4], &Paint::color(gray));
                    self.c.fill_rrect(&r.inflate(-1.), [(q.0 - 1., q.1 - 1.); 4], &blank);
                }
            }
            ("input", "radio") => {
                let k = (r.w / 2., r.h / 2.);
                self.c.fill_rrect(r, [k; 4], &Paint::color(if on { accent } else { gray }));
                self.c.fill_rrect(&r.inflate(-1.), [(k.0 - 1., k.1 - 1.); 4], &blank);
                if on {
                    let d = (r.w * 0.16).round();
                    self.c.fill_rrect(&r.inflate(-d), [((k.0 - d).max(0.), (k.1 - d).max(0.)); 4], &Paint::color(accent));
                }
            }
            ("input", "range") => {
                let (lo, hi) = (num("min", 0.), num("max", 100.));
                let v: f32 = crate::css::select::control_value(self.d, n).parse().unwrap_or((lo + hi) / 2.);
                let f = if hi > lo { ((v - lo) / (hi - lo)).clamp(0., 1.) } else { 0. };
                let th = (r.h * 0.9).min(16.);
                let cy = r.y + r.h / 2.;
                bar(self, &Rect::new(r.x, cy - 2.5, r.w, 5.), (th / 2. + f * (r.w - th)) / r.w, accent, false);
                let cx = r.x + f * (r.w - th);
                self.c.fill_rrect(&Rect::new(cx, cy - th / 2., th, th), [(th / 2., th / 2.); 4], &Paint::color(accent));
            }
            ("input", "color") => {
                let c = parse_hex(crate::css::select::control_value(self.d, n).trim_start_matches('#')).unwrap_or(Rgba::BLACK);
                let r = r.inset([4., 2., 4., 2.]);
                self.c.fill_rect(&r, &Paint::color(gray));
                self.c.fill_rect(&r.inflate(-1.), &Paint::color(c));
            }
            _ => {
                let mx = num("max", 1.);
                let v = self.d.attr(n, "value").and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.);
                bar(self, &Rect::new(r.x, r.y + r.h * 0.25, r.w, r.h * 0.5), v / mx.max(1e-6), accent, s.rtl);
            }
        }
    }

    /// Thin overlay scrollbars for scrollable boxes.
    fn scrollbars(&mut self, b: BoxId, x: f32, y: f32) {
        let e = &self.l.b[b as usize];
        let s = &e.style;
        let root = b == 0;
        let (ax, ay) = if root { self.l.root_scrolls(self.d) } else { (matches!(s.overflow_x, Overflow::Auto | Overflow::Scroll), matches!(s.overflow_y, Overflow::Auto | Overflow::Scroll)) };
        if (!ax && !ay) || s.scrollbar_none {
            return;
        }
        let node = if root { self.d.html() } else { e.node };
        let bar = self.st.pseudos.get(&(node, Pseudo::Scrollbar));
        if bar.is_some_and(|p| p.display == Display::None || p.width == Len::ZERO || p.height == Len::ZERO) || (root && self.l.b[self.l.root as usize].style.scrollbar_none) {
            return;
        }
        let thumb = self.st.pseudos.get(&(node, Pseudo::ScrollbarThumb));
        if thumb.is_some_and(|p| !p.visible || p.opacity <= 0. || p.display == Display::None) {
            return;
        }
        let thumb = thumb.map(|p| p.bg_color).filter(|c| c.a > 0.);
        let color = Paint::color(thumb.unwrap_or(Rgba::u8(128, 128, 128, 0.55)));
        let (mx, my) = self.l.max_scroll(b);
        let ((sx, sy), back) = (self.l.scroll_of(self.d, b), self.l.runs_back(b));
        let (sx, sy) = (if back.0 { sx + mx } else { sx }, if back.1 { sy + my } else { sy });
        let p = Rect::new(x, y, e.w, e.h).inset(e.bw);
        let t = bar.and_then(|b| b.width.resolve(None)).map_or(8., |w| w.clamp(3., 12.) - 2.);
        if ay && my > 0.5 {
            let len = (p.h * p.h / (p.h + my)).max(24.).min(p.h);
            let at = p.y + (p.h - len) * sy / my;
            self.c.fill_rrect(&Rect::new(p.right() - t - 1., at + 1., t, len - 2.), [(t / 2., t / 2.); 4], &color);
        }
        if ax && mx > 0.5 {
            let len = (p.w * p.w / (p.w + mx)).max(24.).min(p.w);
            let at = p.x + (p.w - len) * sx / mx;
            self.c.fill_rrect(&Rect::new(at + 1., p.bottom() - t - 1., len - 2., t), [(t / 2., t / 2.); 4], &color);
        }
    }
}

/// The line of `text-decoration: wavy` between two places, with waves from `start` on that are `half` wide up and down.
fn wave((from, to): (f32, f32), start: f32, y: f32, high: f32, half: f32) -> Path {
    let at = |x: f32| {
        // A curve that goes down and up again, with both handles half way.
        let u = ((x - start) / half / 2.).rem_euclid(1.);
        let (mut a, mut z) = (0f32, 1f32);
        for _ in 0..12 {
            let t = (a + z) / 2.;
            if 1.5 * t * (1. - t) + t * t * t < u { a = t } else { z = t }
        }
        let t = (a + z) / 2.;
        y + high * 3. * t * (1. - t) * (1. - 2. * t)
    };
    let n = ((to - from) * 6. / half).clamp(1., 4000.).ceil();
    let mut p = Path::new();
    p.move_to(from, at(from));
    for i in 1..=n as u32 {
        let x = from + (to - from) * i as f32 / n;
        p.line_to(x, at(x));
    }
    p
}

/// The light or the dark side of a border that looks raised or sunken.
fn relief(c: Rgba, dark: bool) -> Rgba {
    let v = c.r.max(c.g).max(c.b);
    if v < 0.1 {
        let d = if dark { 0.33 } else { 0.66 };
        return Rgba { r: c.r + d, g: c.g + d, b: c.b + d, a: c.a };
    }
    let k = if dark { (v - 0.33).max(0.) / v } else if v > 0.9 { 1. } else { (v + 0.33).min(1.) / v };
    Rgba { r: c.r * k, g: c.g * k, b: c.b * k, a: c.a }
}

/// How many dashes of length `d` fit in a line, and the gap between them that comes closest to `g`.
fn dash_gap(len: f32, d: f32, g: f32, closed: bool) -> (usize, f32) {
    let n = ((if closed { len } else { len + g }) / (d + g)).floor().clamp(1., 20000.);
    let gap = |n: f32| (len - n * d) / (if closed { n } else { n - 1. }).max(1e-3);
    let (a, b) = (gap(n), gap(n + 1.));
    if b <= 0. || (a - g).abs() < (b - g).abs() { (n as usize, a.max(0.)) } else { (n as usize + 1, b) }
}

fn pos_matrix(s: &Style, w: f32, h: f32) -> Mat {
    crate::layout::own_matrix(s, w, h)
}

/// Where a picture of the given size goes in a box, by `object-fit` and `object-position`.
fn fitted(s: &Style, area: &Rect, nw: f32, nh: f32) -> Rect {
    let (w, h) = match s.object_fit {
        Fit::Fill => (area.w, area.h),
        Fit::None => (nw, nh),
        f => {
            let (a, b) = (area.w / nw, area.h / nh);
            let mut q = if f == Fit::Cover { a.max(b) } else { a.min(b) };
            if f == Fit::ScaleDown {
                q = q.min(1.);
            }
            (nw * q, nh * q)
        }
    };
    Rect::new(area.x + s.object_pos.0.px(area.w - w), area.y + s.object_pos.1.px(area.h - h), w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dashes_end_in_the_corners() {
        // 11 dashes leave gaps of 3.4, 12 of them 2.55, which is further from 3.
        let (n, g) = dash_gap(100., 6., 3., false);
        assert!(n == 11 && (g - 3.4).abs() < 1e-3, "{n} {g}");
        for (len, d, g) in [(0., 2., 1.), (1., 6., 3.), (1e9, 2., 2.), (1e30, 1e-9, 1e-9), (5., 5., 5.)] {
            let (n, g) = dash_gap(len, d, g, true);
            assert!((1..=20001).contains(&n) && g >= 0. && g.is_finite(), "{len} {d}: {n} {g}");
        }
    }
    #[test]
    fn raised_borders() {
        let of = |v: u8, dark| (relief(Rgba::u8(v, v, v, 1.), dark).r * 255.).round() as i32;
        // Measured in Chrome.
        assert!([(0, true, 84), (0, false, 168), (128, false, 212), (238, false, 238), (238, true, 154)].iter().all(|q| (of(q.0, q.1) - q.2).abs() <= 1));
    }
}
