//! A frame as a list of drawing operations in device pixels. The painter records it once; any
//! part of the picture can then be drawn from it, by several threads at the same time.
use crate::apart::shared::picture;
use super::canvas::*;
use super::damage::{self, mix, Item};
use super::filter::*;
use super::font::GlyphBm;
use super::path::{Path, Poly};
use super::row;
use super::Mat;
use crate::css::style::{Blend, FOp};
use crate::util::{timed, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// A rounded rectangle whose edges lie on pixel boundaries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Round {
    pub r: IRect,
    pub rad: [(f32, f32); 4],
}
impl Round {
    /// The areas that are not covered completely: top left, top right, bottom right, bottom left.
    pub fn corners(&self) -> [IRect; 4] {
        let (r, c) = (&self.r, self.rad.map(|q| (row::ceil(q.0), row::ceil(q.1))));
        [
            IRect { x0: r.x0, y0: r.y0, x1: r.x0 + c[0].0, y1: r.y0 + c[0].1 },
            IRect { x0: r.x1 - c[1].0, y0: r.y0, x1: r.x1, y1: r.y0 + c[1].1 },
            IRect { x0: r.x1 - c[2].0, y0: r.y1 - c[2].1, x1: r.x1, y1: r.y1 },
            IRect { x0: r.x0, y0: r.y1 - c[3].1, x1: r.x0 + c[3].0, y1: r.y1 },
        ]
    }
    pub fn polys(&self) -> Vec<Poly> {
        let mut p = Path::new();
        p.rrect(self.r.x0 as f32, self.r.y0 as f32, self.r.w() as f32, self.r.h() as f32, self.rad);
        p.flatten(&Mat::ID)
    }
    fn hash(&self) -> u64 {
        self.rad.iter().fold(mix(self.r.w() as u64, self.r.h() as u64), |h, r| damage::floats(h, &[r.0, r.1]))
    }
}

/// A clip that is not a rectangle, on top of others.
pub struct Shape {
    k: Outline,
    at: (i32, i32),
    /// Describes it relative to `at`.
    h: u64,
    next: Option<Arc<Shape>>,
}
pub enum Outline {
    Round(Round),
    Polys(Vec<Poly>, bool),
    /// The opaque parts of what these draw.
    Ops(Vec<Op>),
    Mask(Mask),
}
impl Shape {
    pub fn new(k: Outline, next: Option<Arc<Shape>>) -> Shape {
        let (at, h) = match &k {
            Outline::Round(q) => ((q.r.x0, q.r.y0), q.hash()),
            Outline::Polys(p, e) => {
                let b = bounds(p);
                ((b.x0, b.y0), damage::polys(*e as u64, p, (b.x0, b.y0)))
            }
            Outline::Ops(v) => {
                let b = inner(v);
                ((b.x0, b.y0), content(v, (b.x0, b.y0)))
            }
            Outline::Mask(m) => ((m.r.x0, m.r.y0), 0),
        };
        Shape { k, at, h, next }
    }
    fn cuts(&self, r: &IRect) -> bool {
        match &self.k {
            Outline::Round(q) => q.corners().iter().any(|c| !c.and(r).is_empty()),
            _ => true,
        }
    }
    /// Coverage of `r`, which lies inside the bounds.
    pub fn cover(&self, r: &IRect) -> Mask {
        let mut m = match &self.k {
            Outline::Round(q) => {
                let mut m = Mask::new(*r, vec![255; (r.w() * r.h()) as usize]);
                let c = q.corners();
                m.solid = (c[0].y1.max(c[1].y1).clamp(r.y0, r.y1), c[2].y0.min(c[3].y0).clamp(r.y0, r.y1));
                let polys = q.polys();
                for c in c.iter().map(|c| c.and(r)).filter(|c| !c.is_empty()) {
                    m.put(&c, rasterize(&polys, false, &c).as_ref());
                }
                m
            }
            Outline::Polys(p, e) => {
                let mut m = Mask::new(*r, vec![0; (r.w() * r.h()) as usize]);
                m.put(r, rasterize(p, *e, r).as_ref());
                m
            }
            Outline::Ops(v) => {
                let mut c = Canvas::part(*r, 0);
                c.play(v);
                Mask::new(*r, c.bm.px.iter().map(|p| (p >> 24) as u8).collect())
            }
            Outline::Mask(k) => {
                let mut m = Mask::new(*r, vec![0; (r.w() * r.h()) as usize]);
                m.put(r, Some(k));
                m
            }
        };
        if let Some(n) = &self.next {
            if n.cuts(r) || n.next.is_some() {
                m.intersect(&n.cover(r));
            }
        }
        m
    }
}

#[derive(Clone)]
pub struct Clip {
    pub r: IRect,
    pub shape: Option<Arc<Shape>>,
}
impl Clip {
    pub fn rect(r: IRect) -> Clip {
        Clip { r, shape: None }
    }
    /// The shapes that matter for `r`.
    pub fn cutting(&self, r: &IRect) -> Option<&Arc<Shape>> {
        let mut s = self.shape.as_ref();
        while let Some(k) = s.filter(|k| !k.cuts(r)) {
            s = k.next.as_ref();
        }
        s
    }
    /// Describes these as seen from `at`; 0 if there are none.
    pub fn hash(&self, r: &IRect, at: (i32, i32)) -> u64 {
        let (mut h, mut s) = (0, self.cutting(r));
        while let Some(k) = s {
            if k.cuts(r) {
                h = mix(mix(h, k.h), damage::point((k.at.0 - at.0, k.at.1 - at.1)));
            }
            s = k.next.as_ref();
        }
        h
    }
}

