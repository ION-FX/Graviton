//! Sizing rules, intrinsic widths and block formatting.
use super::*;

pub struct Fl {
    r: [f32; 4],
    left: bool,
}
/// Floats of one block formatting context, in its coordinates.
pub(super) struct Bfc {
    fl: Vec<Fl>,
    /// The lowest edge of all of them.
    end: f32,
    /// The highest place whose floats somebody asked for.
    asked: Cell<f32>,
}
impl Default for Bfc {
    fn default() -> Self {
        Bfc { fl: vec![], end: 0., asked: Cell::new(f32::INFINITY) }
    }
}
impl Bfc {
    fn ask(&self, y: f32) {
        self.asked.set(self.asked.get().min(y));
    }
    /// Whether all floats end above `y`, so that those who only ask below it notice nothing.
    fn past(&self, y: f32) -> bool {
        self.is_empty() || self.end <= y + 0.002
    }
    /// Narrows `[l, r]` by floats overlapping `[y, y+h)`.
    pub fn band(&self, y: f32, h: f32, mut l: f32, mut r: f32) -> (f32, f32) {
        self.ask(y);
        for f in &self.fl {
            if f.r[1] < y + h.max(0.01) - 0.005 && f.r[3] > y + 0.005 {
                if f.left {
                    l = l.max(f.r[2]);
                } else {
                    r = r.min(f.r[0]);
                }
            }
        }
        (l, r)
    }
    /// Whether some of them start below `y`, where a line or a box that got higher meets them.
    pub fn below(&self, y: f32) -> bool {
        self.fl.iter().any(|f| f.r[1] >= y - 0.005)
    }
    /// Next float bottom below `y`.
    pub fn next(&self, y: f32) -> Option<f32> {
        self.fl.iter().map(|f| f.r[3]).filter(|b| *b > y + 0.005).min_by(f32::total_cmp)
    }
    pub fn clear(&self, c: Clear) -> f32 {
        // Even floats that end right here can make a difference for margins.
        self.ask(f32::NEG_INFINITY);
        self.fl.iter().filter(|f| c == Clear::Both || (c == Clear::Left) == f.left).map(|f| f.r[3]).fold(f32::MIN, f32::max)
    }
    pub(super) fn bottom(&self) -> f32 {
        self.end
    }
    pub fn is_empty(&self) -> bool {
        self.fl.is_empty()
    }
}

/// The `<legend>` that sits on the border of `b`, if that is a `<fieldset>`.
pub fn legend(l: &[LBox], b: BoxId) -> Option<BoxId> {
    let x = &l[b as usize];
    x.kids.iter().copied().filter(|_| x.fieldset).find(|&k| l[k as usize].is_legend && !l[k as usize].abs && l[k as usize].style.float == Float::None)
}

