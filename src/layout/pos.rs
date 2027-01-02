//! Positioned boxes, overflow bounds, stacking order and geometry queries.
use super::anchor::By;
use super::grid::{area, pick, within};
use crate::css::style::Line as GLine;
use super::*;
use crate::gfx::Mat;

pub(super) fn in_flex(l: &[LBox], b: BoxId) -> bool {
    matches!(l[l[b as usize].parent as usize].kind, Kind::Flex | Kind::Grid)
}

pub(super) fn is_ctx(l: &[LBox], b: BoxId) -> bool {
    let x = &l[b as usize];
    !matches!(x.kind, Kind::Text(_) | Kind::Br) && (if x.kind == Kind::Inline { x.style.stacking_inline() } else { x.style.stacking() } || (x.style.z.is_some() && in_flex(l, b)))
}

/// Whether one scrolls to the left, and up, as what is in there starts on the right or at the bottom.
pub(super) fn runs_back(s: &Style) -> (bool, bool) {
    if !matches!(s.display, Display::Flex | Display::InlineFlex) {
        return (s.rtl, false);
    }
    let wrap = s.flex_wrap == Wrap::Rev;
    match s.flex_dir {
        FlexDir::Row => (s.rtl, wrap),
        FlexDir::RowRev => (!s.rtl, wrap),
        FlexDir::Col => (s.rtl != wrap, false),
        FlexDir::ColRev => (s.rtl != wrap, true),
    }
}

/// Where a box outside the flow can be.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// The box around it, and the one that it hangs on, which is another one if that is part of a line.
    pub cb: BoxId,
    pub stop: BoxId,
    /// The closest box around it that is not part of a line.
    around: BoxId,
    /// Where the flow would have put it.
    flow: (f32, f32),
    /// The room that there is, from the corner of `cb`.
    pub r: [f32; 4],
    pub rtl: bool,
    /// It stays when the page scrolls.
    pub fixed: bool,
    /// The room is an area of a grid.
    pub area: bool,
}