/// What happens to a finished layer before it is put on the one below.
#[derive(Clone)]
pub struct Fx {
    pub opacity: f32,
    pub blend: Blend,
    pub filters: Vec<FOp>,
    /// Device pixels per unit of the filters.
    pub scale: f32,
    pub custom: Option<Custom>,
    /// How far from a pixel the filters read.
    pub reach: i32,
}
/// A filter from elsewhere, with a hash of what it does.
pub type Custom = (u64, Arc<dyn Fn(Bitmap) -> Bitmap + Send + Sync>);

impl Fx {
    pub fn new(opacity: f32, blend: Blend) -> Fx {
        Fx { opacity, blend, filters: vec![], scale: 1., custom: None, reach: 0 }
    }
    pub fn filter(mut filters: Vec<FOp>, scale: f32) -> Fx {
        // Pages can ask for anything, but the pictures have to fit into the memory.
        let (blur, far) = (MAX_BLUR / scale.max(1e-6), 2e4 / scale.max(1e-6));
        for f in &mut filters {
            match f {
                FOp::Blur(r) => *r = r.min(blur),
                FOp::Drop(s) => (s.x, s.y, s.blur) = (s.x.clamp(-far, far), s.y.clamp(-far, far), s.blur.min(blur * 2.)),
                _ => {}
            }
        }
        let reach = damage::reach(&filters, scale);
        Fx { filters, scale, reach, ..Fx::new(1., Blend::Normal) }
    }
    fn hash(&self) -> u64 {
        let h = mix(damage::filters(&self.filters), (self.opacity.to_bits() as u64) << 32 | self.scale.to_bits() as u64);
        mix(mix(h, self.blend as u64), self.custom.as_ref().map_or(0, |c| c.0))
    }
    /// Where something shows if what is in the layer is inside of `r`.
    pub fn over(&self, r: &IRect) -> IRect {
        if self.custom.is_some() { r.grow(self.reach) } else { damage::over(&self.filters, self.scale, *r) }
    }
    /// Every pixel of the result depends on one pixel of the layer.
    fn plain(&self) -> bool {
        self.filters.is_empty() && self.custom.is_none()
    }
    pub fn fades(&self) -> bool {
        self.plain() && self.blend == Blend::Normal
    }
    /// The radius of a single large blur.
    fn big(&self) -> Option<f32> {
        match self.filters[..] {
            [FOp::Blur(r)] if r * self.scale > 12. && self.custom.is_none() && self.blend == Blend::Normal => Some(r * self.scale),
            _ => None,
        }
    }
    pub fn alpha(&self) -> u32 {
        (self.opacity.clamp(0., 1.) * 256.) as u32
    }
}

pub struct Op {
    /// Where it would draw without a clip, and what is left of that.
    pub full: IRect,
    pub r: IRect,
    pub clip: Clip,
    /// Describes it relative to `full`.
    pub h: u64,
    pub k: Kind,
}
pub enum Kind {
    Fill(Paint),
    Round(Box<Round>, Paint),
    /// The area between two rounded rectangles.
    Ring(Box<[Round; 2]>, Paint),
    Polys(Polys, Paint),
    /// Glyphs at positions, with a hash that says which.
    Glyphs(Vec<(Arc<GlyphBm>, i32, i32)>, u64, Paint),
    Shade(Box<Shade>),
    Group(Box<Group>),
    Back(Box<Back>),
    /// Multiplies the layer by something about what these draw.
    Mask(Vec<Op>, By),
}
#[derive(Clone, Copy, PartialEq)]
pub enum By {
    Alpha,
    /// What is opaque there vanishes.
    Hole,
    Light,
}
/// Whether these draw anything, and whether text or a picture is among it.
fn shows(l: &[Op]) -> (bool, bool) {
    let picture = |p: &Paint| matches!(p, Paint::Image { .. });
    let one = |o: &Op| match &o.k {
        _ if o.r.is_empty() => (false, false),
        Kind::Glyphs(g, ..) => (true, !g.is_empty()),
        Kind::Fill(p) | Kind::Round(_, p) | Kind::Ring(_, p) | Kind::Polys(_, p) => (true, picture(p)),
        Kind::Group(g) => shows(&g.ops),
        _ => (true, false),
    };
    let mut any = false;
    for o in l {
        let (a, b) = one(o);
        any |= a;
        if b {
            return (true, true);
        }
    }
    (any, false)
}
/// Lines that enclose something, displaced by `at`. They may be kept between frames.
#[derive(Clone)]
pub struct Polys {
    pub v: Arc<Vec<Poly>>,
    pub at: (i32, i32),
    pub even: bool,
    /// Describes them relative to their own corner.
    pub h: u64,
}
impl Polys {
    /// Also returns which pixels they touch.
    pub fn new(v: Vec<Poly>, even: bool) -> (Polys, IRect) {
        let b = bounds(&v);
        (Polys { h: damage::polys(even as u64, &v, (b.x0, b.y0)), v: Arc::new(v), at: (0, 0), even }, b)
    }
}
/// A box shadow: a small mask whose middle row and column repeat.
pub struct Shade {
    /// The size it is stretched to.
    pub full: IRect,
    pub mask: Arc<Mask>,
    pub key: u64,
    pub color: u32,
    /// The box itself, below which nothing shows.
    pub hole: Option<Round>,
}
pub struct Group {
    pub ops: Vec<Op>,
    /// Area of the operations.
    pub inner: IRect,
    pub fx: Fx,
    /// Describes the operations relative to `inner`; 0 if they depend on what lies below.
    pub key: u64,
}
impl Group {
    /// Names its kept picture. That of a blurred one is of no use to another blur.
    fn name(&self) -> u64 {
        self.fx.big().map_or(self.key, |s| mix(self.key, s.to_bits() as u64 + 1))
    }
    /// The part of the layer that `vis` depends on.
    pub fn area(&self, vis: &IRect) -> IRect {
        match self.fx.reach {
            0 => vis.and(&self.inner),
            // Blurs work on a coarse grid; keep it in the same place for every frame.
            n => {
                let all = vis.grow(n).snap().and(&self.fx.over(&self.inner).snap());
                // Rather without a shadow from far away than without memory.
                if all.w().max(0) as i64 * all.h().max(0) as i64 > 60_000_000 { all.and(&vis.grow(1024).snap()) } else { all }
            }
        }
    }
}
/// A filter for what has been drawn so far.
pub struct Back {
    pub f: Vec<FOp>,
    pub scale: f32,
    /// Large blurs are made for the whole `area` at once and kept.
    pub sigma: f32,
    pub reach: i32,
    pub area: IRect,
    pub key: u64,
    /// So many of 256 parts of the result show.
    pub alpha: u32,
}

