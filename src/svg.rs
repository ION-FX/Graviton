//! SVG rendering, for inline `<svg>` elements and standalone images.
pub mod smil;
use crate::css::cascade::{Env, Sheet, Stylist, Vars};
use crate::css::parse::{parse_sheet, tokenize};
use crate::css::style::*;
use crate::css::values::*;
use crate::dom::*;
use crate::gfx::font::{Fonts, Glyph, GlyphBm, Metrics};
use crate::gfx::shape::{cursive, is_mark, places, plain, MOVE};
use crate::gfx::*;
use crate::layout::{ops_matrix, own_matrix, Layout, Res};
use crate::paint::{clip_outline, Inner, Pics};
use crate::util::HashMap;
use std::rc::Rc;
use std::sync::Arc;

struct Ctx<'a, 'p, 'l> {
    d: &'a Dom,
    st: &'a mut Stylist,
    fonts: &'a mut Fonts,
    c: &'a mut Canvas,
    pics: &'a mut (dyn Pics + 'p),
    /// The boxes of the HTML inside.
    inner: Option<&'a mut Inner<'l>>,
    /// Size percentages refer to.
    vw: f32,
    vh: f32,
    /// Style context while drawing `<use>` content.
    under: Option<(Rc<Style>, Vars)>,
    depth: u32,
    /// How many more elements may be drawn: a few that use each other can stand for billions.
    left: u32,
    /// The same for measuring the boxes around groups, which walks through them once more for each box.
    boxes: u32,
    /// Device pixels per pixel around the drawing.
    zoom: f32,
    /// Everything is dark on nothing, so a darkened page has to lighten it.
    lighten: bool,
}

fn cx() -> Cx {
    Cx::plain(0., 0.)
}

fn view_box(d: &Dom, n: NodeId) -> Option<[f32; 4]> {
    let v: Vec<f32> = d.drawn(n, "viewBox")?.split([' ', ',', '\n', '\t']).filter_map(|x| x.parse().ok()).collect();
    (v.len() == 4 && v[2] > 0. && v[3] > 0.).then(|| [v[0], v[1], v[2], v[3]])
}

/// Maps a viewBox into `r` following preserveAspectRatio.
fn fit(d: &Dom, n: NodeId, r: &Rect) -> Mat {
    let Some(v) = view_box(d, n) else { return Mat::translate(r.x, r.y) };
    fit_box(&v, d.drawn(n, "preserveAspectRatio").unwrap_or(""), r)
}
fn fit_box(v: &[f32; 4], par: &str, r: &Rect) -> Mat {
    let (sx, sy) = (r.w / v[2], r.h / v[3]);
    if par.contains("none") {
        return Mat([sx, 0., 0., sy, r.x - v[0] * sx, r.y - v[1] * sy]);
    }
    let s = if par.contains("slice") { sx.max(sy) } else { sx.min(sy) };
    let al = |free: f32, a: &str, z: &str| if par.contains(a) { 0. } else if par.contains(z) { free } else { free / 2. };
    let (dx, dy) = (al(r.w - v[2] * s, "xMin", "xMax"), al(r.h - v[3] * s, "YMin", "YMax"));
    Mat([s, 0., 0., s, r.x + dx - v[0] * s, r.y + dy - v[1] * s])
}

/// Elements that one drawing may consist of, with everything that is used more than once.
const BUDGET: u32 = 200_000;
/// Elements that may be looked at to find the boxes around groups. A drawing that is drawn in full has
/// room for a few boxes within each other, each of which goes through all that is in it.
const BOXES: u32 = BUDGET * 4;

#[allow(clippy::too_many_arguments)]
pub fn draw(d: &Dom, st: &mut Stylist, fonts: &mut Fonts, c: &mut Canvas, pics: &mut dyn Pics, n: NodeId, r: &Rect, inner: Option<&mut Inner>) {
    if d.el(n).is_none() {
        return;
    }
    let m = fit(d, n, r);
    let vb = view_box(d, n);
    let zoom = c.m.mean_scale();
    c.save();
    c.m = c.m.mul(&m);
    let (vw, vh) = vb.map_or((r.w, r.h), |v| (v[2], v[3]));
    let mut cx = Ctx { d, st, fonts, c, pics, inner, vw, vh, under: None, depth: 0, left: BUDGET, boxes: BOXES, zoom, lighten: false };
    cx.lighten = cx.c.dark && cx.all_dark(n);
    cx.kids(n);
    c.restore();
}

/// The `<mask>` that an element is seen through, or 0.
fn mask_of(d: &Dom, n: NodeId, s: &Style) -> NodeId {
    let m = match (s.mask_image.first(), d.drawn(n, "mask")) {
        (Some(Some(Image::Url(u))), _) => u.strip_prefix('#').map_or(0, |u| d.by_id(u)),
        (None, Some(v)) => v.trim().strip_prefix("url(").map_or(0, |v| d.by_id(v.trim_end_matches(')').trim_matches(['"', '\'']).trim_start_matches('#'))),
        _ => 0,
    };
    if d.tag(m) == "mask" { m } else { 0 }
}
/// Whether the brightness of a `<mask>` counts, and not only what is there.
fn mask_by(d: &Dom, mask: NodeId) -> By {
    let css = d.style(mask).unwrap_or("").split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim() == "mask-type").map(|p| p.1.trim());
    if css.or(d.drawn(mask, "mask-type")) == Some("alpha") { By::Alpha } else { By::Light }
}

/// Where a `<foreignObject>` is: its area in its own coordinates and the way from there to `area`,
/// which the drawing `root` fills.
pub fn place(d: &Dom, st: &Stylist, root: NodeId, n: NodeId, area: &Rect) -> (Rect, Mat) {
    let mut way = vec![];
    let mut p = n;
    while p != root && p != 0 {
        way.push(p);
        p = d.n(p).parent;
    }
    let mut m = fit(d, root, area);
    let (mut vw, mut vh) = view_box(d, root).map_or((area.w, area.h), |v| (v[2], v[3]));
    let port = |n: NodeId, vw: f32, vh: f32| {
        let f = |a: &str, b: f32| number(d, n, a, b);
        let css = |l: Option<&Len>, b: f32| l.and_then(|l| l.resolve(Some(b)));
        let s = st.styles.get(n as usize).and_then(|s| s.as_ref());
        Rect::new(f("x", vw).unwrap_or(0.), f("y", vh).unwrap_or(0.), css(s.map(|s| &s.width), vw).or(f("width", vw)).unwrap_or(0.), css(s.map(|s| &s.height), vh).or(f("height", vh)).unwrap_or(0.))
    };
    let mut r = Rect::default();
    for k in way.into_iter().rev() {
        r = port(k, vw, vh);
        let s = st.styles.get(k as usize).cloned().flatten().unwrap_or_default();
        m = m.mul(&transform(d, k, &s, &r, vw, vh));
        if d.tag(k) == "svg" {
            m = m.mul(&fit(d, k, &r));
            (vw, vh) = view_box(d, k).map_or((r.w, r.h), |v| (v[2], v[3]));
        }
    }
    (r, m)
}

/// Union of a `<clipPath>`'s shapes for something with the bounds `b`, and whether it follows the even-odd rule.
pub fn clip_path(d: &Dom, st: &mut Stylist, fonts: &mut Fonts, n: NodeId, b: &Rect, vw: f32, vh: f32) -> (Path, bool) {
    let (mut out, mut odd) = (Path::new(), false);
    let bbox = d.drawn(n, "clipPathUnits") == Some("objectBoundingBox");
    let (units, vw, vh) = if bbox { (Mat([b.w, 0., 0., b.h, b.x, b.y]), 1., 1.) } else { (Mat::ID, vw, vh) };
    let all = units.mul(&transform(d, n, &st.style_of(d, n), b, vw, vh));
    for k in d.children(n).collect::<Vec<_>>() {
        if d.el(k).is_none() {
            continue;
        }
        let s = st.style_of(d, k);
        let (mut t, mut m) = (k, all.mul(&transform(d, k, &s, &Rect::default(), vw, vh)));
        if d.tag(k) == "use" {
            t = href(d, k);
            m = m.mul(&Mat::translate(number(d, k, "x", vw).unwrap_or(0.), number(d, k, "y", vh).unwrap_or(0.)));
            m = m.mul(&transform(d, t, &st.style_of(d, t), &Rect::default(), vw, vh));
        }
        if d.el(t).is_none() || s.display == Display::None || !s.visible {
            continue;
        }
        let s = st.style_of(d, t);
        if d.tag(t) == "text" {
            for q in runs(d, fonts, t, &s, &mut |k, _| st.style_of(d, k), vw, vh) {
                out.extend(&outline(fonts, &q).transform(&m.mul(&q.place())));
            }
        } else if let Some(p) = shape(d, t, &s, vw, vh) {
            odd |= s.ink.clip_evenodd;
            out.extend(&p.transform(&m));
        }
    }
    (out, odd)
}

fn href(d: &Dom, n: NodeId) -> NodeId {
    let h = d.drawn(n, "href").or(d.drawn(n, "xlink:href")).unwrap_or("");
    h.strip_prefix('#').map_or(0, |i| d.by_id(i))
}

/// The way from the coordinates of an element to those around it; `vw` and `vh` are the size of the drawing.
fn transform(d: &Dom, n: NodeId, s: &Style, bbox: &Rect, vw: f32, vh: f32) -> Mat {
    let attr = d.drawn(n, "transform").filter(|_| s.transform.is_empty()).map(|t| svg_transform(t, &cx()));
    if s.origin.0.is_auto() && !s.has_transform() {
        return attr.map_or(Mat::ID, |t| ops_matrix(&t, 0., 0.));
    }
    // Unlike in HTML, all of this refers to the whole drawing and its corner.
    let r = if s.fill_box { *bbox } else { Rect::new(0., 0., vw, vh) };
    let o = (r.x + s.origin.0.px(r.w), r.y + s.origin.1.px(r.h));
    let mut c = s.clone();
    c.origin = (Len::ZERO, Len::ZERO);
    if let Some(t) = attr {
        c.transform = t.into();
    }
    Mat::translate(o.0, o.1).mul(&own_matrix(&c, r.w, r.h)).mul(&Mat::translate(-o.0, -o.1))
}

