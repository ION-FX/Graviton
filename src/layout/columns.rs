//! Columns: everything is laid out in a single long one first, which is then cut into pieces that stand side by side.
use super::block::Bfc;
use super::*;

/// How many columns there may be at most. What comes after them stays in the last one.
pub(super) const MOST: usize = 2000;
const EPS: f32 = 0.01;
/// By how much what holds two things together reaches into each, and less than any of them is high.
const HOLD: f32 = 0.03;
const NEAR: f32 = 0.05;

/// What columns do to a box.
#[derive(Default, Debug, PartialEq)]
pub struct Cut {
    /// The pieces of a box that goes on in other columns, inside of the one around them all, and how much of the box
    /// comes before each.
    pub parts: Vec<(Rect, f32)>,
    /// The height of all of them together.
    pub h: f32,
    /// For the one with the columns: middle, top and height of the lines between them.
    pub rules: Vec<(f32, f32, f32)>,
}

/// A place in the long column, and where it ends up.
#[derive(Clone, Copy, Debug)]
struct Piece {
    from: f32,
    to: f32,
    dx: f32,
    dy: f32,
    /// The height of the column.
    h: f32,
    /// It goes across all columns.
    over: bool,
}

/// What is in the long column, from above.
#[derive(Default)]
struct Parts {
    /// What had better stay together, and what has to.
    soft: Vec<(f32, f32)>,
    firm: Vec<(f32, f32)>,
    /// Margins between two boxes, which vanish where a column ends.
    gaps: Vec<(f32, f32)>,
    /// Where a new column has to start.
    force: Vec<f32>,
    /// Where boxes end.
    ends: Vec<f32>,
    /// Boxes across all columns, with their margins.
    over: Vec<(f32, f32, BoxId)>,
}

/// Puts ranges in order and joins those that overlap.
fn join(v: &mut Vec<(f32, f32)>) {
    v.retain(|r| r.1 > r.0 + EPS);
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.dedup_by(|r, last| {
        let same = r.0 < last.1 - EPS;
        if same {
            last.1 = last.1.max(r.1);
        }
        same
    });
}
/// The one of the ranges that goes on across `y`.
fn across(v: &[(f32, f32)], y: f32) -> Option<(f32, f32)> {
    v[..v.partition_point(|r| r.0 < y - EPS)].last().copied().filter(|r| r.1 > y + EPS)
}

impl Parts {
    /// Cuts what is between `from` and `to` into columns of height `h`. Also returns by how much they would have to be higher
    /// at least for one of them to hold more.
    fn fill(&self, from: f32, to: f32, h: f32) -> (Vec<(f32, f32)>, f32) {
        let (mut out, mut at, mut lack) = (vec![], from, f32::MAX);
        let h = h.max(1.);
        while out.len() < MOST {
            let end = at + h;
            let next = self.force[self.force.partition_point(|f| *f <= at + EPS)..].first().copied().filter(|f| *f <= end + EPS && *f < to - EPS);
            let (cut, next) = if let Some(f) = next {
                (f, f)
            } else if end + NEAR >= to {
                out.push((at, to));
                return (out, lack);
            } else {
                let mut cut = end;
                if let Some(u) = across(&self.soft, end) {
                    lack = lack.min(u.1 - end);
                    cut = u.0;
                    if cut <= at + EPS {
                        cut = match across(&self.firm, end) {
                            None => end,
                            // Nothing can be done about what is higher than a column.
                            Some(u) if u.0 <= at + EPS => u.1,
                            Some(u) => u.0,
                        };
                    }
                }
                let gap = self.gaps[..self.gaps.partition_point(|g| g.0 <= cut + EPS)].last().filter(|g| g.1 >= cut - EPS);
                gap.map_or((cut, cut), |g| (cut, g.1))
            };
            if next >= to - EPS {
                out.push((at, to));
                return (out, lack);
            }
            out.push((at, cut));
            at = if next > at { next } else { end.max(at * 1.0001) };
        }
        if let Some(l) = out.last_mut() {
            l.1 = to;
        }
        (out, lack)
    }