impl Kind {
    pub fn hash(&self, at: (i32, i32)) -> u64 {
        match self {
            Kind::Fill(p) => p.hash(at),
            Kind::Round(q, p) => mix(q.hash(), p.hash(at)),
            Kind::Ring(q, p) => damage::irect(mix(mix(q[0].hash(), q[1].hash()), p.hash(at)), &q[1].r.shift(-at.0, -at.1)),
            Kind::Polys(q, p) => mix(p.hash(at), q.h),
            Kind::Glyphs(_, h, p) => mix(*h, p.hash(at)),
            Kind::Shade(s) => {
                let h = mix(mix(7, s.key), s.color as u64);
                s.hole.map_or(h, |q| damage::irect(mix(h, q.hash()), &q.r.shift(-at.0, -at.1)))
            }
            Kind::Group(g) => mix(g.key, g.fx.hash()),
            Kind::Back(b) => mix(damage::filters(&b.f), b.scale.to_bits() as u64),
            Kind::Mask(v, l) => mix(content(v, at), *l as u64 + 8),
        }
    }
    /// Makes it more transparent, if that is possible without a layer.
    pub fn fade(&mut self, a: u32) -> bool {
        match self {
            Kind::Glyphs(v, ..) if v.iter().any(|g| matches!(*g.0, GlyphBm::Color(..))) => false,
            Kind::Fill(p) | Kind::Round(_, p) | Kind::Ring(_, p) | Kind::Polys(_, p) | Kind::Glyphs(_, _, p) => match p {
                Paint::Solid(c) => {
                    *c = row::scale_px(*c, a);
                    true
                }
                Paint::Image { alpha, .. } => {
                    *alpha = *alpha * a >> 8;
                    true
                }
                Paint::Grad(_) => false,
            },
            Kind::Shade(s) => {
                s.color = row::scale_px(s.color, a);
                true
            }
            _ => false,
        }
    }
}

pub fn inner(v: &[Op]) -> IRect {
    v.iter().filter(|o| !matches!(o.k, Kind::Mask(..))).fold(IRect::default(), |a, o| a.or(&o.r))
}
/// Describes operations relative to `at`.
fn content(v: &[Op], at: (i32, i32)) -> u64 {
    v.iter().fold(v.len() as u64, |h, o| damage::irect(mix(mix(h, o.h), damage::point((o.full.x0 - at.0, o.full.y0 - at.1))), &o.r.shift(-at.0, -at.1)))
}
fn sees_below(v: &[Op]) -> bool {
    v.iter().any(|o| match &o.k {
        Kind::Back(_) => true,
        Kind::Group(g) => g.key == 0,
        Kind::Mask(v, _) => sees_below(v),
        _ => false,
    })
}
impl Group {
    pub fn new(ops: Vec<Op>, inner: IRect, fx: Fx) -> Group {
        let key = if sees_below(&ops) { 0 } else { content(&ops, (inner.x0, inner.y0)).max(1) };
        Group { ops, inner, fx, key }
    }
}

/// A box with a scroll position, where it shows, and how far it is scrolled in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroll {
    pub id: u32,
    pub r: IRect,
    pub at: (f32, f32),
}

