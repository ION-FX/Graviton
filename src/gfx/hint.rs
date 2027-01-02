//! Moves parts of letters up and down a little so that what is level in them falls on whole pixels. Nothing moves
//! sideways: a letter keeps its width, and a line of text its length.
use super::path::{Path, Poly, Seg};
use super::Mat;
use ttf_parser::{Face, Tag};

/// Where the letters of a font end above and below, in parts of its size and down from the baseline: how far flat ones
/// like `x` reach, and how far round ones like `o`.
#[derive(Clone, Debug, Default)]
pub struct Zones {
    tops: Vec<(f32, f32)>,
    feet: Vec<(f32, f32)>,
    /// How high small letters are.
    x: f32,
    cff: Option<Cff>,
}

/// What a CFF font says about itself. Windows draws them in another way than other fonts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cff {
    /// How wide the strokes are that go up, as a part of the size.
    stroke: f32,
    /// From this size on, in thousands, what is round reaches further than what is flat.
    scale: f32,
    /// Whether letters say what is level in them. If they do not, they stay as they are.
    hints: bool,
}

/// Something level in a letter.
#[derive(Clone, Copy, Debug)]
struct Edge {
    y: f32,
    /// Whether the letter is below it.
    top: bool,
    x: (f32, f32),
}

/// More strokes above each other than this are left as they are, as is what has more level parts than that.
const MOST: usize = 7;
const PARTS: usize = 200;

/// Whether a font is made to be fitted to pixels. Where the system does it with all of them, so do we.
pub fn wanted(f: &Face) -> bool {
    !cfg!(target_os = "macos") && (cfg!(not(windows)) || f.tables().cff.is_some() || f.raw_face().table(Tag::from_bytes(b"fpgm")).is_some_and(|t| t.len() > 32))
}

impl Zones {
    /// `outline` draws a letter with a size of 1000.
    pub fn of(f: &Face, outline: impl Fn(u16) -> Path) -> Zones {
        // The middle one of several letters, as single ones can be odd.
        let end = |letters: &str, top: bool| {
            let mut v: Vec<f32> = letters.chars().filter_map(|c| {
                let b = outline(f.glyph_index(c)?.0).flatten(&Mat::ID).into_iter().flat_map(|p| p.0).map(|p| p.1);
                if top { b.reduce(f32::min) } else { b.reduce(f32::max) }
            }).collect();
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).map(|y| y / 1000.)
        };
        let pair = |flat: &str, round: &str, top: bool| {
            let y = end(flat, top)?;
            let far = end(round, top).unwrap_or(y);
            Some((y, if (far < y) == top && (far - y).abs() < 0.05 { far } else { y }))
        };
        let mut z = Zones {
            tops: [pair("xzvw", "oesc", true), pair("HEZT", "OCS", true), pair("bdhkl", "f", true), pair("17", "089", true)].into_iter().flatten().collect(),
            feet: [pair("xzHEn", "oesO", false), pair("pq", "gjy", false)].into_iter().flatten().collect(),
            x: end("xzvw", true).unwrap_or(0.),
            cff: f.raw_face().table(Tag::from_bytes(b"CFF ")).filter(|_| cfg!(windows)).map(|t| {
                let letters: Vec<u16> = "Hexo".chars().filter_map(|c| f.glyph_index(c)).map(|g| g.0).collect();
                cff(t, &letters).unwrap_or(Cff { stroke: 0.075, scale: 0.04, hints: true })
            }),
        };
        // Two that are almost the same are one.
        for l in [&mut z.tops, &mut z.feet] {
            l.sort_by(|a, b| a.0.total_cmp(&b.0));
            l.dedup_by(|b, a| (b.0 - a.0).abs() < 0.012 && { a.1 = if a.1 < a.0 { a.1.min(b.1) } else { a.1.max(b.1) }; true });
        }
        z
    }

    /// How much higher letters get, so that small ones end with a whole pixel. Rather a little too high than too low:
    /// what is small is hard to read.
    fn grown(&self, size: f32) -> f32 {
        if self.cff.is_some() {
            return 1.;
        }
        let high = -self.x * size;
        let to = (high + 0.625).floor();
        if high > 3. && to > high { to / high } else { 1. }
    }

    /// Where an edge goes that is at the end of letters.
    fn snap(&self, e: &Edge, size: f32, grown: f32) -> Option<f32> {
        let near = 0.008f32.max(0.12 / size);
        let (y, l) = (e.y / size, if e.top { &self.tops } else { &self.feet });
        l.iter().filter(|(flat, round)| y > flat.min(*round) - near && y < flat.max(*round) + near).min_by(|a, b| (a.0 - y).abs().total_cmp(&(b.0 - y).abs())).map(|(flat, _)| {
            let up = self.cff.filter(|_| e.top).map_or(0., |c| (0.6 - 0.6 * size / (1000. * c.scale)).clamp(0., 0.5));
            let at = (flat * size * grown - up).round();
            // What is round reaches further only if that is most of a pixel.
            let past = e.y - flat * size;
            at + if past.abs() > 0.6 { past.round() } else { 0. }
        })
    }
}