impl Lx<'_> {
    /// Applies the offset of a relative box, or lays out an absolutely positioned one. Its
    /// ancestors must have been through this already.
    pub(super) fn positioned(&mut self, b: BoxId) {
        let s = self.b[b as usize].style.clone();
        if self.b[self.b[b as usize].parent as usize].kind == Kind::Rep(Rep::Svg) {
            self.place_foreign(b, &s);
        } else if self.is_abs(b) {
            if self.marks.is_some() && self.by_anchor(b) {
                return self.place_by(b);
            }
            let f = self.frame(b, &s);
            self.put_abs(b, &s, &f, &By::default());
        } else if s.position == Position::Relative && !matches!(self.b[b as usize].kind, Kind::Inline) {
            let p = self.b[b as usize].cp;
            let (pw, ph) = if p == 0 { (self.vw, Some(self.vh)) } else { ((self.b[p as usize].w - self.pbw(p)).max(0.), Some(self.b[p as usize].h - self.pbh(p)).filter(|_| self.sure(p))) };
            // Items of a grid move by a part of their area.
            let (pw, ph) = self.grids.get(&p).filter(|_| self.b[p as usize].kind == Kind::Grid).and_then(|g| g.area_of(b)).map_or((pw, ph), |a| (a.0, Some(a.1)));
            let dx = s.inset[3].resolve(Some(pw)).or(s.inset[1].resolve(Some(pw)).map(|v| -v)).unwrap_or(0.);
            let dy = s.inset[0].resolve(ph).or(s.inset[2].resolve(ph).map(|v| -v)).unwrap_or(0.);
            let e = &mut self.b[b as usize];
            let at = (e.fx + dx, e.fy + dy);
            if (e.x, e.y) == at {
                return;
            }
            (e.x, e.y) = at;
            self.grow(p);
            // The paint pass reads atoms from their fragment, so keep both in step.
            if let Some(i) = &mut self.b[p as usize].inl {
                for f in i.lines.iter_mut().flat_map(|l| &mut l.frags).filter(|f| f.b == b) {
                    (f.x, f.y) = at;
                }
            }
        }
    }

    /// Whether the height of a box is known without its contents.
    fn sure(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        let up = &self.b[x.parent as usize];
        // What an item gets of a column is no more certain than the height of that.
        x.sure && (up.kind != Kind::Flex || up.sure || matches!(up.style.flex_dir, FlexDir::Row | FlexDir::RowRev) || !x.style.height.is_auto())
    }

    /// Puts a `<foreignObject>` where the drawing wants it.
    fn place_foreign(&mut self, b: BoxId, s: &Rc<Style>) {
        let (n, p) = (self.b[b as usize].node, self.b[b as usize].parent);
        let e = &self.b[p as usize];
        let area = Rect::new(0., 0., e.w, e.h).inset(std::array::from_fn(|k| e.bw[k] + e.pad[k]));
        let (r, m) = crate::svg::place(self.d, self.st, e.node, n, &area);
        let Mat([a, b0, c, d, x, y]) = m.mul(&Mat::translate(r.x, r.y));
        // The box stays in units of the drawing; its style carries the way to the page.
        let own: Rc<[TOp]> = if (a, b0, c, d) == (1., 0., 0., 1.) { Rc::new([]) } else { Rc::new([TOp::Matrix([a, b0, c, d, 0., 0.])]) };
        if s.transform != own || s.has_transform() == own.is_empty() {
            let mut s = (**s).clone();
            (s.transform, s.translate, s.rotate, s.scale, s.origin) = (own, None, None, None, (Len::ZERO, Len::ZERO));
            self.b[b as usize].style = Rc::new(s);
        }
        self.edges(b, r.w);
        self.layout(b, r.w, Some(r.h), Some(r.h), None);
        let e = &mut self.b[b as usize];
        let old = (e.x, e.y, e.cp);
        if old != (x, y, p) {
            (e.x, e.y, e.cp) = (x, y, p);
            self.grow(old.2);
            self.grow(p);
        }
    }

    /// The box that one outside the flow is placed in.
    pub(super) fn holder(&self, b: BoxId, s: &Style) -> BoxId {
        let fixed = s.position == Position::Fixed;
        let mut cb = if s.top { 0 } else { self.b[b as usize].parent };
        while cb != 0 {
            let p = &self.b[cb as usize];
            if p.style.holds(fixed, p.kind == Kind::Inline) || (!fixed && p.style.position != Position::Static && !matches!(p.kind, Kind::Text(_))) {
                break;
            }
            cb = p.parent;
        }
        cb
    }
    pub(super) fn frame(&self, b: BoxId, s: &Style) -> Frame {
        let cb = self.holder(b, s);
        // Where the flow would have put it: relative to the closest box that is not inline.
        let mut p = self.b[b as usize].parent;
        while matches!(self.b[p as usize].kind, Kind::Inline) {
            p = self.b[p as usize].parent;
        }
        let around = p;
        // Static position relative to the containing block's border box.
        let (mut sx, mut sy) = (self.b[b as usize].fx, self.b[b as usize].fy);
        let stop = if matches!(self.b[cb as usize].kind, Kind::Inline) { self.b[cb as usize].cp } else { cb };
        while p != stop && p != 0 {
            sx += self.b[p as usize].x;
            sy += self.b[p as usize].y;
            p = self.b[p as usize].cp;
        }
        if stop != cb {
            sx -= self.b[cb as usize].x;
            sy -= self.b[cb as usize].y;
        }
        let mut part = false;
        let r = if cb == 0 {
            [0., 0., self.vw, self.vh]
        } else {
            let e = &self.b[cb as usize];
            match area(&self.b, &self.grids, cb, s) {
                Some([x, y, w, h]) => {
                    part = s.grid_col != [GLine::Auto; 2] || s.grid_row != [GLine::Auto; 2];
                    [e.bw[3] + x, e.bw[0] + y, w, h]
                }
                None => [e.bw[3], e.bw[0], (e.w - e.bw[1] - e.bw[3]).max(0.), (e.h - e.bw[0] - e.bw[2]).max(0.)],
            }
        };
        let rtl = if cb == 0 { self.view_rtl } else { self.b[cb as usize].style.rtl };
        Frame { cb, stop, around, flow: (sx, sy), r, rtl, fixed: s.position == Position::Fixed && stop == 0, area: part }
    }

    /// Lays out a box that is not in the flow, and puts it where it belongs.
    pub(super) fn put_abs(&mut self, b: BoxId, s: &Rc<Style>, f: &Frame, by: &By) {
        let Frame { cb, stop, around: p0, flow: (sx, sy), r: [cx, cy, cw, ch], rtl: cb_rtl, .. } = *f;
        let par = self.b[b as usize].parent;
        let ps = self.b[par as usize].style.clone();
        // A child of a grid that says nothing of where it is starts in its area, or else in all that is inside of
        // the grid, and is aligned there like an item.
        let spot = (self.b[par as usize].kind == Kind::Grid).then(|| {
            let q = if par == cb { [cx, cy, cw, ch] } else { [sx, sy, self.b[par as usize].w - self.pbw(par), self.b[par as usize].h - self.pbh(par)] };
            (q, pick(s.justify_self, ps.justify_items), pick(s.align_self, ps.align_items))
        });
        self.edges(b, cw);
        let m = self.b[b as usize].m;
        let ins = |i: usize, base: f32| s.inset[i].resolve(Some(base));
        let (l, r, t, bt) = (ins(3, cw), ins(1, cw), ins(0, ch), ins(2, ch));
        let rep = matches!(self.b[b as usize].kind, Kind::Rep(_));
        let table = self.b[b as usize].kind == Kind::Table;
        let w = match (l, r) {
            (Some(l), Some(r)) if s.width.is_auto() && matches!(s.justify_self, Align::Normal | Align::Stretch) && !rep && !table && !(s.aspect.is_some() && (!s.height.is_auto() || t.is_some() && bt.is_some())) => {
                let w = self.ratio_limits(b, cw - l - r - m[1] - m[3], Some(ch));
                self.clamp_w(b, w, Some(cw))
            }
            _ => {
                let room = match (l, r, &spot) {
                    (None, None, Some((q, a, _))) => {
                        // Up to the side that it does not start from, and as far to both sides from the middle.
                        let far = within(1., [false; 2], *a, ps.rtl, s.rtl);
                        let at = (q[0] + far * q[2] - cx).max(0.).min(cw);
                        if far == 0. { cw - at } else if far == 1. { at } else { 2. * at.min(cw - at) }
                    }
                    (None, None, None) => cw - (sx - cx).max(0.).min(cw),
                    _ => cw - l.unwrap_or(0.) - r.unwrap_or(0.),
                };
                let avail = room - m[1] - m[3];
                match (s.aspect, t, bt) {
                    // Height from both insets drives the width through the ratio.
                    (Some(_), Some(t), Some(bt)) if s.width.is_auto() && s.height.is_auto() && !rep => {
                        let w = self.ratio_w(b, self.clamp_h(b, ch - t - bt - m[0] - m[2], Some(ch))).unwrap_or(0.);
                        self.clamp_w(b, w, Some(cw))
                    }
                    _ => self.fit_w(b, cw, avail, Some(ch)),
                }
            }
        };
        let h = match (t, bt) {
            (Some(t), Some(bt)) if s.height.is_auto() && matches!(s.align_self, Align::Normal | Align::Stretch) && !rep && !(s.aspect.is_some() && !s.width.is_auto()) => Some(self.clamp_h(b, ch - t - bt - m[0] - m[2], Some(ch))),
            _ => self.def_h(b, w, Some(ch)),
        };
        self.layout(b, w, h, Some(ch), None);
        let h = self.b[b as usize].h;
        // The inside of the box around it, which has no end on the side to which one can scroll.
        let ends = |i: usize, size: f32, rtl: bool| {
            let (e, own) = (&self.b[cb as usize], s.position != Position::Fixed);
            let (a, z, open) = if cb == 0 { (0., size, own) } else if i == 3 { (e.bw[3], e.w - e.bw[1], e.style.scrolls()) } else { (e.bw[0], e.h - e.bw[2], e.style.scrolls()) };
            if !open { (a, z) } else if rtl { (f32::NEG_INFINITY, z) } else { (a, f32::INFINITY) }
        };
        let axis = |a: Option<f32>, z: Option<f32>, size: f32, cs: f32, ma: f32, mz: f32, aa: bool, az: bool, stat: f32, off: f32, rtl: bool, al: Align, ends: (f32, f32), mid: Option<f32>, loose: bool, across: bool| match (a, z) {
            // Between the two it may be somewhere else than at the start. Where it does not fit, it is moved so that as
            // little as possible of it is outside of the box around it.
            (Some(a), Some(z)) if !aa && !az && !matches!(al, Align::Normal | Align::Stretch) => {
                let all = size + ma + mz;
                let free = cs - a - z - all;
                let at = match mid {
                    Some(m) if free >= 0. => (m - all / 2.).max(off + a).min(off + a + free),
                    Some(m) => m - all / 2.,
                    None => off + a + within(free, [false; 2], al, rtl, s.rtl),
                };
                let (lo, hi) = (ends.0.min(off + a), ends.1.max(off + cs - z) - all);
                ma + if free >= 0. || loose { at } else if rtl { at.max(lo).min(hi) } else { at.min(hi).max(lo) }
            }
            // What is said of the left counts less there.
            (Some(a), Some(z)) if rtl && (aa == az) && (!aa || cs - a - z - size - ma - mz < 0.) => off + cs - z - mz - size,
            (Some(a), Some(z)) if aa || az => {
                let free = cs - a - z - size - ma - mz;
                // Up and down, it sticks out as far on both sides.
                off + a + ma + if aa && az { if across { free.max(0.) / 2. } else { free / 2. } } else if aa { free } else { 0. }
            }
            (Some(a), _) => off + a + ma,
            (None, Some(z)) => off + cs - z - mz - size,
            _ => stat + ma,
        };
        let mut x = axis(l, r, w, cw, m[3], m[1], s.margin[3].is_auto(), s.margin[1].is_auto(), sx, cx, cb_rtl, s.justify_self, ends(3, cw, cb_rtl), by.mid[0], by.loose[0], true);
        let mut y = axis(t, bt, h, ch, m[0], m[2], s.margin[0].is_auto(), s.margin[2].is_auto(), sy, cy, false, s.align_self, ends(0, ch, false), by.mid[1], by.loose[1], false);
        let far = l.is_none() && r.is_none() && self.b[p0 as usize].style.rtl;
        if far && matches!(self.b[p0 as usize].kind, Kind::Block | Kind::Cell { .. } | Kind::Caption) {
            // It starts on the right, or ends where it would start in a line.
            let had = if s.was_inline { 0. } else { self.b[p0 as usize].w - self.pbw(p0) };
            x += had - w - m[1] - m[3];
        }
        if let Some((q, ja, al)) = spot {
            if l.is_none() && r.is_none() {
                x = q[0] + m[3] + within(q[2] - w - m[1] - m[3], [false; 2], ja, ps.rtl, s.rtl);
            }
            if t.is_none() && bt.is_none() {
                y = q[1] + m[0] + within(q[3] - h - m[0] - m[2], [false; 2], al, false, false);
            }
        } else if self.b[par as usize].kind == Kind::Flex {
            // The static position inside flex containers follows their alignment.
            let (pw, ph) = (self.b[par as usize].w - self.pbw(par), self.b[par as usize].h - self.pbh(par));
            let flex = ps.display != Display::WebkitBox;
            let row = !matches!(ps.flex_dir, FlexDir::Col | FlexDir::ColRev);
            // Whether the start of the main and of the cross axis is at the far end.
            let rev = flex && matches!(ps.flex_dir, FlexDir::RowRev | FlexDir::ColRev) != (row && ps.rtl);
            let crev = flex && (ps.flex_wrap == Wrap::Rev) != (!row && ps.rtl);
            let al = |a: Align, free: f32, rev: bool| match a.plain() {
                Align::Center | Align::Around | Align::Evenly => free / 2.,
                Align::End => free,
                Align::FlexEnd if !rev => free,
                Align::Normal | Align::Stretch | Align::FlexStart | Align::Between if rev => free,
                _ => 0.,
            };
            let own = if s.align_self == Align::Normal { ps.align_items } else { s.align_self };
            let main = ps.justify_content;
            if l.is_none() && r.is_none() {
                x += if row { al(main, pw - w - m[1] - m[3], rev) } else { al(own, pw - w - m[1] - m[3], crev) };
            }
            if t.is_none() && bt.is_none() {
                y += if row { al(own, ph - h - m[0] - m[2], crev) } else { al(main, ph - h - m[0] - m[2], rev) };
            }
        }
        let mut at = (x, y, cb);
        if stop != cb {
            // Inline boxes are not coordinate parents; hang off their container instead.
            let i = &self.b[cb as usize];
            at = (x + i.x, y + i.y, stop);
        }
        let e = &mut self.b[b as usize];
        let old = (e.x, e.y, e.cp);
        if old != at {
            (e.x, e.y, e.cp) = at;
            self.grow(old.2);
            self.grow(at.2);
        }
    }

    /// Notes that the bounds of `b` may have changed.
    pub(super) fn grow(&mut self, b: BoxId) {
        let x = &mut self.b[b as usize];
        if !std::mem::replace(&mut x.grown, true) {
            self.grown.push(b);
        }
    }

    /// Finds out how far the contents of those boxes reach, and with that how far the boxes
    /// around them do. `pos` lists the positioned boxes.
    pub(super) fn bounds(&mut self, pos: &[BoxId]) {
        // Boxes outside the flow count for their containing block.
        let mut far: Vec<(BoxId, BoxId)> = pos.iter().filter(|&&b| self.is_abs(b)).map(|&b| (self.b[b as usize].cp, b)).collect();
        far.sort_unstable();
        // By depth, so that everything inside a box comes before it.
        let mut todo: Vec<Vec<BoxId>> = vec![];
        let add = |l: &[LBox], todo: &mut Vec<Vec<BoxId>>, b: BoxId| {
            let depth = std::iter::successors(Some(b), |&b| Some(l[b as usize].parent).filter(|_| b != 0)).count();
            if todo.len() < depth {
                todo.resize(depth, vec![]);
            }
            todo[depth - 1].push(b);
        };
        for b in std::mem::take(&mut self.grown) {
            add(&self.b, &mut todo, b);
        }
        while let Some(l) = todo.pop() {
            for b in l {
                self.b[b as usize].grown = false;
                let at = far.partition_point(|f| f.0 < b);
                let far = far[at..].iter().take_while(|f| f.0 == b).map(|f| f.1);
                if self.reach(b, far) {
                    let cp = self.b[b as usize].cp;
                    if !std::mem::replace(&mut self.b[cp as usize].grown, true) {
                        add(&self.b, &mut todo, cp);
                    }
                }
            }
        }
    }

    /// How much room the page needs, for a window that is made for it. What is outside the flow does not make it wider.
    pub(super) fn needs(&mut self, pos: &[BoxId]) -> (f32, f32) {
        let r = self.root;
        let x = &self.b[r as usize];
        let (edges, low) = ((x.bw, x.pad, x.m), x.y + x.h + x.m[2]);
        let w = self.contrib(r).0;
        let x = &mut self.b[r as usize];
        (x.bw, x.pad, x.m) = edges;
        let low = low.max(x.over.bottom() + x.y);
        let over = pos.iter().map(|&b| &self.b[b as usize]).filter(|x| x.abs && x.cp == 0 && x.style.position != Position::Fixed).map(|x| x.over.bottom() + x.y);
        (w, over.fold(low, f32::max))
    }
    /// Computes the bounds of `b`. Returns whether they matter to the box around it.
    fn reach(&mut self, b: BoxId, far: impl Iterator<Item = BoxId>) -> bool {
        let x = &self.b[b as usize];
        if x.seen == 0 && b != 0 || matches!(x.kind, Kind::Text(_) | Kind::Br | Kind::Col { .. }) {
            return false;
        }
        // What is drawn inside, and what one can scroll to.
        let (mut vis, mut sc) = (Rect::default(), Rect::default());
        let mut add = |k: BoxId| {
            let k = &self.b[k as usize];
            if !matches!(k.kind, Kind::Text(_) | Kind::Br | Kind::Col { .. } | Kind::Inline) {
                vis = vis.union(&k.ink.shift(k.x, k.y));
                if b != 0 || !k.abs || k.style.position != Position::Fixed {
                    sc = sc.union(&k.over.shift(k.x, k.y));
                }
            }
        };
        far.for_each(&mut add);
        if b == 0 {
            if self.root != 0 {
                add(self.root);
            }
            let x = &mut self.b[0];
            (x.w, x.h) = (self.vw, self.vh);
            let far = if self.view_rtl { self.vw - sc.x } else { sc.right() };
            (x.sw, x.sh) = (far.max(self.vw), sc.bottom().max(self.vh));
            return false;
        }
        if !matches!(x.kind, Kind::Inline) {
            x.kids.iter().copied().filter(|&k| !self.is_abs(k)).for_each(&mut add);
        }
        if let Some(i) = &x.inl {
            for t in &i.items {
                if let Item::Atom(k) | Item::Float(k) = *t {
                    if self.b[k as usize].parent != b {
                        add(k);
                    }
                }
            }
            let (all, drawn) = self.line_rects(b);
            (vis, sc) = (vis.union(&drawn), sc.union(&all));
        }
        let scrolls = self.b[b as usize].style.scrolls();
        let [top, right, bottom, left] = if scrolls { self.contents(b) } else { [f32::MAX, 0., 0., f32::MAX] };
        let x = &mut self.b[b as usize];
        let s = &*x.style;
        let own = Rect::new(0., 0., x.w, x.h);
        let pad = Rect::new(x.bw[3], x.bw[0], x.w - x.bw[1] - x.bw[3], x.h - x.bw[0] - x.bw[2]);
        // To the left with lines that run that way, where the room at the end is on the left as well.
        let first = if sc.w > 0. || sc.h > 0. { (sc.x, sc.y) } else { (pad.x, pad.y) };
        let back = runs_back(s);
        x.sw = if back.0 { pad.right() - first.0.min(left) } else { sc.right().max(right) - pad.x }.max(pad.w);
        x.sh = if back.1 { pad.bottom() - first.1.min(top) } else { sc.bottom().max(bottom) - pad.y }.max(pad.h);
        if s.clips() {
            vis = Rect::default();
            sc = Rect::default();
        }
        let mut v = own.union(&vis);
        for q in s.shadow.iter().filter(|q| !q.inset) {
            v = v.union(&own.shift(q.x, q.y).inflate(q.blur * 1.5 + q.spread));
        }
        if let Some(e) = s.own.as_ref().and_then(|_| crate::css::edge::EdgeImage::of(s)) {
            v = v.union(&e.area(&own, x.bw));
        }
        if s.outlined() > 0. {
            v = v.union(&own.inflate(s.outlined() + s.outline_off.max(0.)));
        }
        if x.marker.is_some() {
            let (fs, n) = (s.font_size, x.marker.as_ref().map_or(0, |m| m.chars().count().min(100)));
            let k = (fs * (n + 2) as f32).max(60.);
            v = v.union(&Rect::new(-k, -fs, x.w + 2. * k, x.h + 2. * fs));
        }
        for f in s.filter.iter() {
            match f {
                FOp::Blur(r) => v = v.inflate(r * 3.),
                FOp::Drop(q) => v = v.union(&v.shift(q.x, q.y).inflate(q.blur * 3.)),
                _ => {}
            }
        }
        let mut all = own.union(&sc);
        if s.has_transform() {
            let m = own_matrix(s, x.w, x.h);
            v = m.map_rect(&v);
            all = m.map_rect(&all);
        }
        if (x.ink, x.over) == (v, all) {
            return false;
        }
        (x.ink, x.over) = (v, all);
        !matches!(x.kind, Kind::Inline)
    }

    /// The edges of the contents in the flow, from the top on, with their margins and the padding around them.
    pub(super) fn contents(&self, b: BoxId) -> [f32; 4] {
        let x = &self.b[b as usize];
        let (mut from, mut to) = ((f32::MAX, f32::MAX), (0f32, 0f32));
        let mut add = |k: &LBox| {
            let low = Mg { pos: k.m[2].max(k.trail.pos), neg: k.m[2].min(k.trail.neg) }.sum();
            from = (from.0.min(k.fx - k.m[3]), from.1.min(k.fy - k.m[0]));
            to = (to.0.max(k.fx + k.w + k.m[1]), to.1.max(k.fy + k.h + low));
        };
        if b == 0 {
            if self.root != 0 {
                add(&self.b[self.root as usize]);
            }
        } else if x.inl.is_some() {
            let all = self.line_rects(b).0;
            to = (all.right(), all.bottom());
            from = if all.w > 0. { (all.x, all.y) } else { from };
        } else if x.kind != Kind::Inline {
            x.kids.iter().filter(|&&k| !self.is_abs(k)).map(|&k| &self.b[k as usize]).filter(|k| k.w > 0. || k.h > 0.).for_each(add);
        }
        if x.kind == Kind::Grid && x.style.scrolls() {
            // One can also scroll to the rest of the areas that items do not fill.
            if let Some(r) = self.grids.get(&b).map(|g| g.reach).filter(|r| r.w > 0. || r.h > 0.) {
                let (l, t) = (x.bw[3] + x.pad[3], x.bw[0] + x.pad[0]);
                from = (from.0.min(l + r.x), from.1.min(t + r.y));
                to = (to.0.max(l + r.right()), to.1.max(t + r.bottom()));
            }
        }
        [from.1 - x.pad[0], to.0 + x.pad[1], to.1 + x.pad[2], from.0 - x.pad[3]]
    }

    /// Bounds of the line boxes in `b`, without and with what glyphs and shadows add.
    fn line_rects(&self, b: BoxId) -> (Rect, Rect) {
        let inl = self.b[b as usize].inl.as_ref().unwrap();
        if let Some(r) = inl.rects.get() {
            return r;
        }
        let (mut all, mut drawn) = (Rect::default(), Rect::default());
        for l in &inl.lines {
            let mut r = Rect::new(l.x, l.y, l.w, l.h);
            all = all.union(&r);
            for f in &l.frags {
                if matches!(f.k, FragKind::Text { .. }) {
                    // Glyphs may overhang their advance box slightly.
                    r = r.union(&Rect::new(f.x, f.y, f.w, f.h).inflate(f.h * 0.3));
                    for sh in self.b[f.b as usize].style.ink.text_shadow.iter() {
                        r = r.union(&Rect::new(f.x + sh.x, f.y + sh.y, f.w, f.h).inflate(sh.blur * 1.5));
                    }
                }
            }
            drawn = drawn.union(&r);
        }
        inl.rects.set(Some((all, drawn)));
        (all, drawn)
    }
}

