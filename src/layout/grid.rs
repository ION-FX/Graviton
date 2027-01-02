//! Grid layout: placement and track sizing.
use super::flex::distribute;
use super::*;
use crate::css::style::Line as GLine;
use std::ops::Range;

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
    /// Whether it asks for all that is in the track without breaking lines.
    fn whole(self) -> bool {
        matches!(self, Sz::Auto | Sz::Max | Sz::Fit(_))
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
#[derive(Clone, Copy)]
struct Contrib {
    at: usize,
    span: usize,
    /// The least that it needs, min-content and max-content outer sizes.
    auto: f32,
    min: f32,
    max: f32,
}

/// One axis of a grid after its layout, for scripts that ask and for boxes that are placed in it.
#[derive(Clone, Debug, Default)]
pub struct GridAxis {
    /// The tracks, and where each of them starts in the content box.
    pub sizes: Vec<f32>,
    at: Vec<f32>,
    /// How many of them come before those that the style tells of, and how many these are.
    pub before: usize,
    own: usize,
    pub names: Vec<(Atom, usize)>,
}
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub cols: GridAxis,
    pub rows: GridAxis,
    /// Width and height of the areas of items that may be moved from where they are by a part of it, in the order of
    /// their boxes.
    moved: Vec<(BoxId, f32, f32)>,
    /// All areas of items together, from the content box on.
    pub(super) reach: Rect,
}
impl Grid {
    pub(super) fn area_of(&self, item: BoxId) -> Option<(f32, f32)> {
        self.moved.binary_search_by_key(&item, |m| m.0).ok().map(|i| (self.moved[i].1, self.moved[i].2))
    }
}

fn one(l: &Len, base: Option<f32>) -> Sz {
    match l {
        Len::Auto => Sz::Auto,
        Len::MinContent => Sz::Min,
        Len::MaxContent => Sz::Max,
        Len::FitContent => Sz::Auto,
        l => of_size(l, base).map_or(Sz::Auto, |v| Sz::Px(v.max(0.))),
    }
}
fn of_size(l: &Len, base: Option<f32>) -> Option<f32> {
    l.resolve(base).filter(|_| base.is_some() || !l.has_pct())
}
fn fun(t: &Track, base: Option<f32>) -> Fun {
    match t {
        Track::Len(l) => {
            let s = one(l, base);
            (s, s)
        }
        Track::Fr(f) => (Sz::Auto, Sz::Fr(*f)),
        Track::Fit(l) => (Sz::Auto, of_size(l, base).map_or(Sz::Max, |v| Sz::Fit(v.max(0.)))),
        Track::MinMax(a, b) => (fun(a, base).0, fun(b, base).1),
        Track::Auto(_, l) => l.list.first().map_or((Sz::Auto, Sz::Auto), |t| fun(t, base)),
    }
}
fn funs(t: &[Track], base: Option<f32>) -> Vec<Fun> {
    t.iter().map(|t| fun(t, base)).collect()
}
/// Whether the size of a track can only be told once that of the grid is known.
fn of_grid(t: &Track) -> bool {
    match t {
        Track::Len(l) | Track::Fit(l) => l.has_pct(),
        Track::MinMax(a, b) => of_grid(a) || of_grid(b),
        _ => false,
    }
}

struct Axis {
    tracks: Vec<Track>,
    names: Vec<(Atom, usize)>,
    /// Range of tracks made by `auto-fit`, which collapse when empty.
    fit: Option<(usize, usize)>,
}

/// Writes out `repeat(auto-fill, …)`: as many as there is room for, or as fill `least`.
fn expand(t: &Tracks, avail: Option<f32>, least: Option<f32>, gap: f32) -> Axis {
    let mut a = Axis { tracks: vec![], names: vec![], fit: None };
    let of = |t: &Track| size_of(fun(t, avail.or(least)));
    let fixed: f32 = t.list.iter().map(|x| if let Track::Auto(..) = x { 0. } else { of(x) + gap }).sum();
    let mut names = t.names.iter().peekable();
    for (i, x) in t.list.iter().enumerate() {
        while let Some(n) = names.next_if(|n| n.1 <= i) {
            a.names.push((n.0, a.tracks.len()));
        }
        if let Track::Auto(is_fit, l) = x {
            // Even those without a size are few enough.
            let w: f32 = l.list.iter().map(|t| of(t).max(1.) + gap).sum();
            let n = match (avail, least) {
                (Some(v), _) => ((v + gap - fixed + 0.01) / w).floor(),
                (_, Some(v)) => ((v + gap - fixed - 0.01) / w).ceil(),
                _ => 1.,
            };
            let from = a.tracks.len();
            for _ in 0..(n.max(1.) as usize).min(10000 / l.list.len()).max(1) {
                let at = a.tracks.len();
                a.names.extend(l.names.iter().map(|(n, i)| (*n, at + i)));
                a.tracks.extend(l.list.iter().cloned());
            }
            if *is_fit {
                a.fit = Some((from, a.tracks.len()));
            }
        } else {
            a.tracks.push(x.clone());
        }
    }
    a.names.extend(names.map(|n| (n.0, a.tracks.len())));
    a
}
fn size_of(f: Fun) -> f32 {
    match f {
        (_, Sz::Px(v)) => if let Sz::Px(m) = f.0 { v.max(m) } else { v },
        (Sz::Px(v), _) => v,
        _ => 0.,
    }
}