/// What is level in an outline that is `size` high.
fn edges(polys: &[Poly], size: f32) -> Vec<Edge> {
    let area = |p: &[(f32, f32)]| (0..p.len()).map(|i| { let (a, b) = (p[i], p[(i + 1) % p.len()]); a.0 * b.1 - b.0 * a.1 }).sum::<f32>();
    let Some(way) = polys.iter().map(|p| area(&p.0)).max_by(|a, b| a.abs().total_cmp(&b.abs())) else { return vec![] };
    let mut out: Vec<Edge> = vec![];
    for (p, _) in polys {
        let n = p.len();
        // In which direction a piece goes that is almost level.
        let level = |i: usize| {
            let (a, b) = (p[i % n], p[(i + 1) % n]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if dx == 0. || dy.abs() > 0.2 * dx.abs() { 0 } else if dx > 0. { 1 } else { -1 }
        };
        let Some(from) = (0..n).find(|&i| level(i) != level(i + n - 1)) else { continue };
        let mut i = from;
        while i < from + n {
            let way_here = level(i);
            let start = i;
            while i < from + n && level(i) == way_here {
                i += 1;
            }
            if way_here == 0 {
                continue;
            }
            let pts: Vec<(f32, f32)> = (start..=i).map(|k| p[k % n]).collect();
            let (a, z) = (pts[0], pts[pts.len() - 1]);
            if (z.0 - a.0).abs() < 0.045 * size {
                continue;
            }
            let (lo, hi) = pts.iter().fold((f32::MAX, f32::MIN), |r, p| (r.0.min(p.1), r.1.max(p.1)));
            let y = if lo < a.1.min(z.1) - 0.001 * size { lo } else if hi > a.1.max(z.1) + 0.001 * size { hi } else {
                // Where it is most level.
                let best = pts.windows(2).max_by(|p, q| { let v = |w: &[(f32, f32)]| (w[1].0 - w[0].0).abs() - 4. * (w[1].1 - w[0].1).abs(); v(p).total_cmp(&v(q)) }).unwrap();
                (best[0].1 + best[1].1) / 2.
            };
            out.push(Edge { y, top: (way_here > 0) == (way > 0.), x: (a.0.min(z.0), a.0.max(z.0)) });
        }
    }
    out.sort_by(|a, b| a.y.total_cmp(&b.y));
    // Pieces of the same height belong together.
    let mut l: Vec<Edge> = vec![];
    for e in out {
        match l.iter_mut().rev().take_while(|o| e.y - o.y < 0.012 * size).find(|o| o.top == e.top) {
            Some(o) => o.x = (o.x.0.min(e.x.0), o.x.1.max(e.x.1)),
            None => l.push(e),
        }
    }
    l
}

/// Fits an outline to pixels that is `size` high.
pub fn fit(p: &mut Path, z: &Zones, size: f32) {
    if let Some(c) = z.cff {
        widen(p, bolder(c.stroke, size));
        if !c.hints {
            return;
        }
    }
    level(p, z, size);
}
fn level(p: &mut Path, z: &Zones, size: f32) {
    let more = (64. / size).max(1.);
    let mut polys = p.flatten(&Mat([more, 0., 0., more, 0., 0.]));
    polys.iter_mut().flat_map(|p| &mut p.0).for_each(|q| *q = (q.0 / more, q.1 / more));
    let l = edges(&polys, size);
    if l.len() > PARTS {
        return;
    }
    // Strokes have an edge above and one below.
    let meets = |a: &Edge, b: &Edge| a.x.1.min(b.x.1) - a.x.0.max(b.x.0) > 0.4 * (a.x.1 - a.x.0).min(b.x.1 - b.x.0);
    let mut strokes: Vec<(usize, usize)> = vec![];
    for (i, t) in l.iter().enumerate().filter(|(_, e)| e.top) {
        let Some((j, f)) = l.iter().enumerate().skip(i + 1).find(|(_, e)| !e.top && meets(t, e)) else { continue };
        let back = l[..j].iter().rposition(|e| e.top && meets(e, f));
        if back == Some(i) && f.y - t.y < 0.28 * size {
            strokes.push((i, j));
        }
    }
    if strokes.len() > MOST {
        return;
    }
    let thick = |h: f32| if z.cff.is_some() { h } else { h.round().max(1.) };
    let grown = z.grown(size);
    // Places with where they go, in order.
    let mut map: Vec<(f32, f32)> = vec![];
    fn add(map: &mut Vec<(f32, f32)>, size: f32, at: &[(f32, f32)]) -> bool {
        let fits = |map: &[(f32, f32)]| at.iter().all(|a| map.iter().all(|m| {
            let (was, is) = (a.0 - m.0, a.1 - m.1);
            // Nothing may change places, and no gap may close.
            was.abs() < 0.004 * size && is.abs() < 0.01 || was * is > 0. && is.abs() > (was.abs() * 0.5).min(0.9)
        }));
        if !fits(map) {
            return false;
        }
        for &a in at {
            let i = map.partition_point(|m| m.0 < a.0);
            map.insert(i, a);
        }
        true
    }
    let mut left = vec![];
    for &(i, j) in &strokes {
        let (t, f) = (l[i], l[j]);
        let h = thick(f.y - t.y);
        let at = match (z.snap(&t, size, grown), z.snap(&f, size, grown)) {
            (Some(a), Some(b)) if b - a >= 1. && z.cff.is_none() => [(t.y, a), (f.y, b)],
            (_, Some(b)) => [(t.y, b - h), (f.y, b)],
            (Some(a), _) => [(t.y, a), (f.y, a + h)],
            _ => {
                left.push((i, j));
                continue;
            }
        };
        add(&mut map, size, &at);
    }
    for (_, e) in l.iter().enumerate().filter(|(k, _)| !strokes.iter().any(|s| s.0 == *k || s.1 == *k)) {
        if let Some(y) = z.snap(e, size, grown) {
            add(&mut map, size, &[(e.y, y)]);
        }
    }
    for (i, j) in left {
        let (t, f) = (l[i], l[j]);
        let h = thick(f.y - t.y);
        let y = moved(&map, (t.y + f.y) / 2.) - h / 2.;
        let mut ways = vec![y.round(), if y.round() > y { y.floor() } else { y.ceil() }];
        if z.cff.is_some() {
            // Either edge will do.
            ways.extend([(y + h).floor() - h, (y + h).ceil() - h]);
            ways.sort_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()));
        }
        let _ = ways.into_iter().any(|y| add(&mut map, size, &[(t.y, y), (f.y, y + h)]));
    }
    if map.is_empty() {
        return;
    }
    let m = |y: &mut f32| *y = moved(&map, *y);
    for s in &mut p.segs {
        match s {
            Seg::Move(_, y) | Seg::Line(_, y) => m(y),
            Seg::Quad(_, b, _, y) => [b, y].into_iter().for_each(m),
            Seg::Cubic(_, b, _, d, _, y) => [b, d, y].into_iter().for_each(m),
            Seg::Close => {}
        }
    }
}