/// Matrix of a box's own transform, about its origin, in border-box coordinates.
pub fn own_matrix(s: &Style, w: f32, h: f32) -> Mat {
    let o = s.pivot();
    let (ox, oy) = (o.0.px(w), o.1.px(h));
    let mut m = Mat::translate(ox, oy);
    if let Some((x, y)) = &s.translate {
        m = m.mul(&Mat::translate(x.px(w), y.px(h)));
    }
    if let Some((on, a)) = s.rotate {
        m = m.mul(&ops_matrix(&[if on == 0 { TOp::Rotate(a) } else { TOp::Turn(on == 2, a) }], w, h));
    }
    if let Some((x, y)) = s.scale {
        m = m.mul(&Mat::scale(x, y));
    }
    m.mul(&ops_matrix(&s.transform, w, h)).mul(&Mat::translate(-ox, -oy))
}
pub fn ops_matrix(t: &[TOp], w: f32, h: f32) -> Mat {
    let mut m = Mat::ID;
    for op in t {
        m = m.mul(&match op {
            TOp::Translate(x, y) => Mat::translate(x.px(w), y.px(h)),
            TOp::Scale(x, y) => Mat::scale(*x, *y),
            TOp::Rotate(a) => Mat::rotate(*a),
            TOp::Turn(true, a) => Mat::scale(a.to_radians().cos(), 1.),
            TOp::Turn(false, a) => Mat::scale(1., a.to_radians().cos()),
            TOp::Skew(x, y) => Mat([1., y.to_radians().tan(), x.to_radians().tan(), 1., 0., 0.]),
            TOp::Matrix(m) => Mat(*m),
        });
    }
    m
}