/// What a canvas has recorded.
#[derive(Default)]
pub struct Rec {
    /// Operations of the open layers, outermost first.
    pub open: Vec<Vec<Op>>,
    pub scrolls: Vec<Scroll>,
}

/// Results that are worth keeping between frames, by what they show.
#[derive(Default)]
pub struct Kept {
    of: HashMap<u64, Pic>,
    under: Vec<Under>,
}
struct Pic {
    bm: Arc<Bitmap>,
    /// How much smaller than the area it is, if it was blurred.
    n: i32,
    /// Relative to the origin of what it shows.
    area: IRect,
    /// Which backdrop it is, whatever lies below.
    place: u64,
    used: bool,
}
/// What lies below a backdrop filter with something moving there, before it is blurred.
struct Under {
    place: u64,
    items: Vec<Item>,
    bm: Bitmap,
}
impl Kept {
    /// Drops what takes more than `max` bytes. Blurred pictures may be four times as large.
    pub fn trim(&mut self, max: usize) {
        self.of.retain(|_, p| p.bm.px.len() * if p.n > 1 { 1 } else { 4 } <= max);
        self.under.clear();
    }
    pub fn bytes(&self) -> usize {
        self.of.values().map(|p| p.bm.px.len() * 4).sum::<usize>() + self.under.iter().map(|u| u.bm.px.len() * 4 + size_of_val(&u.items[..])).sum::<usize>()
    }
}

/// A recorded frame.
pub struct List {
    ops: Vec<Op>,
    pub scrolls: Vec<Scroll>,
    pub items: Vec<Item>,
    view: IRect,
    /// Colour below everything.
    base: u32,
    /// Groups and backdrops whose results may be kept: where they are in the tree, the visible
    /// part, and how many items lie below.
    keep: Vec<(Vec<usize>, IRect, usize)>,
}

impl List {
    /// Pictures in `swap` give way to others first.
    pub fn new(c: &mut Canvas, base: u32, kept: &Kept, swap: &[(Arc<Bitmap>, Arc<Bitmap>)]) -> List {
        let rec = c.rec.take().unwrap_or_default();
        let mut l = List { ops: rec.open.into_iter().next().unwrap_or_default(), scrolls: rec.scrolls, items: vec![], view: c.clip.r, base, keep: vec![] };
        if !swap.is_empty() {
            l.swap(swap);
        }
        l.again(kept);
        l
    }
    /// Whether anything is drawn, and whether text or a picture is among it.
    pub fn shows(&self) -> (bool, bool) {
        shows(&self.ops)
    }

    /// Puts new pictures in the place of others of the same size. The list has to be flattened
    /// again afterwards. Returns how many places there were.
    pub fn swap(&mut self, new: &[(Arc<Bitmap>, Arc<Bitmap>)]) -> usize {
        fn go(ops: &mut [Op], new: &[(Arc<Bitmap>, Arc<Bitmap>)]) -> usize {
            let mut all = 0;
            for o in ops {
                let hit = match &mut o.k {
                    Kind::Fill(Paint::Image { bm, .. }) | Kind::Round(_, Paint::Image { bm, .. }) | Kind::Polys(_, Paint::Image { bm, .. }) => match new.iter().find(|n| Arc::ptr_eq(&n.0, bm)) {
                        Some(n) => {
                            *bm = n.1.clone();
                            1
                        }
                        None => 0,
                    },
                    Kind::Group(g) => {
                        let hit = go(&mut g.ops, new);
                        if hit > 0 && g.key != 0 {
                            g.key = content(&g.ops, (g.inner.x0, g.inner.y0)).max(1);
                        }
                        hit
                    }
                    Kind::Mask(v, _) => go(v, new),
                    _ => 0,
                };
                if hit > 0 {
                    let at = (o.full.x0, o.full.y0);
                    o.h = mix(o.k.hash(at), o.clip.hash(&o.r, at));
                }
                all += hit;
            }
            all
        }
        go(&mut self.ops, new)
    }
    /// Lists everything once more, with the pictures that are there now.
    pub fn again(&mut self, kept: &Kept) {
        let mut ops = std::mem::take(&mut self.ops);
        (self.items, self.keep) = (vec![], vec![]);
        self.flatten(&mut ops, &self.view.clone(), &mut vec![], &mut vec![], kept);
        self.ops = ops;
    }