/// Finds the lines of one axis. They count from the start of the `n` tracks that the style tells of, so that those
/// before it are negative. All lines that are not in there have every name.
struct Names<'a> {
    n: i32,
    list: &'a [(Atom, usize)],
    areas: &'a [Vec<Atom>],
    col: bool,
}
impl Names<'_> {
    fn area(&self, a: &str) -> Option<(usize, usize)> {
        if self.areas.is_empty() || a == "." {
            return None;
        }
        let (y, row) = self.areas.iter().enumerate().find(|(_, r)| r.iter().any(|n| n.as_str() == a))?;
        let x = row.iter().position(|n| n.as_str() == a)?;
        Some(if self.col { (x, x + row[x..].iter().take_while(|n| n.as_str() == a).count()) } else { (y, y + self.areas[y..].iter().take_while(|r| r[x].as_str() == a).count()) })
    }
    fn all(&self, a: Atom) -> Vec<i32> {
        let mut l: Vec<i32> = self.list.iter().filter(|n| n.0 == a).map(|n| n.1 as i32).collect();
        // The edges of areas have names too.
        let s = a.as_str();
        for (end, by) in [(false, "-start"), (true, "-end")] {
            if let Some((a, z)) = s.strip_suffix(by).and_then(|s| self.area(s)) {
                l.push(if end { z } else { a } as i32);
            }
        }
        l.sort_unstable();
        l.dedup();
        l
    }
    fn nth(&self, a: Atom, k: i32) -> i32 {
        let l = self.all(a);
        let (n, m) = (l.len() as i32, k.abs());
        match k {
            _ if m <= n => l[if k > 0 { m - 1 } else { n - m } as usize],
            1.. => self.n + m - n,
            _ => n - m,
        }
    }
    /// The `k`th line with that name after `from`, or before it.
    fn far(&self, from: i32, a: Atom, k: u32, back: bool) -> i32 {
        let mut l = self.all(a);
        l.retain(|v| if back { *v < from } else { *v > from });
        if back {
            l.reverse();
        }
        let more = k as i32 - l.len() as i32;
        match l.get(k as usize - 1) {
            Some(v) => *v,
            None if back => from.min(0) - more,
            None => from.max(self.n) + more,
        }
    }
    fn line(&self, l: &GLine, end: bool) -> Option<i32> {
        match *l {
            GLine::Num(k) if k > 0 => Some(k - 1),
            GLine::Num(k) if k < 0 => Some(self.n + 1 + k),
            GLine::Name(a) => Some(self.all(Atom::new(&format!("{}{}", a.as_str(), if end { "-end" } else { "-start" }))).first().copied().unwrap_or_else(|| self.nth(a, 1))),
            GLine::Nth(a, k) => Some(self.nth(a, k)),
            _ => None,
        }
    }
    /// The first and the last line, as far as the style says so.
    fn sides(&self, l: &[GLine; 2]) -> (Option<i32>, Option<i32>) {
        match (self.line(&l[0], false), self.line(&l[1], true)) {
            (Some(a), Some(b)) if a == b => (Some(a), Some(a + 1)),
            (Some(a), Some(b)) => (Some(a.min(b)), Some(a.max(b))),
            (Some(a), None) => (
                Some(a),
                match l[1] {
                    GLine::Span(k) => Some(a + k as i32),
                    GLine::SpanTo(n, k) => Some(self.far(a, n, k, false)),
                    _ => None,
                },
            ),
            (None, Some(b)) => (
                match l[0] {
                    GLine::Span(k) => Some(b - k as i32),
                    GLine::SpanTo(n, k) => Some(self.far(b, n, k, true)),
                    _ => None,
                },
                Some(b),
            ),
            _ => (None, None),
        }
    }
    /// The first line of an item, unless it is placed automatically, and how many tracks it covers.
    fn want(&self, l: &[GLine; 2]) -> (Option<i32>, usize) {
        match self.sides(l) {
            (Some(a), b) => (Some(a), (b.unwrap_or(a + 1) - a) as usize),
            (None, Some(b)) => (Some(b - 1), 1),
            _ => match (l[0], l[1]) {
                (GLine::Span(k), _) | (GLine::Auto, GLine::Span(k)) => (None, k as usize),
                _ => (None, 1),
            },
        }
    }
}

struct Placed {
    items: Vec<Place>,
    cols: Vec<Track>,
    rows: Vec<Track>,
    /// Collapsed tracks, if there are any.
    dead: [Vec<bool>; 2],
    before: [usize; 2],
    own: [usize; 2],
    names: [Vec<(Atom, usize)>; 2],
}

