//! Grid layout: placement and track sizing.
use super::flex::distribute;
use super::*;
use crate::css::style::Line as GLine;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sz {
    Px(f32),
    Auto,
    Min,
    Max,
    Fr(f32),
    /// fit-content(limit)
    Fit(f32),
}
impl Sz {
    fn intrinsic(self) -> bool {
        matches!(self, Sz::Auto | Sz::Min | Sz::Max | Sz::Fit(_))
    }
}
type Fun = (Sz, Sz);

#[derive(Clone, Copy, Debug)]
struct Place {
    b: BoxId,
    c: usize,
    cs: usize,
    r: usize,
    rs: usize,
}

/// Contribution of one item to the tracks it spans.
struct Contrib {
    at: usize,
    span: usize,
    /// Automatic minimum, min-content and max-content outer sizes.
    auto: f32,
    min: f32,
    max: f32,
    /// The minimum for `auto` over several tracks of which one is flexible: contents do not count.
    few: f32,
}

fn one(l: &Len, base: Option<f32>) -> Sz {
    match l {
        Len::Auto => Sz::Auto,
        Len::MinContent => Sz::Min,
        Len::MaxContent => Sz::Max,
        Len::FitContent => Sz::Auto,
        l => l.resolve(base).map_or(Sz::Auto, |v| Sz::Px(v.max(0.))),
    }
}
fn fun(t: &Track, base: Option<f32>) -> Fun {
    match t {
        Track::Len(l) => {
            let s = one(l, base);
            (s, s)
        }
        Track::Fr(f) => (Sz::Auto, Sz::Fr(*f)),
        Track::Fit(l) => (Sz::Auto, l.resolve(base).map_or(Sz::Max, Sz::Fit)),
        Track::MinMax(a, b) => {
            let (a, b) = (fun(a, base).0, fun(b, base).1);
            (a, b)
        }
        Track::Auto(_, l) => l.first().map_or((Sz::Auto, Sz::Auto), |t| fun(t, base)),
    }
}

struct Axis {
    tracks: Vec<Fun>,
    names: Vec<(Atom, usize)>,
    /// Range of tracks made by `auto-fit`, which collapse when empty.
    fit: Option<(usize, usize)>,
}

fn expand(t: &Tracks, avail: Option<f32>, gap: f32) -> Axis {
    let mut tracks = vec![];
    let mut fit = None;
    let mut at = usize::MAX;
    let mut added = 0usize;
    let fixed: f32 = t.list.iter().map(|x| if let Track::Auto(..) = x { 0. } else { size_of(fun(x, avail)) + gap }).sum();
    for (i, x) in t.list.iter().enumerate() {
        if let Track::Auto(is_fit, l) = x {
            let one: Vec<Fun> = l.iter().map(|t| fun(t, avail)).collect();
            let w: f32 = one.iter().map(|f| size_of(*f) + gap).sum();
            let n = avail.map_or(1, |a| if w > 0. { ((a + gap - fixed + 0.01) / w).floor().max(1.) as usize } else { 1 }).min(1000);
            if *is_fit {
                fit = Some((tracks.len(), tracks.len() + n * one.len()));
            }
            at = i;
            added = n * one.len();
            for _ in 0..n {
                tracks.extend(one.iter().copied());
            }
        } else {
            tracks.push(fun(x, avail));
        }
    }
    let names = t.names.iter().map(|(n, i)| (*n, if at != usize::MAX && *i > at { i + added - 1 } else { *i })).collect();
    Axis { tracks, names, fit }
}
fn size_of(f: Fun) -> f32 {
    match f {
        (_, Sz::Px(v)) => if let Sz::Px(m) = f.0 { v.max(m) } else { v },
        (Sz::Px(v), _) => v,
        _ => 0.,
    }
}