impl Layout {
    pub fn is_ctx(&self, b: BoxId) -> bool {
        is_ctx(&self.b, b)
    }
    /// Painted out of flow order as its own layer.
    pub fn is_layer(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        !matches!(x.kind, Kind::Text(_) | Kind::Br) && (x.style.position != Position::Static || self.is_ctx(b)) && b != self.root
    }

    /// Whether it is a `<foreignObject>`, which is painted together with the drawing that it is in.
    pub fn in_drawing(&self, b: BoxId) -> bool {
        self.b[self.b[b as usize].parent as usize].kind == Kind::Rep(Rep::Svg)
    }

    /// Whether it shows its back, which is hidden, like one side of a card that turns around, or hides with its anchor.
    pub fn away(&self, mut b: BoxId) -> bool {
        if self.shut(b) {
            return true;
        }
        let mut away = false;
        let mut s = &self.b[b as usize].style;
        if !s.back_hidden {
            return false;
        }
        loop {
            let turned = |a: f32| a.to_radians().cos() < 0.;
            away ^= s.rotate.is_some_and(|r| r.0 != 0 && turned(r.1)) != (s.transform.iter().filter(|t| matches!(t, TOp::Turn(_, a) if turned(*a))).count() % 2 == 1);
            b = self.b[b as usize].parent;
            s = &self.b[b as usize].style;
            if b == 0 || !s.deep || s.clips() {
                return away;
            }
        }
    }