/// Geometry of a basic shape in user space.
fn shape(d: &Dom, n: NodeId, s: &Style, vw: f32, vh: f32) -> Option<Path> {
    let diag = ((vw * vw + vh * vh) / 2.).sqrt();
    let len = |a: &str, base: f32| -> Option<f32> {
        let v = d.drawn(n, a)?.trim();
        if let Ok(v) = v.parse::<f32>() {
            return Some(v);
        }
        length(tokenize(v).first()?, &Cx { em: s.font_size, ..cx() }).map(|l| l.px(base))
    };
    let mut p = Path::new();
    match d.tag(n) {
        "path" => p = Path::parse(d.drawn(n, "d").unwrap_or("")),
        "rect" => {
            let css = |l: &Len, a: &str, b: f32| l.resolve(Some(b)).or_else(|| len(a, b)).unwrap_or(0.);
            let (w, h) = (css(&s.width, "width", vw), css(&s.height, "height", vh));
            let (rx, ry) = (len("rx", vw), len("ry", vh));
            let (rx, ry) = (rx.or(ry).unwrap_or(0.).min(w / 2.), ry.or(rx).unwrap_or(0.).min(h / 2.));
            if w > 0. && h > 0. {
                p.rrect(len("x", vw).unwrap_or(0.), len("y", vh).unwrap_or(0.), w, h, [(rx, ry); 4]);
            }
        }
        "circle" => {
            let r = len("r", diag).unwrap_or(0.);
            if r > 0. {
                p.arc(len("cx", vw).unwrap_or(0.), len("cy", vh).unwrap_or(0.), r, r, 0., 0., std::f32::consts::TAU, false);
                p.close();
            }
        }
        "ellipse" => {
            let (rx, ry) = (len("rx", vw), len("ry", vh));
            let (rx, ry) = (rx.or(ry).unwrap_or(0.), ry.or(rx).unwrap_or(0.));
            if rx > 0. && ry > 0. {
                p.arc(len("cx", vw).unwrap_or(0.), len("cy", vh).unwrap_or(0.), rx, ry, 0., 0., std::f32::consts::TAU, false);
                p.close();
            }
        }
        "line" => {
            p.move_to(len("x1", vw).unwrap_or(0.), len("y1", vh).unwrap_or(0.));
            p.line_to(len("x2", vw).unwrap_or(0.), len("y2", vh).unwrap_or(0.));
        }
        t @ ("polyline" | "polygon") => {
            // Points follow the same rules as the numbers of a path.
            p = Path::parse(&format!("M{}", d.drawn(n, "points")?));
            if t == "polygon" {
                p.close();
            }
        }
        _ => return None,
    }
    Some(p)
}

/// A piece of a `<text>` in one style.
struct Run {
    of: NodeId,
    g: Rc<[Glyph]>,
    s: Rc<Style>,
    x: f32,
    y: f32,
    w: f32,
    /// What `textLength` adds after each letter, and how much wider it makes them.
    gap: f32,
    wide: f32,
    text: Rc<str>,
    /// How far it is turned around where it begins, in degrees.
    turn: f32,
}
/// A letter as a script sees it, in the coordinates of its element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter {
    /// The left end of its line, how wide it is, and how far it reaches up and down.
    at: (f32, f32),
    pub w: f32,
    asc: f32,
    desc: f32,
    /// Whether it is read from its right end to its left one.
    back: bool,
    pub turn: f32,
    /// Around what it is turned.
    hub: (f32, f32),
    /// Those with the same number are one picture.
    pub of: u32,
}
impl Letter {
    fn place(&self) -> Mat {
        turned(self.turn, self.hub)
    }
    /// Where it begins or ends.
    pub fn end(&self, last: bool) -> (f32, f32) {
        let x = if last != self.back { self.at.0 + self.w } else { self.at.0 };
        self.place().apply(x, self.at.1)
    }
    pub fn has(&self, x: f32, y: f32) -> bool {
        let p = turned(-self.turn, self.hub).apply(x, y);
        Rect::new(self.at.0, self.at.1 - self.asc, self.w, self.asc + self.desc).contains(p.0, p.1)
    }
    pub fn extent(&self) -> Rect {
        self.place().map_rect(&Rect::new(self.at.0, self.at.1 - self.asc, self.w, self.asc + self.desc))
    }
}
fn turned(deg: f32, hub: (f32, f32)) -> Mat {
    if deg == 0. {
        return Mat::ID;
    }
    Mat::translate(hub.0, hub.1).mul(&Mat::rotate(deg)).mul(&Mat::translate(-hub.0, -hub.1))
}
impl Run {
    fn place(&self) -> Mat {
        turned(self.turn, (self.x, self.y))
    }
    /// One for each half of a surrogate pair and each other character. `of` counts the pictures.
    fn letters(&self, m: &Metrics, of: &mut u32, out: &mut Vec<Letter>) {
        // Where each group of glyphs that belong together begins, and how wide it is, from left to right.
        let (mut at, mut x): (Vec<(u32, f32, f32)>, f32) = (vec![], 0.);
        for g in self.g.iter() {
            let (own, gap) = if g.id == MOVE { (g.adv, 0.) } else { (g.adv + self.s.letter_spacing, self.gap / self.wide) };
            match at.last_mut().filter(|l| l.0 == g.cl) {
                Some(l) => l.2 = x + own - l.1,
                None => at.push((g.cl, x, own)),
            }
            x += own + gap;
        }
        at.sort_by_key(|l| l.0);
        let mut ways = if self.s.rtl || !plain(&self.text) { shape::runs(&self.text, self.s.rtl) } else { vec![] };
        ways.sort_by_key(|w| w.0.start);
        let mut ways = ways.into_iter().peekable();
        let mut last = usize::MAX;
        for (i, c) in self.text.char_indices() {
            // What sits on a letter is a part of it, also where the font has it as a picture of its own.
            let k = if last != usize::MAX && is_mark(c) { last } else { at.partition_point(|l| l.0 as usize <= i).saturating_sub(1) };
            let Some(&(_, x, w)) = at.get(k) else { break };
            *of += (k != last) as u32;
            last = k;
            while ways.next_if(|w| w.0.end <= i).is_some() {}
            let back = ways.peek().is_some_and(|w| w.1);
            let l = Letter { at: (self.x + x * self.wide, self.y), w: w * self.wide, asc: m.asc, desc: m.desc, back, turn: self.turn, hub: (self.x, self.y), of: *of };
            out.extend(std::iter::repeat_n(l, c.len_utf16()));
        }
    }
    fn count(&self) -> usize {
        self.g.iter().filter(|g| g.id != MOVE).count()
    }
    /// The letters with where they are.
    fn each(&self, mut f: impl FnMut(&Glyph, f32, f32)) {
        let gap = self.s.letter_spacing + self.gap / self.wide;
        places(&self.g, |_| gap, |g, x, y| f(g, self.x + x * self.wide, self.y + y));
    }
}
fn number(d: &Dom, n: NodeId, a: &str, base: f32) -> Option<f32> {
    let v = d.drawn(n, a)?.trim();
    v.parse().ok().or_else(|| length(tokenize(v).first()?, &cx()).map(|l| l.px(base)))
}

/// Writes a `<text>` piece by piece.
struct Pen<'a> {
    d: &'a Dom,
    fonts: &'a mut Fonts,
    vw: f32,
    vh: f32,
    x: f32,
    y: f32,
    out: Vec<Run>,
    /// What follows a given position is anchored as a whole.
    from: usize,
    /// A space that is only written if something follows, and what it is in.
    space: Option<(NodeId, Rc<Style>)>,
    turn: f32,
    fresh: bool,
    /// How many pieces the one that is written is inside of.
    deep: u32,
}
type Styler<'a> = &'a mut dyn FnMut(NodeId, &Rc<Style>) -> Rc<Style>;
impl Pen<'_> {
    fn anchor(&mut self) {
        let v = &mut self.out[self.from..];
        let (x, rtl) = v.first().map_or((0., false), |q| (q.x, q.s.rtl));
        let w = v.last().map_or(0., |q| q.x + q.w) - x;
        if rtl {
            // The first piece is the one on the right.
            v.iter_mut().for_each(|q| q.x = 2. * x + w - q.x - q.w);
        }
        let back = v.first().map_or(0., |q| [0., w / 2., w][q.s.ink.text_anchor.min(2) as usize]);
        let back = if rtl { w - back } else { back };
        v.iter_mut().for_each(|q| q.x -= back);
        self.from = self.out.len();
    }
    fn write(&mut self, of: NodeId, s: &Rc<Style>, t: &str) {
        let set = self.fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
        let t = crate::layout::transform(&t.into(), s);
        let g = self.fonts.line(&set, s.font_size, &t, s.rtl);
        // Letters that join stay together.
        let s = &if s.letter_spacing != 0. && t.contains(cursive) { Rc::new(Style { letter_spacing: 0., ..(**s).clone() }) } else { s.clone() };
        let m = self.fonts.metrics(&set, s.font_size);
        let down = [0., m.x_height / 2., (m.asc - m.desc) / 2., m.asc * 0.8, m.asc, -m.desc][s.ink.baseline.min(5) as usize];
        let w = places(&g, |_| s.letter_spacing, |_, _, _| {});
        self.out.push(Run { of, g, x: self.x, y: self.y + down, w, s: s.clone(), gap: 0., wide: 1., text: t, turn: self.turn });
        self.x += w;
    }
    fn walk(&mut self, n: NodeId, s: &Rc<Style>, keep: bool, style: Styler) {
        let d = self.d;
        let keep = match d.drawn(n, "xml:space") {
            Some(v) => v == "preserve",
            None => keep || s.ws_pre,
        };
        // There can be a position for each letter.
        let c = Cx { em: s.font_size, ..cx() };
        let list = |a: &str, base: f32| -> Vec<f32> {
            let v = d.drawn(n, a).unwrap_or("").split([' ', ',', '\n', '\t']).filter(|v| !v.is_empty());
            v.map_while(|v| v.parse().ok().or_else(|| length(tokenize(v).first()?, &c).map(|l| l.px(base)))).collect()
        };
        let at = [list("x", self.vw), list("y", self.vh), list("dx", self.vw), list("dy", self.vh)];
        let go = |p: &mut Self, i: usize| {
            if i < at[0].len().max(at[1].len()) {
                p.anchor();
                p.space = None;
            }
            p.x = at[0].get(i).copied().unwrap_or(p.x) + at[2].get(i).unwrap_or(&0.);
            p.y = at[1].get(i).copied().unwrap_or(p.y) + at[3].get(i).unwrap_or(&0.);
        };
        go(self, 0);
        let (first, x0, own) = (self.out.len(), self.x, at.iter().map(|v| v.len()).max().unwrap_or(0));
        // How far each letter is turned. The last number is for all that follow.
        let turns: Vec<f32> = d.drawn(n, "rotate").unwrap_or("").split([' ', ',', '\n', '\t']).filter(|v| !v.is_empty()).map_while(|v| v.parse().ok().filter(|v: &f32| v.is_finite())).collect();
        let turn0 = self.turn;
        let mut i = 0;
        for k in d.children(n) {
            if let Some(t) = d.text_of(k) {
                let mut piece = String::new();
                for c in t.chars() {
                    if c.is_ascii_whitespace() && !keep {
                        if self.space.is_none() && !self.fresh {
                            self.space = Some((n, s.clone()));
                        }
                        continue;
                    }
                    if let Some((of, s)) = self.space.take() {
                        if of == n {
                            piece.push(' ');
                            i += 1;
                        } else {
                            self.write(of, &s, " ");
                        }
                    }
                    if i > 0 && i < own {
                        if !piece.is_empty() {
                            self.write(n, s, &std::mem::take(&mut piece));
                        }
                        go(self, i);
                    }
                    let turn = turns.get(i).or(turns.last()).copied().unwrap_or(turn0);
                    if (turn != self.turn || turn != 0. && !is_mark(c)) && !piece.is_empty() {
                        self.write(n, s, &std::mem::take(&mut piece));
                    }
                    self.turn = turn;
                    piece.push(if c.is_ascii_whitespace() { ' ' } else { c });
                    (self.fresh, i) = (false, i + 1);
                }
                if !piece.is_empty() {
                    self.write(n, s, &piece);
                }
            } else if matches!(d.tag(k), "tspan" | "a") && self.deep < 24 {
                // Pieces within pieces go no deeper than the drawing itself does, as the stack has an end.
                let q = style(k, s);
                if q.display != Display::None {
                    self.deep += 1;
                    self.walk(k, &q, keep, style);
                    self.deep -= 1;
                }
            }
        }
        self.turn = turn0;
        // A given length is reached by moving the letters apart, or by widening them.
        let (w, c) = (self.x - x0, self.out[first..].iter().map(Run::count).sum::<usize>());
        if let Some(l) = number(d, n, "textLength", self.vw).filter(|l| *l > 0. && w > 0. && self.from <= first && own < 2) {
            if d.drawn(n, "lengthAdjust") == Some("spacingAndGlyphs") {
                let k = l / w;
                self.out[first..].iter_mut().for_each(|q| (q.x, q.w, q.wide) = (x0 + (q.x - x0) * k, q.w * k, q.wide * k));
            } else if c > 1 {
                let gap = (l - w) / (c - 1) as f32;
                let mut before = 0;
                for q in &mut self.out[first..] {
                    let c = q.count();
                    (q.x, q.w, q.gap) = (q.x + gap * before as f32, q.w + gap * c as f32, gap);
                    before += c;
                }
                if let Some(q) = self.out.last_mut() {
                    q.w -= gap;
                }
            }
            self.x = x0 + l;
        }
    }
}
fn runs(d: &Dom, fonts: &mut Fonts, n: NodeId, s: &Rc<Style>, style: Styler, vw: f32, vh: f32) -> Vec<Run> {
    let mut p = Pen { d, fonts, vw, vh, x: 0., y: 0., out: vec![], from: 0, space: None, turn: 0., fresh: true, deep: 0 };
    p.walk(n, s, false, style);
    p.anchor();
    p.out
}
/// The letters of a piece as a shape.
fn outline(fonts: &Fonts, q: &Run) -> Path {
    let mut p = Path::new();
    q.each(|g, x, y| {
        if let Some(i) = fonts.insts.get(g.face as usize) {
            p.extend(&i.outline(g.id, q.s.font_size).transform(&Mat([q.wide, 0., 0., 1., x, y])));
        }
    });
    p
}