    /// The height of `n` columns that hold all from `from` to `to`, up to `most`. The last margin ends at `low`.
    fn balance(&self, from: f32, to: f32, low: f32, n: usize, most: f32) -> f32 {
        let mut runs: Vec<(f32, f32)> = vec![];
        let mut at = from;
        let first = self.force.partition_point(|f| *f <= from + EPS);
        for &f in self.force[first..].iter().take_while(|f| **f < to - EPS) {
            runs.push((f - at, 1.));
            at = f;
        }
        runs.push((low.max(to) - at, 1.));
        for _ in runs.len()..n {
            // The longest one gets another column.
            if let Some(r) = runs.iter_mut().max_by(|a, b| (a.0 / a.1).total_cmp(&(b.0 / b.1))) {
                r.1 += 1.;
            }
        }
        let inside = self.soft[self.soft.partition_point(|u| u.0 < from - EPS)..].iter().take_while(|u| u.0 < to).filter(|u| u.1 <= to + EPS);
        let mut h = runs.iter().map(|r| r.0 / r.1).chain(inside.map(|u| u.1 - u.0)).fold(0., f32::max);
        for i in 0.. {
            if h >= most {
                return most;
            }
            let (cols, lack) = self.fill(from, to, h);
            if cols.len() <= n.max(runs.len()) || h >= low - from {
                break;
            }
            let rest = (to - cols[n.min(cols.len() - 1)].0) / n as f32;
            // Many steps are only needed for a great many things of all sizes.
            h += if lack < f32::MAX { lack } else { rest }.max(0.02).max(h * 0.001 * (i - 60).max(0) as f32);
        }
        h
    }
}

/// Where the top of something ends up, or its bottom.
fn place(map: &[Piece], y: f32, end: bool) -> usize {
    map.partition_point(|p| if end { p.from < y - NEAR } else { p.from <= y + NEAR }).saturating_sub(1)
}