/// Resolves a start/end pair to (start line, span); a missing start means auto-placement.
fn lines(l: &[GLine; 2], n: usize, names: &[(Atom, usize)], areas: &dyn Fn(Atom) -> Option<(usize, usize)>) -> (Option<i32>, usize) {
    let find = |a: Atom, end: bool| -> Option<i32> {
        if let Some((s, e)) = areas(a) {
            return Some(if end { e } else { s } as i32);
        }
        let s = a.as_str();
        for (suf, is_end) in [("-start", false), ("-end", true)] {
            if let Some(b) = s.strip_suffix(suf) {
                if let Some((s, e)) = areas(Atom::new(b)) {
                    return Some(if is_end { e } else { s } as i32);
                }
            }
        }
        let suffixed = Atom::new(&format!("{s}{}", if end { "-end" } else { "-start" }));
        names.iter().find(|(x, _)| *x == a || *x == suffixed).map(|x| x.1 as i32)
    };
    let pos = |l: &GLine, end: bool| match l {
        GLine::Num(k) if *k > 0 => Some(k - 1),
        GLine::Num(k) if *k < 0 => Some(n as i32 + 1 + k),
        GLine::Name(a) => find(*a, end),
        _ => None,
    };
    let span = |l: &GLine| if let GLine::Span(s) = l { Some(*s as i32) } else { None };
    let (a, b) = (pos(&l[0], false), pos(&l[1], true));
    match (a, b) {
        (Some(a), Some(b)) if a < b => (Some(a), (b - a) as usize),
        (Some(a), Some(b)) if a > b => (Some(b), (a - b) as usize),
        (Some(a), _) => (Some(a), span(&l[1]).unwrap_or(1) as usize),
        (None, Some(b)) => {
            let s = span(&l[0]).unwrap_or(1);
            (Some(b - s), s as usize)
        }
        _ => (None, span(&l[0]).or(span(&l[1])).unwrap_or(1) as usize),
    }
}