    /// Where in the grid around it a box is that is not in the flow, or how large the area of an item is.
    pub fn area(&self, b: BoxId) -> Option<[f32; 4]> {
        let e = &self.b[b as usize];
        if e.abs {
            return area(&self.b, &self.grids, e.cp, &e.style);
        }
        self.grids.get(&e.cp).filter(|_| self.b[e.cp as usize].kind == Kind::Grid)?.area_of(b).map(|(w, h)| [0., 0., w, h])
    }

    /// The margins of a box for scripts: an automatic one is the room that it takes up.
    pub fn margins(&self, b: BoxId) -> [f32; 4] {
        let e = &self.b[b as usize];
        let (s, p, mut m) = (&e.style, &self.b[e.parent as usize], e.m);
        let line = match p.style.display {
            Display::Flex | Display::InlineFlex => p.kids.len() > 1 && matches!(p.style.flex_dir, FlexDir::Row | FlexDir::RowRev),
            d => matches!(d, Display::Grid | Display::InlineGrid),
        };
        if e.parent == 0 || line || e.abs || s.float != Float::None || !matches!(s.display, Display::Block | Display::FlowRoot | Display::Flex | Display::Grid | Display::Table | Display::ListItem) {
            return m;
        }
        let x = e.fx - p.bw[3] - p.pad[3];
        if s.margin[3].is_auto() {
            m[3] = x;
        }
        if s.margin[1].is_auto() {
            m[1] = p.w - p.bw[1] - p.bw[3] - p.pad[1] - p.pad[3] - x - e.w;
        }
        m
    }