/// How much wider a stroke gets with letters that are `size` high, if it is as wide as this part of it. What Windows does
/// with CFF fonts, as does FreeType if it is told to: thin strokes would be too pale. Found by measuring.
fn bolder(stroke: f32, size: f32) -> f32 {
    const L: [(f32, f32); 4] = [(0.7, 0.5), (1., 0.34), (1.667, 0.325), (2.4, 0.)];
    let w = stroke * size;
    match L.iter().position(|p| w < p.0) {
        Some(0) => L[0].1,
        Some(i) => L[i - 1].1 + (w - L[i - 1].0) / (L[i].0 - L[i - 1].0) * (L[i].1 - L[i - 1].1),
        None => 0.,
    }
}

/// Makes what is inside of an outline wider by `more`, towards the right.
fn widen(p: &mut Path, more: f32) {
    type P = (f32, f32);
    if more <= 0. {
        return;
    }
    // The pieces of each ring: where it begins, its handles and its end.
    let (mut rings, mut ring, mut at, mut start): (Vec<Vec<Vec<P>>>, Vec<Vec<P>>, P, P) = (vec![], vec![], (0., 0.), (0., 0.));
    for s in p.segs.iter().copied().chain([Seg::Move(0., 0.)]) {
        let q: Vec<P> = match s {
            Seg::Move(x, y) => {
                if at != start {
                    ring.push(vec![at, start]);
                }
                rings.extend(Some(std::mem::take(&mut ring)).filter(|r| !r.is_empty()));
                (at, start) = ((x, y), (x, y));
                continue;
            }
            Seg::Line(x, y) => vec![at, (x, y)],
            Seg::Quad(a, b, x, y) => vec![at, (a, b), (x, y)],
            Seg::Cubic(a, b, c, d, x, y) => vec![at, (a, b), (c, d), (x, y)],
            Seg::Close => vec![at, start],
        };
        let end = q[q.len() - 1];
        if q.iter().any(|x| *x != at) {
            ring.push(q);
        }
        at = end;
    }
    let area = |r: &Vec<Vec<P>>| r.iter().flat_map(|q| q.windows(2)).map(|w| w[0].0 * w[1].1 - w[1].0 * w[0].1).sum::<f32>();
    let way = rings.iter().map(area).max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.).signum();
    // How far a piece moves that goes in some direction: those on the right are the ones that go down.
    let off = |a: P, b: P| {
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1) * way);
        let side = if dx > 2. * dy.abs() { 0. } else if dy.abs() > 2. * dx { dy.signum() } else { 0.7 * dy.signum() };
        more / 2. * (1. + side)
    };
    let far = more * 4.;
    p.segs.clear();
    for r in &mut rings {
        for q in r.iter_mut() {
            let n = q.len();
            let first = (1..n).map(|i| q[i]).find(|x| *x != q[0]).unwrap_or(q[0]);
            let last = (0..n - 1).rev().map(|i| q[i]).find(|x| *x != q[n - 1]).unwrap_or(q[n - 1]);
            let (a, b) = (off(q[0], first), off(last, q[n - 1]));
            for (i, x) in q.iter_mut().enumerate() {
                x.0 += if i * 2 < n { a } else { b };
            }
        }
        // Straight pieces that came apart meet again where they would cross.
        let n = r.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (&r[i], &r[j]);
            if i == j || a.len() != 2 || b.len() != 2 || a[1] == b[0] {
                continue;
            }
            let (u, v) = ((a[1].0 - a[0].0, a[1].1 - a[0].1), (b[1].0 - b[0].0, b[1].1 - b[0].1));
            let cross = u.0 * v.1 - u.1 * v.0;
            let t = ((b[0].0 - a[0].0) * v.1 - (b[0].1 - a[0].1) * v.0) / cross;
            let c = (a[0].0 + u.0 * t, a[0].1 + u.1 * t);
            if cross.abs() > 1e-6 && (c.0 - a[1].0).abs() < far && (c.1 - a[1].1).abs() < far {
                (r[i][1], r[j][0]) = (c, c);
            }
        }
        let mut at = r[0][0];
        p.segs.push(Seg::Move(at.0, at.1));
        for q in r.iter() {
            if q[0] != at {
                p.segs.push(Seg::Line(q[0].0, q[0].1));
            }
            p.segs.push(match q[..] {
                [_, a, b, c] => Seg::Cubic(a.0, a.1, b.0, b.1, c.0, c.1),
                [_, a, b] => Seg::Quad(a.0, a.1, b.0, b.1),
                _ => Seg::Line(q[q.len() - 1].0, q[q.len() - 1].1),
            });
            at = q[q.len() - 1];
        }
        p.segs.push(Seg::Close);
    }
}