impl Lx<'_> {
    /// Places items. `ih` is the height inside, `lim` its limits for when it is not known.
    fn grid_place(&mut self, b: BoxId, iw: Option<f32>, ih: Option<f32>, lim: (f32, f32)) -> Placed {
        let s = self.b[b as usize].style.clone();
        let gx = s.col_gap.px(iw.unwrap_or(0.));
        let gy = s.row_gap.px(ih.unwrap_or(0.));
        // Without a width yet, the limits tell how many columns there will be at least.
        let (max_w, min_w) = if iw.is_some() || !s.grid_cols.list.iter().any(|t| matches!(t, Track::Auto(..))) {
            (iw, None)
        } else {
            let pb = self.pbw(b);
            let fix = |l: &Len| matches!(l, Len::Px(_));
            // The larger one of the two counts if they do not go together.
            let max = if fix(&s.max_w) { self.spec_w(b, &s.max_w, None).map(|w| w - pb) } else { None };
            let min = if fix(&s.min_w) { self.spec_w(b, &s.min_w, None).map(|w| w - pb) } else { None };
            (max.map(|w| w.max(min.unwrap_or(0.))), min)
        };
        let cols = expand(&s.grid_cols, max_w, min_w, gx);
        let rows = expand(&s.grid_rows, ih.or(Some(lim.1).filter(|h| *h < f32::MAX)), Some(lim.0).filter(|h| *h > 0.), gy);
        let (nc, nr) = (cols.tracks.len().max(s.grid_areas.first().map_or(0, |r| r.len())), rows.tracks.len().max(s.grid_areas.len()));
        let mut kids: Vec<BoxId> = self.b[b as usize].kids.iter().copied().filter(|&k| !self.is_abs(k)).collect();
        kids.sort_by_key(|&k| self.b[k as usize].style.order);
        type Want = (Option<i32>, usize);
        let find = |col: bool| Names { n: if col { nc } else { nr } as i32, list: if col { &cols.names } else { &rows.names }, areas: &s.grid_areas, col };
        let (by_col, by_row) = (find(true), find(false));
        let wants: Vec<(BoxId, Want, Want)> = kids
            .iter()
            .map(|&k| {
                let st = &self.b[k as usize].style;
                (k, by_col.want(&st.grid_col), by_row.want(&st.grid_row))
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
        // Tracks that the style has no size for take turns with those of `grid-auto-columns`, in both directions.
        let fill = |t: Vec<Track>, off: usize, auto: &[Track], need: usize| {
            let own = off + t.len();
            let of = |i: usize| auto.get(i % auto.len().max(1)).cloned().unwrap_or(Track::Len(Len::Auto));
            let mut v: Vec<Track> = (0..off).map(|i| of(auto.len() * off - off + i)).collect();
            v.extend(t);
            v.extend((own..need).map(|i| of(i - own)));
            v
        };
        // `auto-fit` tracks without items collapse, gutters included.
        let empty = |fit: Option<(usize, usize)>, off: usize, need: usize, covers: &dyn Fn(&Place) -> Range<usize>| {
            let Some((a, z)) = fit else { return vec![] };
            let mut dead = vec![false; need];
            dead[a + off..z + off].fill(true);
            places.iter().for_each(|p| dead[covers(p)].fill(false));
            if dead.contains(&true) { dead } else { vec![] }
        };
        let dead = [empty(cols.fit, off_c, need_c, &|p| p.c..p.c + p.cs), empty(rows.fit, off_r, need_r, &|p| p.r..p.r + p.rs)];
        Placed { items: places, cols: fill(cols.tracks, off_c, &s.auto_cols, need_c), rows: fill(rows.tracks, off_r, &s.auto_rows, need_r), dead, before: [off_c, off_r], own: [nc, nr], names: [cols.names, rows.names] }
    }

    fn col_contribs(&mut self, places: &[Place], t: &[Fun], gap: f32) -> Vec<Contrib> {
        places
            .iter()
            .map(|p| {
                let (min, max) = self.contrib(p.b);
                let st = self.b[p.b as usize].style.clone();
                let m = self.mw(p.b);
                let edge = (m + self.pbw(p.b)).max(0.);
                // Without a width of its own, `min-width` decides how narrow the item can get.
                let auto = if !st.width.is_auto() && !st.width.has_pct() {
                    min
                } else if !st.min_w.is_auto() {
                    self.spec_w(p.b, &st.min_w, Some(0.)).map_or(edge, |w| (w + m).max(0.))
                } else {
                    least(&t[p.c..p.c + p.cs], gap, scrolls_in(st.overflow_x, &st), edge, min)
                };
                Contrib { at: p.c, span: p.cs, auto, min, max }
            })
            .collect()
    }

    pub(super) fn grid_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let gap = self.b[b as usize].style.col_gap.px(0.);
        let g = self.grid_place(b, None, None, (0., f32::MAX));
        let t = funs(&g.cols, None);
        let c = self.col_contribs(&g.items, &t, gap);
        let sum = |room: Room| {
            let f = Fit { room, gap, stretch: false, dead: &g.dead[0], lim: (0., f32::MAX) };
            size_tracks(&t, &c, &f).iter().sum::<f32>() + f.gaps(0..t.len())
        };
        let max = sum(Room::Most);
        // Under a min-content constraint there is no room into which tracks could grow.
        (sum(Room::Least).min(max), max)
    }

    pub(super) fn layout_grid(&mut self, b: BoxId, iw: f32, ih: Option<f32>, cb_h: Option<f32>) -> f32 {
        let s = self.b[b as usize].style.clone();
        let (left, top) = (self.b[b as usize].bw[3] + self.b[b as usize].pad[3], self.b[b as usize].bw[0] + self.b[b as usize].pad[0]);
        let pbh = self.pbh(b);
        let min_h = self.spec_h(b, &s.min_h, cb_h).map_or(0., |v| (v - pbh).max(0.));
        let max_h = self.spec_h(b, &s.max_h, cb_h).map_or(f32::MAX, |v| (v - pbh).max(min_h));
        let (gx, mut gy) = (s.col_gap.px(iw), s.row_gap.px(ih.unwrap_or(0.)));
        let g = self.grid_place(b, Some(iw), ih, (min_h, max_h));
        let (places, dead) = (&g.items, &g.dead[0]);
        let cols = funs(&g.cols, Some(iw));
        let c = self.col_contribs(places, &cols, gx);
        let stretch = |a: Align| matches!(a, Align::Normal | Align::Stretch);
        let live = |n: usize, dead: &[bool]| n - dead.iter().filter(|d| **d).count();
        let fit = Fit { room: Room::Px(iw), gap: gx, stretch: stretch(s.justify_content), dead, lim: (0., f32::MAX) };
        let cw = size_tracks(&cols, &c, &fit);
        let used: f32 = cw.iter().sum::<f32>() + fit.gaps(0..cw.len());
        let (cx, cgap) = distribute(toward(s.justify_content, s.rtl), iw - used, live(cw.len(), dead).max(1), false);
        let starts = |sz: &[f32], off: f32, gap: f32, dead: &[bool]| {
            let mut p = off;
            let mut v = Vec::with_capacity(sz.len());
            let mut open = false;
            for (i, w) in sz.iter().enumerate() {
                let on = !dead.get(i).copied().unwrap_or(false);
                // The gutters of a track that collapsed are one with those beside it.
                p += if on && open { gap } else { 0. };
                v.push(p);
                p += w;
                open |= on;
            }
            v
        };
        let xs = starts(&cw, cx, gx + cgap, dead);
        let span = |st: &[f32], sz: &[f32], a: usize, n: usize| (st[a], st[a + n - 1] + sz[a + n - 1] - st[a]);
        let rows = funs(&g.rows, ih);
        let mut widths = vec![];
        let mut rc = vec![];
        let mut softs = vec![];
        // The lowest baseline of the items that share a row, by the row and whether it is that of their last lines.
        let mut deep = HashMap::<(usize, bool), f32>::default();
        let mut bases = vec![];
        for p in places {
            let k = p.b;
            let (_, aw) = span(&xs, &cw, p.c, p.cs);
            self.edges(k, aw);
            let st = self.b[k as usize].style.clone();
            let ja = pick(st.justify_self, s.justify_items);
            let avail = aw - self.mw(k);
            let rep = matches!(self.b[k as usize].kind, Kind::Rep(_));
            let bent = |a: usize, z: usize| st.margin[a].is_auto() || st.margin[z].is_auto();
            // Percentage heights resolve only against fixed rows at this point.
            let r = p.r..p.r + p.rs;
            let fixed: Option<f32> = rows[r.clone()].iter().map(|f| match f { (Sz::Px(a), Sz::Px(z)) if z <= a => Some(*a), _ => None }).sum::<Option<f32>>().map(|v| v + gy * (p.rs - 1) as f32);
            // Pictures and the like keep their size unless they are told to fill the area.
            let fill = st.width.is_auto() && !bent(1, 3) && (ja == Align::Stretch || ja == Align::Normal && !rep && !(st.aspect.is_some() && self.spec_h(k, &st.height, fixed).is_some()));
            let w = if fill {
                let w = self.ratio_limits(k, avail, None);
                self.clamp_w(k, w, Some(aw))
            } else {
                self.fit_w(k, aw, avail, fixed)
            };
            let h = self.def_h(k, w, fixed);
            self.measure(k, w, h, fixed);
            let m = self.mh(k);
            let edge = (m + self.pbh(k)).max(0.);
            let o = self.b[k as usize].h + m;
            let (auto, soft) = if !st.height.is_auto() && !st.height.has_pct() || h.is_some() && fixed.is_some() {
                (o, false)
            } else if !st.min_h.is_auto() {
                (self.spec_h(k, &st.min_h, Some(fixed.unwrap_or(0.))).map_or(edge, |h| (h + m).max(0.)), false)
            } else {
                (edge, true)
            };
            rc.push(Contrib { at: p.r, span: p.rs, auto, min: o, max: o });
            softs.push(soft);
            widths.push((w, h, fixed, fill));
            let e = &self.b[k as usize];
            let al = pick(st.align_self, s.align_items);
            // Whose height depends on a row whose height depends on it cannot be aligned that way.
            let round = st.height.has_pct() && fixed.is_none() && rows[r.clone()].iter().any(|t| t.0.intrinsic() || matches!(t.1, Sz::Fr(_)));
            let by = matches!(al, Align::Baseline | Align::Last).then_some(al == Align::Last).filter(|_| !bent(0, 2) && !round).map(|last| {
                let v = if last { e.h - e.base_of(true) + e.m[2] } else { e.base_of(false) + e.m[0] };
                ((if last { r.end } else { r.start }, last), v)
            });
            if let Some((at, v)) = by {
                let d = deep.entry(at).or_insert(f32::MIN);
                *d = d.max(v);
            }
            bases.push(by);
        }
        // Items move to the baseline of their row, which needs room.
        let shims: Vec<Option<(bool, f32)>> = bases.into_iter().map(|by| by.map(|(at, v)| (at.1, deep[&at] - v))).collect();
        for (((c, p), shim), soft) in rc.iter_mut().zip(places).zip(&shims).zip(softs) {
            let d = shim.map_or(0., |s| s.1);
            (c.auto, c.min, c.max) = (c.auto + d, c.min + d, c.max + d);
            if soft {
                let st = &self.b[p.b as usize].style;
                c.auto = least(&rows[p.r..p.r + p.rs], gy, scrolls_in(st.overflow_y, st), c.auto, c.min);
            }
        }
        let dead = &g.dead[1];
        let mut fit = Fit { room: ih.map_or(Room::Open, Room::Px), gap: gy, stretch: stretch(s.align_content), dead, lim: (min_h, max_h) };
        let mut rh = size_tracks(&rows, &rc, &fit);
        let mut total = rh.iter().sum::<f32>() + fit.gaps(0..rh.len());
        let boxh = ih.unwrap_or(total.min(max_h).max(min_h));
        if ih.is_none() && (s.row_gap.has_pct() || g.rows.iter().any(of_grid)) {
            // Parts of a height that comes from the rows themselves are known only now, and change it no more.
            gy = s.row_gap.px(boxh);
            (fit.gap, fit.room) = (gy, Room::Px(boxh));
            rh = size_tracks(&funs(&g.rows, Some(boxh)), &rc, &fit);
            total = rh.iter().sum::<f32>() + fit.gaps(0..rh.len());
        }
        let (cy, rgap) = distribute(toward(s.align_content, false), boxh - total, live(rh.len(), dead).max(1), false);
        let ys = starts(&rh, cy, gy + rgap, dead);
        let mut moved = vec![];
        // The baseline of the grid is one that items of its first row are aligned by, or else that of the first item.
        // The one of its last row is found the same way, from the end.
        let mut first: Option<((u8, usize, usize), f32)> = None;
        let mut last: Option<((u8, usize, usize), f32)> = None;
        let mut reach = Rect::default();
        let end = places.iter().map(|p| p.r + p.rs).max().unwrap_or(0);
        let begin = places.iter().map(|p| p.r).min().unwrap_or(0);
        for ((p, (w, h0, fixed, wide)), shim) in places.iter().zip(widths).zip(shims) {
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
            let fill = st.height.is_auto() && !st.margin[0].is_auto() && !st.margin[2].is_auto() && (al == Align::Stretch || al == Align::Normal && !rep && st.aspect.is_none());
            let mut w = w;
            if fill && !wide && st.width.is_auto() && (rep || st.aspect.is_some()) {
                // As high as the area, it keeps its shape.
                let h = self.clamp_h(k, (ah - m[0] - m[2]).max(0.), Some(ah));
                if let Some(v) = if rep { self.rep_width(k, h, Some(aw), Some(ah)) } else { self.ratio_w(k, h).map(|v| self.clamp_w(k, v, Some(aw))) } {
                    w = v;
                }
            }
            let h = if fill { Some(self.clamp_h(k, (ah - m[0] - m[2]).max(0.), Some(ah))) } else { self.def_h(k, w, Some(ah)) };
            match h {
                Some(h) => self.layout(k, w, Some(h), Some(ah), None),
                None => self.layout(k, w, h0, fixed, None),
            }
            let h = self.b[k as usize].h;
            // Columns go the other way in a grid from right to left.
            let ax = if s.rtl { iw - ax - aw } else { ax };
            let ja = pick(st.justify_self, s.justify_items);
            let dx = within(aw - w - m[1] - m[3], [st.margin[3].is_auto(), st.margin[1].is_auto()], ja, s.rtl, st.rtl);
            let dy = match shim {
                Some((false, d)) => d,
                Some((true, d)) => ah - h - m[0] - m[2] - d,
                None => within(ah - h - m[0] - m[2], [st.margin[0].is_auto(), st.margin[2].is_auto()], al, false, false),
            };
            self.put(k, left + ax + m[3] + dx, top + ay + m[0] + dy);
            if st.position == Position::Relative {
                moved.push((k, aw, ah));
            }
            reach = reach.union(&Rect::new(ax, ay, aw, ah));
            let e = &self.b[k as usize];
            let (own, below) = (shim.map(|s| s.0), p.r + p.rs);
            let rank = (if own == Some(false) && p.r == begin { 0 } else if own == Some(true) && below == begin + 1 { 1 } else { 2 }, p.r, p.c);
            if first.is_none_or(|f| rank < f.0) {
                first = Some((rank, e.base_of(rank.0 == 1) + e.y));
            }
            let rank = (if own == Some(true) && below == end { 2 } else if own == Some(false) && p.r + 1 == end { 1 } else { 0 }, below, p.c + p.cs);
            if last.is_none_or(|f| rank > f.0) {
                last = Some((rank, e.base_of(rank.0 != 1) + e.y));
            }
        }
        for k in self.b[b as usize].kids.clone() {
            if self.is_abs(k) {
                self.put(k, left, top);
            }
        }
        (self.b[b as usize].base, self.b[b as usize].last_base) = (first.map(|f| f.1), last.map(|f| f.1));
        moved.sort_unstable_by_key(|m| m.0);
        let [nc, nr] = g.names;
        let cols = GridAxis { sizes: cw, at: xs, before: g.before[0], own: g.own[0], names: nc };
        let rows = GridAxis { sizes: rh, at: ys, before: g.before[1], own: g.own[1], names: nr };
        self.grids.insert(b, Rc::new(Grid { cols, rows, moved, reach }));
        boxh
    }
}