    /// Lists what matters for comparing frames: groups fall apart if their members can be drawn
    /// one by one.
    fn flatten(&mut self, ops: &mut [Op], lim: &IRect, path: &mut Vec<usize>, on: &mut Vec<(u64, Clip)>, kept: &Kept) {
        for (i, o) in ops.iter_mut().enumerate() {
            let r = o.r.and(lim);
            if r.is_empty() {
                continue;
            }
            path.push(i);
            let at = (o.full.x0, o.full.y0);
            let cuts = on.iter().any(|(_, c)| c.cutting(&r).is_some()) || o.clip.shape.is_some();
            let h = on.iter().fold(o.h, |h, (g, c)| mix(mix(h, *g), c.hash(&r, at)));
            let mut item = Item { full: o.full, r, h, flat: false, exact: false, reach: 0, whole: false };
            match &mut o.k {
                Kind::Group(g) if g.fx.plain() && !g.ops.iter().any(|o| matches!(o.k, Kind::Mask(..))) => {
                    if g.fx.opacity < 1. && g.ops.len() > 1 && g.key != 0 {
                        self.keep.push((path.clone(), r, self.items.len()));
                    }
                    on.push((g.fx.hash(), o.clip.clone()));
                    self.flatten(&mut g.ops, &r, path, on, kept);
                    on.pop();
                    path.pop();
                    continue;
                }
                Kind::Group(g) => {
                    item.exact = true;
                    if g.fx.big().is_some() && g.key != 0 {
                        self.keep.push((path.clone(), r, self.items.len()));
                    }
                }
                Kind::Back(b) => {
                    b.area = b.area.and(&self.view);
                    b.key = self.items.iter().filter(|i| !i.r.and(&b.area).is_empty()).fold(damage::irect(mix(h, self.base as u64), &b.area), |h, i| damage::irect(mix(h, i.h), &i.r)).max(1);
                    let known = b.sigma > 0. && kept.of.contains_key(&b.key);
                    // Known results need nothing around them, and nothing around them has changed.
                    (item.exact, item.whole, item.reach) = (true, b.sigma > 0., if known { 0 } else { b.reach.max(1) });
                    // Not part of the key, as fading does not need another picture.
                    item.h = mix(item.h, b.alpha as u64);
                    if b.sigma > 0. {
                        self.keep.push((path.clone(), r, self.items.len()));
                    }
                }
                Kind::Fill(Paint::Solid(_)) => item.flat = !cuts,
                _ => {}
            }
            self.items.push(item);
            path.pop();
        }
    }

    /// How a scrolled box and its content have moved since the last frame.
    pub fn moved(&self, old: &[Scroll]) -> Option<(IRect, (i32, i32))> {
        let area = |r: &IRect| r.w() as i64 * r.h() as i64;
        self.scrolls
            .iter()
            .filter_map(|s| {
                let o = old.iter().find(|o| o.id == s.id && o.r == s.r)?;
                let (dx, dy) = (o.at.0 - s.at.0, o.at.1 - s.at.1);
                let d = (dx.round() as i32, dy.round() as i32);
                let whole = (dx - d.0 as f32).abs() < 0.01 && (dy - d.1 as f32).abs() < 0.01;
                (d != (0, 0) && whole && d.0.abs() < s.r.w() && d.1.abs() < s.r.h()).then_some((s.r, d))
            })
            .max_by_key(|m| area(&m.0))
    }

    fn find(&self, path: &[usize]) -> &Op {
        let (mut v, (last, up)) = (&self.ops, path.split_last().unwrap());
        for i in up {
            if let Kind::Group(g) = &v[*i].k {
                v = &g.ops;
            }
        }
        &v[*last]
    }