/// Measures the content of an `<svg>` element that is laid out as `area` on the page.
pub struct Ruler<'a> {
    pub d: &'a Dom,
    pub st: &'a mut Stylist,
    pub fonts: &'a mut Fonts,
}
impl Ruler<'_> {
    /// The box around an element in its own coordinates, and the way from there to `area`.
    pub fn measure(&mut self, root: NodeId, n: NodeId, area: &Rect) -> (Rect, Mat) {
        let mut way = vec![];
        let mut p = n;
        while p != root && p != 0 {
            way.push(p);
            p = self.d.n(p).parent;
        }
        let mut m = fit(self.d, root, area);
        let (mut vw, mut vh) = view_box(self.d, root).map_or((area.w, area.h), |v| (v[2], v[3]));
        let mut left = BOXES;
        for k in way.into_iter().rev() {
            m = m.mul(&self.step(k, vw, vh, 0, &mut left));
            if self.d.tag(k) == "svg" && k != n {
                (vw, vh) = self.port(k, vw, vh).1;
            }
        }
        (self.around(n, vw, vh, 0, &mut left).unwrap_or_default(), m)
    }
    /// The pieces of a text that are in `n`, which is one or a part of one.
    fn runs_in(&mut self, n: NodeId, tag: &str, vw: f32, vh: f32) -> Vec<(Run, Metrics)> {
        let (d, mut of) = (self.d, n);
        while tag != "text" && of != 0 && d.tag(of) != "text" {
            of = d.n(of).parent;
        }
        let s = self.st.style_of(d, of);
        let st = &mut *self.st;
        let v = runs(d, self.fonts, of, &s, &mut |k, _| st.style_of(d, k), vw, vh);
        v.into_iter().filter(|q| d.contains(n, q.of)).map(|q| {
            let set = self.fonts.set(&q.s.font_family, q.s.font_weight, q.s.italic, &q.s.ink.forms, q.s.letter_spacing != 0.);
            let m = self.fonts.metrics(&set, q.s.font_size);
            (q, m)
        }).collect()
    }
    /// The letters of a text or a part of one, if it is to be seen at all.
    pub fn letters(&mut self, root: NodeId, n: NodeId, area: &Rect) -> Vec<Letter> {
        let (d, mut way, mut p) = (self.d, vec![], n);
        while p != root && p != 0 {
            way.push(p);
            p = d.n(p).parent;
        }
        let (mut vw, mut vh) = view_box(d, root).map_or((area.w, area.h), |v| (v[2], v[3]));
        for k in way.into_iter().rev() {
            if self.st.style_of(d, k).display == Display::None {
                return vec![];
            }
            if d.tag(k) == "svg" {
                (vw, vh) = self.port(k, vw, vh).1;
            }
        }
        let (mut out, mut of) = (vec![], 0);
        if matches!(d.tag(n), "text" | "tspan") {
            self.runs_in(n, d.tag(n), vw, vh).iter().for_each(|(q, m)| q.letters(m, &mut of, &mut out));
        }
        out
    }
    /// The area and the user units of a nested `<svg>`.
    fn port(&self, n: NodeId, vw: f32, vh: f32) -> (Rect, (f32, f32)) {
        let f = |a: &str, b: f32| number(self.d, n, a, b);
        let r = Rect::new(f("x", vw).unwrap_or(0.), f("y", vh).unwrap_or(0.), f("width", vw).unwrap_or(vw), f("height", vh).unwrap_or(vh));
        (r, view_box(self.d, n).map_or((r.w, r.h), |v| (v[2], v[3])))
    }
    /// From the coordinates of an element to those of its parent, for an element that is `depth` deep.
    fn step(&mut self, n: NodeId, vw: f32, vh: f32, depth: u32, left: &mut u32) -> Mat {
        let s = self.st.style_of(self.d, n);
        // Its own box is only looked at a few levels deep, as each box within one is measured twice. Inside
        // of that the depth goes on from where it is, so that what uses itself comes to an end.
        let b = if s.fill_box && s.has_transform() { self.around(n, vw, vh, depth.max(20), left).unwrap_or_default() } else { Rect::default() };
        let m = transform(self.d, n, &s, &b, vw, vh);
        match self.d.tag(n) {
            "svg" => m.mul(&fit(self.d, n, &self.port(n, vw, vh).0)),
            "use" => m.mul(&Mat::translate(number(self.d, n, "x", vw).unwrap_or(0.), number(self.d, n, "y", vh).unwrap_or(0.))),
            _ => m,
        }
    }
    /// The box around an element. `left` is how many more elements may be looked at: a few that use
    /// each other can stand for billions here too.
    fn around(&mut self, n: NodeId, vw: f32, vh: f32, depth: u32, left: &mut u32) -> Option<Rect> {
        if depth > 24 || *left == 0 || self.d.el(n).is_none() {
            return None;
        }
        *left -= 1;
        let s = self.st.style_of(self.d, n);
        if s.display == Display::None {
            return None;
        }
        if let Some(p) = shape(self.d, n, &s, vw, vh) {
            // Long outlines take longer, as when they are drawn.
            *left = left.saturating_sub(p.len() as u32 / 16);
            return (!p.is_empty()).then(|| p.bounds());
        }
        match self.d.tag(n) {
            t @ ("text" | "tspan") => {
                self.runs_in(n, t, vw, vh).iter().map(|(q, m)| q.place().map_rect(&Rect::new(q.x, q.y - m.asc, q.w, m.asc + m.desc))).reduce(join)
            }
            "image" | "foreignObject" => Some(self.port(n, vw, vh).0),
            "use" => {
                let t = href(self.d, n);
                // What uses something that it is in is not drawn either.
                if self.d.contains(t, n) { None } else { self.around(t, vw, vh, depth + 1, left) }
            }
            t @ ("g" | "a" | "switch" | "svg") => {
                let (vw, vh) = if t == "svg" { self.port(n, vw, vh).1 } else { (vw, vh) };
                let kids: Vec<_> = self.d.children(n).collect();
                kids.into_iter().filter_map(|k| Some(self.step(k, vw, vh, depth + 1, left).map_rect(&self.around(k, vw, vh, depth + 1, left)?))).reduce(join)
            }
            _ => None,
        }
    }
}
fn join(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
}