/// The part of the grid `g` that a box outside the flow says that it wants to be in: left, top, width and height from
/// the inside of the border on. Where it says nothing, or tells of a line that is not there, this is the edge.
pub(super) fn area(boxes: &[LBox], grids: &HashMap<BoxId, Rc<Grid>>, g: BoxId, s: &Style) -> Option<[f32; 4]> {
    let e = &boxes[g as usize];
    let grid = grids.get(&g).filter(|_| e.kind == Kind::Grid)?;
    let gs = &e.style;
    let (w, h) = ((e.w - e.bw[1] - e.bw[3]).max(0.), (e.h - e.bw[0] - e.bw[2]).max(0.));
    let side = |x: &GridAxis, l: &[GLine; 2], col: bool, pad: f32, size: f32| {
        if *l == [GLine::Auto; 2] {
            return (0., size);
        }
        let (a, z) = Names { n: x.own as i32, list: &x.names, areas: &gs.grid_areas, col }.sides(l);
        let n = x.sizes.len();
        let at = |v: Option<i32>| v.map(|v| v + x.before as i32).filter(|v| (0..=n as i32).contains(v)).map(|v| v as usize);
        let end = |i: usize| x.at[i] + x.sizes[i];
        // Lines are as wide as the gutters: an area starts after one and ends before one.
        let a = at(a).map_or(0., |i| pad + if i < n { x.at[i] } else if n > 0 { end(n - 1) } else { 0. });
        let z = at(z).map_or(size, |i| pad + if i > 0 { end(i - 1) } else { x.at.first().copied().unwrap_or(0.) });
        (a, (z - a).max(0.))
    };
    // Columns count from the right in a grid from right to left.
    let (x, aw) = side(&grid.cols, &s.grid_col, true, if gs.rtl { e.pad[1] } else { e.pad[3] }, w);
    let (y, ah) = side(&grid.rows, &s.grid_row, false, e.pad[0], h);
    Some([if gs.rtl { w - x - aw } else { x }, y, aw, ah])
}