    /// Makes what is needed for `areas` and worth keeping, and forgets the rest. Groups that
    /// only fade are kept from the second frame on that shows them; `seen` remembers those.
    pub fn prepare(&mut self, areas: &[IRect], kept: &mut Arc<Kept>, seen: &mut HashSet<u64>) {
        let mut now = HashSet::default();
        let areas: Vec<IRect> = areas.iter().map(|a| needed(self, a)).collect();
        for (path, r, at) in std::mem::take(&mut self.keep) {
            let (path, r) = (&path, &r);
            let o = self.find(path);
            let hit = areas.iter().any(|a| !a.and(r).is_empty());
            match &o.k {
                Kind::Group(g) => {
                    let big = g.fx.big();
                    let key = g.name();
                    now.insert(key);
                    let at = (g.inner.x0, g.inner.y0);
                    let rel = r.and(&g.inner).shift(-at.0, -at.1);
                    if let Some(p) = Arc::get_mut(kept).and_then(|k| k.of.get_mut(&key)).filter(|p| big.is_some() || p.area.and(&rel) == rel) {
                        p.used = true;
                        continue;
                    }
                    if !hit || big.is_none() && (!seen.contains(&key) || rel.w() * rel.h() < 20_000) {
                        continue;
                    }
                    let (area, pic) = match big {
                        Some(sigma) => {
                            let area = g.inner.grow(g.fx.reach);
                            let n = blur_factor(area.w(), area.h(), sigma);
                            // Half as large again as what is blurred is fine enough for simple shapes.
                            let small = Some(n / 2).filter(|k| *k > 1).and_then(|k| sketch(&g.ops, &area, k)).map(|b| shrunk(&b, 2, false));
                            let mut bm = small.unwrap_or_else(|| self.raster(&area, (n, false), kept, None, &|c, _| c.play(&g.ops)));
                            blur_full(&mut bm, sigma / n as f32, false);
                            (area, (bm, n))
                        }
                        None => (r.and(&g.inner), (self.raster(&r.and(&g.inner), (1, false), kept, None, &|c, _| c.play(&g.ops)), 0)),
                    };
                    keep(kept, key, pic, area.shift(-at.0, -at.1), 0);
                }
                Kind::Back(b) => {
                    if let Some(p) = Arc::get_mut(kept).and_then(|k| k.of.get_mut(&b.key)) {
                        p.used = true;
                    } else if hit {
                        let (n, all, place) = (blur_factor(b.area.w(), b.area.h(), b.sigma), b.area, damage::irect(mix(o.h, self.base as u64), &b.area).max(1));
                        let old = Arc::get_mut(kept).and_then(|k| Some(k.under.swap_remove(k.under.iter().position(|u| u.place == place)?)));
                        let moving = old.is_some() || kept.of.values().any(|p| p.place == place);
                        let mut bm = timed(format_args!("backdrop of {}x{}", all.w(), all.h()), || {
                            let draw = |r: &IRect| self.raster(r, (n, true), kept, Some(at), &|c, r| {
                                c.play_to(&self.ops, path);
                                c.bm = c.backdrop(r);
                                c.org = (r.x0, r.y0);
                            });
                            // Only what has changed is drawn again, in steps of the smaller picture.
                            let grid = |r: &IRect| {
                                let r = r.and(&all).shift(-all.x0, -all.y0);
                                IRect { x0: r.x0 / n * n, y0: r.y0 / n * n, x1: (r.x1 + n - 1) / n * n, y1: (r.y1 + n - 1) / n * n }.shift(all.x0, all.y0).and(&all)
                            };
                            let news = old.map(|u| (damage::compare(&u.items, &self.items[..at]).iter().filter(|r| !r.and(&all).is_empty()).map(grid).collect::<Vec<_>>(), u.bm));
                            let Some((v, mut bm)) = news.filter(|(v, _)| v.iter().map(area).sum::<usize>() < area(&all) / 4 * 3) else { return draw(&all) };
                            for r in v {
                                let (p, x, y) = (draw(&r), (r.x0 - all.x0) / n, (r.y0 - all.y0) / n);
                                for (i, row) in p.px.chunks_exact(p.w as usize).enumerate() {
                                    bm.px[((y + i as i32) * bm.w + x) as usize..][..row.len()].copy_from_slice(row);
                                }
                            }
                            bm
                        });
                        if let Some(k) = Arc::get_mut(kept).filter(|_| moving) {
                            k.under.push(Under { place, items: self.items[..at].to_vec(), bm: bm.clone() });
                        }
                        blur_full(&mut bm, b.sigma / n as f32, true);
                        apply_filters(&mut bm, &b.f[1..], b.scale, true);
                        keep(kept, b.key, (bm, n), all, place);
                        // From here on it can be drawn without what lies below.
                        self.items[at].reach = 0;
                    }
                }
                _ => {}
            }
        }
        if let Some(k) = Arc::get_mut(kept) {
            k.of.retain(|_, p| std::mem::take(&mut p.used));
            k.under.retain(|u| k.of.values().any(|p| p.place == u.place));
        }
        *seen = now;
    }

    /// Draws one area with `f`, in strips, and makes it `n` times smaller; see `shrunk`. If it
    /// shows the whole picture up to some item, `below` is the number of items.
    fn raster(&self, r: &IRect, (n, clamp): (i32, bool), kept: &Arc<Kept>, below: Option<usize>, f: &(dyn Fn(&mut Canvas, &IRect) + Sync)) -> Bitmap {
        let items = &self.items[..below.unwrap_or(0)];
        let v = strips(r, reach(items, r), n);
        let parts = share(v.len(), area(r), |i| {
            let p = damage::needed(&v[i], items, &self.view);
            let mut c = Canvas::part(p, below.map_or(0, |_| self.base));
            c.kept = kept.clone();
            f(&mut c, &v[i]);
            let bm = if (c.org, c.bm.w, c.bm.h) == ((v[i].x0, v[i].y0), v[i].w(), v[i].h()) { c.bm } else { c.snapshot(&v[i]) };
            if n > 1 { shrunk(&bm, n, clamp) } else { bm }
        });
        let (w, h) = ((r.w() + n - 1) / n, (r.h() + n - 1) / n);
        let mut px = Vec::with_capacity((w * h) as usize);
        parts.iter().for_each(|p| px.extend_from_slice(&p.px));
        Bitmap { w, h, px: px.into(), solid: false }
    }
    /// Draws areas of the picture.
    /// Areas that show nothing but one of the `films` need no work, and `spare` has bitmaps that
    /// can be used again.
    pub fn draw(&self, areas: &[IRect], kept: &Arc<Kept>, films: &[(u32, Arc<Bitmap>)], spare: &mut Vec<Arc<Bitmap>>) -> Vec<(IRect, Arc<Bitmap>)> {
        let mut out = vec![];
        let areas: Vec<IRect> = areas.iter().copied().filter(|r| self.film_in(r, films).map(|bm| out.push((*r, bm))).is_none()).collect();
        let v: Vec<Vec<IRect>> = areas.iter().map(|r| strips(r, reach(&self.items, r), 1)).collect();
        // Every area has one bitmap, and every strip its rows in there.
        let mut to: Vec<Arc<Bitmap>> = areas.iter().map(|r| {
            let i = spare.iter_mut().position(|b| (b.w, b.h) == (r.w(), r.h()) && Arc::get_mut(b).is_some());
            i.map_or_else(|| Arc::new(picture(r.w(), r.h())), |i| spare.swap_remove(i))
        }).collect();
        let mut jobs = vec![];
        for (v, to) in v.iter().zip(&mut to) {
            let mut px = &mut Arc::get_mut(to).unwrap().px[..];
            for r in v {
                let (a, b) = px.split_at_mut(area(r));
                jobs.push((*r, std::sync::Mutex::new(a)));
                px = b;
            }
        }
        share(jobs.len(), areas.iter().map(area).sum(), |i| {
            let (r, to) = &jobs[i];
            let p = needed(self, r);
            // A thread draws all its strips in the same place, which stays in its cache.
            let mut c = Canvas::part_in(ROOM.take(), p, self.base);
            c.kept = kept.clone();
            c.play(&self.ops);
            let part = (p != *r).then(|| c.snapshot(r));
            to.lock().unwrap().copy_from_slice(&part.as_ref().unwrap_or(&c.bm).px);
            ROOM.set(c.bm.px.into_vec());
        });
        ROOM.take();
        drop(jobs);
        out.extend(areas.into_iter().zip(to));
        out
    }
    /// The picture of a video that fills this area pixel by pixel, with nothing above it or to be seen through it.
    fn film_in(&self, r: &IRect, films: &[(u32, Arc<Bitmap>)]) -> Option<Arc<Bitmap>> {
        let o = self.ops.iter().rev().find(|o| !o.r.and(r).is_empty())?;
        let Kind::Fill(Paint::Image { bm, inv, alpha: 256, .. }) = &o.k else { return None };
        let fits = (bm.w, bm.h) == (r.w(), r.h()) && *inv == Mat::translate(-r.x0 as f32, -r.y0 as f32);
        (fits && bm.solid && o.r.and(r) == *r && o.clip.cutting(r).is_none() && films.iter().any(|f| Arc::ptr_eq(&f.1, bm))).then(|| bm.clone())
    }
}