    pub fn box_of(&self, n: NodeId) -> BoxId {
        self.of.get(n as usize).copied().unwrap_or(0)
    }

    /// The box of something that style sheets put before or after what is in `n`.
    pub fn part_of(&self, n: NodeId, p: Pseudo) -> BoxId {
        let mut todo = vec![self.box_of(n)];
        while let Some(b) = todo.pop() {
            for &k in self.b[b as usize].kids.iter().filter(|_| b != 0) {
                let x = &self.b[k as usize];
                if x.node == n && x.pseudo == Some(p) {
                    return k;
                }
                if x.node == 0 {
                    todo.push(k);
                }
            }
        }
        0
    }

    /// Scroll offset of the content inside `b`.
    pub fn scroll_of(&self, d: &Dom, b: BoxId) -> (f32, f32) {
        let x = &self.b[b as usize];
        let (n, on) = if b == 0 { (d.html(), true) } else { (x.node, (x.style.scrolls() || x.node == d.focus && x.node != 0 && d.is_field(x.node)) && x.pseudo.is_none()) };
        if !on {
            return (0., 0.);
        }
        let Some(e) = d.el(n) else { return (0., 0.) };
        if d.focus == n && b != 0 && d.is_field(n) {
            // Only the caret moves the text of a field.
            return e.scroll;
        }
        let (mx, my) = self.max_scroll(b);
        self.within(b, e.scroll, (mx, my))
    }
    /// The closest position that one can scroll to: from 0 to the left if lines run that way, and up from the end of some.
    pub fn within(&self, b: BoxId, (x, y): (f32, f32), (mx, my): (f32, f32)) -> (f32, f32) {
        let (left, up) = self.runs_back(b);
        (if left { x.clamp(-mx, 0.) } else { x.clamp(0., mx) }, if up { y.clamp(-my, 0.) } else { y.clamp(0., my) })
    }
    pub fn runs_back(&self, b: BoxId) -> (bool, bool) {
        if b == 0 { (self.view_rtl, false) } else { runs_back(&self.b[b as usize].style) }
    }
    /// Whether what `b` holds starts on the right.
    pub fn rtl(&self, b: BoxId) -> bool {
        if b == 0 { self.view_rtl } else { self.b[b as usize].style.rtl }
    }
    pub fn max_scroll(&self, b: BoxId) -> (f32, f32) {
        let x = &self.b[b as usize];
        ((x.sw - (x.w - x.bw[1] - x.bw[3])).max(0.), (x.sh - (x.h - x.bw[0] - x.bw[2])).max(0.))
    }