impl Ctx<'_, '_, '_> {
    fn style(&mut self, n: NodeId) -> Rc<Style> {
        match &self.under {
            Some((p, v)) => {
                let (p, v) = (p.clone(), v.clone());
                self.st.style_under(self.d, n, &p, &v).0
            }
            None => self.st.style_of(self.d, n),
        }
    }

    fn all_dark(&mut self, root: NodeId) -> bool {
        let (mut n, mut left) = (self.d.next_in(root, root), 300);
        while n != 0 && left > 0 {
            if self.d.el(n).is_some() {
                let s = self.style(n);
                if [s.ink.fill, s.ink.stroke].iter().any(|p| matches!(p, SvgPaint::Color(c) if c.a > 0. && tone::light(*c) > 0.5)) {
                    return false;
                }
            }
            (n, left) = (self.d.next_in(n, root), left - 1);
        }
        true
    }

    fn kids(&mut self, n: NodeId) {
        for k in self.d.children(n).collect::<Vec<_>>() {
            if self.d.el(k).is_some() {
                self.node(k);
            }
        }
    }
    /// The first child that is meant for us.
    fn choose(&mut self, n: NodeId) {
        let d = self.d;
        let fits = |k: &NodeId| {
            let ok = |a: &str, f: fn(&str) -> bool| d.drawn(*k, a).is_none_or(|v| v.split([' ', ',']).any(f));
            d.el(*k).is_some() && ok("requiredExtensions", |v| v == "http://www.w3.org/1999/xhtml") && ok("systemLanguage", |v| v == "en" || v.starts_with("en-"))
        };
        if let Some(k) = d.children(n).find(fits) {
            self.node(k);
        }
    }

    fn node(&mut self, n: NodeId) {
        if self.depth > 24 || self.left == 0 {
            return;
        }
        self.left -= 1;
        let tag = self.d.tag(n);
        if matches!(tag, "defs" | "symbol" | "linearGradient" | "radialGradient" | "clipPath" | "mask" | "filter" | "title" | "desc" | "metadata" | "style" | "marker" | "pattern" | "script" | "animate" | "animateTransform" | "animateMotion" | "set") {
            return;
        }
        // What is inside of something used inherits from there.
        let inside = self.under.clone().map(|(p, v)| self.st.style_under(self.d, n, &p, &v));
        let s = inside.as_ref().map_or_else(|| self.st.style_of(self.d, n), |i| i.0.clone());
        if s.display == Display::None || s.opacity <= 0. {
            return;
        }
        self.depth += 1;
        self.c.save();
        let p = self.figure(n, &s);
        let bb = p.as_ref().map_or(Rect::default(), |p| if s.has_transform() || !matches!(s.ink.fill, SvgPaint::Color(_) | SvgPaint::None | SvgPaint::Current) || !matches!(s.ink.stroke, SvgPaint::Color(_) | SvgPaint::None | SvgPaint::Current) { p.bounds() } else { Rect::default() });
        let bb = if p.is_none() && s.fill_box && s.has_transform() { self.around(n) } else { bb };
        self.c.m = self.c.m.mul(&transform(self.d, n, &s, &bb, self.vw, self.vh));
        if !matches!(s.clip_path, ClipPath::None | ClipPath::Url(_)) {
            let b = p.as_ref().map_or_else(|| self.around(n), |p| p.bounds());
            if let Some(p) = clip_outline(&s.clip_path, &b) {
                self.c.clip_path(&p, false);
            }
        }
        if let ClipPath::Url(id) = &s.clip_path {
            let k = self.d.by_id(id.as_str());
            let b = if self.d.drawn(k, "clipPathUnits") == Some("objectBoundingBox") { p.as_ref().map_or_else(|| self.around(n), |p| p.bounds()) } else { Rect::default() };
            self.clip(k, &b);
        }
        let url = |a: Option<&str>, d: &Dom| a.and_then(|v| v.trim().strip_prefix("url(")).map_or(0, |v| d.by_id(v.trim_end_matches(')').trim_matches(['"', '\'']).trim_start_matches('#')));
        let mask = mask_of(self.d, n, &s);
        let filter_el = match s.filter.first() {
            Some(FOp::Svg(id)) => self.d.by_id(Atom::text(*id)),
            _ => url(self.d.drawn(n, "filter"), self.d),
        };
        let has_filter = self.d.tag(filter_el) == "filter";
        let group = s.opacity < 1. || mask != 0 || has_filter || s.blend != Blend::Normal || !s.filter.is_empty();
        // A single painted shape can take its opacity directly.
        let direct = group && mask == 0 && !has_filter && s.blend == Blend::Normal && s.filter.is_empty() && p.is_some() && (s.ink.stroke == SvgPaint::None || s.ink.fill == SvgPaint::None);
        let layered = group && !direct && !self.c.clip.r.is_empty();
        // Long outlines and layers within each other take longer.
        self.left = self.left.saturating_sub(p.as_ref().map_or(0, |p| p.path.len() as u32 / 16) + if layered { self.depth * 4 } else { 0 });
        let scale = self.c.m.mean_scale();
        let mut fx = Fx { opacity: s.opacity, blend: s.blend, ..Fx::filter(s.filter.to_vec(), scale) };
        if has_filter {
            let (f, reach) = filter(self.d, filter_el, scale);
            (fx.custom, fx.reach) = (Some(f), fx.reach + reach);
        }
        if layered {
            self.c.push_layer_for(None, fx.reach);
        }
        let k = if direct { s.opacity } else { 1. };
        let old = inside.map(|i| self.under.replace(i));
        match tag {
            "g" | "a" => self.kids(n),
            "switch" => self.choose(n),
            "svg" => self.nested(n, &s, None),
            "use" => self.use_el(n, &s),
            "image" => self.image(n, &s),
            // What is used elsewhere has no boxes there.
            "foreignObject" if self.under.is_none() => {
                if let Some(i) = self.inner.as_deref_mut() {
                    let at = |a: &str, b: f32| number(self.d, n, a, b).unwrap_or(0.);
                    i.draw(self.d, self.st, self.fonts, self.pics, self.c, n, (at("x", self.vw), at("y", self.vh)));
                }
            }
            "text" => self.text(n, &s),
            _ => {
                if let Some(p) = &p {
                    if s.visible {
                        self.shape(p, &s, k, self.long(n, p, &s));
                        if ["marker-start", "marker-mid", "marker-end"].iter().any(|a| self.d.drawn(n, a).is_some()) {
                            self.markers(n, &p.path, &s);
                        }
                    }
                }
            }
        }
        if let Some(old) = old {
            self.under = old;
        }
        if layered {
            if mask != 0 {
                let r = p.as_ref().map_or_else(|| self.around(n), |p| p.bounds());
                self.c.push_layer(None);
                self.mask(mask, &r);
                self.c.pop_mask(mask_by(self.d, mask));
            }
            self.c.pop_layer(fx);
        }
        self.c.restore();
        self.depth -= 1;
    }

    fn around(&mut self, n: NodeId) -> Rect {
        let (vw, vh) = (self.vw, self.vh);
        Ruler { d: self.d, st: self.st, fonts: self.fonts }.around(n, vw, vh, 0, &mut self.boxes).unwrap_or_default()
    }

    /// Clips to a `<clipPath>`, which can be clipped itself.
    fn clip(&mut self, mut k: NodeId, b: &Rect) {
        for _ in 0..8 {
            if self.d.tag(k) != "clipPath" {
                return;
            }
            let (q, odd) = clip_path(self.d, self.st, self.fonts, k, b, self.vw, self.vh);
            self.c.clip_path(&q, odd);
            let ClipPath::Url(id) = &self.st.style_of(self.d, k).clip_path else { return };
            k = self.d.by_id(id.as_str());
        }
    }

    fn mask(&mut self, n: NodeId, r: &Rect) {
        self.c.save();
        let old = (self.vw, self.vh);
        let user = self.d.drawn(n, "maskUnits") == Some("userSpaceOnUse");
        let (bw, bh) = if user { old } else { (1., 1.) };
        let f = |a: &str, b: f32, or: f32| number(self.d, n, a, b).unwrap_or(or * b);
        let area = Rect::new(f("x", bw, -0.1), f("y", bh, -0.1), f("width", bw, 1.2), f("height", bh, 1.2));
        if user {
            self.c.clip_rect(&area);
        } else if !r.is_empty() {
            self.c.clip_rect(&Rect::new(r.x + area.x * r.w, r.y + area.y * r.h, area.w * r.w, area.h * r.h));
        }
        if self.d.drawn(n, "maskContentUnits") == Some("objectBoundingBox") {
            self.c.m = self.c.m.mul(&Mat([r.w, 0., 0., r.h, r.x, r.y]));
            (self.vw, self.vh) = (1., 1.);
        }
        self.depth += 4;
        self.kids(n);
        self.depth -= 4;
        (self.vw, self.vh) = old;
        self.c.restore();
    }

    fn num(&self, n: NodeId, a: &str, base: f32) -> Option<f32> {
        number(self.d, n, a, base)
    }

    /// `<svg>` or `<symbol>` establishing a new viewport.
    fn nested(&mut self, n: NodeId, s: &Style, size: Option<(Option<f32>, Option<f32>)>) {
        let (uw, uh) = size.unwrap_or((None, None));
        let w = uw.or(self.num(n, "width", self.vw)).unwrap_or(self.vw);
        let h = uh.or(self.num(n, "height", self.vh)).unwrap_or(self.vh);
        let r = Rect::new(self.num(n, "x", self.vw).unwrap_or(0.), self.num(n, "y", self.vh).unwrap_or(0.), w, h);
        if r.is_empty() {
            return;
        }
        let old = (self.vw, self.vh);
        self.c.save();
        if s.overflow_x != Overflow::Visible {
            self.c.clip_rect(&r);
        }
        self.c.m = self.c.m.mul(&fit(self.d, n, &r));
        (self.vw, self.vh) = view_box(self.d, n).map_or((w, h), |v| (v[2], v[3]));
        self.kids(n);
        self.c.restore();
        (self.vw, self.vh) = old;
    }

    fn use_el(&mut self, n: NodeId, s: &Rc<Style>) {
        let t = href(self.d, n);
        let far = self.d.attr(n, "href").or(self.d.attr(n, "xlink:href")).and_then(|h| h.split_once('#')).filter(|h| t == 0 && !h.0.is_empty());
        if t == 0 && far.is_none() || self.d.contains(t, n) {
            return;
        }
        self.c.translate(self.num(n, "x", self.vw).unwrap_or(0.), self.num(n, "y", self.vh).unwrap_or(0.));
        let size = (self.num(n, "width", self.vw), self.num(n, "height", self.vh));
        // Inside of something else that is used, that is already the context.
        let old = self.under.clone();
        if old.is_none() {
            self.under = Some((s.clone(), self.st.style_vars(self.d, n).1));
        }
        if let Some((file, id)) = far {
            if let Some(mut f) = self.pics.sheet(file) {
                let t = f.d.by_id(id);
                let mut there = Ctx { d: &f.d, st: &mut f.st, fonts: self.fonts, c: self.c, pics: self.pics, inner: None, under: self.under.clone(), vw: self.vw, vh: self.vh, depth: self.depth, left: self.left, boxes: self.boxes, zoom: self.zoom, lighten: self.lighten };
                there.used(t, size);
                (self.left, self.boxes) = (there.left, there.boxes);
                self.pics.done(file, f);
            }
        } else {
            self.used(t, size);
        }
        self.under = old;
    }
    /// Draws the target of a `<use>`.
    fn used(&mut self, t: NodeId, size: (Option<f32>, Option<f32>)) {
        if matches!(self.d.tag(t), "symbol" | "svg") {
            let Some((p, v)) = self.under.clone() else { return };
            let ts = self.st.style_under(self.d, t, &p, &v);
            self.under = Some(ts.clone());
            self.depth += 1;
            if self.depth < 24 {
                self.nested(t, &ts.0, Some(size));
            }
            self.depth -= 1;
        } else {
            self.node(t);
        }
    }

    fn image(&mut self, n: NodeId, s: &Style) {
        let Some(u) = self.d.attr(n, "href").or(self.d.attr(n, "xlink:href")).map(str::to_string) else { return };
        let Some((nw, nh)) = self.pics.image_size(&u) else {
            self.pics.url(&u, 1, 1);
            return;
        };
        let side = |l: &Len, a: &str, b: f32| l.resolve(Some(b)).or_else(|| self.num(n, a, b));
        let (w, h) = match (side(&s.width, "width", self.vw), side(&s.height, "height", self.vh)) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * nh / nw),
            (None, Some(h)) => (h * nw / nh, h),
            _ => (nw, nh),
        };
        let area = Rect::new(self.num(n, "x", self.vw).unwrap_or(0.), self.num(n, "y", self.vh).unwrap_or(0.), w, h);
        if area.is_empty() || !s.visible {
            return;
        }
        let par = self.d.drawn(n, "preserveAspectRatio").unwrap_or("");
        let r = fit_box(&[0., 0., nw, nh], par, &area).map_rect(&Rect::new(0., 0., nw, nh));
        let m = self.c.m.mean_scale();
        if let Some(b) = self.pics.url(&u, (r.w * m).round().max(1.) as i32, (r.h * m).round().max(1.) as i32) {
            self.c.save();
            if par.contains("slice") {
                self.c.clip_rect(&area);
            }
            self.c.draw_bitmap(&b, &r, !s.ink.pixelated);
            self.c.restore();
        }
    }

    fn paint(&mut self, p: SvgPaint, s: &Style, op: f32, bb: impl Fn() -> Rect) -> Option<Paint> {
        match p {
            SvgPaint::None => None,
            SvgPaint::Color(c) => Some(Paint::color(if self.lighten { tone::ink(c) } else { c }.mul_alpha(op))),
            SvgPaint::Current => Some(Paint::color(if self.c.dark { tone::ink(s.color) } else { s.color }.mul_alpha(op))),
            SvgPaint::Url(id) => {
                let n = self.d.by_id(id.as_str());
                if self.d.tag(n) == "pattern" { self.pattern(n, op, &bb()) } else { self.gradient(n, op, &bb()) }
            }
        }
    }

    /// Attributes and contents of gradients and patterns inherit through href.
    fn chain(&self, n: NodeId) -> Vec<NodeId> {
        let mut chain = vec![n];
        while chain.len() < 8 {
            let h = href(self.d, *chain.last().unwrap());
            if h == 0 || chain.contains(&h) {
                break;
            }
            chain.push(h);
        }
        chain
    }

    /// Draws one tile of a `<pattern>`.
    fn pattern(&mut self, n: NodeId, op: f32, bb: &Rect) -> Option<Paint> {
        let d = self.d;
        let chain = self.chain(n);
        let get = |a: &str| chain.iter().find(|&&k| d.drawn(k, a).is_some()).copied();
        let user = |a: &str| get(a).and_then(|k| d.drawn(k, a)) == Some("userSpaceOnUse");
        let units = user("patternUnits");
        let f = |a: &str, b: f32| get(a).and_then(|k| number(d, k, a, if units { b } else { 1. })).unwrap_or(0.);
        let r = Rect::new(f("x", self.vw), f("y", self.vh), f("width", self.vw), f("height", self.vh));
        let r = if units { r } else { Rect::new(bb.x + r.x * bb.w, bb.y + r.y * bb.h, r.w * bb.w, r.h * bb.h) };
        let from = chain.iter().copied().find(|&k| d.children(k).any(|c| d.el(c).is_some()))?;
        if r.is_empty() || self.depth > 20 {
            return None;
        }
        let way = get("patternTransform").and_then(|k| d.drawn(k, "patternTransform")).map_or(Mat::ID, |t| ops_matrix(&svg_transform(t, &cx()), 0., 0.));
        let m = self.c.m.mul(&way).mul(&Mat::translate(r.x, r.y));
        let px = |side: f32, a: f32, b: f32| (side * a.hypot(b)).round().clamp(1., 2048.);
        let (w, h) = (px(r.w, m.0[0], m.0[1]), px(r.h, m.0[2], m.0[3]));
        // Each shape draws its tile anew, so a tile counts by its size: 64 by 64 pixels are one element.
        self.left = self.left.checked_sub((w * h) as u32 / 4096)?;
        let mut tile = Canvas::new(w as i32, h as i32);
        tile.m = Mat::scale(w / r.w, h / r.h);
        let old = (self.vw, self.vh, self.under.take());
        if let Some(k) = get("viewBox").filter(|&k| view_box(d, k).is_some()) {
            tile.m = tile.m.mul(&fit(d, k, &Rect::new(0., 0., r.w, r.h)));
        } else if get("patternContentUnits").is_some() && !user("patternContentUnits") {
            tile.m = tile.m.mul(&Mat::scale(bb.w, bb.h));
            (self.vw, self.vh) = (1., 1.);
        }
        tile.dark = self.c.dark;
        std::mem::swap(self.c, &mut tile);
        self.depth += 4;
        self.kids(from);
        self.depth -= 4;
        std::mem::swap(self.c, &mut tile);
        (self.vw, self.vh, self.under) = old;
        // What did not change keeps its address, by which the painter knows it.
        thread_local!(static KEPT: std::cell::RefCell<Vec<Arc<Bitmap>>> = const { std::cell::RefCell::new(vec![]) });
        let bm = KEPT.with_borrow_mut(|v| {
            let at = v.iter().position(|b| (b.w, b.h) == (tile.bm.w, tile.bm.h) && b.px == tile.bm.px);
            let b = at.map_or_else(|| Arc::new(tile.bm), |i| v.remove(i));
            v.truncate(7);
            if b.px.len() < 1 << 18 {
                v.insert(0, b.clone());
            }
            b
        });
        let inv = m.mul(&Mat::scale(r.w / w, r.h / h)).invert()?;
        Some(Paint::Image { bm, inv, repeat: (true, true), smooth: true, alpha: (op.clamp(0., 1.) * 256.) as u32 })
    }

    fn gradient(&mut self, n: NodeId, op: f32, bb: &Rect) -> Option<Paint> {
        let tag = self.d.tag(n);
        if !matches!(tag, "linearGradient" | "radialGradient") {
            return None;
        }
        let chain = self.chain(n);
        let get = |a: &str| chain.iter().find_map(|&k| self.d.drawn(k, a));
        let user = get("gradientUnits") == Some("userSpaceOnUse");
        if !user && bb.is_empty() {
            return None;
        }
        let (bw, bh) = if user { (self.vw, self.vh) } else { (1., 1.) };
        let num = |a: &str, def: f32, base: f32| {
            get(a).map_or(def * base, |v| {
                let v = v.trim();
                v.strip_suffix('%').and_then(|p| p.parse::<f32>().ok()).map_or_else(|| v.trim_end_matches("px").parse().unwrap_or(def * base), |p| p / 100. * base)
            })
        };
        // Back and forth is the same as repeating both ways as one.
        let back = get("spreadMethod") == Some("reflect");
        let twice = if back { 2. } else { 1. };
        let (kind, local) = if tag == "linearGradient" {
            let (x1, y1, x2, y2) = (num("x1", 0., bw), num("y1", 0., bh), num("x2", 1., bw), num("y2", 0., bh));
            let (dx, dy) = ((x2 - x1) * twice, (y2 - y1) * twice);
            let l = (dx * dx + dy * dy).max(1e-9);
            (GradShape::Linear { x0: x1, y0: y1, dx: dx / l, dy: dy / l }, Mat::ID)
        } else {
            let diag = if user { ((bw * bw + bh * bh) / 2.).sqrt() } else { 1. };
            let r = num("r", 0.5, diag).max(1e-6);
            let c = (num("cx", 0.5, bw), num("cy", 0.5, bh));
            let focus = (num("fx", c.0 / bw, bw), num("fy", c.1 / bh, bh), num("fr", 0., diag));
            GradShape::circles(focus, (c.0, c.1, r), twice)
        };
        let gt = get("gradientTransform").map_or(Mat::ID, |t| ops_matrix(&svg_transform(t, &cx()), 0., 0.));
        let repeat = matches!(get("spreadMethod"), Some("repeat" | "reflect"));
        let owner = chain.iter().copied().find(|&k| self.d.children(k).any(|c| self.d.tag(c) == "stop"))?;
        let mut stops: Vec<(f32, Rgba)> = vec![];
        for c in self.d.children(owner).collect::<Vec<_>>() {
            if self.d.tag(c) != "stop" {
                continue;
            }
            let s = self.st.style_of(self.d, c);
            let o = self.d.drawn(c, "offset").map_or(0., |v| v.trim().strip_suffix('%').map_or_else(|| v.trim().parse().unwrap_or(0.), |p| p.parse::<f32>().unwrap_or(0.) / 100.));
            let o = o.clamp(0., 1.).max(stops.last().map_or(0., |s| s.0));
            stops.push((o, s.stop_color.mul_alpha(s.stop_opacity * op)));
        }
        if back {
            stops = stops.iter().map(|s| (s.0 / 2., s.1)).chain(stops.iter().rev().map(|s| (1. - s.0 / 2., s.1))).collect();
        }
        let units = if user { Mat::ID } else { Mat([bb.w.max(1e-6), 0., 0., bb.h.max(1e-6), bb.x, bb.y]) };
        let inv = self.c.m.mul(&units).mul(&gt).mul(&local).invert()?;
        Some(Paint::Grad(Arc::new(GradPaint::new(kind, inv, &apart(&stops), repeat))))
    }

    /// What an element looks like. That is read only once, as long as it can be seen.
    fn figure(&mut self, n: NodeId, s: &Style) -> Option<Arc<Figure>> {
        let d = self.d;
        if d.tag(n) != "path" {
            return shape(d, n, s, self.vw, self.vh).map(|p| {
                let key = p.key();
                Arc::new(Figure::new(p, key))
            });
        }
        let text = d.drawn(n, "d").unwrap_or("");
        let key = damage::text(text);
        let e = self.c.figures.paths.entry(key).or_insert_with(|| (Arc::new(Figure::new(Path::parse(text), key)), true));
        e.1 = true;
        Some(e.0.clone())
    }

    /// How long the author thinks a length along the outline is.
    fn long(&self, n: NodeId, p: &Figure, s: &Style) -> f32 {
        let Some(l) = self.d.drawn(n, "pathLength").and_then(|v| v.trim().parse::<f32>().ok()).filter(|l| *l > 0. && !s.ink.stroke_dash.is_empty()) else { return 1. };
        let close = |v: &Vec<(f32, f32)>, c: bool| if c && v.len() > 1 { (v[0].0 - v[v.len() - 1].0).hypot(v[0].1 - v[v.len() - 1].1) } else { 0. };
        let len = p.path.flatten(&Mat::scale(16., 16.)).iter().map(|(v, c)| v.windows(2).map(|w| (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1)).sum::<f32>() + close(v, *c)).sum::<f32>();
        len / 16. / l
    }

    fn shape(&mut self, p: &Figure, s: &Style, k: f32, long: f32) {
        if p.path.is_empty() {
            return;
        }
        if s.ink.line_first {
            self.stroke(p, s, k, long);
        }
        if let Some(f) = self.paint(s.ink.fill, s, s.ink.fill_opacity * k, || p.bounds()) {
            self.c.fill_figure(p.key, s.ink.fill_evenodd, &f, |m| p.path.flatten(m));
        }
        if !s.ink.line_first {
            self.stroke(p, s, k, long);
        }
    }
    fn stroke(&mut self, p: &Figure, s: &Style, k: f32, long: f32) {
        let w = s.ink.stroke_width.px(((self.vw * self.vw + self.vh * self.vh) / 2.).sqrt());
        if w <= 0. {
            return;
        }
        let Some(f) = self.paint(s.ink.stroke, s, s.ink.stroke_opacity * k, || p.bounds()) else { return };
        let one = if s.thin { self.zoom } else { 1. };
        let far = long * one;
        let st = Stroke { width: w * one, cap: s.ink.stroke_cap, join: s.ink.stroke_join, miter: s.ink.stroke_miter, dash: s.ink.stroke_dash.iter().map(|d| d * far).collect(), offset: s.ink.stroke_offset * far };
        let key = damage::floats(damage::floats(damage::mix(p.key, (st.cap as u64) << 8 | st.join as u64 | 1 << 16), &[st.width, st.miter, st.offset]), &st.dash);
        if s.thin {
            // Scaled first and outlined then.
            let m = std::mem::replace(&mut self.c.m, Mat::ID);
            self.c.fill_figure(damage::floats(key, &m.0), false, &f, |i| stroke(&p.path.transform(&i.mul(&m)), &st, &Mat::ID));
            self.c.m = m;
        } else {
            self.c.fill_figure(key, false, &f, |m| stroke(&p.path, &st, m));
        }
    }

    /// Arrow heads and dots at the points of a line.
    fn markers(&mut self, n: NodeId, p: &Path, s: &Style) {
        let d = self.d;
        let of = |a: &str| d.drawn(n, a).and_then(|v| v.trim().strip_prefix("url(")).map_or(0, |v| d.by_id(v.trim_end_matches(')').trim_matches(['"', '\'']).trim_start_matches('#')));
        let at = p.corners();
        let old = (self.vw, self.vh, self.under.take());
        for (i, &(x, y, a, b)) in at.iter().enumerate().take(2000) {
            let (first, last) = (i == 0, i + 1 == at.len());
            for (yes, name) in [(first, "marker-start"), (!first && !last, "marker-mid"), (last, "marker-end")] {
                let k = if yes { of(name) } else { 0 };
                if k == 0 || d.tag(k) != "marker" || self.depth > 20 {
                    continue;
                }
                let turn = match d.drawn(k, "orient").unwrap_or("0") {
                    "auto" => if first { b } else if last { a } else { a + ((b - a + 540.).rem_euclid(360.) - 180.) / 2. },
                    "auto-start-reverse" => if first { b + 180. } else if last { a } else { a + ((b - a + 540.).rem_euclid(360.) - 180.) / 2. },
                    v => v.trim_end_matches("deg").parse().unwrap_or(0.),
                };
                let w = if d.drawn(k, "markerUnits") == Some("userSpaceOnUse") { 1. } else { s.ink.stroke_width.px(self.vw) };
                let f = |a: &str, or: f32| number(d, k, a, or).unwrap_or(or);
                let r = Rect::new(0., 0., f("markerWidth", 3.), f("markerHeight", 3.));
                if r.is_empty() || w <= 0. {
                    continue;
                }
                let m = fit(d, k, &r);
                let c = m.apply(f("refX", 0.), f("refY", 0.));
                self.c.save();
                self.c.m = self.c.m.mul(&Mat::translate(x, y)).mul(&Mat::rotate(turn)).mul(&Mat::scale(w, w)).mul(&Mat::translate(-c.0, -c.1));
                if self.st.style_of(d, k).overflow_x != Overflow::Visible {
                    self.c.clip_rect(&r);
                }
                self.c.m = self.c.m.mul(&m);
                (self.vw, self.vh) = view_box(d, k).map_or((r.w, r.h), |v| (v[2], v[3]));
                self.depth += 4;
                self.kids(k);
                self.depth -= 4;
                (self.vw, self.vh) = (old.0, old.1);
                self.c.restore();
            }
        }
        self.under = old.2;
    }

    fn text(&mut self, n: NodeId, s: &Rc<Style>) {
        let (d, under) = (self.d, self.under.clone());
        let st = &mut *self.st;
        // Inside of `<use>` the custom properties are those of the text.
        let mut style = |k: NodeId, p: &Rc<Style>| match &under {
            Some((_, v)) => st.style_under(d, k, p, v).0,
            None => st.style_of(d, k),
        };
        for q in runs(d, self.fonts, n, s, &mut style, self.vw, self.vh) {
            if !q.s.visible {
                continue;
            }
            let mut p = outline(self.fonts, &q);
            if q.s.deco_line != 0 {
                let set = self.fonts.set(&q.s.font_family, q.s.font_weight, q.s.italic, &q.s.ink.forms, q.s.letter_spacing != 0.);
                let m = self.fonts.metrics(&set, q.s.font_size);
                let h = m.underline.1.max(1.);
                for (kind, y) in [(UNDERLINE, -m.underline.0), (OVERLINE, -m.asc), (LINE_THROUGH, -m.x_height / 2.)] {
                    if q.s.deco_line & kind != 0 {
                        p.rect(q.x, q.y + y - h / 2., q.w, h);
                    }
                }
            }
            if q.turn != 0. {
                p = p.transform(&q.place());
            }
            let key = p.key();
            self.shape(&Figure::new(p, key), &q.s, 1., 1.);
            // Emoji are pictures.
            let (size, k, m) = (q.s.font_size, self.c.m.mean_scale(), self.c.m);
            self.c.m = m.mul(&q.place());
            q.each(|g, x, y| {
                if !self.fonts.insts.get(g.face as usize).is_some_and(|i| i.picture(g.id)) {
                    // Drawn above.
                } else if let GlyphBm::Color(b, l, t) = &*self.fonts.raster(g.face, g.id, (size * k).clamp(1., 512.), 0) {
                    let k = size / (size * k).clamp(1., 512.);
                    self.c.draw_bitmap(b, &Rect::new(x + *l as f32 * k, y + *t as f32 * k, b.w as f32 * k, b.h as f32 * k), true);
                }
            });
            self.c.m = m;
        }
    }
}

