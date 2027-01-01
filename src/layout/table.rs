//! Table layout.
use super::*;

pub(super) struct Cell {
    pub b: BoxId,
    r: usize,
    c: usize,
    rs: usize,
    cs: usize,
}
pub(super) struct Tab {
    rows: Vec<BoxId>,
    /// Which rows are neither in the head nor in the foot.
    body: std::ops::Range<usize>,
    pub cells: Vec<Cell>,
    nc: usize,
    pub caps: Vec<BoxId>,
    /// Column widths from `<col>`.
    cols: Vec<Len>,
    /// With collapsed borders: what each row draws, and what its group draws around it.
    lines: Vec<([f32; 4], [f32; 4])>,
    /// The widest of them at the left and the right.
    side: (f32, f32),
}
impl Tab {
    /// Borders above and below the cells of a row.
    fn above(&self, r: usize) -> f32 {
        self.lines.get(r).map_or(0., |(a, b)| a[0] + b[0])
    }
    fn below(&self, r: usize) -> f32 {
        self.lines.get(r).map_or(0., |(a, b)| a[2] + b[2])
    }
}

impl Lx<'_> {
    pub(super) fn table_grid(&self, b: BoxId) -> Tab {
        let mut t = Tab { rows: vec![], body: 0..0, cells: vec![], nc: 0, caps: vec![], cols: vec![], lines: vec![], side: (0., 0.) };
        let (mut head, mut body, mut foot) = (vec![], vec![], vec![]);
        for &k in &self.b[b as usize].kids {
            let x = &self.b[k as usize];
            match x.kind {
                Kind::Row => body.push(k),
                Kind::RowGroup => match self.d.tag(x.node) {
                    "thead" => head.extend(&x.kids),
                    "tfoot" => foot.extend(&x.kids),
                    _ => body.extend(&x.kids),
                },
                Kind::Caption => t.caps.push(k),
                Kind::Col { span } => {
                    let kids: Vec<(u32, Len)> = x.kids.iter().filter_map(|&c| if let Kind::Col { span } = self.b[c as usize].kind { Some((span, self.b[c as usize].style.width.clone())) } else { None }).collect();
                    let list = if kids.is_empty() { vec![(span, x.style.width.clone())] } else { kids };
                    for (n, w) in list {
                        t.cols.extend((0..n).map(|_| w.clone()));
                    }
                }
                _ => {}
            }
        }
        [&mut head, &mut body, &mut foot].into_iter().for_each(|l| l.retain(|&r| self.b[r as usize].kind == Kind::Row));
        t.body = head.len()..head.len() + body.len();
        t.rows = head.into_iter().chain(body).chain(foot).collect();
        let mut busy: Vec<usize> = vec![];
        for (r, &row) in t.rows.iter().enumerate() {
            let mut c = 0;
            for &k in &self.b[row as usize].kids {
                let Kind::Cell { cols, rows } = self.b[k as usize].kind else { continue };
                while busy.get(c).is_some_and(|b| *b > r) {
                    c += 1;
                }
                let (cs, rs) = (cols as usize, (rows as usize).min(t.rows.len() - r));
                if busy.len() < c + cs {
                    busy.resize(c + cs, 0);
                }
                busy[c..c + cs].fill(r + rs);
                t.cells.push(Cell { b: k, r, c, rs, cs });
                c += cs;
            }
        }
        t.nc = busy.len().max(t.cols.len());
        if self.b[b as usize].style.border_collapse {
            self.row_lines(b, &mut t);
        }
        t
    }

    /// Rows and row groups have borders if they collapse with those of the cells. Where a cell or the
    /// table draws one too, that is enough.
    fn row_lines(&self, b: BoxId, t: &mut Tab) {
        let own = self.b[b as usize].style.border_w;
        let nr = t.rows.len();
        // Whether cells have a border at the four sides of each row.
        let mut has = vec![[false; 4]; nr];
        for c in &t.cells {
            let w = self.b[c.b as usize].style.border_w;
            has[c.r][0] |= w[0] > 0.;
            has[c.r + c.rs - 1][2] |= w[2] > 0.;
            has[c.r][3] |= c.c == 0 && w[3] > 0.;
            has[c.r][1] |= c.c + c.cs == t.nc && w[1] > 0.;
        }
        let up = |r: usize| self.b[t.rows[r] as usize].parent;
        for r in 0..nr {
            let row = self.b[t.rows[r] as usize].style.border_w;
            let group = if up(r) == b { [0.; 4] } else { self.b[up(r) as usize].style.border_w };
            let free = [
                !has[r][0] && if r > 0 { !has[r - 1][2] && t.below(r - 1) == 0. } else { own[0] == 0. },
                !has[r][1] && own[1] == 0.,
                !has[r][2] && (r + 1 < nr || own[2] == 0.),
                !has[r][3] && own[3] == 0.,
            ];
            let edge = [r == 0 || up(r - 1) != up(r), true, r + 1 == nr || up(r + 1) != up(r), true];
            let a: [f32; 4] = std::array::from_fn(|i| if free[i] { row[i] } else { 0. });
            let z: [f32; 4] = std::array::from_fn(|i| if free[i] && edge[i] && a[i] == 0. { group[i] } else { 0. });
            t.side = (t.side.0.max(a[3] + z[3]), t.side.1.max(a[1] + z[1]));
            t.lines.push((a, z));
        }
    }

    /// Whether something in a cell has a height in percent, which refers to that of the cell in the end.
    fn fills(&self, c: BoxId) -> bool {
        self.b[c as usize].kids.iter().any(|&k| !self.is_abs(k) && self.b[k as usize].style.height.has_pct())
    }

    fn spacing(&self, b: BoxId) -> (f32, f32) {
        let s = &self.b[b as usize].style;
        if s.border_collapse { (0., 0.) } else { s.ink.border_spacing }
    }

    /// Resolves cell edges; collapsed borders are drawn once by the earlier cell.
    fn cell_edges(&mut self, b: BoxId, t: &Tab, w: f32) {
        let collapse = self.b[b as usize].style.border_collapse;
        // The last cell so far in each column.
        let mut last: Vec<Option<&Cell>> = vec![None; if collapse { t.nc } else { 0 }];
        for c in &t.cells {
            self.edges(c.b, w);
            if collapse {
                let own = self.b[b as usize].bw;
                let has = |p: Option<&Cell>, row: usize, side: usize| p.is_some_and(|p| p.r + p.rs > row && self.b[p.b as usize].style.border_w[side] > 0.);
                let kill_l = if c.c > 0 { has(last[c.c - 1], c.r, 1) } else { own[3] > 0. };
                let kill_t = if c.r > 0 { has(last[c.c], c.r - 1, 2) || t.below(c.r - 1) > 0. } else { own[0] > 0. };
                last[c.c..c.c + c.cs].fill(Some(c));
                let (kill_r, kill_b) = (c.c + c.cs == t.nc && own[1] > 0., c.r + c.rs == t.rows.len() && own[2] > 0.);
                let x = &mut self.b[c.b as usize];
                for (k, i) in [(kill_t, 0), (kill_r, 1), (kill_b, 2), (kill_l, 3)] {
                    if k {
                        x.bw[i] = 0.;
                    }
                }
            }
        }
    }

    /// Per-column (min, max, specified).
    fn table_cols(&mut self, b: BoxId, t: &Tab) -> Vec<(f32, f32, Option<Len>)> {
        let sp = self.spacing(b).0;
        self.cell_edges(b, t, 0.);
        let mut v: Vec<(f32, f32, Option<Len>)> = (0..t.nc).map(|i| (0., 0., t.cols.get(i).filter(|l| !l.is_auto()).cloned())).collect();
        let mut wide = vec![];
        for c in &t.cells {
            let (mut mn, mut mx) = self.intrinsic(c.b);
            let st = self.b[c.b as usize].style.clone();
            let pb = self.pbw(c.b);
            let mut spec = None;
            // Cells cut their text with a small `max-width`, though they get as wide as the column.
            let hi = self.spec_w(c.b, &st.max_w, None).unwrap_or(f32::MAX);
            (mn, mx) = (mn.min(hi), mx.min(hi));
            if let Some(w) = st.width.resolve(None).filter(|_| !st.width.is_auto()) {
                let w = if st.border_box { w.max(pb) } else { w + pb }.min(hi);
                mx = mx.max(w).min(w.max(mn));
                spec = Some(Len::Px(w.max(mn)));
            } else if st.width.has_pct() {
                spec = Some(st.width.clone());
            }
            if let Some(m) = st.min_w.resolve(None) {
                mn = mn.max(m);
                mx = mx.max(mn);
            }
            if c.cs == 1 {
                let e = &mut v[c.c];
                e.0 = e.0.max(mn);
                e.1 = e.1.max(mx);
                if let Some(s) = spec {
                    e.2 = Some(match (&e.2, s) {
                        (Some(Len::Px(a)), Len::Px(b)) => Len::Px(a.max(b)),
                        (Some(l), Len::Px(_)) if l.has_pct() => l.clone(),
                        (_, s) => s,
                    });
                }
            } else {
                wide.push((c.c, c.cs, mn, mx));
            }
        }
        wide.sort_by_key(|w| w.1);
        for (c, n, mn, mx) in wide {
            let gaps = sp * (n - 1) as f32;
            let r = &mut v[c..c + n];
            let (a, z): (f32, f32) = (r.iter().map(|e| e.0).sum(), r.iter().map(|e| e.1).sum());
            let (da, dz) = ((mn - gaps - a).max(0.), (mx - gaps - z).max(0.));
            for e in r.iter_mut() {
                let k = if z > 0. { e.1 / z } else { 1. / n as f32 };
                e.0 += da * k;
                e.1 += dz * k;
            }
        }
        v.iter_mut().for_each(|e| e.1 = e.1.max(e.0));
        v
    }

    /// With `table-layout: fixed` only `<col>` and the first row count, whatever the cells contain.
    /// Returns whether that is so.
    fn fixed_cols(&self, b: BoxId, t: &Tab, v: &mut [(f32, f32, Option<Len>)]) -> bool {
        let st = &self.b[b as usize].style;
        let fixed = st.table_fixed && !st.width.is_auto();
        for (i, e) in v.iter_mut().enumerate().filter(|_| fixed) {
            if !t.cells.iter().any(|c| c.r == 0 && c.c == i && c.cs == 1) {
                e.2 = t.cols.get(i).filter(|l| !l.is_auto()).cloned();
            }
            e.0 = if let Some(Len::Px(w)) = e.2 { w } else { 0. };
        }
        fixed
    }

    pub(super) fn table_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let t = self.table_grid(b);
        let gaps = if t.nc == 0 { 0. } else { self.spacing(b).0 * (t.nc + 1) as f32 } + t.side.0 + t.side.1;
        let mut v = self.table_cols(b, &t);
        let mut mx = v.iter().map(|c| match &c.2 { Some(Len::Px(w)) => w.max(c.0), _ => c.1 }).sum::<f32>();
        // Columns in percent make the table so wide that all contents fit their shares.
        let (mut part, mut rest) = (0., mx);
        for (_, w, l) in &v {
            if let Some(l) = l.as_ref().filter(|l| l.has_pct()) {
                let k = l.px(1.).min(1. - part).max(0.);
                (part, rest) = (part + k, rest - w);
                if k > 0. {
                    mx = mx.max(w / k);
                }
            }
        }
        if part > 0. && rest > 0.01 {
            mx = mx.max((rest / (1. - part).max(1e-6)).min(1e6));
        }
        mx += gaps;
        self.fixed_cols(b, &t, &mut v);
        let mut mn: f32 = v.iter().map(|c| c.0).sum::<f32>() + gaps;
        for &c in &t.caps {
            mn = mn.max(self.contrib(c).0);
        }
        (mn, mx.max(mn))
    }

    pub(super) fn layout_table(&mut self, b: BoxId, iw: f32, ih: Option<f32>) -> f32 {
        let t = self.table_grid(b);
        let (left, top) = (self.b[b as usize].bw[3] + self.b[b as usize].pad[3], self.b[b as usize].bw[0] + self.b[b as usize].pad[0]);
        let (sx, sy) = self.spacing(b);
        // Groups without rows, and rows without cells, take no space.
        for k in self.b[b as usize].kids.iter().copied().filter(|&k| !matches!(self.b[k as usize].kind, Kind::Caption)).chain(t.rows.iter().copied()).collect::<Vec<_>>() {
            self.clear(k);
            self.b[k as usize].bw = [0.; 4];
        }
        // Captions are outside of the border and the background.
        let full = self.b[b as usize].w;
        let (mut y, mut below) = (0., 0.);
        for &c in &t.caps {
            self.edges(c, full);
            let w = full - self.mw(c);
            self.layout(c, w, None, None, None);
            let x = &self.b[c as usize];
            let (m, h) = (x.m, x.h + x.m[0] + x.m[2]);
            if x.style.caption_bottom {
                below += h;
            } else {
                self.put(c, m[3], y + m[0]);
                y += h;
            }
        }
        // Once the height of the table is known.
        let under = |me: &mut Self, mut y: f32| {
            for &c in &t.caps {
                let x = &me.b[c as usize];
                if x.style.caption_bottom {
                    let (m, h) = (x.m, x.h + x.m[0] + x.m[2]);
                    me.put(c, m[3], y + m[0]);
                    y += h;
                }
            }
        };
        let pbh = self.pbh(b);
        if t.nc == 0 {
            under(self, y + pbh);
            return y + below;
        }
        let avail = (iw - sx * (t.nc + 1) as f32 - t.side.0 - t.side.1).max(0.);
        let mut v = self.table_cols(b, &t);
        if self.fixed_cols(b, &t, &mut v) {
            v.iter_mut().for_each(|e| e.1 = e.0);
        }
        let mut w: Vec<f32> = v.iter().map(|e| match &e.2 { Some(l) => l.px(avail).max(e.0), None => e.0 }).collect();
        let auto: Vec<usize> = (0..t.nc).filter(|&i| v[i].2.is_none()).collect();
        let mut free = avail - w.iter().sum::<f32>();
        if free < 0. {
            // Specified widths give way down to the minimum.
            let slack: f32 = w.iter().zip(&v).map(|(w, e)| w - e.0).sum();
            if slack > 0. {
                let k = (-free / slack).min(1.);
                w.iter_mut().zip(&v).for_each(|(w, e)| *w -= (*w - e.0) * k);
            }
        } else {
            let room: f32 = auto.iter().map(|&i| v[i].1 - v[i].0).sum();
            if room > 0. {
                let k = (free / room).min(1.);
                auto.iter().for_each(|&i| w[i] += (v[i].1 - v[i].0) * k);
                free -= room * k;
            }
            if free > 0.01 {
                let to: Vec<usize> = if auto.is_empty() { (0..t.nc).collect() } else { auto };
                let sum: f32 = to.iter().map(|&i| w[i]).sum();
                to.iter().for_each(|&i| w[i] += if sum > 0. { free * w[i] / sum } else { free / to.len() as f32 });
            }
        }
        let mut xs = vec![sx + t.side.0];
        for c in &w {
            xs.push(xs.last().unwrap() + c + sx);
        }
        self.cell_edges(b, &t, iw);
        let nr = t.rows.len();
        let mut rh = vec![0f32; nr];
        // Rows with a height of their own only grow when there are no others.
        let mut own = vec![false; nr];
        let share = |rh: &mut [f32], own: &[bool], rows: std::ops::Range<usize>, extra: f32| {
            let list = |free: bool| rows.clone().filter(|&r| rh[r] > 0. && !(free && own[r])).collect::<Vec<_>>();
            let mut to = list(true);
            if to.is_empty() {
                to = list(false);
            }
            let sum: f32 = to.iter().map(|&r| rh[r]).sum();
            to.iter().for_each(|&r| rh[r] += extra * rh[r] / sum);
            !to.is_empty()
        };
        for (r, &row) in t.rows.iter().enumerate() {
            if let Some(h) = self.b[row as usize].style.height.resolve(ih) {
                (rh[r], own[r]) = (h, true);
            }
        }
        // Where the first lines are in cells that stand on one line with others of their row, and where the lowest one of each
        // row is. The end of its contents takes the place of a line if there is none.
        let mut line = vec![None; t.cells.len()];
        let mut low: Vec<Option<f32>> = vec![None; nr];
        for (c, line) in t.cells.iter().zip(&mut line) {
            let cw = xs[c.c + c.cs] - sx - xs[c.c];
            if self.fills(c.b) {
                self.measure(c.b, cw, None, None);
            } else {
                self.layout(c.b, cw, None, None, None);
            }
            let e = &self.b[c.b as usize];
            if !matches!(e.style.vertical_align, VAlign::Top | VAlign::Middle | VAlign::Bottom) && (e.h > self.pbh(c.b) || e.inl.is_none() && e.kids.iter().any(|&k| !self.is_abs(k) && self.b[k as usize].style.float == Float::None)) {
                let v = e.base.unwrap_or(e.h - e.bw[2] - e.pad[2]);
                *line = Some(v);
                low[c.r] = Some(low[c.r].map_or(v, |l| l.max(v)));
            }
        }
        let down = |i: usize| line[i].map_or(0., |v| low[t.cells[i].r].map_or(0., |l| l - v));
        let mut order: Vec<(usize, &Cell)> = t.cells.iter().enumerate().collect();
        order.sort_by_key(|c| c.1.rs);
        for (i, c) in order {
            let mut h = self.b[c.b as usize].h + down(i);
            if let Some(s) = { let l = self.b[c.b as usize].style.height.clone(); self.spec_h(c.b, &l, None) } {
                h = h.max(s);
                own[c.r] |= c.rs == 1;
            }
            let have: f32 = rh[c.r..c.r + c.rs].iter().sum::<f32>() + (c.r + 1..c.r + c.rs).map(|r| sy + t.below(r - 1) + t.above(r)).sum::<f32>();
            if h > have && (c.rs == 1 || !share(&mut rh, &own, c.r..c.r + c.rs, h - have)) {
                rh[c.r + c.rs - 1] += h - have;
            }
        }
        // Rows share a taller table's extra height.
        let used: f32 = rh.iter().enumerate().map(|(r, h)| h + t.above(r) + t.below(r)).sum::<f32>() + sy * (nr + 1) as f32 + y + below;
        if let Some(h) = ih.filter(|h| *h > used && nr > 0) {
            let rows = if t.body.is_empty() { 0..nr } else { t.body.clone() };
            if !share(&mut rh, &own, rows.clone(), h - used) {
                let n = rows.len() as f32;
                rh[rows].iter_mut().for_each(|r| *r += (h - used) / n);
            }
        }
        // Where the cells of each row start; borders of rows are around them.
        let mut ys = vec![];
        let mut end = y + sy;
        for (r, h) in rh.iter().enumerate() {
            end += t.above(r);
            ys.push(end);
            end += h + t.below(r) + sy;
        }
        let inner = iw - 2. * sx;
        for (r, &row) in t.rows.iter().enumerate() {
            let (a, z) = t.lines.get(r).copied().unwrap_or_default();
            self.put(row, left + sx, top + ys[r] - a[0]);
            let e = &mut self.b[row as usize];
            (e.w, e.h, e.bw) = (inner, rh[r] + a[0] + a[2], a);
            let up = e.parent;
            if up != b {
                let g = &mut self.b[up as usize].bw;
                *g = std::array::from_fn(|i| g[i].max(z[i]));
            }
        }
        for (i, c) in t.cells.iter().enumerate() {
            let to = c.r + c.rs - 1;
            let h = ys[to] + rh[to] - ys[c.r];
            if self.fills(c.b) {
                self.layout(c.b, xs[c.c + c.cs] - sx - xs[c.c], Some(h), Some(h), None);
            }
            let e = &self.b[c.b as usize];
            let gap = h - e.h;
            let shift = match e.style.vertical_align {
                VAlign::Middle => gap / 2.,
                VAlign::Bottom => gap,
                VAlign::Top => 0.,
                _ => down(i),
            };
            if shift > 0. {
                self.shift_content(c.b, shift);
            }
            let e = &mut self.b[c.b as usize];
            (e.h, e.shift) = (h, shift.max(0.));
            self.grow(c.b);
            let mut x = xs[c.c] - sx;
            if self.b[b as usize].style.rtl {
                x = inner - x - self.b[c.b as usize].w;
            }
            self.put(c.b, x, t.lines.get(c.r).map_or(0., |l| l.0[0]));
        }
        // Row groups wrap their rows, whose offsets become relative to the group.
        for k in self.b[b as usize].kids.clone() {
            if !matches!(self.b[k as usize].kind, Kind::RowGroup) {
                continue;
            }
            let rows = self.b[k as usize].kids.clone();
            let (Some(&f), Some(&l)) = (rows.first(), rows.last()) else { continue };
            let bw = self.b[k as usize].bw;
            let (gx, gy) = (self.b[f as usize].x, self.b[f as usize].y - bw[0]);
            let bottom = self.b[l as usize].y + self.b[l as usize].h + bw[2];
            for r in rows {
                self.nudge(r, -gx, -gy);
            }
            self.put(k, gx, gy);
            let e = &mut self.b[k as usize];
            (e.w, e.h) = (inner, bottom - gy);
        }
        // A row stands on the line of its cells, or else on the lowest end of the contents in it.
        let stand = |me: &Self, r: usize| {
            let ends = t.cells.iter().filter(|c| c.r == r).map(|c| &me.b[c.b as usize]).map(|e| e.h - e.bw[2] - e.pad[2]);
            top + ys[r] + low[r].or_else(|| ends.reduce(f32::max)).unwrap_or(rh[r])
        };
        (self.b[b as usize].base, self.b[b as usize].last_base) = if nr == 0 { (None, None) } else { (Some(stand(self, 0)), Some(stand(self, nr - 1))) };
        under(self, end + pbh);
        end + below
    }
}

/// Heights of the captions above and below a table.
pub fn captions(l: &[LBox], b: BoxId) -> (f32, f32) {
    let caps = l[b as usize].kids.iter().map(|&k| &l[k as usize]).filter(|k| k.kind == Kind::Caption);
    caps.fold((0., 0.), |(a, z), k| {
        let h = k.h + k.m[0] + k.m[2];
        if k.style.caption_bottom { (a, z + h) } else { (a + h, z) }
    })
}