    /// Offset that keeps a sticky box in view, and one that goes by an anchor beside that.
    pub fn sticky(&self, d: &Dom, b: BoxId) -> (f32, f32) {
        let x = &self.b[b as usize];
        if x.style.position != Position::Sticky {
            return self.shifted(b);
        }
        let (mut px, mut py) = (x.x, x.y);
        let mut par = x.cp;
        // Cells and rows may travel through the whole table.
        while matches!(self.b[par as usize].kind, Kind::Row | Kind::RowGroup) {
            px += self.b[par as usize].x;
            py += self.b[par as usize].y;
            par = self.b[par as usize].cp;
        }
        let at = (px, py);
        let mut p = par;
        while p != 0 && !self.b[p as usize].style.scrolls() {
            px += self.b[p as usize].x;
            py += self.b[p as usize].y;
            p = self.b[p as usize].cp;
        }
        let (sx, sy) = self.scroll_of(d, p);
        let port = &self.b[p as usize];
        // The padding of the box that scrolls stays free.
        let (vw, vh) = (port.w - port.bw[1] - port.bw[3] - port.pad[1] - port.pad[3], port.h - port.bw[0] - port.bw[2] - port.pad[0] - port.pad[2]);
        (px, py) = (px - port.bw[3] - port.pad[3], py - port.bw[0] - port.pad[0]);
        let c = &self.b[par as usize];
        let ax = |pos: f32, size: f32, sc: f32, view: f32, a: Option<f32>, z: Option<f32>, room_a: f32, room_z: f32| {
            let mut o = 0f32;
            if let Some(z) = z {
                o = (sc + view - z - size - pos).min(0.).max(-room_a.max(0.));
            }
            if let Some(a) = a {
                o = o.max((sc + a - pos).max(0.).min(room_z.max(0.)));
            }
            o
        };
        let i = &x.style.inset;
        // The parent's content box limits how far the box may travel.
        let (rx0, ry0) = (at.0 - c.bw[3] - c.pad[3] - x.m[3], at.1 - c.bw[0] - c.pad[0] - x.m[0]);
        let (rx1, ry1) = if par == p { (f32::MAX, c.sh - (at.1 + x.h)) } else { (c.w - c.bw[1] - c.pad[1] - at.0 - x.w - x.m[1], c.h - c.bw[2] - c.pad[2] - at.1 - x.h - x.m[2]) };
        (ax(px, x.w, sx, vw, i[3].resolve(Some(vw)), i[1].resolve(Some(vw)), rx0, rx1), ax(py, x.h, sy, vh, i[0].resolve(Some(vh)), i[2].resolve(Some(vh)), ry0, ry1))
    }