fn cff(t: &[u8], letters: &[u16]) -> Option<Cff> {
    /// Where the parts of a list are, and where it ends.
    fn list(t: &[u8], at: usize, most: usize) -> Option<(Vec<(usize, usize)>, usize)> {
        let n = u16::from_be_bytes([*t.get(at)?, *t.get(at + 1)?]) as usize;
        if n == 0 {
            return Some((vec![], at + 2));
        }
        let size = *t.get(at + 2)? as usize;
        if !(1..=4).contains(&size) {
            return None;
        }
        let from = at + 3;
        let data = from + (n + 1) * size - 1;
        let place = |i: usize| Some(t.get(from + i * size..from + (i + 1) * size)?.iter().fold(0, |v, b| v << 8 | *b as usize));
        let end = data.checked_add(place(n)?)?;
        let parts = (0..n.min(most)).map(|i| Some((data.checked_add(place(i)?)?, data.checked_add(place(i + 1)?)?))).collect::<Option<Vec<_>>>()?;
        Some((parts, end))
    }
    /// The numbers before an operator.
    fn find(d: &[u8], op: u16) -> Option<Vec<f32>> {
        let (mut v, mut i) = (vec![], 0);
        while let Some(&b) = d.get(i) {
            i += 1;
            let next = |k: usize| d.get(i + k).map(|b| *b as i32);
            match b {
                0..=21 => {
                    let long = b == 12;
                    let o = if long { 0xc00 | next(0)? as u16 } else { b as u16 };
                    i += long as usize;
                    if o == op {
                        return Some(v);
                    }
                    v.clear();
                }
                28 => { v.push((next(0)? << 8 | next(1)?) as i16 as f32); i += 2; }
                29 => { v.push((next(0)? << 24 | next(1)? << 16 | next(2)? << 8 | next(3)?) as f32); i += 4; }
                30 => {
                    // Digits, two in each byte.
                    let mut s = String::new();
                    'all: while let Some(b) = d.get(i) {
                        i += 1;
                        for k in [b >> 4, b & 15] {
                            s.push_str(match k { 0..=9 => &"0123456789"[k as usize..k as usize + 1], 10 => ".", 11 => "E", 12 => "E-", 14 => "-", _ => break 'all });
                        }
                    }
                    v.push(s.parse().ok()?);
                }
                32..=246 => v.push(b as f32 - 139.),
                247..=250 => { v.push(((b as i32 - 247) * 256 + next(0)? + 108) as f32); i += 1; }
                251..=254 => { v.push((-(b as i32 - 251) * 256 - next(0)? - 108) as f32); i += 1; }
                _ => return None,
            }
        }
        None
    }
    let (_, tops) = list(t, *t.get(2)? as usize, 0)?;
    let (tops, names) = list(t, tops, 1)?;
    let mut top = t.get(tops.first()?.0..tops.first()?.1)?;
    let all = find(top, 17)?;
    let em = find(top, 0xc07).and_then(|m| m.first().copied()).filter(|m| *m > 0.).unwrap_or(0.001);
    if let Some(l) = find(top, 0xc24) {
        // One that is made of several fonts.
        let (l, _) = list(t, *l.first()? as usize, 1)?;
        top = t.get(l.first()?.0..l.first()?.1)?;
    }
    let own = find(top, 18)?;
    let (size, at) = (*own.first()? as usize, *own.get(1)? as usize);
    let own = t.get(at..at.checked_add(size)?)?;
    let one = |op: u16| find(own, op).and_then(|v| v.first().copied());
    // The pieces that letters have in common: those of the whole font and those of this part.
    let (_, common) = list(t, names, 0)?;
    let (common, _) = list(t, common, usize::MAX)?;
    let parts = one(19).and_then(|o| list(t, at.checked_add(o as usize)?, usize::MAX)).map_or(vec![], |l| l.0);
    let (all, _) = list(t, *all.first()? as usize, usize::MAX)?;
    /// Whether it says something about strokes before it begins to draw. Nothing if it does neither.
    fn says(t: &[u8], at: &(usize, usize), lists: [&[(usize, usize)]; 2], deep: u32, steps: &mut u32) -> Option<bool> {
        let d = t.get(at.0..at.1)?;
        let (mut i, mut last) = (0, 0i32);
        while let Some(&b) = d.get(i) {
            // Pieces that are made of each other can take for ever.
            *steps = steps.checked_sub(1)?;
            let next = |k: usize| d.get(i + k).map_or(0, |b| *b as i32);
            (last, i) = match b {
                1 | 3 | 18 | 23 => return Some(true),
                28 => ((next(1) << 8 | next(2)) as i16 as i32, i + 3),
                32..=246 => (b as i32 - 139, i + 1),
                247..=250 => ((b as i32 - 247) * 256 + next(1) + 108, i + 2),
                251..=254 => (-(b as i32 - 251) * 256 - next(1) - 108, i + 2),
                255 => (0, i + 5),
                10 | 29 => {
                    let l = lists[(b == 10) as usize];
                    let from = if l.len() < 1240 { 107 } else if l.len() < 33900 { 1131 } else { 32768 };
                    let said = if deep > 0 { says(t, l.get((last + from) as usize)?, lists, deep - 1, steps) } else { None };
                    if said.is_some() {
                        return said;
                    }
                    (0, i + 1)
                }
                11 => return None,
                _ => return Some(false),
            };
        }
        None
    }
    let mut steps = 10_000;
    Some(Cff {
        stroke: one(11).filter(|w| *w > 0. && *w < 1000.).map_or(0.075, |w| w * em),
        scale: one(0xc09).filter(|s| *s > 0.).unwrap_or(0.039625).clamp(0.01, 0.1),
        hints: letters.iter().filter_map(|g| all.get(*g as usize)).any(|g| says(t, g, [&common, &parts], 10, &mut steps) == Some(true)),
    })
}

/// Where a height goes: between two places of the list in proportion, and outside of them like the last one.
fn moved(map: &[(f32, f32)], y: f32) -> f32 {
    let i = map.partition_point(|m| m.0 <= y);
    match (i.checked_sub(1).map(|i| map[i]), map.get(i)) {
        (Some(a), Some(b)) if b.0 > a.0 => a.1 + (y - a.0) * (b.1 - a.1) / (b.0 - a.0),
        (Some(a), _) => y + a.1 - a.0,
        (None, Some(b)) => y + b.1 - b.0,
        (None, None) => y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zones(cff: Option<Cff>) -> Zones {
        Zones { tops: vec![(-0.5, -0.512), (-0.7, -0.712)], feet: vec![(0., 0.012)], x: 0.5, cff }
    }
    /// A box with these sides, and another one cut out of it.
    fn ring(a: [f32; 4], b: [f32; 4]) -> Path {
        let quad = |[l, t, r, b]: [f32; 4], back: bool| {
            let mut p = [(l, t), (r, t), (r, b), (l, b)];
            if back {
                p.reverse();
            }
            [Seg::Move(p[0].0, p[0].1), Seg::Line(p[1].0, p[1].1), Seg::Line(p[2].0, p[2].1), Seg::Line(p[3].0, p[3].1), Seg::Close]
        };
        let mut p = Path::default();
        p.segs = quad(a, false).into_iter().chain(quad(b, true)).collect();
        p
    }
    fn heights(p: &Path) -> Vec<f32> {
        let mut v: Vec<f32> = p.flatten(&Mat::ID).iter().flat_map(|p| p.0.iter().map(|q| (q.1 * 1000.).round() / 1000.)).collect();
        v.sort_by(f32::total_cmp);
        v.dedup();
        v
    }

    #[test]
    fn level_parts_fall_on_pixels() {
        // An `o` of straight lines, 15 pixels high: 7.5 of them are above the baseline, and its strokes are 1.2 thick.
        let mut p = ring([1., -7.5, 7., 0.], [2., -6.3, 6., -1.2]);
        fit(&mut p, &zones(None), 15.);
        assert_eq!(heights(&p), [-8., -7., -1., 0.]);
        // What is to the left and right of it stays.
        assert_eq!(p.bounds(), crate::gfx::Rect::new(1., -8., 6., 8.));
        // Without hints, strokes only get wider.
        let mut p = ring([1., -7.5, 7., 0.], [2., -6.3, 6., -1.2]);
        fit(&mut p, &zones(Some(Cff { stroke: 1. / 15., scale: 0.04, hints: false })), 15.);
        assert_eq!(heights(&p), [-7.5, -6.3, -1.2, 0.]);
        assert!((p.bounds().right() - 7.34).abs() < 0.001, "{:?}", p.bounds());
    }

    #[test]
    fn odd_outlines() {
        let mut odd = vec![Path::default(), ring([0.; 4], [0.; 4]), ring([-1e30, -1e30, 1e30, 1e30], [f32::NAN; 4]), ring([0., -1e-20, 1e-20, 0.], [f32::INFINITY; 4])];
        let mut many = Path::default();
        for i in 0..20_000 {
            many.segs.extend(ring([0., i as f32, 9., i as f32 + 0.5], [0.; 4]).segs);
        }
        odd.push(many);
        let mut open = Path::default();
        open.segs = vec![Seg::Close, Seg::Line(3., 4.), Seg::Quad(1., 1., 1., 1.), Seg::Move(2., 2.), Seg::Move(2., 2.), Seg::Close, Seg::Close];
        odd.push(open);
        for p in odd {
            for z in [zones(None), zones(Some(Cff { stroke: 0.05, scale: 0.04, hints: true })), Zones::default()] {
                for size in [0.01, 12., 5000.] {
                    fit(&mut p.clone(), &z, size);
                }
            }
        }
    }

    /// A table with these letters and pieces that they have in common.
    fn table(letters: &[&[u8]], common: &[&[u8]], own: &[u8]) -> Vec<u8> {
        let list = |l: &[&[u8]]| {
            let mut out = (l.len() as u16).to_be_bytes().to_vec();
            if !l.is_empty() {
                out.push(4);
                let mut at = 1u32;
                out.extend(at.to_be_bytes());
                for p in l {
                    at += p.len() as u32;
                    out.extend(at.to_be_bytes());
                }
                l.iter().for_each(|p| out.extend(*p));
            }
            out
        };
        let long = |v: usize| [&[29u8][..], &(v as u32).to_be_bytes()].concat();
        let (name, words, common, letters) = (list(&[b"T"]), list(&[]), list(common), list(letters));
        let top = |at: usize, own_at: usize| list(&[&[long(at), vec![17], long(own.len()), long(own_at), vec![18]].concat()]);
        let at = 4 + name.len() + top(0, 0).len() + words.len() + common.len();
        [vec![1, 0, 4, 4], name, top(at, at + letters.len()), words, common, letters, own.to_vec()].concat()
    }

    #[test]
    fn what_a_cff_font_says() {
        // Strokes that are 80 wide, and a letter that begins with a hint.
        let t = table(&[&[14], &[139, 149, 1, 14]], &[], &[219, 11]);
        let c = cff(&t, &[1]).unwrap();
        assert!((c.stroke - 0.08).abs() < 1e-5 && c.scale == 0.039625 && c.hints, "{c:?}");
        assert_eq!(cff(&t, &[0]).map(|c| c.hints), Some(false));
        // The hint is in a piece that is named by its number less 107.
        let t = table(&[&[32, 29, 14]], &[&[139, 149, 1, 11]], &[219, 11]);
        assert!(cff(&t, &[0]).unwrap().hints);
        // Nothing that is cut off or wrong gets it out of step.
        for i in 0..t.len() {
            cff(&t[..i], &[0, 9]);
            for v in [0, 1, 29, 127, 255] {
                let mut t = t.clone();
                t[i] = v;
                cff(&t, &[0, 9]);
            }
        }
    }
    #[test]
    fn pieces_of_pieces() {
        // Each one has the next one a thousand times.
        let calls: Vec<Vec<u8>> = (0..12u8).map(|i| [33 + i, 29].repeat(1000)).collect();
        let t = table(&[&[32, 29, 14]], &calls.iter().map(|c| &c[..]).collect::<Vec<_>>(), &[219, 11]);
        assert!(!cff(&t, &[0]).unwrap().hints);
    }
}