pub(super) fn pick(own: Align, container: Align) -> Align {
    if own == Align::Normal { container } else { own }
}
/// `left` and `right` as the start and end of an axis, which runs to the left if `rev` is set.
fn toward(a: Align, rev: bool) -> Align {
    match a {
        Align::Left => if rev { Align::End } else { Align::Start },
        Align::Right => if rev { Align::Start } else { Align::End },
        a => a,
    }
}
/// How far to the right or down a box is in an area with `free` room left. `rev` says that the area starts at the far
/// side, and `turned` that the box itself does. `auto` tells of the margins on both sides.
pub(super) fn within(free: f32, auto: [bool; 2], a: Align, rev: bool, turned: bool) -> f32 {
    // Margins only take what there is.
    match auto {
        _ if free < 0. => {}
        [true, true] => return free / 2.,
        [true, false] => return free,
        [false, true] => return 0.,
        _ => {}
    }
    let far = match a {
        Align::Center | Align::AnchorCenter => return free / 2.,
        Align::SafeCenter if free > 0. => return free / 2.,
        Align::End | Align::FlexEnd | Align::Last => !rev,
        Align::SafeEnd => rev != (free > 0.),
        Align::Left => false,
        Align::Right => true,
        Align::SelfStart => turned,
        Align::SelfEnd => !turned,
        _ => rev,
    };
    if far { free } else { 0. }
}
fn scrolls_in(o: Overflow, s: &Style) -> bool {
    matches!(o, Overflow::Auto | Overflow::Scroll | Overflow::Hidden) || o == Overflow::Visible && s.scrolls()
}
/// The automatic minimum size of an item in the tracks `t`: as small as what is in it, but not if it scrolls or if
/// the tracks have other ways to find their size.
fn least(t: &[Fun], gap: f32, scrolls: bool, edge: f32, content: f32) -> f32 {
    if scrolls || !t.iter().any(|t| t.0 == Sz::Auto) || t.len() > 1 && t.iter().any(|t| matches!(t.1, Sz::Fr(_))) {
        return edge;
    }
    // More than the tracks can grow to would only stick out.
    match t.iter().map(|t| if let Sz::Px(v) = t.1 { Some(v) } else { None }).sum::<Option<f32>>() {
        Some(v) => content.min(v + gap * (t.len() - 1) as f32).max(edge),
        None => content,
    }
}