impl Lx<'_> {
    /// Places items; returns placements plus the final column and row track lists.
    fn grid_place(&mut self, b: BoxId, iw: Option<f32>, ih: Option<f32>) -> (Vec<Place>, Vec<Fun>, Vec<Fun>, Vec<bool>) {
        let s = self.b[b as usize].style.clone();
        let gx = s.col_gap.px(iw.unwrap_or(0.));
        let gy = s.row_gap.px(ih.unwrap_or(0.));
        let mut cols = expand(&s.grid_cols, iw, gx);
        let mut rows = expand(&s.grid_rows, ih, gy);
        let area_cols = s.grid_areas.iter().map(|r| r.len()).max().unwrap_or(0);
        let auto_c: Vec<Fun> = if s.auto_cols.is_empty() { vec![(Sz::Auto, Sz::Auto)] } else { s.auto_cols.iter().map(|t| fun(t, iw)).collect() };
        let auto_r: Vec<Fun> = if s.auto_rows.is_empty() { vec![(Sz::Auto, Sz::Auto)] } else { s.auto_rows.iter().map(|t| fun(t, ih)).collect() };
        while cols.tracks.len() < area_cols {
            cols.tracks.push(auto_c[0]);
        }
        while rows.tracks.len() < s.grid_areas.len() {
            rows.tracks.push(auto_r[0]);
        }
        let (nc, nr) = (cols.tracks.len(), rows.tracks.len());
        let areas = s.grid_areas.clone();
        let area = |a: Atom, col: bool| {
            let mut r: Option<(usize, usize)> = None;
            for (y, row) in areas.iter().enumerate() {
                for (x, n) in row.iter().enumerate() {
                    if *n == a {
                        let v = if col { x } else { y };
                        r = Some(r.map_or((v, v + 1), |(s, e)| (s.min(v), e.max(v + 1))));
                    }
                }
            }
            r
        };
        let mut kids: Vec<BoxId> = self.b[b as usize].kids.iter().copied().filter(|&k| !self.is_abs(k)).collect();
        kids.sort_by_key(|&k| self.b[k as usize].style.order);
        type Want = (Option<i32>, usize);
        let wants: Vec<(BoxId, Want, Want)> = kids
            .iter()
            .map(|&k| {
                let st = &self.b[k as usize].style;
                (k, lines(&st.grid_col, nc, &cols.names, &|a| area(a, true)), lines(&st.grid_row, nr, &rows.names, &|a| area(a, false)))
            })
            .collect();
        // Implicit tracks before the explicit grid shift everything.
        let off_c = wants.iter().filter_map(|w| w.1 .0).min().unwrap_or(0).min(0).unsigned_abs() as usize;
        let off_r = wants.iter().filter_map(|w| w.2 .0).min().unwrap_or(0).min(0).unsigned_abs() as usize;
        let flow_col = s.grid_flow_col;
        // "major" is the axis auto-placement advances along, "minor" the one it fills.
        let minor_n = if flow_col { nr + off_r } else { nc + off_c }.max(1);
        let mut minor_n = wants.iter().map(|w| if flow_col { (w.2 .0.unwrap_or(0) + off_r as i32) as usize + w.2 .1 } else { (w.1 .0.unwrap_or(0) + off_c as i32) as usize + w.1 .1 }).fold(minor_n, usize::max);
        let mut occ: Vec<Vec<bool>> = vec![];
        let free = |occ: &Vec<Vec<bool>>, ma: usize, mi: usize, mas: usize, mis: usize| (ma..ma + mas).all(|a| occ.get(a).is_none_or(|r| r.iter().skip(mi).take(mis).all(|o| !o)));
        let mark = |occ: &mut Vec<Vec<bool>>, ma: usize, mi: usize, mas: usize, mis: usize| {
            if occ.len() < ma + mas {
                occ.resize(ma + mas, vec![]);
            }
            for r in &mut occ[ma..ma + mas] {
                if r.len() < mi + mis {
                    r.resize(mi + mis, false);
                }
                r[mi..mi + mis].fill(true);
            }
        };
        let split = |w: &(BoxId, Want, Want)| if flow_col { ((w.1, off_c), (w.2, off_r)) } else { ((w.2, off_r), (w.1, off_c)) };
        let mut out: Vec<Option<(usize, usize, usize, usize)>> = vec![None; wants.len()];
        for (i, w) in wants.iter().enumerate() {
            let ((ma, oa), (mi, oi)) = split(w);
            if let (Some(a), Some(m)) = (ma.0, mi.0) {
                let (a, m) = ((a + oa as i32) as usize, (m + oi as i32) as usize);
                mark(&mut occ, a, m, ma.1, mi.1);
                out[i] = Some((a, m, ma.1, mi.1));
            }
        }
        // Those that say only which line they are in go next to each other there, also past the last track that there is.
        let mut ends = HashMap::<usize, usize>::default();
        for (i, w) in wants.iter().enumerate() {
            let ((ma, oa), (mi, _)) = split(w);
            if let (Some(a), None) = (ma.0, mi.0) {
                let (a, sp) = ((a + oa as i32) as usize, mi.1);
                let mut m = if s.grid_dense { 0 } else { ends.get(&a).copied().unwrap_or(0) };
                while !free(&occ, a, m, ma.1, sp) {
                    m += 1;
                }
                ends.insert(a, m + sp);
                minor_n = minor_n.max(m + sp);
                mark(&mut occ, a, m, ma.1, sp);
                out[i] = Some((a, m, ma.1, sp));
            }
        }
        let (mut ca, mut cm) = (0, 0);
        for (i, w) in wants.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let ((ma, _), (mi, oi)) = split(w);
            let sp = mi.1.min(minor_n);
            if s.grid_dense {
                (ca, cm) = (0, 0);
            }
            if let Some(m) = mi.0 {
                let m = (m + oi as i32) as usize;
                if m < cm {
                    ca += 1;
                }
                cm = m;
                while !free(&occ, ca, m, ma.1, sp) {
                    ca += 1;
                }
            } else {
                loop {
                    if cm + sp > minor_n {
                        ca += 1;
                        cm = 0;
                    }
                    if free(&occ, ca, cm, ma.1, sp) {
                        break;
                    }
                    cm += 1;
                }
            }
            mark(&mut occ, ca, cm, ma.1, sp);
            out[i] = Some((ca, cm, ma.1, sp));
            cm += sp;
        }
        let places: Vec<Place> = wants
            .iter()
            .zip(out)
            .map(|(w, o)| {
                let (a, m, as_, ms) = o.unwrap();
                if flow_col { Place { b: w.0, c: a, cs: as_, r: m, rs: ms } } else { Place { b: w.0, c: m, cs: ms, r: a, rs: as_ } }
            })
            .collect();
        let need_c = places.iter().map(|p| p.c + p.cs).fold(nc + off_c, usize::max);
        let need_r = places.iter().map(|p| p.r + p.rs).fold(nr + off_r, usize::max);
        let mk = |t: Vec<Fun>, off: usize, auto: &[Fun], need: usize| {
            let n = t.len();
            let mut v: Vec<Fun> = (0..off).map(|i| auto[(auto.len() * off - off + i) % auto.len()]).collect();
            v.extend(t);
            for i in 0..need.saturating_sub(off + n) {
                v.push(auto[i % auto.len()]);
            }
            v
        };
        // auto-fit tracks without items collapse, gutters included.
        let mut dead = vec![false; need_c];
        if let Some((a, z)) = cols.fit {
            for (i, d) in dead.iter_mut().enumerate().take(z + off_c).skip(a + off_c) {
                *d = !places.iter().any(|p| i >= p.c && i < p.c + p.cs);
            }
        }
        (places, mk(cols.tracks, off_c, &auto_c, need_c), mk(rows.tracks, off_r, &auto_r, need_r), dead)
    }

    fn col_contribs(&mut self, places: &[Place]) -> Vec<Contrib> {
        places
            .iter()
            .map(|p| {
                let (min, max) = self.contrib(p.b);
                let st = self.b[p.b as usize].style.clone();
                let m = self.mw(p.b);
                let edge = m + self.pbw(p.b);
                // Without a width of its own, `min-width` decides how narrow the item can get.
                let own = if st.width.is_auto() || st.width.has_pct() { self.spec_w(p.b, &st.min_w, None).map(|w| (w + m).max(0.)) } else { Some(min) };
                Contrib { at: p.c, span: p.cs, auto: own.unwrap_or(if st.scrolls() { edge } else { min }), min, max, few: own.unwrap_or(edge) }
            })
            .collect()
    }

    pub(super) fn grid_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let gap = self.b[b as usize].style.col_gap.px(0.);
        let (places, cols, _, _) = self.grid_place(b, None, None);
        let raw = self.col_contribs(&places);
        let c: Vec<Contrib> = raw.iter().map(|c| Contrib { auto: c.min, few: c.min, ..*c }).collect();
        let gaps = gap * cols.len().saturating_sub(1) as f32;
        let max: f32 = size_tracks(&cols, &c, None, gap, false, &[]).iter().sum::<f32>() + gaps;
        // Under a min-content constraint there is no room into which tracks could grow.
        let min: f32 = size_tracks(&cols, &raw, Some(0.), gap, false, &[]).iter().sum::<f32>() + gaps;
        (min.min(max), max)
    }

    pub(super) fn layout_grid(&mut self, b: BoxId, iw: f32, ih: Option<f32>, cb_h: Option<f32>) -> f32 {
        let s = self.b[b as usize].style.clone();
        let (left, top) = (self.b[b as usize].bw[3] + self.b[b as usize].pad[3], self.b[b as usize].bw[0] + self.b[b as usize].pad[0]);
        let (gx, gy) = (s.col_gap.px(iw), s.row_gap.px(ih.unwrap_or(0.)));
        let (places, cols, rows, dead) = self.grid_place(b, Some(iw), ih);
        let c = self.col_contribs(&places);
        let stretch = |a: Align| matches!(a, Align::Normal | Align::Stretch);
        let cw = size_tracks(&cols, &c, Some(iw), gx, stretch(s.justify_content), &dead);
        let live = cw.len() - dead.iter().filter(|d| **d).count();
        let used: f32 = cw.iter().sum::<f32>() + gx * live.saturating_sub(1) as f32;
        let (cx, cgap) = distribute(s.justify_content, iw - used, live, false);
        let starts = |sz: &[f32], off: f32, gap: f32, dead: &[bool]| {
            let mut p = off;
            let mut v = Vec::with_capacity(sz.len());
            for (i, w) in sz.iter().enumerate() {
                v.push(p);
                if !dead.get(i).copied().unwrap_or(false) {
                    p += w + gap;
                }
            }
            v
        };
        let xs = starts(&cw, cx, gx + cgap, &dead);
        let span = |st: &[f32], sz: &[f32], a: usize, n: usize| (st[a], st[a + n - 1] + sz[a + n - 1] - st[a]);
        let mut widths = vec![];
        let mut rc = vec![];
        // The lowest baseline of each row, and those of the items.
        let mut deep = vec![0f32; rows.len()];
        let mut bases = vec![];
        for p in &places {
            let k = p.b;
            let (_, aw) = span(&xs, &cw, p.c, p.cs);
            self.edges(k, aw);
            let st = self.b[k as usize].style.clone();
            let ja = pick(st.justify_self, s.justify_items);
            let avail = aw - self.mw(k);
            let rep = matches!(self.b[k as usize].kind, Kind::Rep(_));
            let fill = matches!(ja, Align::Stretch | Align::Normal) && st.width.is_auto() && !st.margin[1].is_auto() && !st.margin[3].is_auto() && !rep && !(ja == Align::Normal && st.aspect.is_some() && !st.height.is_auto());
            let w = if fill {
                let w = self.ratio_limits(k, avail, None);
                self.clamp_w(k, w, Some(aw))
            } else {
                self.fit_w(k, aw, avail, None)
            };
            // Percentage heights resolve only against fixed rows at this point.
            let fixed: Option<f32> = rows[p.r..p.r + p.rs].iter().map(|f| if let (Sz::Px(a), Sz::Px(_)) = f { Some(*a) } else { None }).sum::<Option<f32>>().map(|v| v + gy * (p.rs - 1) as f32);
            let h = self.def_h(k, w, fixed);
            self.measure(k, w, h, fixed);
            let m = self.mh(k);
            let edge = m + self.pbh(k);
            let o = self.b[k as usize].h + m;
            let own = if h.is_none() { self.spec_h(k, &st.min_h, fixed).map(|h| h + m) } else { Some(o) };
            rc.push(Contrib { at: p.r, span: p.rs, auto: own.unwrap_or(if st.scrolls() { edge } else { o }), min: o, max: o, few: own.unwrap_or(edge) });
            widths.push((w, h, fixed, fill || rep));
            let e = &self.b[k as usize];
            let by = (pick(st.align_self, s.align_items) == Align::Baseline && !st.margin[0].is_auto() && !st.margin[2].is_auto()).then(|| e.base.unwrap_or(e.h) + e.m[0]);
            deep[p.r] = deep[p.r].max(by.unwrap_or(0.));
            bases.push(by);
        }
        // Items move down to the baseline of their row, which needs room.
        let down: Vec<f32> = places.iter().zip(bases).map(|(p, by)| by.map_or(0., |v| deep[p.r] - v)).collect();
        for (c, d) in rc.iter_mut().zip(&down).filter(|c| *c.1 > 0.) {
            (c.auto, c.min, c.max, c.few) = (c.auto + d, c.min + d, c.max + d, c.few + d);
        }
        let pbh = self.pbh(b);
        let min_h = self.spec_h(b, &s.min_h, cb_h).map_or(0., |v| v - pbh);
        let mut rh = size_tracks(&rows, &rc, ih, gy, stretch(s.align_content), &[]);
        let gaps = gy * rh.len().saturating_sub(1) as f32;
        let mut total = rh.iter().sum::<f32>() + gaps;
        if ih.is_none() && total < min_h {
            rh = size_tracks(&rows, &rc, Some(min_h), gy, stretch(s.align_content), &[]);
            total = rh.iter().sum::<f32>() + gaps;
        }
        let boxh = ih.unwrap_or(total.max(min_h));
        let (cy, rgap) = distribute(s.align_content, boxh - total, rh.len(), false);
        let ys = starts(&rh, cy, gy + rgap, &[]);
        let mut base = None;
        for ((p, (w, h0, fixed, wide)), down) in places.iter().zip(widths).zip(down) {
            let k = p.b;
            let ((ax, aw), (ay, ah)) = (span(&xs, &cw, p.c, p.cs), span(&ys, &rh, p.r, p.rs));
            let st = self.b[k as usize].style.clone();
            let m = self.b[k as usize].m;
            let rep = matches!(self.b[k as usize].kind, Kind::Rep(_));
            let al = pick(st.align_self, s.align_items);
            // A part of the height of the area makes a width only now that the area has one.
            let w = match if wide || !st.width.is_auto() { None } else { self.width_by_ratio(k, Some(ah)) } {
                Some(w) => self.clamp_w(k, w, Some(aw)),
                None => w,
            };
            let fill = matches!(al, Align::Stretch | Align::Normal) && st.height.is_auto() && !st.margin[0].is_auto() && !st.margin[2].is_auto() && !rep && !(al == Align::Normal && st.aspect.is_some());
            let h = if fill { Some(self.clamp_h(k, (ah - m[0] - m[2]).max(0.), Some(ah))) } else { self.def_h(k, w, Some(ah)) };
            match h {
                Some(h) => self.layout(k, w, Some(h), Some(ah), None),
                None => self.layout(k, w, h0, fixed, None),
            }
            let h = self.b[k as usize].h;
            let place = |free: f32, a: bool, z: bool, al: Align| match (a, z) {
                (true, true) => free / 2.,
                (true, false) => free,
                (false, true) => 0.,
                _ => match al {
                    Align::End | Align::FlexEnd => free,
                    Align::Center => free / 2.,
                    _ => 0.,
                },
            };
            let mut side = pick(st.justify_self, s.justify_items);
            let mut ax = ax;
            if s.rtl {
                // Columns go the other way, and so does what starts in them.
                ax = iw - ax - aw;
                side = match side {
                    Align::End | Align::FlexEnd => Align::Start,
                    Align::Center => side,
                    _ => Align::End,
                };
            }
            let dx = place(aw - w - m[1] - m[3], st.margin[3].is_auto(), st.margin[1].is_auto(), side);
            let dy = down + place(ah - h - m[0] - m[2], st.margin[0].is_auto(), st.margin[2].is_auto(), al);
            self.put(k, left + ax + m[3] + dx, top + ay + m[0] + dy);
            let e = &self.b[k as usize];
            if base.is_none() {
                base = e.base.map(|v| v + e.y);
            }
        }
        for k in self.b[b as usize].kids.clone() {
            if self.is_abs(k) {
                self.put(k, left, top);
            }
        }
        (self.b[b as usize].base, self.b[b as usize].last_base) = (base, base);
        self.grids.insert(b, (cw, rh));
        boxh
    }
}