/// A primitive of an SVG filter.
struct Prim {
    tag: String,
    attrs: Vec<(String, String)>,
    /// Inputs of a merge.
    merge: Vec<Option<String>>,
    /// Tables of what becomes of red, green, blue and alpha.
    tables: Option<[Vec<u8>; 4]>,
    /// Colours are light here, and not what the screen gets.
    light: bool,
}
impl Prim {
    fn attr(&self, k: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str())
    }
}

/// Reads a `<filter>`, also telling how far from a pixel it looks. Lengths are multiplied by `k`.
fn filter(d: &Dom, f: NodeId, k: f32) -> (list::Custom, i32) {
    const ATTRS: [&str; 17] = ["in", "in2", "result", "stdDeviation", "dx", "dy", "flood-color", "flood-opacity", "values", "type", "operator", "k1", "k2", "k3", "k4", "mode", "x"];
    let space = |n: NodeId| {
        let css = d.style(n).unwrap_or("").split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim() == "color-interpolation-filters").map(|p| p.1.trim());
        css.or(d.drawn(n, "color-interpolation-filters"))
    };
    let table = |p: NodeId, tag: &str| -> Vec<u8> {
        let f = d.children(p).filter(|&k| d.tag(k) == tag).last().unwrap_or(0);
        let num = |a: &str, or: f32| number(d, f, a, 1.).unwrap_or(or);
        let v: Vec<f32> = d.drawn(f, "tableValues").unwrap_or("").split([' ', ',', '\n', '\t']).filter_map(|v| v.parse().ok()).collect();
        let n = v.len();
        (0..256).map(|i| {
            let c = i as f32 / 255.;
            let o = match d.drawn(f, "type").unwrap_or("") {
                "linear" => num("slope", 1.) * c + num("intercept", 0.),
                "gamma" => num("amplitude", 1.) * c.powf(num("exponent", 1.)) + num("offset", 0.),
                "discrete" if n > 0 => v[((c * n as f32) as usize).min(n - 1)],
                "table" if n > 0 => {
                    let at = c * (n - 1) as f32;
                    let k = (at as usize).min(n - 1);
                    v[k] + (at - k as f32) * (v[(k + 1).min(n - 1)] - v[k])
                }
                _ => c,
            };
            (o.clamp(0., 1.) * 255.).round() as u8
        }).collect()
    };
    let read = |n: NodeId| ATTRS.iter().filter_map(|a| Some((a.to_string(), d.drawn(n, a)?.to_string()))).collect();
    let v: Vec<Prim> = d
        .children(f)
        .filter(|&p| d.tag(p).starts_with("fe"))
        .map(|p| Prim { tag: d.tag(p).into(), attrs: read(p), merge: d.children(p).filter(|&m| d.tag(m) == "feMergeNode").map(|m| d.drawn(m, "in").map(str::to_string)).collect(), tables: (d.tag(p) == "feComponentTransfer").then(|| ["feFuncR", "feFuncG", "feFuncB", "feFuncA"].map(|t| table(p, t))), light: space(p).or(space(f)) != Some("sRGB") })
        .collect();
    let text = |h: u64, s: &str| s.bytes().fold(damage::mix(h, s.len() as u64), |h, b| damage::mix(h, b as u64));
    let h = v.iter().fold(k.to_bits() as u64, |h, p| {
        let h = p.attrs.iter().fold(text(h, &p.tag), |h, a| text(text(h, &a.0), &a.1));
        let h = p.tables.iter().flatten().fold(h, |h, t| t.iter().fold(h, |h, b| damage::mix(h, *b as u64)));
        p.merge.iter().fold(h, |h, m| text(h, m.as_deref().unwrap_or("")))
    });
    let far = |p: &Prim, a: &str| p.attr(a).and_then(|v| v.split([' ', ',']).next()?.parse::<f32>().ok()).unwrap_or(0.).abs();
    let reach = v.iter().map(|p| far(p, "stdDeviation") * 3. + far(p, "dx").max(far(p, "dy"))).sum::<f32>() * k;
    ((h, Arc::new(move |b| run_filter(&v, b, k))), (reach.ceil() as i32).min(256))
}

