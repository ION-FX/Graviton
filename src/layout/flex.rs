//! Flexible box layout.
use super::*;

struct Fi {
    b: BoxId,
    /// Hypothetical and used main size, border box.
    base: f32,
    hyp: f32,
    main: f32,
    cross: f32,
    min: f32,
    max: f32,
    /// Padding and border along the main axis, which do not shrink.
    pb: f32,
    /// Outer margins along the main and cross axes.
    mm: f32,
    mc: f32,
    frozen: bool,
}

/// Leading offset and gap for distributing `free` space over `n` items. With `rev` the flex start is at the far end.
pub(super) fn distribute(a: Align, free: f32, n: usize, rev: bool) -> (f32, f32) {
    let n = n as f32;
    let pos = free.max(0.);
    match a.plain() {
        // Whoever asks for it to be safe wants nothing to stick out at the start.
        _ if free < 0. && matches!(a, Align::SafeEnd | Align::SafeCenter) => (if rev { free } else { 0. }, 0.),
        Align::End => (free, 0.),
        Align::FlexEnd => (if rev { 0. } else { free }, 0.),
        Align::Center => (free / 2., 0.),
        Align::Between if n > 1. && free > 0. => (0., free / (n - 1.)),
        Align::Normal | Align::Stretch | Align::FlexStart | Align::Between if rev => (free, 0.),
        Align::Around => (pos / n / 2., pos / n),
        Align::Evenly => (pos / (n + 1.), pos / (n + 1.)),
        _ => (0., 0.),
    }
}

/// What the names from before `flex` say about a box of that time, by the names of today, which mean nothing to it.
pub(super) fn old_box(s: &Rc<Style>) -> Rc<Style> {
    if s.display != Display::WebkitBox {
        return s.clone();
    }
    let says = |p: &str| s.kept(p).map(|v| &v[..]);
    let mut n = Style::clone(s);
    n.flex_dir = match (matches!(says("-webkit-box-orient"), Some("vertical" | "block-axis")), says("-webkit-box-direction") == Some("reverse")) {
        (false, false) => FlexDir::Row,
        (false, true) => FlexDir::RowRev,
        (true, false) => FlexDir::Col,
        (true, true) => FlexDir::ColRev,
    };
    let side = |v: Option<&str>| match v {
        Some("start") => Align::Start,
        Some("end") => Align::End,
        Some("center") => Align::Center,
        Some("baseline") => Align::Baseline,
        Some("justify") => Align::Between,
        _ => Align::Normal,
    };
    (n.align_items, n.justify_content) = (side(says("-webkit-box-align")), side(says("-webkit-box-pack")));
    Rc::new(n)
}