    /// Matrix from the border box of `b` to viewport coordinates.
    pub fn to_view(&self, d: &Dom, mut b: BoxId) -> Mat {
        let mut m = Mat::ID;
        while b != 0 {
            let x = &self.b[b as usize];
            if x.style.has_transform() && !matches!(x.kind, Kind::Inline) {
                m = own_matrix(&x.style, x.w, x.h).mul(&m);
            }
            let (sx, sy) = self.sticky(d, b);
            let fixed = x.style.position == Position::Fixed && x.cp == 0;
            let (ox, oy) = if fixed { (0., 0.) } else { self.scroll_of(d, x.cp) };
            m = Mat::translate(x.x + sx - ox, x.y + sy - oy).mul(&m);
            b = x.cp;
        }
        m
    }
    pub fn rect(&self, d: &Dom, b: BoxId) -> Rect {
        let x = &self.b[b as usize];
        Self::place(&self.to_view(d, b), Rect::new(0., 0., x.w, x.h))
    }
    /// Far down on a page, the difference between two edges is no longer exactly the size of a box. Where it only
    /// moves, it keeps the one that it has.
    fn place(m: &Mat, r: Rect) -> Rect {
        let to = m.map_rect(&r);
        if m.0[..4] == Mat::ID.0[..4] { Rect { w: r.w, h: r.h, ..to } } else { to }
    }

    /// Client rects of a node: one per line for inline boxes and text.
    pub fn rects(&self, d: &Dom, n: NodeId) -> Vec<Rect> {
        let b = self.box_of(n);
        if b == 0 {
            // display: contents and similar: union of children.
            return d.flat_children(n).into_iter().filter(|_| d.el(n).is_some()).flat_map(|c| self.rects(d, c)).collect();
        }
        let x = &self.b[b as usize];
        if matches!(x.kind, Kind::Inline | Kind::Text(_)) {
            let c = x.cp;
            let m = self.to_view(d, c);
            let mut v: Vec<Rect> = self.b[c as usize].inl.iter().flat_map(|i| &i.lines).flat_map(|l| &l.frags).filter(|f| f.b == b).map(|f| Self::place(&m, Rect::new(f.x, f.y, f.w, f.h))).collect();
            if v.is_empty() && x.kind == Kind::Inline {
                // Without anything in it, it still has a place.
                v.push(m.map_rect(&Rect::new(x.x, x.y, 0., 0.)));
            }
            return v;
        }
        if x.kind == Kind::Br {
            let Some(l) = self.b[x.cp as usize].inl.iter().flat_map(|i| &i.lines).find(|l| l.br == b) else { return vec![Rect::default()] };
            let at = Rect::new(self.sides(x.cp, l).1, l.base - x.base.unwrap_or(0.), 0., x.h);
            return vec![Self::place(&self.to_view(d, x.cp), at)];
        }
        if let Some(c) = self.cuts.get(&b).filter(|c| !c.parts.is_empty()) {
            let m = self.to_view(d, b);
            return c.parts.iter().map(|p| Self::place(&m, p.0)).collect();
        }
        vec![self.rect(d, b)]
    }
    /// The size of the border box, which for one that goes on in other columns is that of all its pieces put together.
    pub fn size(&self, b: BoxId) -> (f32, f32) {
        match self.cuts.get(&b).and_then(|c| c.parts.first().map(|p| (p.0.w, c.h))) {
            Some(s) => s,
            None => (self.b[b as usize].w, self.b[b as usize].h),
        }
    }
    pub fn bounding(&self, d: &Dom, n: NodeId) -> Rect {
        Self::union(&self.rects(d, n))
    }
    pub fn union(v: &[Rect]) -> Rect {
        let Some(&f) = v.first() else { return Rect::default() };
        v.iter().skip(1).fold(f, |a, r| {
            let (x, y) = (a.x.min(r.x), a.y.min(r.y));
            Rect::new(x, y, a.right().max(r.right()) - x, a.bottom().max(r.bottom()) - y)
        })
    }
}