/// What the `<filter>`s among the filters of an element do.
pub fn add_filter(d: &Dom, f: &[FOp], fx: &mut Fx) {
    for f in f {
        let FOp::Svg(id) = f else { continue };
        let n = d.by_id(Atom::text(*id));
        if d.tag(n) == "filter" {
            let (f, reach) = filter(d, n, fx.scale);
            (fx.custom, fx.reach) = (Some(f), fx.reach + reach);
        }
    }
}

/// Changes the colour channels, without the alpha that they are multiplied with.
fn recolor(b: &mut Bitmap, light: bool, f: impl Fn([f32; 4]) -> [f32; 4]) {
    let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let gam = |c: f32| if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 };
    let (mut was, mut is) = (0, None);
    for q in b.px.iter_mut() {
        if is.is_none() || was != *q {
            was = *q;
            let al = (*q >> 24) as f32 / 255.;
            let un = |s: u32| if al > 0. { ((*q >> s & 255) as f32 / 255. / al).min(1.) } else { 0. };
            let c = [un(16), un(8), un(0)];
            let c = if light { c.map(lin) } else { c };
            let c = f([c[0], c[1], c[2], al]).map(|v| v.clamp(0., 1.));
            let g = |v: f32| if light { gam(v) } else { v };
            is = Some(Rgba { r: g(c[0]), g: g(c[1]), b: g(c[2]), a: c[3] }.premul());
        }
        *q = is.unwrap_or(0);
    }
}