impl Lx<'_> {
    fn flex_items(&self, b: BoxId) -> Vec<BoxId> {
        let old = self.b[b as usize].style.display == Display::WebkitBox;
        let mut v: Vec<BoxId> = self.b[b as usize].kids.iter().copied().filter(|&k| !self.is_abs(k)).collect();
        v.sort_by_key(|&k| {
            let s = &self.b[k as usize].style;
            if old { s.kept("-webkit-box-ordinal-group").and_then(|v| v.parse().ok()).unwrap_or(1) } else { s.order }
        });
        v
    }

    /// (is row, reversed main axis, wrap)
    pub(super) fn flex_axes(&self, s: &Style) -> (bool, bool, Wrap) {
        let rev = matches!(s.flex_dir, FlexDir::RowRev | FlexDir::ColRev);
        let row = matches!(s.flex_dir, FlexDir::Row | FlexDir::RowRev);
        (row, rev != (row && s.rtl), if s.display == Display::WebkitBox { Wrap::No } else { s.flex_wrap })
    }

    pub(super) fn flex_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let s = old_box(&self.b[b as usize].style);
        let (row, _, wrap) = self.flex_axes(&s);
        let items = self.flex_items(b);
        let gap = s.col_gap.px(0.) * items.len().saturating_sub(1) as f32;
        let (mut mn, mut mx) = (0f32, 0f32);
        for k in items {
            let (a, z) = self.contrib(k);
            // A definite flex-basis replaces the content contribution.
            let st = self.b[k as usize].style.clone();
            let (a, z) = match st.basis {
                Len::Px(_) if row && st.basis != Len::ZERO => {
                    let w = self.spec_w(k, &st.basis, None).unwrap_or(0.);
                    let w = self.clamp_w(k, w, None) + self.mw(k);
                    (if st.shrink > 0. { a.min(w) } else { w }, if st.grow > 0. { z.max(w) } else { w.max(a.min(w)) })
                }
                _ => (a, z),
            };
            if row && wrap == Wrap::No {
                mn += a;
                mx += z;
            } else if row {
                mn = mn.max(a);
                mx += z;
            } else {
                mn = mn.max(a);
                mx = mx.max(z);
            }
        }
        if row {
            (mn + if wrap == Wrap::No { gap } else { 0. }, mx + gap)
        } else {
            (mn, mx)
        }
    }

    /// Whether `align-items: stretch` changes the size of the item. Boxes to tick keep theirs.
    fn stretchy(&self, k: BoxId) -> bool {
        let x = &self.b[k as usize];
        x.kind != Kind::Rep(Rep::Control) || !matches!(self.d.attr(x.node, "type"), Some("checkbox" | "radio"))
    }

    /// Where the baseline of an item is that takes up `size` across the line, from the side where lines start on. In a
    /// column this is its left edge.
    fn line_base(&self, k: BoxId, size: f32, row: bool, rtl: bool, last: bool) -> f32 {
        let c = &self.b[k as usize];
        if row { c.base_of(last) + c.m[0] } else if rtl { size - c.m[3] } else { c.m[3] }
    }

    pub(super) fn self_align(&self, k: BoxId, s: &Style) -> Align {
        let own = if s.display == Display::WebkitBox { Align::Normal } else { self.b[k as usize].style.align_self };
        match super::grid::pick(own, s.align_items) {
            Align::Normal => Align::Stretch,
            Align::Last => Align::Last,
            a => a.plain(),
        }
    }

    pub(super) fn layout_flex(&mut self, b: BoxId, iw: f32, ih: Option<f32>, cb_h: Option<f32>) -> f32 {
        let s = old_box(&self.b[b as usize].style);
        let (row, rev, wrap) = self.flex_axes(&s);
        let (left, top) = (self.b[b as usize].bw[3] + self.b[b as usize].pad[3], self.b[b as usize].bw[0] + self.b[b as usize].pad[0]);
        let (gm, gc) = if row { (s.col_gap.px(iw), s.row_gap.px(ih.unwrap_or(0.))) } else { (s.row_gap.px(ih.unwrap_or(0.)), s.col_gap.px(iw)) };
        let pbh = self.pbh(b);
        let lim = |me: &Self| {
            let mx = me.spec_h(b, &s.max_h, cb_h).map_or(f32::MAX, |v| v - pbh);
            let mn = me.spec_h(b, &s.min_h, cb_h).map_or(0., |v| v - pbh);
            (mn, mx)
        };
        let (min_h, max_h) = lim(self);
        let kids = self.flex_items(b);
        let mut items: Vec<Fi> = Vec::with_capacity(kids.len());
        for k in kids {
            self.edges(k, iw);
            let st = self.b[k as usize].style.clone();
            let m = self.b[k as usize].m;
            let (mm, mc) = if row { (m[1] + m[3], m[0] + m[2]) } else { (m[0] + m[2], m[1] + m[3]) };
            let rep = matches!(self.b[k as usize].kind, Kind::Rep(_));
            let (base, min, max);
            if row {
                let stretch_h = match (ih, wrap, self.self_align(k, &s)) {
                    (Some(h), Wrap::No, Align::Stretch) if st.height.is_auto() && !st.margin[0].is_auto() && !st.margin[2].is_auto() && self.stretchy(k) => Some(if st.aspect.is_some() { self.clamp_h(k, h - mc, ih) } else { h - mc }),
                    _ => None,
                };
                // Pictures keep their ratio when their height is known.
                let rep_w = if rep { stretch_h.filter(|_| st.width.is_auto()).and_then(|h| self.rep_width(k, h, Some(iw), ih)) } else { None };
                let tall = if rep { None } else { stretch_h.or_else(|| self.def_h(k, 0., ih)) };
                let spec = if st.basis.is_auto() { st.width.clone() } else { st.basis.clone() };
                base = match self.spec_w(k, &spec, Some(iw)) {
                    Some(w) => w,
                    None if rep => rep_w.unwrap_or_else(|| self.rep_size(k, Some(iw), ih, None).0),
                    None => match tall.filter(|_| st.aspect.is_some()) {
                        Some(h) => self.ratio_w(k, h).unwrap_or(0.),
                        None => {
                            let w = self.intrinsic_h(k, tall).1;
                            self.ratio_limits(k, w, ih)
                        }
                    },
                };
                max = self.spec_w(k, &st.max_w, Some(iw)).unwrap_or(f32::MAX);
                min = match self.spec_w(k, &st.min_w, Some(iw)) {
                    Some(v) => v,
                    None if st.scrolls() => 0.,
                    None => {
                        let c = if rep { rep_w.unwrap_or_else(|| self.rep_size(k, Some(iw), ih, None).0) } else { self.intrinsic_h(k, tall).0 };
                        let c = self.spec_w(k, &st.width, Some(iw)).map_or(c, |w| if rep { w } else { c.min(w) });
                        c.min(max)
                    }
                };
            } else {
                let w = self.col_item_w(k, iw, wrap, &s);
                let spec = if st.basis.is_auto() { st.height.clone() } else { st.basis.clone() };
                // Percentage basis against an indefinite height behaves as content.
                base = match self.spec_h(k, &spec, ih) {
                    Some(h) => h,
                    None if rep => self.rep_size(k, Some(iw), ih, Some(w)).1,
                    None => match self.ratio_h(k, w) {
                        Some(h) => h,
                        None => {
                            self.measure(k, w, None, ih);
                            self.b[k as usize].h
                        }
                    },
                };
                max = self.spec_h(k, &st.max_h, ih).unwrap_or(f32::MAX);
                min = match self.spec_h(k, &st.min_h, ih) {
                    Some(v) => v,
                    None if st.scrolls() => 0.,
                    None => {
                        // Content height is only needed when the item may be smaller than it.
                        let own = st.basis.is_auto() && st.aspect.is_none();
                        let c = if rep { self.rep_size(k, Some(iw), ih, Some(w)).1 } else if own && ih.is_none() && max_h == f32::MAX { 0. } else if own && st.height.is_auto() { base } else {
                            self.measure(k, w, None, ih);
                            self.b[k as usize].h
                        };
                        self.spec_h(k, &st.height, ih).map_or(c, |h| c.min(h)).min(max)
                    }
                };
            }
            let floor = if row { self.pbw(k) } else { self.pbh(k) };
            let min = min.max(floor);
            let hyp = base.min(max).max(min);
            items.push(Fi { b: k, base, hyp, main: hyp, cross: 0., min, max, pb: floor, mm, mc, frozen: false });
        }
        // Main size of the container.
        let sum: f32 = items.iter().map(|i| i.hyp + i.mm).sum::<f32>() + gm * items.len().saturating_sub(1) as f32;
        let avail = if row { iw } else { ih.unwrap_or_else(|| sum.min(max_h).max(min_h)) };
        let wrap_at = if row { iw } else { ih.unwrap_or(max_h) };
        // Lines.
        let mut lines: Vec<std::ops::Range<usize>> = vec![];
        let mut st = 0;
        if wrap == Wrap::No {
            lines.push(0..items.len());
        } else {
            let mut w = 0.;
            for (i, it) in items.iter().enumerate() {
                let o = it.hyp + it.mm;
                if i > st && w + gm + o > wrap_at + 0.01 {
                    lines.push(st..i);
                    st = i;
                    w = 0.;
                }
                w += if i > st { gm + o } else { o };
            }
            lines.push(st..items.len());
        }
        let mut cross_sizes = vec![];
        for l in &lines {
            let its = &mut items[l.clone()];
            flex_lengths(its, avail - gm * its.len().saturating_sub(1) as f32, &self.b);
            let mut line_cross = 0f32;
            // How far items that share a baseline reach to both sides of it, those that do so by their last lines apart.
            let (mut asc, mut desc) = ([0f32; 2], [0f32; 2]);
            for it in its.iter_mut() {
                let k = it.b;
                if row {
                    let hs = self.def_h(k, it.main, ih);
                    self.measure(k, it.main, hs, ih);
                    it.cross = self.b[k as usize].h;
                } else {
                    let w = self.col_item_w(k, iw, wrap, &s);
                    let mut h = Some(it.main);
                    if ih.is_none() && self.b[k as usize].pct && self.def_h(k, w, ih).is_none() {
                        // Items that did not flex are as high as their contents, which gives percentages nothing to refer to.
                        self.measure(k, w, None, ih);
                        h = h.filter(|h| (h - self.b[k as usize].h).abs() > 0.01);
                    }
                    self.layout(k, w, h, ih, None);
                    it.cross = w;
                }
                let al = self.self_align(k, &s);
                if matches!(al, Align::Baseline | Align::Last) {
                    let i = (al == Align::Last) as usize;
                    let bl = self.line_base(k, it.cross + it.mc, row, s.rtl, i == 1);
                    asc[i] = asc[i].max(bl);
                    desc[i] = desc[i].max(it.cross + it.mc - bl);
                } else {
                    line_cross = line_cross.max(it.cross + it.mc);
                }
            }
            cross_sizes.push((line_cross.max(asc[0] + desc[0]).max(asc[1] + desc[1]), asc, desc));
        }
        let cross_avail = if row { ih } else { Some(iw) };
        if wrap == Wrap::No {
            if let Some(c) = cross_avail {
                cross_sizes[0].0 = c;
            } else {
                cross_sizes[0].0 = cross_sizes[0].0.min(max_h).max(min_h);
            }
        }
        let gaps = gc * (lines.len() - 1) as f32;
        let total: f32 = cross_sizes.iter().map(|c| c.0).sum::<f32>() + gaps;
        let cross_box = cross_avail.unwrap_or_else(|| total.min(max_h).max(min_h));
        let mut free = cross_box - total;
        let mut ac = s.align_content;
        let (mut coff, mut cgap) = (0., 0.);
        if wrap != Wrap::No {
            if matches!(ac, Align::Normal | Align::Stretch) {
                if free > 0. {
                    let add = free / lines.len() as f32;
                    cross_sizes.iter_mut().for_each(|c| c.0 += add);
                    free = 0.;
                }
                ac = Align::FlexStart;
            }
            (coff, cgap) = distribute(ac, free, lines.len(), wrap == Wrap::Rev);
        }
        let mut cpos = coff;
        let order: Vec<usize> = if wrap == Wrap::Rev { (0..lines.len()).rev().collect() } else { (0..lines.len()).collect() };
        // That of the first item, or of the first one that is aligned by it, in the first line. The last one is found
        // the same way from the end.
        let mut first: Option<((usize, usize), f32)> = None;
        let mut last: Option<((usize, usize), f32)> = None;
        let (from, to) = (order[0], order[order.len() - 1]);
        let from_end = matches!(s.flex_dir, FlexDir::RowRev | FlexDir::ColRev);
        for li in order {
            let (lc, asc, desc) = cross_sizes[li];
            let range = lines[li].clone();
            let n = range.len();
            let used: f32 = items[range.clone()].iter().map(|i| i.main + i.mm).sum::<f32>() + gm * n.saturating_sub(1) as f32;
            let mut free = avail - used;
            // Auto margins soak up free space before justify-content sees it.
            let sides = if row { (3, 1) } else { (0, 2) };
            let autos: usize = items[range.clone()].iter().map(|i| { let m = &self.b[i.b as usize].style.margin; m[sides.0].is_auto() as usize + m[sides.1].is_auto() as usize }).sum();
            let am = if autos > 0 && free > 0. { free / autos as f32 } else { 0. };
            if am > 0. {
                free = 0.;
            }
            let (off, jgap) = distribute(s.justify_content, free, n, rev);
            let mut mpos = off;
            let idx: Vec<usize> = if rev { range.clone().rev().collect() } else { range.clone().collect() };
            for i in idx {
                let it = &items[i];
                let k = it.b;
                let st = self.b[k as usize].style.clone();
                let m = self.b[k as usize].m;
                let al = self.self_align(k, &s);
                // Columns start on the side where lines do.
                let turned = !row && s.rtl;
                let (c0, c1) = if row { (0, 2) } else if turned { (1, 3) } else { (3, 1) };
                let auto_c = (st.margin[c0].is_auto(), st.margin[c1].is_auto());
                let mut cross = it.cross;
                let mut placed = !row;
                if al == Align::Stretch && !auto_c.0 && !auto_c.1 {
                    let target = (lc - it.mc).max(0.);
                    if row && st.height.is_auto() && !matches!(self.b[k as usize].kind, Kind::Rep(_)) {
                        let t = self.clamp_h(k, target, ih);
                        self.layout(k, it.main, Some(t), ih, None);
                        placed = true;
                        cross = t;
                    } else if row && st.height.is_auto() && self.stretchy(k) && matches!(self.b[k as usize].kind, Kind::Rep(_)) {
                        let t = self.clamp_h(k, target, ih);
                        self.b[k as usize].h = t;
                        self.grow(k);
                        cross = t;
                    } else if !row && wrap != Wrap::No && st.width.is_auto() && self.stretchy(k) {
                        // Only now is the width of the column known.
                        cross = self.clamp_w(k, target, Some(iw));
                        self.layout(k, cross, Some(it.main), ih, None);
                    }
                }
                if !placed {
                    let h = self.b[k as usize].h;
                    let hs = self.def_h(k, it.main, ih);
                    self.layout(k, it.main, hs, ih, None);
                    // Replaced elements may have been stretched just now.
                    self.b[k as usize].h = h;
                }
                let space = lc - cross - it.mc;
                let co = match auto_c {
                    (true, true) => (space / 2.).max(0.),
                    (true, false) => space.max(0.),
                    (false, true) => 0.,
                    _ => match al {
                        Align::End => space,
                        Align::FlexEnd => if wrap == Wrap::Rev { 0. } else { space },
                        Align::FlexStart | Align::Start | Align::Stretch if wrap == Wrap::Rev => space,
                        Align::Center => space / 2.,
                        // All of them together are at the start of the line, or at its end if it is the last baseline.
                        Align::Baseline | Align::Last => {
                            let i = (al == Align::Last) as usize;
                            let bl = self.line_base(k, cross + it.mc, row, s.rtl, i == 1);
                            if (i == 1) == (wrap == Wrap::Rev) { asc[i] - bl } else { lc - desc[i] - bl }
                        }
                        _ => 0.,
                    },
                };
                let (a0, a1) = (st.margin[sides.0].is_auto(), st.margin[sides.1].is_auto());
                if a0 {
                    mpos += am;
                }
                if row {
                    self.put(k, left + mpos + m[3], top + cpos + co + m[0]);
                } else {
                    let x = if turned { cross_box - cpos - co - cross - it.mc } else { cpos + co };
                    self.put(k, left + x + m[3], top + mpos + m[0]);
                }
                let own = if !row { 2 } else if al == Align::Baseline { 0 } else if al == Align::Last { 1 } else { 2 };
                let (c, nr) = (&self.b[k as usize], if from_end { range.end - i } else { i });
                if li == from && first.is_none_or(|f| (own, nr) < f.0) {
                    first = Some(((own, nr), c.base_of(own == 1) + c.y));
                }
                let own = [1, 2, 0][own];
                if li == to && last.is_none_or(|f| (own, nr) > f.0) {
                    last = Some(((own, nr), c.base_of(own != 1) + c.y));
                }
                mpos += it.main + it.mm + gm + jgap + if a1 { am } else { 0. };
            }
            cpos += lc + gc + cgap;
        }
        let e = &mut self.b[b as usize];
        (e.base, e.last_base) = (first.map(|f| f.1), last.map(|f| f.1));
        // Static positions for out-of-flow children honour the container's alignment.
        for k in self.b[b as usize].kids.clone() {
            if self.is_abs(k) {
                self.put(k, left, top);
            }
        }
        if row { cross_box } else { ih.unwrap_or(avail) }
    }

    /// Border-box width of an item in a column container.
    fn col_item_w(&mut self, k: BoxId, iw: f32, wrap: Wrap, s: &Style) -> f32 {
        let st = self.b[k as usize].style.clone();
        let avail = iw - self.mw(k);
        let stretch = self.self_align(k, s) == Align::Stretch && !st.margin[1].is_auto() && !st.margin[3].is_auto() && wrap == Wrap::No;
        if stretch && st.width.is_auto() && self.stretchy(k) {
            let w = self.ratio_limits(k, avail, None);
            return self.clamp_w(k, w, Some(iw));
        }
        self.fit_w(k, iw, avail, None)
    }
}