fn pick(own: Align, container: Align) -> Align {
    if own == Align::Normal { container } else { own }
}

/// Track sizing (CSS Grid §12), for one axis.
fn size_tracks(t: &[Fun], items: &[Contrib], avail: Option<f32>, gap: f32, stretch: bool, dead: &[bool]) -> Vec<f32> {
    let n = t.len();
    let is_dead = |i: usize| dead.get(i).copied().unwrap_or(false);
    let mut base: Vec<f32> = t.iter().map(|f| if let Sz::Px(v) = f.0 { v } else { 0. }).collect();
    let mut limit: Vec<f32> = t.iter().zip(&base).map(|(f, b)| if let Sz::Px(v) = f.1 { v.max(*b) } else { f32::INFINITY }).collect();
    let want = |s: Sz, c: &Contrib| match s {
        Sz::Auto | Sz::Fit(_) => c.auto,
        Sz::Min => c.min,
        Sz::Max => c.max,
        _ => 0.,
    };
    for c in items.iter().filter(|c| c.span == 1) {
        let i = c.at;
        if t[i].0.intrinsic() {
            base[i] = base[i].max(want(t[i].0, c));
        }
        let hi = match t[i].1 {
            Sz::Min => c.min,
            Sz::Auto | Sz::Max => c.max,
            Sz::Fit(l) => c.max.min(l.max(c.min)),
            _ => continue,
        };
        limit[i] = if limit[i].is_infinite() { hi } else { limit[i].max(hi) };
    }
    let mut wide: Vec<&Contrib> = items.iter().filter(|c| c.span > 1).collect();
    wide.sort_by_key(|c| c.span);
    for c in wide {
        let r = c.at..c.at + c.span;
        let gaps = gap * (c.span - 1) as f32;
        // With flexible tracks among them, only those take what is missing: `minmax(0, 1fr) auto`.
        let flex = r.clone().any(|i| matches!(t[i].1, Sz::Fr(_)));
        let grow: Vec<usize> = r.clone().filter(|&i| t[i].0.intrinsic() && (!flex || matches!(t[i].1, Sz::Fr(_)))).collect();
        if !grow.is_empty() {
            let auto = if flex { c.few } else { c.auto };
            let need = grow.iter().map(|&i| want(t[i].0, &Contrib { auto, ..*c })).fold(0f32, f32::max) - gaps - r.clone().map(|i| base[i]).sum::<f32>();
            if need > 0. {
                let add = need / grow.len() as f32;
                grow.iter().for_each(|&i| base[i] += add);
            }
        }
        let up: Vec<usize> = r.clone().filter(|&i| t[i].1.intrinsic()).collect();
        if !up.is_empty() && !flex {
            let have: f32 = r.clone().map(|i| if limit[i].is_finite() { limit[i].max(base[i]) } else { base[i] }).sum::<f32>() + gaps;
            let need = c.max - have;
            for &i in &up {
                let cur = if limit[i].is_finite() { limit[i].max(base[i]) } else { base[i] };
                limit[i] = cur + need.max(0.) / up.len() as f32;
            }
        }
    }
    for i in 0..n {
        if limit[i].is_infinite() && t[i].1.intrinsic() {
            limit[i] = base[i];
        }
        limit[i] = limit[i].max(base[i]);
        if is_dead(i) {
            (base[i], limit[i]) = (0., 0.);
        }
    }
    let live = n - dead.iter().filter(|d| **d).count();
    let gaps = gap * live.saturating_sub(1) as f32;
    let fr = |i: usize| if let Sz::Fr(f) = t[i].1 { if is_dead(i) { 0. } else { f } } else { 0. };
    // Maximise non-flexible tracks.
    match avail {
        None => (0..n).filter(|&i| !matches!(t[i].1, Sz::Fr(_))).for_each(|i| base[i] = limit[i]),
        Some(a) => {
            let mut free = a - gaps - base.iter().sum::<f32>();
            while free > 0.01 {
                let open: Vec<usize> = (0..n).filter(|&i| !matches!(t[i].1, Sz::Fr(_)) && limit[i] > base[i] + 0.001).collect();
                if open.is_empty() {
                    break;
                }
                let share = free / open.len() as f32;
                for i in open {
                    let d = share.min(limit[i] - base[i]);
                    base[i] += d;
                    free -= d;
                }
            }
        }
    }
    let total_fr: f32 = (0..n).map(fr).sum();
    if total_fr > 0. {
        let size = match avail {
            Some(a) => {
                let mut fixed: Vec<bool> = (0..n).map(|i| fr(i) == 0.).collect();
                loop {
                    let left = a - gaps - (0..n).filter(|&i| fixed[i]).map(|i| base[i]).sum::<f32>();
                    let sum: f32 = (0..n).filter(|&i| !fixed[i]).map(fr).sum();
                    let hyp = left.max(0.) / sum.max(1.);
                    // Tracks whose content is wider than their share stop flexing.
                    match (0..n).find(|&i| !fixed[i] && base[i] > hyp * fr(i) + 0.001) {
                        Some(i) => fixed[i] = true,
                        None => break hyp,
                    }
                }
            }
            None => {
                let mut f = (0..n).filter(|&i| fr(i) > 0.).map(|i| base[i] / fr(i).max(1.)).fold(0f32, f32::max);
                for c in items {
                    let s: f32 = (c.at..c.at + c.span).map(fr).sum();
                    if s > 0. {
                        let rest: f32 = (c.at..c.at + c.span).filter(|&i| fr(i) == 0.).map(|i| base[i]).sum();
                        f = f.max((c.max - rest - gap * (c.span - 1) as f32) / s.max(1.));
                    }
                }
                f
            }
        };
        (0..n).filter(|&i| fr(i) > 0.).for_each(|i| base[i] = base[i].max(size * fr(i)));
    } else if let (Some(a), true) = (avail, stretch) {
        let free = a - gaps - base.iter().sum::<f32>();
        let auto: Vec<usize> = (0..n).filter(|&i| t[i].1 == Sz::Auto && !is_dead(i)).collect();
        if free > 0. && !auto.is_empty() {
            let add = free / auto.len() as f32;
            auto.into_iter().for_each(|i| base[i] += add);
        }
    }
    base
}