/// Runs the filter primitives design tools commonly emit.
fn run_filter(v: &[Prim], src: Bitmap, k: f32) -> Bitmap {
    let mut res: HashMap<String, Bitmap> = HashMap::default();
    let mut last = src.clone();
    let over_all = |a: &Bitmap, b: &Bitmap| Bitmap { px: a.px.iter().zip(&b.px).map(|(d, s)| over(*d, *s)).collect(), solid: false, ..*a };
    for p in v {
        let input = |a: &str, last: &Bitmap, res: &HashMap<String, Bitmap>| -> Bitmap {
            match p.attr(a) {
                None => last.clone(),
                Some("SourceGraphic") => src.clone(),
                Some("SourceAlpha") => Bitmap { px: src.px.iter().map(|p| p & 0xff00_0000).collect(), solid: false, ..src },
                Some(n) => res.get(n).cloned().unwrap_or_else(|| Bitmap::new(src.w, src.h)),
            }
        };
        let num = |a: &str, d: f32| p.attr(a).and_then(|v| v.split([' ', ',']).next()?.parse::<f32>().ok()).unwrap_or(d);
        let mut a = input("in", &last, &res);
        let out = match p.tag.as_str() {
            "feGaussianBlur" => {
                blur_bitmap(&mut a, num("stdDeviation", 0.) * k, false);
                a
            }
            "feOffset" => {
                let (dx, dy) = ((num("dx", 0.) * k).round() as i32, (num("dy", 0.) * k).round() as i32);
                let mut o = Bitmap::new(a.w, a.h);
                for y in 0..a.h {
                    for x in 0..a.w {
                        let (sx, sy) = (x - dx, y - dy);
                        if sx >= 0 && sy >= 0 && sx < a.w && sy < a.h {
                            o.px[(y * a.w + x) as usize] = a.px[(sy * a.w + sx) as usize];
                        }
                    }
                }
                o
            }
            "feFlood" => {
                let c = p.attr("flood-color").and_then(|v| color(tokenize(v).first()?, &cx())).unwrap_or(Rgba::BLACK).mul_alpha(num("flood-opacity", 1.));
                Bitmap { px: vec![c.premul(); a.px.len()].into(), solid: false, ..a }
            }
            "feColorMatrix" => {
                let v: Vec<f32> = p.attr("values").unwrap_or("").split([' ', ',', '\n']).filter_map(|x| x.parse().ok()).collect();
                match p.attr("type").unwrap_or("matrix") {
                    "matrix" if v.len() == 20 => recolor(&mut a, p.light, |c| std::array::from_fn(|r| (0..4).map(|i| v[r * 5 + i] * c[i]).sum::<f32>() + v[r * 5 + 4])),
                    k @ ("saturate" | "hueRotate") => {
                        let m = filter::color_matrix(if k == "saturate" { FOp::Saturate(v.first().copied().unwrap_or(1.)) } else { FOp::Hue(v.first().copied().unwrap_or(0.)) });
                        recolor(&mut a, p.light, |c| std::array::from_fn(|r| if r == 3 { c[3] } else { (0..3).map(|i| m[r][i] * c[i]).sum() }));
                    }
                    _ => {}
                }
                a
            }
            "feComponentTransfer" => {
                if let Some(t) = &p.tables {
                    recolor(&mut a, p.light, |c| std::array::from_fn(|i| t[i][(c[i] * 255. + 0.5) as usize] as f32 / 255.));
                }
                a
            }
            "feDropShadow" => {
                let c = p.attr("flood-color").and_then(|v| color(tokenize(v).first()?, &cx())).unwrap_or(Rgba::BLACK).mul_alpha(num("flood-opacity", 1.));
                apply_filters(&mut a, &[FOp::Drop(Shadow { x: num("dx", 2.), y: num("dy", 2.), blur: num("stdDeviation", 2.) * 2., spread: 0., color: c, inset: false })], k, false);
                a
            }
            "feMerge" => {
                let mut o = Bitmap::new(src.w, src.h);
                for m in &p.merge {
                    let i = match m.as_deref() {
                        Some("SourceGraphic") => src.clone(),
                        Some(n) => res.get(n).cloned().unwrap_or_else(|| Bitmap::new(src.w, src.h)),
                        None => last.clone(),
                    };
                    o = over_all(&o, &i);
                }
                o
            }
            "feBlend" => {
                let b = if p.attr("in2") == Some("BackgroundImageFix") { res.get("BackgroundImageFix").cloned().unwrap_or_else(|| Bitmap::new(src.w, src.h)) } else { input("in2", &last, &res) };
                over_all(&b, &a)
            }
            "feComposite" => {
                let b = input("in2", &last, &res);
                let op = p.attr("operator").unwrap_or("over");
                let v: [f32; 4] = [num("k1", 0.), num("k2", 0.), num("k3", 0.), num("k4", 0.)];
                for (q, r) in a.px.iter_mut().zip(&b.px) {
                    let ba = r >> 24;
                    *q = match op {
                        "in" => scale_px(*q, ba + (ba >> 7)),
                        "out" => scale_px(*q, 256 - ba - (ba >> 7)),
                        "arithmetic" => (0..4).fold(0, |o, i| {
                            let (x, y) = ((*q >> (8 * i) & 255) as f32 / 255., (r >> (8 * i) & 255) as f32 / 255.);
                            o | ((v[0] * x * y + v[1] * x + v[2] * y + v[3]).clamp(0., 1.) * 255.) as u32 * (1 << (8 * i))
                        }),
                        _ => over(*r, *q),
                    };
                }
                a
            }
            _ => a,
        };
        if let Some(r) = p.attr("result") {
            res.insert(r.to_string(), out.clone());
        }
        last = out;
    }
    last
}

/// A standalone SVG document used as an image.
pub struct SvgImage {
    d: Dom,
    st: Stylist,
    root: NodeId,
    /// Natural size, or as much of 300×150 as the shape of the viewBox allows.
    pub size: (f32, f32),
    /// There is a viewBox but no size.
    pub loose: bool,
    /// Shape of the viewBox when it has to be kept.
    ratio: Option<f32>,
    par: String,
    /// The boxes of the HTML inside, if there is any.
    page: Option<Box<Layout>>,
}

/// SVG images may only use embedded pictures. Each is decoded once for a drawing. After them come how
/// many more pixels may be decoded, and how many may be read to make pictures smaller. The last are the
/// addresses of what `<img>` elements inside show.
struct Own(HashMap<u64, Option<Arc<Bitmap>>>, u64, u64, HashMap<NodeId, String>);
/// The pixels that the pictures of one drawing may have together, which is as many as one picture may
/// have: a small file can hold any number of large ones that pack well, and all of them are kept.
const PIXELS: u64 = 64_000_000;
impl Default for Own {
    fn default() -> Own {
        // Making a picture smaller reads all of it, each time it is drawn.
        Own(HashMap::default(), PIXELS, PIXELS * 16, HashMap::default())
    }
}
impl Pics for Own {
    fn node(&mut self, n: NodeId, w: i32, h: i32) -> Option<Arc<Bitmap>> {
        let u = self.3.get(&n)?.clone();
        // Without a size, only what it is by itself matters.
        if w == 0 { self.url(&u, i32::MAX, i32::MAX) } else { self.url(&u, w, h) }
    }
    fn url(&mut self, u: &str, w: i32, h: i32) -> Option<Arc<Bitmap>> {
        let left = &mut self.1;
        let b = self.0.entry(damage::text(u)).or_insert_with(|| {
            let b = data_url(u)?;
            // What there is no room for any more is left out, like a picture that is broken.
            let (w, h) = image::dimensions(&b)?;
            left.checked_sub(w as u64 * h as u64)?;
            let p = image::decode(&b)?;
            // An icon can be larger than its header says, so what counts is what came out. If that
            // is too much, nothing more is decoded at all.
            let n = p.w as u64 * p.h as u64;
            let fits = n <= *left;
            *left = left.saturating_sub(n);
            fits.then(|| Arc::new(p))
        }).clone()?;
        // The painter makes it larger, without the memory for all that is out of sight. And it makes
        // it smaller itself, if less finely, once too much has been read for that.
        let all = b.w as u64 * b.h as u64;
        if (w < b.w || h < b.h) && all <= self.2 {
            self.2 -= all;
            return Some(Arc::new(image::resize(&b, w.min(b.w), h.min(b.h))));
        }
        Some(b)
    }
    fn url_size(&self, u: &str) -> Option<(f32, f32)> {
        match self.0.get(&damage::text(u)) {
            Some(b) => b.as_ref().map(|b| (b.w as f32, b.h as f32)),
            None => image::dimensions(&data_url(u)?).map(|d| (d.0 as f32, d.1 as f32)),
        }
    }
}
impl Res for Own {
    fn natural(&self, n: NodeId) -> Option<(f32, f32)> {
        self.url_size(self.3.get(&n)?)
    }
    fn image(&self, u: &str) -> Option<(f32, f32)> {
        self.url_size(u)
    }
    fn broken(&self, n: NodeId) -> bool {
        self.natural(n).is_none()
    }
}
fn data_url(u: &str) -> Option<Vec<u8>> {
    let (head, body) = u.strip_prefix("data:")?.split_once(',')?;
    Some(if head.ends_with(";base64") { crate::net::base64_decode(body.as_bytes()) } else { crate::net::url::percent_decode(body) })
}

/// Where the first element starts, after comments and all that.
fn root_at(s: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        let i = at + s[at..].find('<')?;
        let r = &s[i..];
        at = i + if r.starts_with("<!--") {
            r.find("-->")? + 3
        } else if r.starts_with("<!") {
            let e = r.find('>')?;
            if r[..e].contains('[') { r.find(']')? + 1 } else { e + 1 }
        } else if r.starts_with("<?") {
            r.find('>')? + 1
        } else {
            return Some(i);
        };
    }
}