/// Resolves flexible lengths (CSS Flexbox §9.7).
fn flex_lengths(its: &mut [Fi], avail: f32, b: &[LBox]) {
    let hyp: f32 = its.iter().map(|i| i.hyp + i.mm).sum();
    let grow = hyp < avail;
    let factor = |i: &Fi| {
        let s = &b[i.b as usize].style;
        if grow { s.grow } else { s.shrink }
    };
    for i in its.iter_mut() {
        i.frozen = factor(i) == 0. || (grow && i.base > i.hyp) || (!grow && i.base < i.hyp);
        i.main = if i.frozen { i.hyp } else { i.base };
    }
    let initial: f32 = avail - its.iter().map(|i| i.main + i.mm).sum::<f32>();
    loop {
        if its.iter().all(|i| i.frozen) {
            return;
        }
        let mut free = avail - its.iter().map(|i| if i.frozen { i.main } else { i.base } + i.mm).sum::<f32>();
        let fsum: f32 = its.iter().filter(|i| !i.frozen).map(factor).sum();
        if fsum < 1. && (initial * fsum).abs() < free.abs() {
            free = initial * fsum;
        }
        let scaled: f32 = its.iter().filter(|i| !i.frozen).map(|i| factor(i) * (i.base - i.pb)).sum();
        let mut viol = 0.;
        let mut tmp = vec![];
        for i in its.iter_mut().filter(|i| !i.frozen) {
            let f = {
                let s = &b[i.b as usize].style;
                if grow { s.grow } else { s.shrink }
            };
            let t = if free == 0. {
                i.base
            } else if grow {
                i.base + free * f / fsum
            } else if scaled > 0. {
                i.base + free * f * (i.base - i.pb) / scaled
            } else {
                i.base
            };
            let c = t.min(i.max).max(i.min);
            viol += c - t;
            tmp.push(c - t);
            i.main = c;
        }
        let mut k = 0;
        for i in its.iter_mut().filter(|i| !i.frozen) {
            let v = tmp[k];
            k += 1;
            if viol.abs() < 1e-4 || (viol > 0. && v > 0.) || (viol < 0. && v < 0.) {
                i.frozen = true;
            }
        }
    }
}