/// Draws an area `k` times smaller, if there are only plain shapes.
fn sketch(ops: &[Op], area: &IRect, k: i32) -> Option<Bitmap> {
    let mut c = Canvas::part(IRect { x0: 0, y0: 0, x1: (area.w() + k - 1) / k, y1: (area.h() + k - 1) / k }, 0);
    let (x, y, f) = (area.x0 as f32, area.y0 as f32, k as f32);
    c.m = Mat::scale(1. / f, 1. / f).mul(&Mat::translate(-x, -y));
    let back = Mat::translate(x, y).mul(&Mat::scale(f, f));
    let path = |r: &IRect, rad: [(f32, f32); 4]| {
        let mut p = Path::new();
        p.rrect(r.x0 as f32, r.y0 as f32, r.w() as f32, r.h() as f32, rad);
        p
    };
    for o in ops {
        let (Kind::Fill(p) | Kind::Round(_, p) | Kind::Polys(_, p)) = &o.k else { return None };
        let p = p.seen(&back).filter(|_| o.clip.shape.is_none())?;
        let shown = path(&o.r, [(0., 0.); 4]);
        c.save();
        if o.r != o.full && !matches!(o.k, Kind::Fill(_)) {
            // Only edges that cut something off, as others would make half covered pixels thinner.
            let (r, f) = (o.r, o.full);
            let at = |a: i32, b: i32, d: i32| if a == b { a + d } else { a };
            c.clip_path(&path(&IRect { x0: at(r.x0, f.x0, -k), y0: at(r.y0, f.y0, -k), x1: at(r.x1, f.x1, k), y1: at(r.y1, f.y1, k) }, [(0., 0.); 4]), false);
        }
        match &o.k {
            Kind::Round(q, _) => c.fill_path(&path(&q.r, q.rad), false, &p),
            Kind::Polys(q, _) => {
                let v = q.v.iter().map(|(v, closed)| (v.iter().map(|p| c.m.apply(p.0 + q.at.0 as f32, p.1 + q.at.1 as f32)).collect(), *closed)).collect();
                c.fill_polys(v, q.even, &p);
            }
            _ => c.fill_path(&shown, false, &p),
        }
        c.restore();
    }
    Some(c.bm)
}
fn keep(kept: &mut Arc<Kept>, key: u64, (bm, n): (Bitmap, i32), area: IRect, place: u64) {
    if let Some(k) = Arc::get_mut(kept) {
        k.of.insert(key, Pic { bm: Arc::new(bm), n, area, place, used: true });
    }
}
thread_local!(static ROOM: std::cell::Cell<Vec<u32>> = const { std::cell::Cell::new(vec![]) });

fn reach(items: &[Item], r: &IRect) -> i32 {
    items.iter().filter(|i| !i.r.and(r).is_empty()).map(|i| i.reach).max().unwrap_or(0)
}
fn needed(l: &List, r: &IRect) -> IRect {
    damage::needed(r, &l.items, &l.view)
}
fn area(r: &IRect) -> usize {
    r.w() as usize * r.h() as usize
}