impl Lx<'_> {
    /// Resolves border, padding and margin against the containing block width.
    pub(super) fn edges(&mut self, b: BoxId, cb_w: f32) {
        let x = &mut self.b[b as usize];
        let s = &x.style;
        if matches!(x.kind, Kind::Row | Kind::RowGroup | Kind::Col { .. }) {
            return;
        }
        x.bw = s.border_w;
        x.pad = if s.border_collapse && x.kind == Kind::Table { [0.; 4] } else { std::array::from_fn(|i| s.padding[i].px(cb_w).max(0.)) };
        x.m = if matches!(x.kind, Kind::Cell { .. }) { [0.; 4] } else { std::array::from_fn(|i| s.margin[i].resolve(Some(cb_w)).unwrap_or(0.)) };
    }
    pub(super) fn pbw(&self, b: BoxId) -> f32 {
        let x = &self.b[b as usize];
        x.bw[1] + x.bw[3] + x.pad[1] + x.pad[3]
    }
    pub(super) fn pbh(&self, b: BoxId) -> f32 {
        let x = &self.b[b as usize];
        x.bw[0] + x.bw[2] + x.pad[0] + x.pad[2]
    }
    pub(super) fn mw(&self, b: BoxId) -> f32 {
        let m = &self.b[b as usize].m;
        m[1] + m[3]
    }
    pub(super) fn mh(&self, b: BoxId) -> f32 {
        let m = &self.b[b as usize].m;
        m[0] + m[2]
    }

    /// Places a box within its parent.
    pub(super) fn put(&mut self, b: BoxId, x: f32, y: f32) {
        let e = &mut self.b[b as usize];
        let far = (e.abs && (e.x, e.y) != (x, y)).then_some(e.cp);
        (e.x, e.y, e.fx, e.fy) = (x, y, x, y);
        // It may already be where it ends up, which another box than the one around it has to hear of.
        if let Some(cp) = far {
            self.grow(cp);
        }
    }
    /// For boxes that end up without a place.
    pub(super) fn clear(&mut self, b: BoxId) {
        self.put(b, 0., 0.);
        let e = &mut self.b[b as usize];
        (e.w, e.h) = (0., 0.);
        self.grow(b);
    }
    pub(super) fn nudge(&mut self, b: BoxId, dx: f32, dy: f32) {
        let e = &self.b[b as usize];
        self.put(b, e.fx + dx, e.fy + dy);
    }

    /// Border-box width for a definite or intrinsic keyword length.
    pub(super) fn spec_w(&mut self, b: BoxId, l: &Len, cb_w: Option<f32>) -> Option<f32> {
        let pb = self.pbw(b);
        match l {
            Len::Auto => None,
            Len::MinContent => Some(self.intrinsic(b).0),
            Len::MaxContent => Some(self.intrinsic(b).1),
            Len::FitContent => {
                let (mn, mx) = self.intrinsic(b);
                Some(cb_w.map_or(mx, |c| mx.min((c - self.mw(b)).max(mn))))
            }
            Len::Stretch => Some((cb_w? - self.mw(b)).max(pb)),
            l => {
                let v = l.resolve(cb_w)?;
                Some(if self.b[b as usize].style.border_box { v.max(pb) } else { v.max(0.) + pb })
            }
        }
    }
    pub(super) fn spec_h(&self, b: BoxId, l: &Len, cb_h: Option<f32>) -> Option<f32> {
        let v = l.resolve(cb_h)?;
        let pb = self.pbh(b);
        if *l == Len::Stretch {
            return Some((v - self.mh(b)).max(pb));
        }
        Some(if self.b[b as usize].style.border_box { v.max(pb) } else { v.max(0.) + pb })
    }
    pub(super) fn clamp_w(&mut self, b: BoxId, w: f32, cb_w: Option<f32>) -> f32 {
        let s = self.b[b as usize].style.clone();
        let mx = self.spec_w(b, &s.max_w, cb_w).unwrap_or(f32::MAX);
        let mn = self.spec_w(b, &s.min_w, cb_w).unwrap_or(0.);
        w.min(mx).max(mn).max(self.pbw(b))
    }
    pub(super) fn clamp_h(&self, b: BoxId, h: f32, cb_h: Option<f32>) -> f32 {
        let s = &self.b[b as usize].style;
        let mx = self.spec_h(b, &s.max_h, cb_h).unwrap_or(f32::MAX);
        let mn = self.spec_h(b, &s.min_h, cb_h).unwrap_or(0.);
        h.min(mx).max(mn).max(self.pbh(b))
    }

    /// Height implied by a border-box width through `aspect-ratio`.
    pub(super) fn ratio_h(&self, b: BoxId, w: f32) -> Option<f32> {
        let s = &self.b[b as usize].style;
        let r = s.aspect.filter(|r| *r > 0.)?;
        if matches!(self.b[b as usize].kind, Kind::Rep(_)) {
            return None;
        }
        Some(if s.border_box { w / r } else { (w - self.pbw(b)).max(0.) / r + self.pbh(b) })
    }
    pub(super) fn ratio_w(&self, b: BoxId, h: f32) -> Option<f32> {
        let s = &self.b[b as usize].style;
        let r = s.aspect.filter(|r| *r > 0.)?;
        Some(if s.border_box { h * r } else { (h - self.pbh(b)).max(0.) * r + self.pbw(b) })
    }

    /// Width that the height in the style makes through `aspect-ratio`, after the limits of the height.
    pub(super) fn width_by_ratio(&self, b: BoxId, cb_h: Option<f32>) -> Option<f32> {
        let s = &self.b[b as usize].style;
        s.aspect?;
        let h = self.spec_h(b, &s.height, cb_h)?;
        self.ratio_w(b, self.clamp_h(b, h, cb_h))
    }
    /// Limits of the height are limits of an automatic width too.
    pub(super) fn ratio_limits(&self, b: BoxId, w: f32, cb_h: Option<f32>) -> f32 {
        let s = &self.b[b as usize].style;
        if s.aspect.is_none() || !s.width.is_auto() {
            return w;
        }
        let lim = |l: &Len| self.spec_h(b, l, cb_h).and_then(|h| self.ratio_w(b, h));
        w.min(lim(&s.max_h).unwrap_or(f32::MAX)).max(lim(&s.min_h).unwrap_or(0.))
    }

    /// Definite border-box height, if the style gives one.
    pub(super) fn def_h(&mut self, b: BoxId, w: f32, cb_h: Option<f32>) -> Option<f32> {
        if let Kind::Rep(_) = self.b[b as usize].kind {
            return Some(self.rep_size(b, None, cb_h, Some(w)).1);
        }
        let s = self.b[b as usize].style.clone();
        let h = self.spec_h(b, &s.height, cb_h)?;
        Some(self.clamp_h(b, h, cb_h))
    }

    /// Width of an in-flow block-level box.
    pub(super) fn flow_w(&mut self, b: BoxId, cb_w: f32, avail: f32, cb_h: Option<f32>) -> f32 {
        let x = &self.b[b as usize];
        if let Kind::Rep(_) = x.kind {
            return self.rep_size(b, Some(cb_w), cb_h, None).0;
        }
        if x.shrink || matches!(x.kind, Kind::Table) {
            return self.fit_w(b, cb_w, avail, cb_h);
        }
        let s = x.style.clone();
        let w = match self.spec_w(b, &s.width, Some(cb_w)) {
            Some(w) => w,
            None => self.width_by_ratio(b, cb_h).unwrap_or_else(|| self.ratio_limits(b, avail, cb_h)),
        };
        self.clamp_w(b, w, Some(cb_w))
    }

    /// Shrink-to-fit width (floats, inline-blocks, absolutely positioned boxes).
    pub(super) fn fit_w(&mut self, b: BoxId, cb_w: f32, avail: f32, cb_h: Option<f32>) -> f32 {
        let x = &self.b[b as usize];
        if let Kind::Rep(_) = x.kind {
            return self.rep_size(b, Some(cb_w), cb_h, None).0;
        }
        let s = x.style.clone();
        let table = matches!(x.kind, Kind::Table);
        let w = match self.spec_w(b, &s.width, Some(cb_w)) {
            Some(w) if table => w.max(self.intrinsic(b).0),
            Some(w) => w,
            None => self.width_by_ratio(b, cb_h).unwrap_or_else(|| {
                let h = self.spec_h(b, &s.height, cb_h);
                let (mn, mx) = self.intrinsic_h(b, h);
                self.ratio_limits(b, mx.min(avail.max(mn)), cb_h)
            }),
        };
        self.clamp_w(b, w, Some(cb_w))
    }

    fn natural(&self, b: BoxId) -> (Option<f32>, Option<f32>, Option<f32>) {
        let x = &self.b[b as usize];
        let n = x.node;
        match x.kind {
            Kind::Rep(Rep::Canvas) => {
                let side = |a: &str, or: f32| {
                    let v = self.d.attr(n, a).unwrap_or("").trim_start();
                    v[..v.bytes().take_while(|b| b.is_ascii_digit()).count()].parse().unwrap_or(or)
                };
                let (w, h) = (side("width", 300.), side("height", 150.));
                (Some(w), Some(h), (w > 0. && h > 0.).then(|| w / h).or(x.style.aspect))
            }
            Kind::Rep(Rep::Img | Rep::Video) => match x.style.picture().map_or_else(|| self.res.natural(n), |u| self.res.image(u)) {
                _ if self.d.tag(n) == "audio" => (Some(300.), Some(crate::page::media::BAR), None),
                Some((w, h)) if self.res.fills(n) => (None, None, Some(w / h)),
                Some((w, h)) => (Some(w), Some(h), (w > 0. && h > 0.).then(|| w / h).or(x.style.aspect)),
                None if x.kind == Kind::Rep(Rep::Video) => (Some(300.), Some(150.), x.style.aspect),
                None if x.kind == Kind::Rep(Rep::Canvas) => {
                    let num = |a: &str, d: f32| self.d.attr(n, a).and_then(|v| v.trim().parse().ok()).unwrap_or(d);
                    let (w, h) = (num("width", 300.), num("height", 150.));
                    (Some(w), Some(h), (w > 0. && h > 0.).then(|| w / h).or(x.style.aspect))
                }
                None => (Some(0.), Some(0.), x.style.aspect),
            },
            Kind::Rep(Rep::Svg) => {
                // Its attributes say how large it is by itself, also where the page wants another size.
                let cx = crate::css::style::cx_for(&x.style, self.b[self.root as usize].style.font_size, self.vw, self.vh, false);
                let side = |a: &str| {
                    let v = self.d.attr(n, a)?.trim();
                    let v = if v.parse::<f32>().is_ok() { format!("{v}px") } else { v.to_string() };
                    match &crate::css::parse::tokenize(&v)[..] {
                        [t] => crate::css::values::length_px(t, &cx).filter(|v| *v >= 0.),
                        _ => None,
                    }
                };
                let (w, h) = (side("width"), side("height"));
                let vb: Vec<f32> = self.d.attr(n, "viewBox").map_or(vec![], |v| v.split(|c: char| c == ',' || c.is_ascii_whitespace()).filter_map(|x| x.parse().ok()).collect());
                let r = match (w, h) {
                    (Some(w), Some(h)) if w > 0. && h > 0. => Some(w / h),
                    _ => (vb.len() == 4 && vb[2] > 0. && vb[3] > 0.).then(|| vb[2] / vb[3]),
                };
                (w, h, r)
            }
            Kind::Rep(Rep::Control) => {
                let em = x.style.font_size;
                match self.d.tag(n) {
                    "progress" | "meter" => (Some(10. * em), Some(em), None),
                    _ => (Some(13.), Some(13.), None),
                }
            }
            _ => (Some(300.), Some(150.), None),
        }
    }

    fn rep_ratio(&self, b: BoxId) -> Option<f32> {
        let s = &self.b[b as usize].style;
        let r = self.natural(b).2;
        if s.aspect_auto && r.is_some() { r } else { s.aspect.or(r) }
    }
    /// Border-box width of replaced content that is stretched to the height `h`.
    pub(super) fn rep_width(&mut self, b: BoxId, h: f32, cb_w: Option<f32>, cb_h: Option<f32>) -> Option<f32> {
        let h = self.clamp_h(b, h, cb_h) - self.pbh(b);
        let w = self.rep_ratio(b).filter(|r| *r > 0.)? * h.max(0.) + self.pbw(b);
        Some(self.clamp_w(b, w, cb_w))
    }

    /// Used border-box size of replaced content. `fixed_w` forces the width.
    pub(super) fn rep_size(&mut self, b: BoxId, cb_w: Option<f32>, cb_h: Option<f32>, fixed_w: Option<f32>) -> (f32, f32) {
        let s = self.b[b as usize].style.clone();
        let (pw, ph) = (self.pbw(b), self.pbh(b));
        let (nw, nh, _) = self.natural(b);
        let r = self.rep_ratio(b);
        let kw = |l: &Len| matches!(l, Len::MinContent | Len::MaxContent | Len::FitContent);
        let conv_w = |me: &mut Self, l: &Len| if kw(l) { nw.map(|n| n + pw) } else { me.spec_w(b, l, cb_w) };
        let w = fixed_w.or_else(|| conv_w(self, &s.width)).map(|w| (w - pw).max(0.));
        let h = self.spec_h(b, &s.height, cb_h).map(|h| (h - ph).max(0.));
        let lim = |me: &mut Self| {
            let maxw = if fixed_w.is_some() { None } else { conv_w(me, &s.max_w) };
            let minw = if fixed_w.is_some() { None } else { conv_w(me, &s.min_w) };
            (minw.map_or(0., |v| (v - pw).max(0.)), maxw.map_or(f32::MAX, |v| (v - pw).max(0.)), me.spec_h(b, &s.min_h, cb_h).map_or(0., |v| (v - ph).max(0.)), me.spec_h(b, &s.max_h, cb_h).map_or(f32::MAX, |v| (v - ph).max(0.)))
        };
        let (minw, maxw, minh, maxh) = lim(self);
        let cw = |v: f32| v.min(maxw).max(minw);
        let ch = |v: f32| v.min(maxh).max(minh);
        let (w, h) = match (w, h) {
            (Some(w), Some(h)) => (cw(w), ch(h)),
            (Some(w), None) => {
                let w = cw(w);
                (w, ch(r.map(|r| w / r).or(nh).unwrap_or(150.)))
            }
            (None, Some(h)) => {
                let h = ch(h);
                (cw(r.map(|r| h * r).or(nw).unwrap_or(300.)), h)
            }
            (None, None) => {
                // Without natural size, SVG fills the available width.
                let w0 = nw.or(nh.zip(r).map(|(h, r)| h * r)).or_else(|| cb_w.filter(|_| r.is_some())).unwrap_or(300.);
                let h0 = nh.or(r.map(|r| w0 / r)).unwrap_or(150.);
                match r {
                    Some(r) if w0 > 0. && h0 > 0. => {
                        // Constraint table of CSS 2.1 §10.4: keep the ratio while clamping.
                        let mut w = cw(w0);
                        let mut h = w / r;
                        if h > maxh {
                            h = maxh;
                            w = cw(h * r);
                        }
                        if h < minh {
                            h = minh;
                            w = cw(h * r);
                        }
                        (w, h)
                    }
                    _ => (cw(w0), ch(h0)),
                }
            }
        };
        (w + pw, h + ph)
    }

    /// Whether the box starts an independent formatting context.
    pub(super) fn is_bfc(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        if !matches!(x.kind, Kind::Block) || b == 0 || x.shrink {
            return true;
        }
        let s = &x.style;
        let p = &self.b[x.parent as usize];
        x.parent == 0
            || s.float != Float::None
            || matches!(s.position, Position::Absolute | Position::Fixed)
            || matches!(s.display, Display::InlineBlock | Display::FlowRoot | Display::WebkitBox)
            || (s.clips() && !(s.overflow_x == Overflow::Clip && s.overflow_y == Overflow::Clip))
            || s.container
            || s.align_content != Align::Normal
            || s.held() & (hold::LAYOUT | hold::PAINT) != 0
            || matches!(p.kind, Kind::Flex | Kind::Grid)
            || p.vcenter
            || x.fieldset
            || x.is_legend
            || s.columns != (None, Len::Auto)
            || s.crosses()
    }

    /// Outer (margin-box) min/max-content contribution.
    pub(super) fn contrib(&mut self, b: BoxId) -> (f32, f32) {
        // Percentages count as zero edges here.
        self.edges(b, 0.);
        let s = self.b[b as usize].style.clone();
        let (mut mn, mut mx);
        let up = self.ph;
        if let Kind::Rep(_) = self.b[b as usize].kind {
            let w = self.rep_size(b, None, up, None).0;
            (mn, mx) = (w, w);
            if s.width.has_pct() || s.max_w.has_pct() {
                mn = self.spec_w(b, &s.min_w, None).unwrap_or(0.).max(self.pbw(b));
            } else if s.width.is_auto() && self.natural(b) == (None, None, self.rep_ratio(b)) && self.rep_ratio(b).is_some() && self.spec_h(b, &s.height, up).is_none() {
                // What only has a shape takes the room that others leave.
                let w = self.pbw(b);
                mn = self.clamp_w(b, w, None);
                mx = mn;
            }
            if let (Len::Auto, true) = (&s.width, s.height.has_pct()) {
                mx = w;
            }
        } else {
            if self.b[b as usize].pct {
                let h = self.spec_h(b, &s.height, up).or_else(|| up.filter(|_| self.as_high(b)).map(|h| h - self.mh(b)));
                self.ph = h.map(|h| (h - self.pbh(b)).max(0.));
            }
            match if s.width.has_pct() || s.width == Len::FitContent { None } else { self.spec_w(b, &s.width, None) } {
                Some(w) => (mn, mx) = (w, w),
                None => match self.width_by_ratio(b, up) {
                    Some(w) => (mn, mx) = (w, w),
                    None => {
                        (mn, mx) = self.intrinsic(b);
                        (mn, mx) = (self.ratio_limits(b, mn, up), self.ratio_limits(b, mx, up));
                    }
                },
            }
            let lo = self.spec_w(b, &s.min_w, None).unwrap_or(0.);
            let hi = if s.max_w.has_pct() { f32::MAX } else { self.spec_w(b, &s.max_w, None).unwrap_or(f32::MAX) };
            mn = mn.min(hi).max(lo);
            mx = mx.min(hi).max(lo);
        }
        self.ph = up;
        let m = self.mw(b);
        ((mn + m).max(0.), (mx + m).max(0.))
    }
    /// Whether a box without a height of its own is as high as the one around it.
    fn as_high(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        let p = &self.b[x.parent as usize];
        if self.seen_through(b) || p.kind != Kind::Flex {
            return self.seen_through(b);
        }
        let s = super::flex::old_box(&p.style);
        matches!(self.flex_axes(&s), (true, _, Wrap::No)) && self.self_align(b, &s) == Align::Stretch
    }
    /// The same as `intrinsic` for a box whose border-box height may be known.
    pub(super) fn intrinsic_h(&mut self, b: BoxId, h: Option<f32>) -> (f32, f32) {
        self.ph = h.map(|h| (h - self.pbh(b)).max(0.));
        let r = self.intrinsic(b);
        self.ph = None;
        r
    }

    /// Border-box min/max-content widths from content alone.
    pub(super) fn intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let pb = self.pbw(b);
        // The cells of tables and grids have heights of their own.
        let up = self.ph;
        let ph = up.filter(|_| self.b[b as usize].pct && !matches!(self.b[b as usize].kind, Kind::Table | Kind::Grid));
        let x = &mut self.b[b as usize];
        x.tall |= ph.is_some();
        if let Some((mn, mx, _)) = x.intr.filter(|i| i.2 == ph.unwrap_or(-1.)) {
            return (mn + pb, mx + pb);
        }
        self.ph = ph;
        let edges = self.save_edges(b);
        let (mn, mx) = match self.b[b as usize].kind.clone() {
            // Containers that are asked for their width cannot get it from their contents.
            Kind::Block | Kind::Flex | Kind::Grid | Kind::Caption if self.b[b as usize].style.container || self.b[b as usize].style.held() & (hold::SIZE | hold::INLINE) != 0 => {
                let w = self.b[b as usize].style.blank[0].1.unwrap_or(0.);
                (w, w)
            }
            Kind::Rep(_) => {
                let w = self.rep_size(b, None, None, None).0 - self.pbw(b);
                (w, w)
            }
            Kind::Flex => self.flex_intrinsic(b),
            Kind::Grid => self.grid_intrinsic(b),
            Kind::Table => self.table_intrinsic(b),
            _ if self.b[b as usize].inl.is_some() => self.inline_intrinsic(b),
            _ => {
                let (mut mn, mut mx, mut fl) = (0f32, 0f32, 0f32);
                for k in self.b[b as usize].kids.clone() {
                    if self.is_abs(k) {
                        continue;
                    }
                    let (a, z) = self.contrib(k);
                    mn = mn.max(a);
                    if self.is_float(k) {
                        fl += z;
                        mx = mx.max(fl);
                    } else {
                        fl = 0.;
                        mx = mx.max(z);
                    }
                }
                (mn, mx)
            }
        };
        for (k, bw, pad, m) in edges {
            let x = &mut self.b[k as usize];
            (x.bw, x.pad, x.m) = (bw, pad, m);
        }
        let s = &self.b[b as usize].style;
        let (mn, mx) = if self.b[b as usize].kind == Kind::Block && s.columns != (None, Len::Auto) {
            // Room for as many as there are to be.
            let w = s.columns.1.resolve(None).unwrap_or(0.);
            let (n, gap) = (s.columns.0.unwrap_or(1).min(10_000) as f32, s.col_gap.resolve(Some(0.)).unwrap_or(s.font_size));
            (mn.max(w) * n + gap * (n - 1.), mx.max(w) * n + gap * (n - 1.))
        } else {
            (mn, mx)
        };
        let mx = mx.max(mn);
        self.ph = up;
        self.b[b as usize].intr = Some((mn, mx, ph.unwrap_or(-1.)));
        (mn + pb, mx + pb)
    }
    /// Measuring widths resolves percentages in edges against nothing. Boxes that are in
    /// place already get theirs back afterwards.
    #[allow(clippy::type_complexity)]
    fn save_edges(&self, b: BoxId) -> Vec<(BoxId, [f32; 4], [f32; 4], [f32; 4])> {
        let x = &self.b[b as usize];
        if x.asked == 0 {
            return vec![];
        }
        let mut v = vec![];
        let mut save = |k: BoxId, sure: bool| {
            let e = &self.b[k as usize];
            if sure || e.style.padding.iter().chain(&e.style.margin).any(|l| l.has_pct()) {
                v.push((k, e.bw, e.pad, e.m));
            }
        };
        if let Some(i) = &x.inl {
            for t in &i.items {
                if let Item::Open(k) | Item::Atom(k) | Item::Float(k) = *t {
                    save(k, false);
                }
            }
        } else if x.kind == Kind::Table {
            let t = self.table_grid(b);
            t.cells.iter().for_each(|c| save(c.b, true));
            t.caps.iter().for_each(|&c| save(c, false));
        } else {
            x.kids.iter().for_each(|&k| save(k, false));
        }
        v
    }

    /// Lays out `b` at border-box width `w`. `h` is the definite border-box height, if any;
    /// `cb_h` the definite height percentages of the box itself refer to.
    pub(super) fn layout(&mut self, b: BoxId, w: f32, h: Option<f32>, cb_h: Option<f32>, fl: Option<(&mut Bfc, f32, f32)>) {
        let indep = self.is_bfc(b);
        let key = self.key(b, w, h, cb_h, indep);
        self.ask(b);
        self.b[b as usize].sure = h.is_some() || self.ratio_h(b, w).is_some();
        let x = &mut self.b[b as usize];
        // Without floats beside it, a block that shares its parent's context is on its own too.
        let alone = indep || fl.as_ref().is_none_or(|f| f.0.is_empty() || x.calm && f.0.past(f.2));
        if let (Some((k, size)), true) = (x.cache, alone && x.shift == 0.) {
            // Fixing the height at what it came out as anyway changes nothing inside.
            let natural = |a: &Key, z: &Key, h: f32| indep && !x.pct && a.h.is_none() && z.h == Some(h) && *a == Key { h: None, ..*z };
            let same = k == key || natural(&k, &key, size.h) || x.sizes.iter().any(|(q, s, ..)| *q == key && natural(&key, &k, s.h));
            if same {
                let asked = x.asked;
                x.sizes.iter_mut().filter(|s| s.0 == key).for_each(|s| s.2 = asked);
                let old = (x.w, x.h);
                (x.w, x.h, x.base, x.last_base, x.trail) = (w, size.h, size.base, size.last_base, size.trail);
                if let (Some((f, _, y)), false) = (fl, indep) {
                    f.ask(if x.calm { y } else { f32::NEG_INFINITY });
                }
                if old != (w, size.h) {
                    self.grow(b);
                }
                return;
            }
        }
        self.work = self.work.saturating_add(1);
        x.shift = 0.;
        self.grow(b);
        if !self.cuts.is_empty() {
            self.cuts.remove(&b);
        }
        // Nothing in a box of its own goes across the columns around it.
        let over = if indep { self.over.take() } else { self.over };
        let ratio = if h.is_none() { self.ratio_h(b, w) } else { None };
        let s = self.b[b as usize].style.clone();
        {
            let x = &mut self.b[b as usize];
            x.w = w;
            x.trail = Mg::default();
            (x.base, x.last_base) = (None, None);
        }
        let (iw, pbh) = ((w - self.pbw(b)).max(0.), self.pbh(b));
        let ratio = ratio.map(|r| self.clamp_h(b, r, cb_h));
        let ih = h.or(ratio).map(|h| (h - pbh).max(0.));
        // In quirks mode the page is at least as high as the window.
        let fill = cb_h.filter(|_| h.is_none() && self.whole(b)).map(|c| (c - self.mh(b)).max(0.));
        let mut own = Bfc::default();
        let (mut keep, mut calm) = (true, true);
        let top = self.b[b as usize].bw[0] + self.b[b as usize].pad[0];
        let left = self.b[b as usize].bw[3] + self.b[b as usize].pad[3];
        let ch = match self.b[b as usize].kind {
            Kind::Rep(_) => {
                let t = self.rep_size(b, None, cb_h, Some(w)).1;
                (t - pbh).max(0.)
            }
            Kind::Flex => self.layout_flex(b, iw, ih, cb_h),
            Kind::Grid => self.layout_grid(b, iw, ih, cb_h),
            Kind::Table => self.layout_table(b, iw, ih),
            _ => {
                let lines = if s.display == Display::WebkitBox { s.line_clamp as usize } else { 0 };
                let (bfc, ox, oy) = match fl {
                    Some((f, x, y)) if !indep => (f, x + left, y + top),
                    _ => (&mut own, 0., 0.),
                };
                let (had, past, asked) = (bfc.fl.len(), bfc.past(oy - top), bfc.asked.replace(f32::INFINITY));
                // Percentages in an anonymous block refer to the box around it.
                let ph = if self.passes(b) { ih.or(fill.map(|f| (f - pbh).max(0.))).or(cb_h) } else { ih };
                let cols = if indep { self.col_count(b, iw, ih) } else { None };
                let c = if let Some(n) = cols {
                    self.layout_columns(b, iw, ih, ph, n)
                } else if self.b[b as usize].inl.is_some() {
                    self.layout_inline(b, iw, ph, bfc, ox, oy)
                } else {
                    let c = self.layout_blocks(b, iw, if self.b[b as usize].split || self.d.quirks { ph } else { ih }, bfc, ox, oy);
                    if lines > 0 && self.count_lines(b) > lines { self.cut_lines(b, &mut lines.clone()).map_or(c, |e| e - top) } else { c }
                };
                if indep {
                    c.max(bfc.bottom())
                } else {
                    calm = bfc.asked.get() >= oy - top - 0.002;
                    keep = bfc.fl.len() == had && (had == 0 || past && calm);
                    bfc.ask(asked);
                    c
                }
            }
        };
        self.over = over;
        // The marker of a list item needs a line even if there is nothing else.
        let ch = if ch == 0. && self.b[b as usize].marker.is_some() {
            let (up, down) = self.strut(b);
            self.b[b as usize].base = Some(top + up);
            up + down
        } else {
            ch
        };
        let n = self.b[b as usize].node;
        let area = self.b[b as usize].shrink && self.d.tag(n) == "textarea" && self.b[b as usize].pseudo.is_none();
        let ch = if area && !s.fits() {
            let (up, down) = self.strut(b);
            self.d.attr(n, "rows").and_then(|v| v.trim().parse::<u16>().ok()).filter(|r| *r > 0).unwrap_or(2) as f32 * (up + down)
        } else {
            ch
        };
        let ch = match self.b[b as usize].shrink.then(|| crate::page::forms::list_rows(self.d, n)).flatten() {
            // As many lines as it is to show, of the height that the first one has.
            Some(rows) => {
                let first = crate::page::forms::options(self.d, n).into_iter().map(|o| self.of[o as usize]).find(|&o| o != 0);
                rows.min(1000) as f32 * first.map_or(s.font_size * 1.2, |o| self.b[o as usize].h)
            }
            None => ch,
        };
        let held = s.held();
        // Nor is the height of what holds its size to itself up to its contents.
        let ch = if held & hold::SIZE != 0 && !matches!(self.b[b as usize].kind, Kind::Rep(_)) { s.blank[1].1.unwrap_or(0.) } else { ch };
        let auto = |me: &Self, c: f32| me.clamp_h(b, c + pbh, cb_h);
        let used = match (h, ratio) {
            // Tables are never lower than their rows.
            (Some(h), _) if self.b[b as usize].kind == Kind::Table => h.max(ch + pbh),
            (Some(h), _) => h,
            (None, Some(r)) if s.clips() || !s.min_h.is_auto() => r,
            // Content taller than the ratio box stretches it.
            (None, Some(r)) => r.max(auto(self, ch)),
            _ => auto(self, ch),
        };
        let used = fill.map_or(used, |f| used.max(f));
        let cell = matches!(self.b[b as usize].kind, Kind::Cell { .. });
        // The table moves the contents of its cells, unless they were to fill a given height.
        if !matches!(self.b[b as usize].kind, Kind::Flex | Kind::Grid) && (!cell || h.is_some()) {
            let part = match s.align_content.plain() {
                _ if cell => match s.vertical_align {
                    VAlign::Middle => 0.5,
                    VAlign::Bottom => 1.,
                    _ => 0.,
                },
                _ if self.b[b as usize].vcenter => 0.5,
                Align::Center => 0.5,
                Align::End | Align::FlexEnd => 1.,
                _ => 0.,
            };
            // The text of a field stays in the middle even if there is no room for it.
            let least = if self.b[b as usize].vcenter && self.d.tag(self.b[b as usize].node) == "input" { f32::MIN } else { 0. };
            let d = ((used - pbh - ch) * part).max(least);
            if d != 0. {
                self.shift_content(b, d);
            }
        }
        let x = &mut self.b[b as usize];
        x.h = used;
        if area {
            (x.base, x.last_base) = (None, None);
        } else if x.vcenter && x.base.is_none() {
            // An empty button stands on the line with what would be its contents.
            x.base = Some(used - x.bw[2] - x.pad[2]);
            x.last_base = x.base;
        }
        if (used - pbh - ch).abs() > 0.01 {
            // `min-height` and the like keep the last margin inside.
            x.trail = Mg::default();
        }
        if held & hold::LAYOUT != 0 {
            (x.base, x.last_base) = (None, None);
        }
        let size = Size { h: used, base: x.base, last_base: x.last_base, trail: x.trail };
        x.calm = calm;
        x.cache = keep.then_some((key, size));
        if indep {
            if x.sizes.len() == MAX_SIZES {
                x.sizes.remove(0);
            }
            if x.sizes.len() == x.sizes.capacity() {
                x.sizes.reserve_exact(2);
            }
            x.sizes.push((key, size, x.asked, self.pass));
        }
    }
    /// Whether `b` is the root or the body of a page in quirks mode, with a height up to its contents.
    fn whole(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        self.d.quirks && x.node != 0 && x.pseudo.is_none() && (x.node == self.d.html() || x.node == self.d.body()) && self.passes(b) && !self.is_float(b)
    }
    fn key(&self, b: BoxId, w: f32, h: Option<f32>, cb_h: Option<f32>, indep: bool) -> Key {
        let x = &self.b[b as usize];
        let s = &x.style;
        let edge = (0..4).map(|i| x.pad[i] * [1., 2.13, 4.57, 9.31][i] + x.bw[i] * [17.9, 37.1, 71.3, 149.7][i]).sum();
        Key { w, h, cb_h: cb_h.filter(|_| s.height.has_pct() || s.min_h.has_pct() || s.max_h.has_pct() || self.passes(b) && x.pct || self.whole(b)), edge, indep, over: self.over.filter(|_| !indep), cut: self.cut(b) }
    }
    /// Keeps only the sizes that the parent used in its last pass.
    fn ask(&mut self, b: BoxId) {
        let x = &mut self.b[b as usize];
        if x.asked != self.pass {
            let last = std::mem::replace(&mut x.asked, self.pass);
            x.sizes.retain(|s| s.2 == last);
        }
    }

    /// Like `layout`, but only the size and baselines of `b` are valid afterwards. The caller
    /// must still call `layout` with the final arguments. Without this distinction, nested
    /// containers would lay out their contents again and again, doubling at every level.
    pub(super) fn measure(&mut self, b: BoxId, w: f32, h: Option<f32>, cb_h: Option<f32>) {
        let key = self.key(b, w, h, cb_h, self.is_bfc(b));
        self.ask(b);
        let x = &mut self.b[b as usize];
        if let Some((_, s, asked, _)) = x.sizes.iter_mut().find(|s| s.0 == key) {
            *asked = x.asked;
            (x.w, x.h, x.base, x.last_base) = (w, s.h, s.base, s.last_base);
            return self.grow(b);
        }
        self.layout(b, w, h, cb_h, None);
    }

    /// Moves everything inside the box down by `d`.
    pub(super) fn shift_content(&mut self, b: BoxId, d: f32) {
        let kids = self.b[b as usize].kids.clone();
        for &k in &kids {
            self.nudge(k, 0., d);
        }
        let mut deep = vec![];
        let x = &mut self.b[b as usize];
        if let Some(i) = &mut x.inl {
            i.rects.set(None);
            for l in &mut i.lines {
                l.y += d;
                l.base += d;
                for f in &mut l.frags {
                    f.y += d;
                    if let FragKind::Text { base, .. } = &mut f.k {
                        *base += d;
                    }
                    deep.push(f.b);
                }
            }
        }
        for v in [&mut x.base, &mut x.last_base].into_iter().flatten() {
            *v += d;
        }
        deep.sort_unstable();
        deep.dedup();
        for k in deep {
            if k != b && self.b[k as usize].parent != b {
                self.nudge(k, 0., d);
            }
        }
    }

    /// Box with nothing around it that would separate its top and bottom margins.
    fn thin(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        if !matches!(x.kind, Kind::Block) || self.is_bfc(b) || x.marker.is_some() {
            return false;
        }
        let s = &x.style;
        let zero = |l: &Len| matches!(l, Len::Auto) || *l == Len::ZERO;
        if s.border_w[0] + s.border_w[2] > 0. || !zero(&s.padding[0]) || !zero(&s.padding[2]) || !zero(&s.height) || !zero(&s.min_h) || s.aspect.is_some() {
            return false;
        }
        true
    }
    /// The same with nothing in it either.
    fn hollow(&self, b: BoxId) -> bool {
        if !self.thin(b) {
            return false;
        }
        let x = &self.b[b as usize];
        if x.inl.is_some() {
            return !self.has_lines(b);
        }
        x.kids.iter().all(|&k| self.is_abs(k) || self.is_float(k) || self.hollow(k))
    }

    /// Margins adjoining the top edge of `b`, including those of leading descendants, and whether it
    /// is hollow. Asking for that at every level would go down to the bottom again and again.
    fn lead(&self, b: BoxId, cb_w: f32) -> (Mg, bool) {
        let x = &self.b[b as usize];
        let s = &x.style;
        let mut m = Mg::of(s.margin[0].px(cb_w));
        if !matches!(x.kind, Kind::Block) || self.is_bfc(b) || s.border_w[0] > 0. || s.padding[0].px(cb_w) > 0. {
            return (m, false);
        }
        if x.inl.is_some() {
            return (m, self.hollow(b));
        }
        for &k in &x.kids {
            if self.is_abs(k) || self.is_float(k) {
                continue;
            }
            if self.b[k as usize].style.clear != Clear::None {
                return (m, self.hollow(b));
            }
            let (l, hollow) = self.lead(k, cb_w);
            m.add(l);
            if !hollow {
                return (m, false);
            }
            m.add(Mg::of(self.b[k as usize].style.margin[2].px(cb_w)));
        }
        (m, self.thin(b))
    }

    /// Children whose lines count for `line-clamp` of a box around them.
    fn with_lines(&self, b: BoxId) -> Vec<BoxId> {
        self.b[b as usize].kids.iter().copied().filter(|&k| !self.is_abs(k) && !self.is_bfc(k)).collect()
    }
    fn count_lines(&self, b: BoxId) -> usize {
        match &self.b[b as usize].inl {
            Some(i) => i.lines.len(),
            None => self.with_lines(b).into_iter().map(|k| self.count_lines(k)).sum(),
        }
    }
    /// Ends the blocks inside `b` after `left` lines, of which there are more, with an ellipsis.
    /// Returns where the last one ends.
    fn cut_lines(&mut self, b: BoxId, left: &mut usize) -> Option<f32> {
        let x = &mut self.b[b as usize];
        let Some(i) = &mut x.inl else {
            for k in self.with_lines(b) {
                if let Some(e) = self.cut_lines(k, left) {
                    self.grow(k);
                    let x = &mut self.b[k as usize];
                    x.h = e + x.bw[2] + x.pad[2];
                    // Another pass has to start from all lines again.
                    x.cache = None;
                    return Some(x.y + x.h);
                }
            }
            return None;
        };
        if i.lines.len() < *left {
            *left -= i.lines.len();
            return None;
        }
        let rest = i.lines.split_off(*left);
        let mut l = i.lines.pop()?;
        i.rects.set(None);
        let rtl = x.style.rtl;
        let end = if rtl { x.bw[3] + x.pad[3] } else { x.w - x.bw[1] - x.pad[1] };
        self.truncate(b, &mut l, end, rtl);
        let e = l.y + l.h;
        let gone: Vec<BoxId> = rest.iter().flat_map(|l| &l.frags).map(|f| f.b).filter(|&k| k != b && !matches!(self.b[k as usize].kind, Kind::Rep(_)) && self.b[k as usize].inl.is_none()).collect();
        let i = self.b[b as usize].inl.as_mut().unwrap();
        i.lines.push(l);
        let kept: HashSet<BoxId> = i.lines.iter().flat_map(|l| &l.frags).map(|f| f.b).collect();
        gone.into_iter().filter(|k| !kept.contains(k)).for_each(|k| self.clear(k));
        Some(e)
    }

    pub(super) fn layout_blocks(&mut self, b: BoxId, iw: f32, ih: Option<f32>, bfc: &mut Bfc, ox: f32, oy: f32) -> f32 {
        let x = &self.b[b as usize];
        let (left, top) = (x.bw[3] + x.pad[3], x.bw[0] + x.pad[0]);
        let bfc_root = self.is_bfc(b);
        let mut at_top = !bfc_root && top == 0.;
        let open_bottom = !bfc_root && x.bw[2] + x.pad[2] == 0. && (x.style.height.is_auto() || x.style.height.has_pct()) && (ih.is_none() || x.split || self.d.quirks && x.style.height.is_auto());
        let kids = x.kids.clone();
        let mut y = 0f32;
        let mut mg = Mg::default();
        let legend = legend(&self.b, b);
        if let Some(k) = legend {
            self.edges(k, iw);
            let avail = iw - self.mw(k);
            let w = self.fit_w(k, iw, avail, ih);
            let h = self.def_h(k, w, ih);
            self.layout(k, w, h, ih, None);
            let x = &self.b[k as usize];
            let auto = |i: usize| x.style.margin[i].is_auto() as u8 as f32;
            let start = if self.b[b as usize].style.rtl && auto(1) + auto(3) == 0. { 1. } else { auto(3) };
            let dx = (avail - w).max(0.) * start / (auto(1) + auto(3)).max(1.);
            let (m, h) = (x.m, x.h);
            y = (m[0] + h + m[2] - self.b[b as usize].bw[0]).max(0.);
            self.put(k, left + m[3] + dx, m[0]);
        }
        // Whether the last thing is an empty box that went below floats.
        let mut cleared = false;
        for k in kids {
            if Some(k) == legend {
                continue;
            }
            if self.is_abs(k) {
                let at = y + mg.sum();
                // What would stand in a line stands beside the floats.
                let (l, r) = if bfc.fl.is_empty() || !self.b[k as usize].style.was_inline { (ox, ox + iw) } else { bfc.band(oy + at, 0., ox, ox + iw) };
                self.put(k, left + l - ox + self.lone_x(b, k, r - l), top + at);
                continue;
            }
            if let Some(wide) = self.over.filter(|_| self.goes_across(k)) {
                // The columns before it end there, and its margins are its own.
                self.edges(k, wide);
                let avail = wide - self.mw(k);
                let w = self.flow_w(k, wide, avail, ih);
                let h = self.def_h(k, w, ih);
                self.layout(k, w, h, ih, None);
                let x = &self.b[k as usize];
                let (m, h, auto) = (x.m, x.h, [x.style.margin[3].is_auto(), x.style.margin[1].is_auto()]);
                let free = (avail - w).max(0.) * match auto { [true, true] => 0.5, [true, false] => 1., _ => 0. };
                y += if at_top { 0. } else { mg.sum() } + m[0];
                self.put(k, left + m[3] + free, top + y);
                y += h + m[2];
                (mg, at_top, cleared) = (Mg::default(), false, false);
                continue;
            }
            self.edges(k, iw);
            if self.is_float(k) {
                let fy = if at_top { y } else { y + mg.sum() };
                self.place_float(k, iw, ih, bfc, ox, oy, oy + fy, left, top);
                continue;
            }
            let (lead, hollow) = self.lead(k, iw);
            mg.add(lead);
            let mut cy = if at_top { y } else { y + mg.sum() };
            let clear = self.b[k as usize].style.clear;
            if clear != Clear::None {
                let c = bfc.clear(clear) - oy;
                if c > cy {
                    // Even an empty box holds on to the place it moved to.
                    (y, cy) = (c, c);
                    mg = Mg::default();
                    (at_top, cleared) = (false, true);
                }
            }
            // Margins may lie below floats, the box itself may not.
            let m = self.b[k as usize].m;
            let (l0, r0) = (ox + m[3], ox + iw - m[1]);
            let (mut l, mut r) = (l0, r0);
            let own = self.is_bfc(k);
            let mut tall = 1f32;
            if own {
                bfc.ask(oy + cy);
            }
            let (w, h) = loop {
                // Independent contexts sit beside floats, or below when they do not fit.
                while own && !bfc.is_empty() {
                    let (fl, fr) = bfc.band(oy + cy, tall, ox, ox + iw);
                    l = if fl > ox { l0.max(fl) } else { l0 };
                    r = if fr < ox + iw { r0.min(fr) } else { r0 };
                    let need = {
                        let s = self.b[k as usize].style.clone();
                        match self.spec_w(k, &s.width, Some(iw)) {
                            Some(w) => self.clamp_w(k, w, Some(iw)),
                            None if self.b[k as usize].shrink || matches!(self.b[k as usize].kind, Kind::Table | Kind::Rep(_)) => self.intrinsic(k).0,
                            // As narrow as need be, even if its contents stick out.
                            None => self.clamp_w(k, 0., Some(iw)),
                        }
                    };
                    if need <= r - l + 0.01 || (fl, fr) == (ox, ox + iw) {
                        break;
                    }
                    match bfc.next(oy + cy) {
                        Some(n) => (cy, tall) = (n - oy, 1.),
                        None => break,
                    }
                }
                let w = self.flow_w(k, iw, r - l, ih);
                let h = self.def_h(k, w, ih);
                // Floats further down are in the way of those that reach that far.
                if !own || !bfc.below(oy + cy + tall) {
                    break (w, h);
                }
                // Inside of each other, all of them twice would take forever.
                if self.waste > 200_000 {
                    break (w, h);
                }
                let before = self.work;
                self.layout(k, w, h, ih, None);
                self.waste += self.work - before;
                let now = self.b[k as usize].h;
                if now <= tall || bfc.band(oy + cy, now, ox, ox + iw) == bfc.band(oy + cy, tall, ox, ox + iw) {
                    break (w, h);
                }
                tall = now;
            };
            let st = self.b[k as usize].style.clone();
            let free = r - l - w;
            let align = self.b[b as usize].style.text_align;
            let rtl = self.b[b as usize].style.rtl;
            let dx = match (st.margin[3].is_auto(), st.margin[1].is_auto()) {
                // What does not fit sticks out where lines end.
                _ if rtl && free < 0. => free,
                (true, true) => (free / 2.).max(0.),
                (true, false) => free.max(0.),
                (false, true) => 0.,
                _ if self.b[b as usize].style.align_kids && align != TextAlign::Justify => match align {
                    TextAlign::Center => (free / 2.).max(0.),
                    TextAlign::Right => free.max(0.),
                    _ => 0.,
                },
                _ if rtl => free,
                _ => 0.,
            };
            let cx = l - ox + dx;
            self.layout(k, w, h, ih, Some((bfc, ox + cx, oy + cy)));
            self.put(k, left + cx, top + cy);
            let c = &self.b[k as usize];
            // Lines in a box that clips do not count for an `inline-block` around it, and the rows of a table are no lines.
            let clb = c.last_base.filter(|_| c.kind != Kind::Table && c.style.overflow_x == Overflow::Visible && c.style.overflow_y == Overflow::Visible);
            let (ch, cb, trail, mb) = (c.h, c.base, c.trail, c.m[2]);
            let e = &mut self.b[b as usize];
            if e.base.is_none() {
                e.base = cb.map(|v| v + top + cy);
            }
            if let Some(v) = clb {
                e.last_base = Some(v + top + cy);
            }
            if hollow && ch == 0. {
                mg.add(Mg::of(mb));
                continue;
            }
            (at_top, cleared) = (false, false);
            y = cy + ch;
            mg = trail;
            mg.add(Mg::of(mb));
        }
        if open_bottom && !cleared {
            if !at_top {
                self.b[b as usize].trail = mg;
            }
            y
        } else {
            (y + if at_top { 0. } else { mg.sum() }).max(0.)
        }
    }

    /// Places a float at or below BFC position `y`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_float(&mut self, k: BoxId, iw: f32, ih: Option<f32>, bfc: &mut Bfc, ox: f32, oy: f32, mut y: f32, left: f32, top: f32) {
        let avail = iw - self.mw(k);
        let w = self.fit_w(k, iw, avail, ih);
        let h = self.def_h(k, w, ih);
        self.layout(k, w, h, ih, None);
        let c = &self.b[k as usize];
        let (ow, oh) = (w + c.m[1] + c.m[3], c.h + c.m[0] + c.m[2]);
        let is_left = c.style.float == Float::Left;
        // Floats never rise above earlier ones.
        y = bfc.fl.iter().map(|f| f.r[1]).fold(y, f32::max);
        if c.style.clear != Clear::None {
            y = y.max(bfc.clear(c.style.clear));
        }
        let (l, r) = loop {
            let (l, r) = bfc.band(y, oh.max(1.), ox, ox + iw);
            if ow <= r - l + 0.01 {
                break (l, r);
            }
            match bfc.next(y) {
                Some(n) => y = n,
                None => break (l, r),
            }
        };
        let fx = if is_left { l } else { r - ow };
        bfc.fl.push(Fl { r: [fx, y, fx + ow, y + oh], left: is_left });
        bfc.end = bfc.end.max(y + oh);
        let m = self.b[k as usize].m;
        self.put(k, left + fx - ox + m[3], top + y - oy + m[0]);
    }

    fn col_count(&self, b: BoxId, iw: f32, ih: Option<f32>) -> Option<usize> {
        let s = &self.b[b as usize].style;
        let gap = s.col_gap.resolve(Some(iw)).unwrap_or(s.font_size);
        let by_w = s.columns.1.resolve(Some(iw)).filter(|w| *w > 0.).map(|w| ((iw + gap) / (w + gap)).floor().max(1.) as usize);
        match (s.columns.0, by_w) {
            (Some(n), Some(w)) => Some(w.min(n as usize)),
            (Some(n), None) => Some(n as usize),
            (None, w) => w,
        }
        .map(|n| n.min(columns::MOST))
        // What does not fit in a single one goes on beside it.
        .filter(|n| *n > 1 || ih.is_some() || !s.max_h.is_auto())
    }
}