impl SvgImage {
    pub fn parse(b: &[u8]) -> Option<SvgImage> {
        let src = String::from_utf8_lossy(b);
        let at = root_at(&src)?;
        let (head, body) = src.split_at(at);
        let mut body = std::borrow::Cow::from(body);
        // `<!ENTITY name "text">` stands for `&name;`. As they can contain each other, the sum counts.
        for e in head.split("<!ENTITY").skip(1).take(100) {
            let mut p = e.splitn(3, ['"', '\'']);
            if let (Some(name), Some(text)) = (p.next(), p.next()) {
                let name = format!("&{};", name.trim());
                if body.contains(&name) && body.len() + body.matches(&name).count() * text.len() < src.len() + (1 << 18) {
                    body = body.replace(&name, text).into();
                }
            }
        }
        // All names can have a prefix, as in `<svg:svg>`.
        if let Some(p) = body[1..].split_once(|c: char| !c.is_alphanumeric()).filter(|p| p.1.starts_with("svg") && body[1 + p.0.len()..].starts_with(':')).map(|p| p.0.to_string()) {
            body = body.replace(&format!("<{p}:"), "<").replace(&format!("</{p}:"), "</").into();
        }
        // A `<body>` inside is an element like any other here, but the parser only knows one.
        let inner_body = body.contains("<foreignObject") && body.contains("<body");
        if inner_body {
            body = body.replace("<body", "<div body").replace("</body>", "</div>").into();
        }
        let mut d = crate::html::parse_document(format!("<!doctype html><body>{body}"));
        let mut root = d.body();
        while root != 0 && d.tag(root) != "svg" {
            root = d.next_in(root, d.root);
        }
        if root == 0 {
            return None;
        }
        let mut st = Stylist::new(Env { vw: 300., vh: 150., dpr: 1., dark: false, reduced_motion: false });
        if inner_body {
            let r = parse_sheet("[body]{margin:8px}", &mut st.layers, None);
            st.sheets.push(Sheet { scope: 0, rules: Rc::new(r), media: vec![], at: 0 });
        }
        let (mut n, mut html) = (root, false);
        while n != 0 {
            html |= d.tag(n) == "foreignObject";
            if d.tag(n) == "style" {
                let r = parse_sheet(&d.text_content(n), &mut st.layers, None);
                st.sheets.push(Sheet { scope: 0, rules: Rc::new(r), media: vec![], at: 0 });
            }
            n = d.next_in(n, d.root);
        }
        st.rebuild(&mut d);
        st.restyle(&mut d);
        let num = |a: &str| d.attr(root, a).filter(|v| !v.ends_with('%')).and_then(|v| length_px(tokenize(v).first()?, &cx()).or_else(|| v.trim().parse().ok())).filter(|v| *v > 0.);
        let vb = view_box(&d, root);
        let sized = num("width").is_some() || num("height").is_some();
        let size = match (num("width"), num("height"), vb) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some(v)) => (w, w * v[3] / v[2]),
            (None, Some(h), Some(v)) => (h * v[2] / v[3], h),
            (_, _, Some(v)) if d.attr(root, "preserveAspectRatio") != Some("none") => {
                let k = (300. / v[2]).min(150. / v[3]);
                (v[2] * k, v[3] * k)
            }
            (w, h, _) => (w.unwrap_or(300.), h.unwrap_or(150.)),
        };
        if vb.is_none() {
            // Without a viewBox the natural size acts as one, so the image scales.
            d.set_attr(root, "viewBox", &format!("0 0 {} {}", size.0, size.1));
        }
        let par = d.attr(root, "preserveAspectRatio").filter(|_| vb.is_some()).map(str::to_string);
        let ratio = vb.filter(|_| par.as_deref() != Some("none")).map(|v| v[2] / v[3]);
        let loose = ratio.is_some() && !sized;
        Some(SvgImage { d, st, root, size, loose, ratio, par: par.unwrap_or("xMidYMid meet".into()), page: html.then(Box::default) })
    }
    /// The same without the HTML inside, for where nobody needs to see that.
    pub fn plain(self) -> SvgImage {
        SvgImage { page: None, ..self }
    }
    /// How long until it looks different, if it moves and has not come to its end.
    pub fn moves(&self) -> Option<f64> {
        self.st.animating().then(|| self.st.frame_interval())
    }
    /// What it looks like `t` seconds after its start.
    pub fn go_to(&mut self, t: f64) {
        self.st.tick(&mut self.d, t);
        self.st.restyle(&mut self.d);
    }
    pub fn render(&mut self, w: i32, h: i32, fonts: &mut Fonts) -> Bitmap {
        let mut c = Canvas::new(w.clamp(1, 4096), h.clamp(1, 4096));
        let r = Rect::new(0., 0., c.bm.w as f32, c.bm.h as f32);
        // A box of another shape letterboxes the drawing; a rounding difference must not.
        let fits = self.ratio.is_none_or(|k| (r.w - r.h * k).abs() <= 1. || (r.h - r.w / k).abs() <= 1.);
        self.d.set_attr(self.root, "preserveAspectRatio", if fits { "none" } else { &self.par });
        let (mut own, mut page) = (Own::default(), self.page.take());
        if let Some(l) = &mut page {
            let mut n = self.root;
            while n != 0 {
                if let Some(u) = self.d.attr(n, "src").filter(|u| self.d.is_html(n, "img") && u.starts_with("data:")) {
                    own.3.insert(n, u.to_string());
                }
                n = self.d.next_in(n, self.root);
            }
            l.flush(&mut self.d, &mut self.st, fonts, &own, self.size, true);
        }
        let mut inner = page.as_deref().map(Inner::new);
        draw(&self.d, &mut self.st, fonts, &mut c, &mut own, self.root, &r, inner.as_mut());
        self.page = page;
        c.bm
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn px(b: &Bitmap, x: i32, y: i32) -> u32 {
        b.px[(y * b.w + x) as usize]
    }
    #[test]
    fn shapes_gradients_use_and_css() {
        let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><style>.r{fill:#f00}</style>
<defs><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="100%" stop-color="#fff"/></linearGradient><rect id="q" width="5" height="5"/></defs>
<rect class="r" width="10" height="10"/><rect x="10" width="20" height="10" fill="url(#g)"/><use href="#q" x="32" y="2" fill="#00f"/><g transform="translate(0 10)"><path d="M0 0h4v4H0z" fill="lime" opacity=".5"/></g></svg>"##;
        let mut s = SvgImage::parse(svg).unwrap();
        assert_eq!((s.size, s.loose), ((300., 150.), true));
        let b = s.render(80, 40, &mut Fonts::default());
        assert_eq!(px(&b, 4, 4), 0xffff0000);
        assert_eq!(px(&b, 68, 8), 0xff0000ff);
        let (l, r) = (px(&b, 22, 5) & 255, px(&b, 57, 5) & 255);
        assert!(l < 20 && r > 235, "{l} {r}");
        let a = px(&b, 3, 23);
        assert!((a >> 24).abs_diff(128) < 3 && (a >> 8 & 255).abs_diff(128) < 3, "{a:x}");
        assert_eq!(px(&b, 70, 30), 0);
    }
    #[test]
    fn viewbox_shape_is_kept() {
        let svg = br##"<svg width="32" height="32" viewBox="0 0 32 16"><rect width="32" height="16" fill="red"/></svg>"##;
        let b = SvgImage::parse(svg).unwrap().render(16, 16, &mut Fonts::default());
        assert_eq!((px(&b, 8, 2), px(&b, 8, 8), px(&b, 8, 14)), (0, 0xffff0000, 0));
    }
    #[test]
    fn clip_and_mask() {
        let svg = br##"<svg width="20" height="20"><defs><clipPath id="c"><circle cx="10" cy="10" r="5"/></clipPath><mask id="m"><rect width="10" height="20" fill="#fff"/></mask></defs><g clip-path="url(#c)"><rect width="20" height="20" fill="red" mask="url(#m)"/></g></svg>"##;
        let b = SvgImage::parse(svg).unwrap().render(20, 20, &mut Fonts::default());
        assert_eq!((px(&b, 8, 10), px(&b, 12, 10), px(&b, 1, 1)), (0xffff0000, 0, 0));
    }
    #[test]
    fn parts_and_corners() {
        let svg = br##"<!DOCTYPE svg [<!ENTITY blue "#00f">]><svg width="40" height="20"><defs><pattern id="p" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="2" height="4" fill="red"/></pattern>
<marker id="m" markerWidth="6" markerHeight="6" refX="3" refY="3" markerUnits="userSpaceOnUse"><rect width="6" height="6" fill="&blue;"/></marker></defs>
<rect width="8" height="8" fill="url(#p)"/><path d="M20 4h10" marker-end="url(#m)"/><rect x="10" y="10" width="4" height="4" fill="lime" transform="scale(2)" style="transform-origin:10px 10px"/>
<switch><g systemLanguage="xx"><rect y="10" width="4" height="4" fill="red"/></g><rect y="10" width="4" height="4" fill="lime"/></switch></svg>"##;
        let b = SvgImage::parse(svg).unwrap().render(40, 20, &mut Fonts::default());
        assert_eq!([(1, 1), (3, 1), (5, 5), (28, 4), (24, 4), (16, 16), (2, 12)].map(|(x, y)| px(&b, x, y)), [0xffff0000, 0, 0xffff0000, 0xff0000ff, 0, 0xff00ff00, 0xff00ff00]);
    }
    #[test]
    fn html_inside_takes_its_turn() {
        let draw = |s: &str| {
            let mut i = SvgImage::parse(format!("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'>{s}</svg>").as_bytes()).unwrap();
            i.render(40, 40, &mut Fonts::default())
        };
        let html = |a: &str, css: &str| format!("<foreignObject width='40' height='40' {a}><div xmlns='http://www.w3.org/1999/xhtml' style='height:100%;background:red;{css}'></div></foreignObject>");
        // What is around it cuts it, and what comes later is above it.
        let b = draw(&format!("<clipPath id='c'><path d='M0 0h20v40h-20z'/></clipPath><rect width='40' height='40' fill='blue'/><g clip-path='url(#c)'>{}</g><rect width='40' height='10' fill='lime'/>", html("", "")));
        assert_eq!([px(&b, 10, 20), px(&b, 30, 20), px(&b, 10, 5)], [0xffff0000, 0xff0000ff, 0xff00ff00]);
        let b = draw(&format!("<mask id='m'><path fill='white' d='M0 0h20v40h-20z'/></mask>{}", html("mask='url(#m)'", "")));
        assert_eq!([px(&b, 10, 20), px(&b, 30, 20)], [0xffff0000, 0]);
        let b = draw(&format!("<g opacity='.5'>{}</g>", html("", "")));
        assert!((0x7e..=0x81).contains(&(px(&b, 10, 20) >> 24)), "{:x}", px(&b, 10, 20));
        // It is placed like the shapes around it, and so are its own boxes.
        let b = draw("<g transform='translate(10 10) scale(.5)'><foreignObject x='10' y='10' width='40' height='40'><body xmlns='http://www.w3.org/1999/xhtml' style='margin:0'><p style='position:fixed;margin:0;left:20px;top:20px;width:20px;height:20px;background:red'></p></body></foreignObject></g>");
        assert_eq!([px(&b, 24, 24), px(&b, 26, 26), px(&b, 34, 34), px(&b, 36, 36)], [0, 0xffff0000, 0xffff0000, 0]);
        // Within itself, and where nobody asks for it.
        let deep = (0..40).fold(String::new(), |s, _| html("", "").replace("</div>", &format!("<svg>{s}</svg></div>")));
        assert_eq!(px(&draw(&deep), 20, 20), 0xffff0000);
        let plain = SvgImage::parse(format!("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='40'>{}</svg>", html("", "")).as_bytes()).unwrap().plain().render(40, 40, &mut Fonts::default());
        assert_eq!(px(&plain, 20, 20), 0);
    }
    #[test]
    fn hostile_drawings_end() {
        let head = r#"<svg width="20" height="20">"#;
        let big = format!(r#"{head}<image href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" width="1000000" height="1000000"/></svg>"#);
        assert_ne!(px(&SvgImage::parse(big.as_bytes()).unwrap().render(20, 20, &mut Fonts::default()), 9, 9), 0);
        let nest: String = (1..40).map(|i| format!(r##"<mask id="m{i}"><rect width="20" height="20" mask="url(#m{0})"/><rect width="20" height="20" mask="url(#m{0})"/></mask>"##, i - 1)).collect();
        SvgImage::parse(format!(r##"{head}{nest}<rect width="20" height="20" mask="url(#m39)"/></svg>"##).as_bytes()).unwrap().render(20, 20, &mut Fonts::default());
        // The box around something that uses itself, alone or by way of another, is looked for and not found.
        let turn = r#"style="transform-box:fill-box;transform:rotate(9deg)""#;
        let own = format!(r##"{head}<g id="a" mask="url(#m)"><use href="#a" {turn}/><g id="b"><use href="#c" {turn}/></g><g id="c"><use href="#b" {turn}/></g><rect width="9" height="9"/></g><mask id="m"><rect width="20" height="20" fill="#fff"/></mask></svg>"##);
        assert_ne!(px(&SvgImage::parse(own.as_bytes()).unwrap().render(20, 20, &mut Fonts::default()), 4, 4), 0);
    }
}