impl Lx<'_> {
    /// Whether it goes across all columns around it.
    pub(super) fn goes_across(&self, b: BoxId) -> bool {
        self.over.is_some() && !self.is_abs(b) && self.b[b as usize].style.crosses() && !self.is_float(b) && !matches!(self.b[b as usize].kind, Kind::Text(_) | Kind::Br | Kind::Inline)
    }

    /// Lays out the contents of `b` in `n` columns, and returns their height.
    pub(super) fn layout_columns(&mut self, b: BoxId, iw: f32, ih: Option<f32>, ph: Option<f32>, n: usize) -> f32 {
        let s = self.b[b as usize].style.clone();
        let (left, top) = (self.b[b as usize].bw[3] + self.b[b as usize].pad[3], self.b[b as usize].bw[0] + self.b[b as usize].pad[0]);
        let gap = s.col_gap.resolve(Some(iw)).unwrap_or(s.font_size);
        let cw = ((iw - gap * (n - 1) as f32) / n as f32).max(0.);
        let was = self.over.replace(iw);
        let mut own = Bfc::default();
        let c = if self.b[b as usize].inl.is_some() { self.layout_inline(b, cw, ph, &mut own, 0., 0.) } else { self.layout_blocks(b, cw, ih, &mut own, 0., 0.) };
        let low = top + c.max(own.bottom());
        let mut p = Parts::default();
        self.parts(b, 0., true, &mut p);
        self.over = was;
        for v in [&mut p.soft, &mut p.firm, &mut p.gaps] {
            join(v);
        }
        p.ends.sort_by(f32::total_cmp);
        p.force.sort_by(f32::total_cmp);
        p.force.dedup();
        p.over.sort_by(|a, b| a.0.total_cmp(&b.0));

        let fill = s.kept("column-fill").is_some_and(|f| &**f == "auto");
        let most = ih.or_else(|| self.spec_h(b, &s.max_h, None).map(|h| h - self.pbh(b))).map(|h| h.max(0.)).or(fill.then_some(f32::MAX));
        // With a height of its own, the first columns are filled up.
        self.b[b as usize].pct |= fill;
        let rule = s.kept("column-rule-style").is_some_and(|r| !matches!(&**r, "none" | "hidden"));
        let (mut map, mut rules): (Vec<Piece>, _) = (vec![], vec![]);
        let (mut y, mut from) = (top, top);
        let free = most == Some(f32::MAX);
        for (a, z, k) in p.over.iter().copied().chain([(low, low, 0)]) {
            // Margins at the end do not count, if it can end at all.
            let to = if free { a } else { p.ends[..p.ends.partition_point(|e| *e <= a + EPS)].last().copied().unwrap_or(from).clamp(from, a.max(from)) };
            if to > from + EPS {
                let room = most.map(|m| (top + m - y).max(0.));
                let h = match room {
                    Some(_) if free => to - from,
                    Some(r) if fill => r,
                    _ => p.balance(from, to, a, n, room.unwrap_or(f32::MAX)),
                };
                let cols = p.fill(from, to, h).0;
                for (i, c) in cols.iter().enumerate() {
                    let dx = i as f32 * (cw + gap);
                    map.push(Piece { from: c.0, to: c.1, dx: if s.rtl { iw - cw - dx } else { dx }, dy: y - c.0, h, over: false });
                    if rule && i > 0 {
                        rules.push((left + if s.rtl { iw - dx + gap / 2. } else { dx - gap / 2. }, y, h));
                    }
                }
                // Without a limit, the end of what is in them may be all there is.
                y += if fill && ih.is_none() { cols.iter().map(|c| c.1 - c.0).fold(0., f32::max) } else { h };
            }
            if k != 0 {
                map.push(Piece { from: a, to: z, dx: 0., dy: y - a, h: z - a, over: true });
                y += z - a;
            }
            from = z;
        }
        if !map.is_empty() {
            self.fold(b, (0., 0.), (0., 0.), (b, left), &map);
        }
        if !rules.is_empty() {
            self.cuts.insert(b, Rc::new(Cut { rules, ..Cut::default() }));
        }
        y - top
    }

    /// Whether columns leave it in one piece.
    fn whole_in_columns(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        let s = &x.style;
        !matches!(x.kind, Kind::Block | Kind::Flex | Kind::Grid) || x.shrink || x.vcenter || x.fieldset || s.scrolls() || s.display == Display::WebkitBox
            || s.columns != (None, Len::Auto) || s.held() != 0
    }

    /// Whether columns may end inside of `b`. What is in it then matters to what comes after it, whatever its size.
    pub(super) fn in_columns(&self, mut b: BoxId) -> bool {
        while b != 0 && !self.is_abs(b) && !self.whole_in_columns(b) {
            b = self.b[b as usize].parent;
            if self.b[b as usize].style.columns != (None, Len::Auto) {
                return true;
            }
        }
        false
    }

    /// Collects what is in `b`, whose border box starts at `y`. `free` tells whether something in it can go across all columns.
    fn parts(&self, b: BoxId, y: f32, free: bool, p: &mut Parts) {
        let x = &self.b[b as usize];
        if let Some(i) = &x.inl {
            let count = |n: &str| x.style.kept(n).and_then(|v| v.parse::<usize>().ok()).unwrap_or(2).clamp(1, 10_000);
            let (head, tail, n) = (count("orphans"), count("widows"), i.lines.len());
            let at = |l: &Line| (y + l.y, y + l.y + l.h);
            p.firm.extend(i.lines.iter().map(at));
            p.ends.extend(i.lines.iter().map(|l| at(l).1));
            if n < head + tail {
                p.soft.extend(i.lines.first().zip(i.lines.last()).map(|(a, z)| (at(a).0, at(z).1)));
            } else {
                p.soft.push((at(&i.lines[0]).0, at(&i.lines[head - 1]).1));
                p.soft.extend(i.lines[head..n - tail].iter().map(at));
                p.soft.push((at(&i.lines[n - tail]).0, at(&i.lines[n - 1]).1));
            }
            for t in &i.items {
                if let Item::Float(k) = *t {
                    self.part(k, y, false, p);
                }
            }
        } else if matches!(x.kind, Kind::Flex | Kind::Grid) {
            let mut rows: Vec<(f32, f32)> = x.kids.iter().filter(|&&k| !self.is_abs(k)).map(|&k| (y + self.b[k as usize].fy, y + self.b[k as usize].fy + self.b[k as usize].h)).collect();
            join(&mut rows);
            p.gaps.extend(rows.windows(2).map(|w| (w[0].1, w[1].0)));
            p.ends.extend(rows.iter().map(|r| r.1));
            p.firm.extend(&rows);
            p.soft.extend(&rows);
        } else {
            let mut last: Option<BoxId> = None;
            let mut start = y + x.bw[0] + x.pad[0];
            for &k in x.kids.iter().filter(|&&k| !self.is_abs(k)) {
                let e = &self.b[k as usize];
                if free && self.goes_across(k) {
                    p.over.push((y + e.fy - e.m[0], y + e.fy + e.h + e.m[2], k));
                    (last, start) = (None, y + e.fy + e.h + e.m[2]);
                    continue;
                }
                if !self.is_float(k) {
                    let says = |k: BoxId, n: &str, v: &str| self.b[k as usize].style.kept(n).is_some_and(|b| &**b == v);
                    if let Some(l) = last {
                        let end = y + self.b[l as usize].fy + self.b[l as usize].h;
                        p.gaps.push((end, y + e.fy));
                        if says(k, "break-before", "column") || says(l, "break-after", "column") {
                            p.force.push(y + e.fy);
                        } else if ["avoid", "avoid-column"].iter().any(|v| says(k, "break-before", v) || says(l, "break-after", v)) {
                            p.soft.push((end - HOLD, y + e.fy + HOLD));
                        }
                    } else if y + e.fy > start {
                        // A margin at the top belongs to what comes first.
                        p.soft.push((start, y + e.fy + HOLD));
                    }
                    last = Some(k);
                }
                self.part(k, y, free && !self.is_bfc(k), p);
            }
        }
    }
    fn part(&self, k: BoxId, y: f32, free: bool, p: &mut Parts) {
        let x = &self.b[k as usize];
        let (a, z) = (y + x.fy, y + x.fy + x.h);
        p.ends.push(z);
        if self.whole_in_columns(k) {
            p.firm.push((a, z));
            p.soft.push((a, z));
            return;
        }
        if x.style.kept("break-inside").is_some_and(|v| matches!(&**v, "avoid" | "avoid-column")) {
            p.soft.push((a, z));
        }
        let first = p.soft.len();
        self.parts(k, a, free, p);
        // What is at the edge of a box stays with what is next to it.
        let (up, down) = (x.bw[0] + x.pad[0], x.bw[2] + x.pad[2]);
        let inner = p.soft[first..].iter().fold((f32::MAX, f32::MIN), |a, u| (a.0.min(u.0), a.1.max(u.1)));
        if inner.0 < inner.1 {
            if up > 0. && inner.0 > a {
                p.soft.push((a, inner.0 + HOLD));
            }
            if down > 0. && x.style.height.is_auto() && inner.1 < z {
                p.soft.push((inner.1 - HOLD, z));
            }
        } else {
            p.soft.extend([(a, a + up), (z - down, z)]);
        }
    }

    /// Moves what is in `b` to its columns. `was` is the place of `b` in the long column, `now` the one that it has got.
    /// Returns whether anything is not where it was inside of `b`.
    fn fold(&mut self, b: BoxId, was: (f32, f32), now: (f32, f32), (top, left): (BoxId, f32), map: &[Piece]) -> bool {
        let mut moved = false;
        let away = |p: &Piece| (was.0 - now.0 + p.dx, was.1 - now.1 + p.dy);
        let kids = match self.b[b as usize].inl.take() {
            None => self.b[b as usize].kids.clone(),
            Some(mut i) => {
                let mut atoms = vec![];
                for l in &mut i.lines {
                    let (dx, dy) = away(&map[place(map, was.1 + l.y, false)]);
                    if dx == 0. && dy == 0. {
                        continue;
                    }
                    moved = true;
                    (l.x, l.y, l.base) = (l.x + dx, l.y + dy, l.base + dy);
                    for f in &mut l.frags {
                        (f.x, f.y) = (f.x + dx, f.y + dy);
                        match &mut f.k {
                            FragKind::Text { base, .. } => *base += dy,
                            FragKind::Atom => atoms.push((f.b, dx, dy)),
                            FragKind::Box { .. } => {}
                        }
                    }
                }
                i.rects.set(None);
                let kids = i.items.iter().filter_map(|t| if let Item::Float(k) | Item::Abs(k) = *t { Some(k) } else { None }).collect();
                let (base, last) = (i.lines.first().map(|l| l.base), i.lines.last().map(|l| l.base));
                if moved {
                    (self.b[b as usize].base, self.b[b as usize].last_base) = (base, last);
                    for (k, dx, dy) in atoms {
                        self.nudge(k, dx, dy);
                    }
                    self.bound_lines(b, &i.lines);
                }
                self.b[b as usize].inl = Some(i);
                kids
            }
        };
        for k in kids {
            let e = &self.b[k as usize];
            if matches!(e.kind, Kind::Text(_) | Kind::Br) {
                continue;
            }
            let (x, y, w, h) = (was.0 + e.fx, was.1 + e.fy, e.w, e.h);
            let edge = self.b[b as usize].bw[3] + self.b[b as usize].pad[3];
            let (mut i, j) = (place(map, y, false), place(map, y + h, true));
            if self.is_abs(k) {
                // It stands after what comes before it, unless it is the first in its box.
                i = place(map, y, true).max(if b == top { 0 } else { place(map, was.1, false) });
            }
            let whole = self.is_abs(k) || self.whole_in_columns(k);
            if whole || i >= j || map[i].over && e.style.crosses() {
                let p = map[i];
                // What goes across starts where the first column does, whatever is around it.
                let x0 = if p.over { x - was.0 - edge + left } else { x };
                let to = (x0 + p.dx - now.0, y + p.dy - now.1);
                if (to.0 - e.fx).abs() > 1e-4 || (to.1 - e.fy).abs() > 1e-4 {
                    self.put(k, to.0, to.1);
                    moved = true;
                }
                if !whole && !p.over && self.fold(k, (x, y), (x + p.dx, y + p.dy), (top, left), map) {
                    self.b[k as usize].cache = None;
                    self.grow(k);
                    moved = true;
                }
                continue;
            }
            // It goes on in other columns.
            let (mut parts, mut all, mut before): (Vec<(Rect, f32)>, _, f32) = (vec![], None::<Rect>, 0.);
            for (m, p) in map.iter().enumerate().take(j + 1).skip(i).filter(|p| !p.1.over) {
                let a = if m == i { y } else { p.from };
                let z = if m == j { y + h } else { p.from + p.h.max(p.to - p.from) };
                let r = Rect::new(x + p.dx, a + p.dy, w, (z - a).max(0.));
                all = Some(all.map_or(r, |o| Layout::union(&[o, r])));
                parts.push((r, before));
                before += r.h;
            }
            // Perhaps there is nothing in it but what goes across.
            let u = all.unwrap_or(Rect::new(x, y + map[i].dy, w, 0.));
            parts.iter_mut().for_each(|p| p.0 = p.0.shift(-u.x, -u.y));
            let at = (u.x, u.y);
            self.put(k, at.0 - now.0, at.1 - now.1);
            let c = &mut self.b[k as usize];
            (c.w, c.h, c.cache) = (u.w, u.h, None);
            for v in [&mut c.base, &mut c.last_base].into_iter().flatten() {
                *v += y + map[place(map, y + *v - EPS * 2., false)].dy - at.1;
            }
            self.cuts.insert(k, Rc::new(Cut { parts, h: before, rules: vec![] }));
            self.fold(k, (x, y), at, (top, left), map);
            self.grow(k);
            moved = true;
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(n: usize, h: f32) -> Parts {
        let v: Vec<_> = (0..n).map(|i| (i as f32 * h, (i + 1) as f32 * h)).collect();
        Parts { soft: v.clone(), firm: v, ..Parts::default() }
    }
    #[test]
    fn columns_of_lines() {
        let p = lines(10, 18.);
        let h = p.balance(0., 180., 180., 3, f32::MAX);
        assert_eq!((h, p.fill(0., 180., h).0), (72., vec![(0., 72.), (72., 144.), (144., 180.)]));
        // Less room than needed makes more columns, and no room at all comes to an end, too.
        assert_eq!((p.balance(0., 180., 180., 3, 40.), p.fill(0., 180., 40.).0.len(), p.fill(0., 180., 0.).0.len()), (40., 5, 10));
        // The same where nothing is in the way.
        let p = Parts::default();
        assert_eq!((p.balance(0., 120., 120., 3, f32::MAX), p.fill(0., 1e7, 1.).0.len()), (40., MOST));
        // Only what is in between counts.
        let p = Parts { force: vec![10., 50.], soft: vec![(0., 40.), (60., 72.), (80., 200.)], ..Parts::default() };
        assert_eq!(p.balance(50., 75., 75., 5, f32::MAX), 12.);
    }
    #[test]
    fn margins_and_breaks() {
        let p = Parts { soft: vec![(0., 28.), (38., 56.)], gaps: vec![(28., 38.)], ..lines(0, 0.) };
        let h = p.balance(0., 56., 66., 3, f32::MAX);
        assert_eq!((h, p.fill(0., 56., h).0), (28., vec![(0., 28.), (38., 56.)]));
        let p = Parts { soft: vec![(0., 18.), (26., 44.), (52., 70.)], gaps: vec![(18., 26.), (44., 52.)], force: vec![26.], ..lines(0, 0.) };
        let h = p.balance(0., 70., 78., 3, f32::MAX);
        assert_eq!((h, p.fill(0., 70., h).0), (26., vec![(0., 26.), (26., 52.), (52., 70.)]));
    }
}