/// What tracks are sized for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Room {
    Px(f32),
    /// A height that comes from what is inside.
    Open,
    /// To find out the least and the most that the grid asks for.
    Least,
    Most,
}
struct Fit<'a> {
    room: Room,
    gap: f32,
    /// Automatic tracks share what is left.
    stretch: bool,
    dead: &'a [bool],
    /// Limits of a size that is not known yet.
    lim: (f32, f32),
}
impl Fit<'_> {
    fn is_dead(&self, i: usize) -> bool {
        self.dead.get(i).copied().unwrap_or(false)
    }
    /// The gutters between those tracks.
    fn gaps(&self, r: Range<usize>) -> f32 {
        let n = if self.dead.is_empty() { r.len() } else { r.filter(|&i| !self.is_dead(i)).count() };
        self.gap * n.saturating_sub(1) as f32
    }
}

/// The sizes of tracks while they are worked out.
struct Sizer<'a> {
    t: Vec<Fun>,
    fit: &'a Fit<'a>,
    base: Vec<f32>,
    /// How far they may grow, which is infinite for some at first.
    limit: Vec<f32>,
    /// Limits that were infinite a moment ago, and may still grow.
    endless: Vec<bool>,
}
impl Sizer<'_> {
    fn fr(&self, i: usize) -> f32 {
        if let Sz::Fr(f) = self.t[i].1 { f } else { 0. }
    }
    fn is_fr(&self, i: usize) -> bool {
        matches!(self.t[i].1, Sz::Fr(_))
    }
    fn total(&self) -> f32 {
        self.base.iter().sum::<f32>() + self.fit.gaps(0..self.t.len())
    }

    /// Makes tracks large enough for a group of items that cover as many each. `on` picks the tracks that grow by what
    /// they say of their smallest size, or of their largest one if it is the limits that grow; `past` those that go on
    /// beyond their limits.
    fn grow(&mut self, group: &[&Contrib], limits: bool, flexed: bool, want: &dyn Fn(&Self, &Contrib) -> f32, on: fn(Sz) -> bool, past: fn(Sz) -> bool) {
        let mut plan: HashMap<usize, f32> = HashMap::default();
        for c in group {
            let r = c.at..c.at + c.span;
            let set: Vec<usize> = r.clone().filter(|&i| on(if limits { self.t[i].1 } else { self.t[i].0 }) && (!flexed || self.is_fr(i))).collect();
            let size = |i: usize| if limits && self.limit[i].is_finite() { self.limit[i] } else { self.base[i] };
            if set.is_empty() {
                continue;
            }
            let mut room = want(self, c) - self.fit.gaps(r.clone()) - r.map(size).sum::<f32>();
            let mut more = vec![0f32; set.len()];
            if room > 0. && flexed {
                // They share it as they share the room of the grid.
                let sum: f32 = set.iter().map(|&i| self.fr(i)).sum();
                let part = if sum > 0. { room * sum.min(1.) } else { 0. };
                for (m, &i) in more.iter_mut().zip(&set) {
                    *m = (room - part) / set.len() as f32 + if sum > 0. { part * self.fr(i) / sum } else { 0. };
                }
            } else if room > 0. {
                let arg = |i: usize| if let Sz::Fit(v) = self.t[i].1 { (v - size(i)).max(0.) } else { f32::INFINITY };
                let up: Vec<f32> = set.iter().map(|&i| arg(i).min(if !limits { (self.limit[i] - self.base[i]).max(0.) } else if self.endless[i] || self.limit[i].is_infinite() { f32::INFINITY } else { 0. })).collect();
                share(&mut room, &mut more, &up);
                let up: Vec<f32> = set.iter().map(|&i| if past(self.t[i].1) { arg(i) } else { 0. }).collect();
                share(&mut room, &mut more, &up);
                if !limits {
                    share(&mut room, &mut more, &vec![f32::INFINITY; set.len()]);
                }
            }
            for (m, i) in more.into_iter().zip(set) {
                let p = plan.entry(i).or_insert(0.);
                *p = p.max(m);
            }
        }
        for (i, p) in plan {
            if !limits {
                self.base[i] += p;
            } else if self.limit[i].is_infinite() {
                (self.limit[i], self.endless[i]) = (self.base[i] + p, true);
            } else {
                self.limit[i] += p;
            }
        }
    }

    /// Both the sizes and the limits for a group of items that cover several tracks, or flexible ones.
    fn hold(&mut self, group: &[&Contrib], flexed: bool) {
        self.grow(group, false, flexed, &|me, c| me.needs(c), Sz::intrinsic, Sz::intrinsic);
        self.grow(group, false, flexed, &|_, c| c.min, |s| matches!(s, Sz::Min | Sz::Max), Sz::intrinsic);
        if self.fit.room == Room::Most {
            self.grow(group, false, flexed, &|me, c| me.capped(c, c.max), |s| matches!(s, Sz::Auto | Sz::Max), Sz::whole);
        }
        self.grow(group, false, flexed, &|_, c| c.max, |s| s == Sz::Max, Sz::whole);
        for i in group.iter().flat_map(|c| c.at..c.at + c.span) {
            self.limit[i] = self.limit[i].max(self.base[i]);
        }
        if !flexed {
            self.endless.fill(false);
            self.grow(group, true, false, &|_, c| c.min, Sz::intrinsic, Sz::intrinsic);
            self.grow(group, true, false, &|_, c| c.max, Sz::whole, Sz::whole);
        }
    }

    /// Not more than the largest size of the tracks, if they tell one.
    fn capped(&self, c: &Contrib, v: f32) -> f32 {
        let r = c.at..c.at + c.span;
        let most = self.t[r.clone()].iter().map(|t| if let Sz::Px(v) | Sz::Fit(v) = t.1 { Some(v) } else { None }).sum::<Option<f32>>();
        most.map_or(v, |m| v.min(m + self.fit.gaps(r))).max(c.auto)
    }
    /// What an automatic track cannot be smaller than.
    fn needs(&self, c: &Contrib) -> f32 {
        if matches!(self.fit.room, Room::Least | Room::Most) { self.capped(c, c.min) } else { c.auto }
    }

    /// Lets tracks grow up to their limits as long as the grid stays within `a`.
    fn fill(&mut self, a: f32) {
        let mut free = a - self.total();
        let mut more = vec![0f32; self.t.len()];
        let up: Vec<f32> = (0..self.t.len()).map(|i| if self.is_fr(i) { 0. } else { self.limit[i] - self.base[i] }).collect();
        share(&mut free, &mut more, &up);
        self.base.iter_mut().zip(more).for_each(|(b, m)| *b += m);
    }

    /// How large `1fr` is where those tracks fill `a`.
    fn share_of(&self, r: Range<usize>, a: f32) -> f32 {
        let a = a - self.fit.gaps(r.clone());
        let mut stiff: Vec<bool> = r.clone().map(|i| !self.is_fr(i)).collect();
        loop {
            let of = |v: bool| r.clone().zip(&stiff).filter(move |s| *s.1 == v).map(|s| s.0);
            let left = a - of(true).map(|i| self.base[i]).sum::<f32>();
            let size = left.max(0.) / of(false).map(|i| self.fr(i)).sum::<f32>().max(1.);
            // Tracks whose content is wider than their share stop flexing.
            let tight: Vec<usize> = of(false).filter(|&i| self.base[i] > size * self.fr(i) + 0.001).collect();
            if tight.is_empty() {
                return size;
            }
            tight.into_iter().for_each(|i| stiff[i - r.start] = true);
        }
    }
}