/// Cuts an area into pieces of a size that is worth handing to another thread. Where filters
/// look around them, larger pieces keep the double work small. All but the last one have a
/// multiple of `k` rows.
fn strips(r: &IRect, reach: i32, k: i32) -> Vec<IRect> {
    let h = (40_000 / r.w().max(1)).max(16).max(reach * 4);
    let n = (r.h() / h).clamp(1, 24);
    let at = |i: i32| if i == n { r.y1 } else { r.y0 + r.h() * i / n / k * k };
    (0..n).map(|i| IRect { y0: at(i), y1: at(i + 1), ..*r }).collect()
}

/// Calls `f` for 0 to `n`, on several threads if there are many pixels to draw.
pub fn share<T: Send>(n: usize, px: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let cores = *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(8)));
    let extra = (px / 60_000).min(n.saturating_sub(1)).min(cores - 1);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut v = vec![];
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return v;
            }
            v.push((i, f(i)));
        }
    };
    let mut out = std::thread::scope(|s| {
        let others: Vec<_> = (0..extra).filter_map(|_| std::thread::Builder::new().name("paint".into()).stack_size(1 << 20).spawn_scoped(s, work).ok()).collect();
        let mut out = work();
        for t in others {
            match t.join() {
                Ok(v) => out.extend(v),
                Err(e) => std::panic::resume_unwind(e),
            }
        }
        out
    });
    out.sort_by_key(|p| p.0);
    out.into_iter().map(|p| p.1).collect()
}

impl Op {
    /// Nothing below it can be seen in `r`.
    fn hides(&self, r: &IRect) -> bool {
        self.r.and(r) == *r
            && match &self.k {
                Kind::Fill(p) => p.solid(r),
                Kind::Round(q, p) => p.solid(r) && q.corners().iter().all(|c| c.and(r).is_empty()),
                _ => false,
            }
            && self.clip.cutting(r).is_none()
    }
}

impl Canvas {
    /// Draws recorded operations.
    pub fn play(&mut self, ops: &[Op]) {
        let all = self.top();
        let from = ops.iter().rposition(|o| o.hides(&all)).unwrap_or(0);
        for o in &ops[from..] {
            let r = o.r.and(&all);
            if !r.is_empty() {
                self.clip = o.clip.clone();
                self.exec(&o.k, &r);
            }
        }
    }
    /// Draws everything below the operation at `path`, and leaves the layers around it open.
    fn play_to(&mut self, ops: &[Op], path: &[usize]) {
        let Some((i, rest)) = path.split_first() else { return };
        self.play(&ops[..*i]);
        if let (Kind::Group(g), false) = (&ops[*i].k, rest.is_empty()) {
            let area = g.area(&ops[*i].r.and(&self.top()));
            self.open(&area);
            self.play_to(&g.ops, rest);
        }
    }

    pub fn group(&mut self, g: &Group, vis: &IRect) {
        let at = (g.inner.x0, g.inner.y0);
        let kept = self.kept.clone();
        if g.fx.fades() {
            if let Some(p) = kept.of.get(&g.key) {
                let a = p.area.shift(at.0, at.1);
                let v = vis.and(&g.inner);
                if a.and(&v) == v {
                    let p = Paint::Image { bm: p.bm.clone(), inv: Mat::translate(-a.x0 as f32, -a.y0 as f32), repeat: (false, false), smooth: false, alpha: g.fx.alpha() };
                    return self.fill(&v, None, &p);
                }
            }
        } else if let Some(p) = kept.of.get(&g.name()).filter(|_| g.fx.big().is_some()) {
            return self.draw_small(&p.bm, p.n, &p.area.shift(at.0, at.1), g.fx.alpha(), vis);
        }
        let clip = self.clip.clone();
        let area = g.area(vis);
        if area.is_empty() {
            return;
        }
        self.open(&area);
        self.play(&g.ops);
        let (bm, org) = self.close();
        self.clip = clip;
        self.finish(bm, org, &g.fx, vis);
    }

    pub fn back(&mut self, b: &Back, vis: &IRect) {
        let kept = self.kept.clone();
        if let Some(p) = kept.of.get(&b.key).filter(|_| b.sigma > 0.) {
            return self.draw_small(&p.bm, p.n, &p.area, b.alpha, vis);
        }
        // Blurs work on a coarse grid, which must not depend on the part being painted.
        let at = (b.area.x0, b.area.y0);
        let area = vis.shift(-at.0, -at.1).grow(b.reach).snap().shift(at.0, at.1).and(&b.area).and(&self.extent());
        let mut bm = self.backdrop(&area);
        apply_filters(&mut bm, &b.f, b.scale, true);
        let p = Paint::Image { bm: Arc::new(bm), inv: Mat::translate(-area.x0 as f32, -area.y0 as f32), repeat: (false, false), smooth: false, alpha: b.alpha };
        self.fill(vis, None, &p);
    }

    /// Draws a bitmap that is `n` times smaller than the area it covers.
    fn draw_small(&mut self, bm: &Arc<Bitmap>, n: i32, area: &IRect, alpha: u32, vis: &IRect) {
        let k = 1. / n as f32;
        let inv = Mat::scale(k, k).mul(&Mat::translate(-area.x0 as f32, -area.y0 as f32));
        self.fill(&vis.and(area), None, &Paint::Image { bm: bm.clone(), inv, repeat: (false, false), smooth: n > 1, alpha });
    }
}