/// Gives all the same part of `room`, but none more than `up`.
fn share(room: &mut f32, more: &mut [f32], up: &[f32]) {
    while *room > 0.0005 {
        let open: Vec<usize> = (0..more.len()).filter(|&i| more[i] + 0.0005 < up[i]).collect();
        if open.is_empty() {
            return;
        }
        let each = *room / open.len() as f32;
        let mut full = false;
        for i in open {
            let d = each.min(up[i] - more[i]);
            full |= d < each;
            more[i] += d;
            *room -= d;
        }
        if !full {
            *room = 0.;
        }
    }
}

/// Track sizing (CSS Grid §12), for one axis.
fn size_tracks(t: &[Fun], items: &[Contrib], fit: &Fit) -> Vec<f32> {
    let n = t.len();
    let t: Vec<Fun> = t.iter().enumerate().map(|(i, t)| if fit.is_dead(i) { (Sz::Px(0.), Sz::Px(0.)) } else { *t }).collect();
    let base: Vec<f32> = t.iter().map(|f| if let Sz::Px(v) = f.0 { v } else { 0. }).collect();
    let limit: Vec<f32> = t.iter().zip(&base).map(|(f, b)| if let Sz::Px(v) = f.1 { v.max(*b) } else { f32::INFINITY }).collect();
    let fr: Vec<bool> = t.iter().map(|t| matches!(t.1, Sz::Fr(_))).collect();
    let flexed = |c: &Contrib| fr[c.at..c.at + c.span].contains(&true);
    let mut z = Sizer { t, fit, base, limit, endless: vec![false; n] };
    for c in items.iter().filter(|c| c.span == 1 && !flexed(c)) {
        let i = c.at;
        z.base[i] = z.base[i].max(match z.t[i].0 {
            Sz::Auto => z.needs(c),
            Sz::Min => c.min,
            Sz::Max => c.max,
            _ => 0.,
        });
        let hi = match z.t[i].1 {
            Sz::Min => c.min,
            Sz::Auto | Sz::Max => c.max,
            Sz::Fit(l) => c.max.min(l),
            _ => continue,
        };
        z.limit[i] = if z.limit[i].is_infinite() { hi } else { z.limit[i].max(hi) };
    }
    for i in 0..n {
        z.limit[i] = z.limit[i].max(z.base[i]);
    }
    let mut wide: Vec<&Contrib> = items.iter().filter(|c| c.span > 1 && !flexed(c)).collect();
    wide.sort_by_key(|c| c.span);
    for group in wide.chunk_by(|a, b| a.span == b.span) {
        z.hold(group, false);
    }
    let over: Vec<&Contrib> = items.iter().filter(|c| flexed(c)).collect();
    if !over.is_empty() {
        z.hold(&over, true);
    }
    for i in 0..n {
        if z.limit[i].is_infinite() {
            z.limit[i] = z.base[i];
        }
    }
    match fit.room {
        Room::Px(a) => z.fill(a),
        Room::Least => {}
        Room::Open | Room::Most => {
            let small = z.base.clone();
            z.fill(f32::INFINITY);
            if z.total() > fit.lim.1 {
                z.base = small;
                z.fill(fit.lim.1);
            }
        }
    }
    if (0..n).any(|i| z.fr(i) > 0.) {
        let size = match fit.room {
            Room::Px(a) => z.share_of(0..n, a),
            Room::Least => 0.,
            Room::Open | Room::Most => {
                let own = (0..n).filter(|&i| z.is_fr(i)).map(|i| z.base[i] / z.fr(i).max(1.)).fold(0f32, f32::max);
                let f = items.iter().filter(|c| flexed(c)).map(|c| z.share_of(c.at..c.at + c.span, c.max)).fold(own, f32::max);
                let total = (0..n).map(|i| z.base[i].max(f * z.fr(i))).sum::<f32>() + fit.gaps(0..n);
                if total > fit.lim.1 {
                    z.share_of(0..n, fit.lim.1)
                } else if total < fit.lim.0 {
                    z.share_of(0..n, fit.lim.0)
                } else {
                    f
                }
            }
        };
        (0..n).for_each(|i| z.base[i] = z.base[i].max(size * z.fr(i)));
    }
    let a = match fit.room {
        Room::Px(a) => a,
        Room::Open => fit.lim.0,
        _ => 0.,
    };
    let free = a - z.total();
    if fit.stretch && free > 0. {
        let auto: Vec<usize> = (0..n).filter(|&i| z.t[i].1 == Sz::Auto).collect();
        let add = free / auto.len().max(1) as f32;
        auto.into_iter().for_each(|i| z.base[i] += add);
    }
    z.base
}
