//! Vector paths: construction, flattening, stroking and SVG path data.
use super::damage::{floats, mix};
use super::{Mat, Rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub segs: Vec<Seg>,
    pub cur: (f32, f32),
    start: (f32, f32),
}

/// Flattened polyline and whether it is closed.
pub type Poly = (Vec<(f32, f32)>, bool);

const K: f32 = 0.552_284_8;

impl Path {
    pub fn new() -> Path {
        Path::default()
    }
    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }
    pub fn len(&self) -> usize {
        self.segs.len()
    }
    /// Tells paths apart.
    pub fn key(&self) -> u64 {
        self.segs.iter().fold(self.segs.len() as u64, |h, s| match *s {
            Seg::Move(x, y) => floats(mix(h, 1), &[x, y]),
            Seg::Line(x, y) => floats(mix(h, 2), &[x, y]),
            Seg::Quad(a, b, x, y) => floats(mix(h, 3), &[a, b, x, y]),
            Seg::Cubic(a, b, c, d, x, y) => floats(mix(h, 4), &[a, b, c, d, x, y]),
            Seg::Close => mix(h, 5),
        })
    }
    pub fn bounds(&self) -> Rect {
        let mut r: Option<(f32, f32, f32, f32)> = None;
        for (x, y) in self.flatten(&Mat::ID).into_iter().flat_map(|p| p.0) {
            r = Some(r.map_or((x, y, x, y), |r| (r.0.min(x), r.1.min(y), r.2.max(x), r.3.max(y))));
        }
        r.map_or(Rect::default(), |r| Rect::new(r.0, r.1, r.2 - r.0, r.3 - r.1))
    }
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.segs.push(Seg::Move(x, y));
        (self.cur, self.start) = ((x, y), (x, y));
    }
    pub fn line_to(&mut self, x: f32, y: f32) {
        if self.segs.is_empty() {
            return self.move_to(x, y);
        }
        self.segs.push(Seg::Line(x, y));
        self.cur = (x, y);
    }
    pub fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        if self.segs.is_empty() {
            self.move_to(a, b);
        }
        self.segs.push(Seg::Quad(a, b, x, y));
        self.cur = (x, y);
    }
    pub fn cubic_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        if self.segs.is_empty() {
            self.move_to(a, b);
        }
        self.segs.push(Seg::Cubic(a, b, c, d, x, y));
        self.cur = (x, y);
    }
    pub fn close(&mut self) {
        self.segs.push(Seg::Close);
        self.cur = self.start;
    }
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.move_to(x, y);
        self.line_to(x + w, y);
        self.line_to(x + w, y + h);
        self.line_to(x, y + h);
        self.close();
    }
    /// Rounded rectangle; radii as (rx, ry) for TL, TR, BR, BL.
    pub fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: [(f32, f32); 4]) {
        let (x1, y1) = (x + w, y + h);
        self.move_to(x + r[0].0, y);
        self.line_to(x1 - r[1].0, y);
        let k = 1. - K;
        if r[1].0 > 0. {
            self.cubic_to(x1 - r[1].0 * k, y, x1, y + r[1].1 * k, x1, y + r[1].1);
        }
        self.line_to(x1, y1 - r[2].1);
        if r[2].0 > 0. {
            self.cubic_to(x1, y1 - r[2].1 * k, x1 - r[2].0 * k, y1, x1 - r[2].0, y1);
        }
        self.line_to(x + r[3].0, y1);
        if r[3].0 > 0. {
            self.cubic_to(x + r[3].0 * k, y1, x, y1 - r[3].1 * k, x, y1 - r[3].1);
        }
        self.line_to(x, y + r[0].1);
        if r[0].0 > 0. {
            self.cubic_to(x, y + r[0].1 * k, x + r[0].0 * k, y, x + r[0].0, y);
        }
        self.close();
    }
    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        self.rrect(cx - rx, cy - ry, rx * 2., ry * 2., [(rx, ry); 4]);
    }

    /// Canvas-style arc; angles in radians.
    pub fn arc(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, rot: f32, a0: f32, a1: f32, ccw: bool) {
        let tau = std::f32::consts::TAU;
        let mut d = a1 - a0;
        if ccw {
            d = if d <= -tau { -tau } else { -((-d).rem_euclid(tau)) };
        } else {
            d = if d >= tau { tau } else { d.rem_euclid(tau) };
        }
        let n = (d.abs() / (tau / 4.) + 0.999).floor().max(1.) as i32;
        let st = d / n as f32;
        let k = 4. / 3. * (st / 4.).tan();
        let (sr, cr) = rot.sin_cos();
        let map = |x: f32, y: f32| (cx + x * rx * cr - y * ry * sr, cy + x * rx * sr + y * ry * cr);
        for i in 0..n {
            let (s0, c0) = (a0 + st * i as f32).sin_cos();
            let (s1, c1) = (a0 + st * (i + 1) as f32).sin_cos();
            let p0 = map(c0, s0);
            if i == 0 {
                self.line_to(p0.0, p0.1);
            }
            let (p1, p2, p3) = (map(c0 - k * s0, s0 + k * c0), map(c1 + k * s1, s1 - k * c1), map(c1, s1));
            self.cubic_to(p1.0, p1.1, p2.0, p2.1, p3.0, p3.1);
        }
    }

    /// SVG elliptical arc command.
    fn svg_arc(&mut self, mut rx: f32, mut ry: f32, phi: f32, large: bool, sweep: bool, x: f32, y: f32) {
        let (x0, y0) = self.cur;
        (rx, ry) = (rx.abs(), ry.abs());
        if rx == 0. || ry == 0. || (x0 == x && y0 == y) {
            return self.line_to(x, y);
        }
        let phi = phi.to_radians();
        let (s, c) = phi.sin_cos();
        let (dx, dy) = ((x0 - x) / 2., (y0 - y) / 2.);
        let (x1, y1) = (c * dx + s * dy, -s * dx + c * dy);
        let l = (x1 / rx).powi(2) + (y1 / ry).powi(2);
        if l > 1. {
            rx *= l.sqrt();
            ry *= l.sqrt();
        }
        let num = (rx * ry).powi(2) - (rx * y1).powi(2) - (ry * x1).powi(2);
        let k = (num / ((rx * y1).powi(2) + (ry * x1).powi(2))).max(0.).sqrt() * if large == sweep { -1. } else { 1. };
        let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
        let (cx, cy) = (c * cx1 - s * cy1 + (x0 + x) / 2., s * cx1 + c * cy1 + (y0 + y) / 2.);
        let a0 = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
        let a1 = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
        self.arc(cx, cy, rx, ry, phi, a0, a1, !sweep);
        self.cur = (x, y);
    }

    pub fn transform(&self, m: &Mat) -> Path {
        let f = |x: f32, y: f32| m.apply(x, y);
        let segs = self
            .segs
            .iter()
            .map(|s| match *s {
                Seg::Move(x, y) => {
                    let p = f(x, y);
                    Seg::Move(p.0, p.1)
                }
                Seg::Line(x, y) => {
                    let p = f(x, y);
                    Seg::Line(p.0, p.1)
                }
                Seg::Quad(a, b, x, y) => {
                    let (p, q) = (f(a, b), f(x, y));
                    Seg::Quad(p.0, p.1, q.0, q.1)
                }
                Seg::Cubic(a, b, c, d, x, y) => {
                    let (p, q, r) = (f(a, b), f(c, d), f(x, y));
                    Seg::Cubic(p.0, p.1, q.0, q.1, r.0, r.1)
                }
                Seg::Close => Seg::Close,
            })
            .collect();
        Path { segs, cur: f(self.cur.0, self.cur.1), start: f(self.start.0, self.start.1) }
    }

    pub fn extend(&mut self, o: &Path) {
        self.segs.extend_from_slice(&o.segs);
        (self.cur, self.start) = (o.cur, o.start);
    }

    /// Converts to polylines in the coordinate space of `m`, within 0.1 px (Wang's bound).
    /// Continues the current subpath with `o`, whose first move becomes a line.
    pub fn append_open(&mut self, o: &Path) {
        for (i, s) in o.segs.iter().enumerate() {
            match *s {
                Seg::Move(x, y) if i == 0 && !self.segs.is_empty() => self.line_to(x, y),
                s => self.segs.push(s),
            }
        }
        self.cur = o.cur;
    }
    /// Whether the filled path has (x, y) inside.
    pub fn covers(&self, x: f32, y: f32) -> bool {
        let mut w = 0;
        for (q, _) in self.flatten(&Mat::ID) {
            for i in 0..q.len() {
                let (a, b) = (q[i], q[(i + 1) % q.len()]);
                if (a.1 <= y) != (b.1 <= y) && x < a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0) {
                    w += if b.1 > a.1 { 1 } else { -1 };
                }
            }
        }
        w != 0
    }
    pub fn flatten(&self, m: &Mat) -> Vec<Poly> {
        self.flatten_for(m, 0.)
    }
    /// The same for a line that reaches `wide` to both sides: its edge goes a longer way around a curve than the middle does.
    fn flatten_for(&self, m: &Mat, wide: f32) -> Vec<Poly> {
        let fine = (wide * 1.25).sqrt();
        // For a great many curves, the middle has to do.
        let many = self.segs.len() > 20_000;
        // Into how many pieces a step is broken in which the direction changes from one to the other.
        let pieces = |u: (f32, f32), v: (f32, f32)| if wide > 0. && !many { ((u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1).abs() * fine).ceil().clamp(1., 32.) as i32 } else { 1 };
        let mut out: Vec<Poly> = vec![];
        let mut cur: Vec<(f32, f32)> = vec![];
        let mut start = (0., 0.);
        let mut last = (0., 0.);
        for s in &self.segs {
            match *s {
                Seg::Move(x, y) => {
                    if cur.len() > 1 {
                        out.push((std::mem::take(&mut cur), false));
                    }
                    cur.clear();
                    last = m.apply(x, y);
                    start = last;
                    cur.push(last);
                }
                Seg::Close => {
                    if !cur.is_empty() {
                        out.push((std::mem::take(&mut cur), true));
                    }
                    last = start;
                }
                _ => {
                    if cur.is_empty() {
                        cur.push(last);
                    }
                    match *s {
                        Seg::Line(x, y) => cur.push(m.apply(x, y)),
                        Seg::Quad(a, b, x, y) => {
                            let (c, e) = (m.apply(a, b), m.apply(x, y));
                            let dd = (last.0 - 2. * c.0 + e.0).hypot(last.1 - 2. * c.1 + e.1);
                            let n = (dd * 2.5).sqrt().ceil().clamp(1., 64.) as i32;
                            let to = |t: f32| {
                                let u = 1. - t;
                                (u * (c.0 - last.0) + t * (e.0 - c.0), u * (c.1 - last.1) + t * (e.1 - c.1))
                            };
                            for i in 1..=n {
                                let k = pieces(to((i - 1) as f32 / n as f32), to(i as f32 / n as f32));
                                for j in 1..=k {
                                    let t = ((i - 1) * k + j) as f32 / (n * k) as f32;
                                    let u = 1. - t;
                                    cur.push((u * u * last.0 + 2. * u * t * c.0 + t * t * e.0, u * u * last.1 + 2. * u * t * c.1 + t * t * e.1));
                                }
                            }
                        }
                        Seg::Cubic(a, b, c, d, x, y) => {
                            let (p, q, e) = (m.apply(a, b), m.apply(c, d), m.apply(x, y));
                            let d1 = (last.0 - 2. * p.0 + q.0).hypot(last.1 - 2. * p.1 + q.1);
                            let d2 = (p.0 - 2. * q.0 + e.0).hypot(p.1 - 2. * q.1 + e.1);
                            let n = (d1.max(d2) * 7.5).sqrt().ceil().clamp(1., 96.) as i32;
                            let to = |t: f32| {
                                let u = 1. - t;
                                let (w0, w1, w2) = (u * u, 2. * u * t, t * t);
                                (w0 * (p.0 - last.0) + w1 * (q.0 - p.0) + w2 * (e.0 - q.0), w0 * (p.1 - last.1) + w1 * (q.1 - p.1) + w2 * (e.1 - q.1))
                            };
                            for i in 1..=n {
                                let k = pieces(to((i - 1) as f32 / n as f32), to(i as f32 / n as f32));
                                for j in 1..=k {
                                    let t = ((i - 1) * k + j) as f32 / (n * k) as f32;
                                    let u = 1. - t;
                                    let (w0, w1, w2, w3) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
                                    cur.push((w0 * last.0 + w1 * p.0 + w2 * q.0 + w3 * e.0, w0 * last.1 + w1 * p.1 + w2 * q.1 + w3 * e.1));
                                }
                            }
                        }
                        _ => {}
                    }
                    last = *cur.last().unwrap();
                }
            }
        }
        if cur.len() > 1 {
            out.push((cur, false));
        }
        out
    }

    /// The points between the segments with the directions in degrees in which they are reached and left.
    pub fn corners(&self) -> Vec<(f32, f32, f32, f32)> {
        let mut out: Vec<(f32, f32, f32, f32)> = vec![];
        let (mut at, mut start) = ((0., 0.), 0);
        for s in &self.segs {
            let (first, last, to) = match *s {
                Seg::Move(x, y) => {
                    start = out.len();
                    out.push((x, y, 0., 0.));
                    at = (x, y);
                    continue;
                }
                Seg::Line(x, y) => ((x, y), at, (x, y)),
                Seg::Quad(a, b, x, y) => ((a, b), (a, b), (x, y)),
                Seg::Cubic(a, b, c, d, x, y) => (if (a, b) == at { (c, d) } else { (a, b) }, if (c, d) == (x, y) { (a, b) } else { (c, d) }, (x, y)),
                Seg::Close => {
                    let p = out.get(start).map_or(at, |p| (p.0, p.1));
                    (p, at, p)
                }
            };
            let turn = |a: (f32, f32), b: (f32, f32)| (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
            let (leave, reach) = (turn(at, first), turn(last, to));
            if let Some(p) = out.last_mut() {
                p.3 = leave;
                if out.len() - 1 == start {
                    out[start].2 = leave;
                }
            }
            out.push((to.0, to.1, reach, reach));
            at = to;
        }
        out
    }

    /// SVG `d` attribute. Stops at the first syntax error, keeping what was parsed.
    pub fn parse(d: &str) -> Path {
        let b = d.as_bytes();
        let mut i = 0;
        let mut p = Path::new();
        let mut cmd = 0u8;
        let mut ctrl: Option<((f32, f32), u8)> = None;
        let sep = |i: &mut usize| {
            while *i < b.len() && (b[*i].is_ascii_whitespace() || b[*i] == b',') {
                *i += 1;
            }
        };
        let num = |i: &mut usize| -> Option<f32> {
            sep(i);
            let st = *i;
            if matches!(b.get(*i), Some(b'+' | b'-')) {
                *i += 1;
            }
            let mut dot = false;
            while let Some(&c) = b.get(*i) {
                if c == b'.' && !dot {
                    dot = true;
                } else if !c.is_ascii_digit() {
                    break;
                }
                *i += 1;
            }
            if matches!(b.get(*i), Some(b'e' | b'E')) && b.get(*i + 1).is_some_and(|c| c.is_ascii_digit() || b"+-".contains(c)) {
                *i += 2;
                while b.get(*i).is_some_and(|c| c.is_ascii_digit()) {
                    *i += 1;
                }
            }
            d.get(st..*i)?.parse().ok()
        };
        let flag = |i: &mut usize| -> Option<bool> {
            sep(i);
            let f = match b.get(*i)? {
                b'0' => false,
                b'1' => true,
                _ => return None,
            };
            *i += 1;
            Some(f)
        };
        loop {
            sep(&mut i);
            let Some(&c) = b.get(i) else { break };
            if c.is_ascii_alphabetic() {
                cmd = c;
                i += 1;
                if matches!(cmd, b'z' | b'Z') && !p.segs.is_empty() {
                    p.close();
                    ctrl = None;
                    continue;
                }
            } else if cmd == 0 || matches!(cmd, b'z' | b'Z') {
                break;
            }
            let rel = cmd.is_ascii_lowercase();
            let (ox, oy) = if rel { p.cur } else { (0., 0.) };
            let mut n = || num(&mut i);
            macro_rules! get {
                () => {
                    match n() {
                        Some(v) => v,
                        None => break,
                    }
                };
            }
            let up = cmd.to_ascii_uppercase();
            if p.segs.is_empty() && up != b'M' {
                break;
            }
            let mut next_ctrl = None;
            match up {
                b'M' => {
                    let (x, y) = (get!() + ox, get!() + oy);
                    p.move_to(x, y);
                    cmd = if rel { b'l' } else { b'L' };
                }
                b'L' => {
                    let (x, y) = (get!() + ox, get!() + oy);
                    p.line_to(x, y);
                }
                b'H' => {
                    let x = get!() + ox;
                    p.line_to(x, p.cur.1);
                }
                b'V' => {
                    let y = get!() + oy;
                    p.line_to(p.cur.0, y);
                }
                b'C' => {
                    let v = [get!() + ox, get!() + oy, get!() + ox, get!() + oy, get!() + ox, get!() + oy];
                    p.cubic_to(v[0], v[1], v[2], v[3], v[4], v[5]);
                    next_ctrl = Some(((v[2], v[3]), b'C'));
                }
                b'S' => {
                    let v = [get!() + ox, get!() + oy, get!() + ox, get!() + oy];
                    let c = p.cur;
                    let r = ctrl.filter(|c| c.1 == b'C').map_or(c, |(q, _)| (2. * c.0 - q.0, 2. * c.1 - q.1));
                    p.cubic_to(r.0, r.1, v[0], v[1], v[2], v[3]);
                    next_ctrl = Some(((v[0], v[1]), b'C'));
                }
                b'Q' => {
                    let v = [get!() + ox, get!() + oy, get!() + ox, get!() + oy];
                    p.quad_to(v[0], v[1], v[2], v[3]);
                    next_ctrl = Some(((v[0], v[1]), b'Q'));
                }
                b'T' => {
                    let (x, y) = (get!() + ox, get!() + oy);
                    let c = p.cur;
                    let r = ctrl.filter(|c| c.1 == b'Q').map_or(c, |(q, _)| (2. * c.0 - q.0, 2. * c.1 - q.1));
                    p.quad_to(r.0, r.1, x, y);
                    next_ctrl = Some((r, b'Q'));
                }
                b'A' => {
                    let (rx, ry, rot) = (get!(), get!(), get!());
                    let (Some(l), Some(s)) = (flag(&mut i), flag(&mut i)) else { break };
                    let (Some(x), Some(y)) = (num(&mut i), num(&mut i)) else { break };
                    p.svg_arc(rx, ry, rot, l, s, x + ox, y + oy);
                }
                _ => break,
            }
            ctrl = next_ctrl;
        }
        p
    }
}

#[derive(Clone, Debug)]
pub struct Stroke {
    pub width: f32,
    /// 0 butt, 1 round, 2 square.
    pub cap: u8,
    /// 0 miter, 1 round, 2 bevel.
    pub join: u8,
    pub miter: f32,
    pub dash: Vec<f32>,
    pub offset: f32,
}
impl Stroke {
    pub fn new(width: f32) -> Stroke {
        Stroke { width, cap: 0, join: 0, miter: 10., dash: vec![], offset: 0. }
    }
}

fn dashes(polys: Vec<Poly>, dash: &[f32], offset: f32) -> Vec<Poly> {
    let total: f32 = dash.iter().sum();
    if total <= 0. || dash.iter().any(|d| *d < 0.) {
        return polys;
    }
    let pat: Vec<f32> = if dash.len() % 2 == 1 { dash.iter().chain(dash).copied().collect() } else { dash.to_vec() };
    let total: f32 = pat.iter().sum();
    let mut out = vec![];
    for (mut pts, closed) in polys {
        if closed {
            pts.push(pts[0]);
        }
        let mut pos = offset.rem_euclid(total);
        let mut k = 0;
        while pos >= pat[k] {
            pos -= pat[k];
            k = (k + 1) % pat.len();
        }
        let mut left = pat[k] - pos;
        let mut cur = if k % 2 == 0 { vec![pts[0]] } else { vec![] };
        let mut budget = 20000;
        for w in pts.windows(2) {
            let (mut a, b) = (w[0], w[1]);
            let mut len = (b.0 - a.0).hypot(b.1 - a.1);
            while len > left && budget > 0 {
                budget -= 1;
                let t = left / len;
                a = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                len -= left;
                if k % 2 == 0 {
                    cur.push(a);
                    out.push((std::mem::take(&mut cur), false));
                } else {
                    cur = vec![a];
                }
                k = (k + 1) % pat.len();
                left = pat[k].max(1e-4);
            }
            left -= len;
            if k % 2 == 0 {
                cur.push(b);
            }
        }
        if cur.len() > 1 {
            out.push((cur, false));
        }
    }
    out
}

/// Outlines a stroke as consistently wound polygons whose union is the stroke,
/// which is exactly what the accumulating rasterizer wants.
pub fn stroke(path: &Path, st: &Stroke, m: &Mat) -> Vec<Poly> {
    // Stroke in user space at a finer flattening, then map to device space.
    let k = m.mean_scale().max(1e-3);
    let up = Mat::scale(k, k);
    let mut polys = path.flatten_for(&up, st.width * k / 2.);
    if !st.dash.is_empty() {
        let d: Vec<f32> = st.dash.iter().map(|d| d * k).collect();
        polys = dashes(polys, &d, st.offset * k);
    }
    let back = m.mul(&Mat::scale(1. / k, 1. / k));
    let flip = back.0[0] * back.0[3] - back.0[1] * back.0[2] < 0.;
    let r = st.width * k / 2.;
    let mut out: Vec<Poly> = vec![];
    let mut emit = |pts: Vec<(f32, f32)>| {
        let area: f32 = (0..pts.len()).map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            a.0 * b.1 - b.0 * a.1
        }).sum();
        let mut p: Vec<(f32, f32)> = pts.into_iter().map(|p| back.apply(p.0, p.1)).collect();
        if (area < 0.) != flip {
            p.reverse();
        }
        out.push((p, true));
    };
    let circle = |c: (f32, f32)| -> Vec<(f32, f32)> {
        let n = (r.sqrt() * 5.).ceil().clamp(8., 64.) as i32;
        (0..n).map(|i| {
            let (s, co) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            (c.0 + co * r, c.1 + s * r)
        }).collect()
    };
    for (mut pts, closed) in polys {
        pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3);
        if closed && pts.len() > 1 {
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            if (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3 {
                pts.pop();
            }
        }
        if pts.len() < 2 {
            if st.cap == 1 {
                emit(circle(pts[0]));
            } else if st.cap == 2 {
                let (x, y) = pts[0];
                emit(vec![(x - r, y - r), (x + r, y - r), (x + r, y + r), (x - r, y + r)]);
            }
            continue;
        }
        let n = pts.len();
        let segs = if closed { n } else { n - 1 };
        let dir = |i: usize| {
            let (a, b) = (pts[i % n], pts[(i + 1) % n]);
            let l = (b.0 - a.0).hypot(b.1 - a.1).max(1e-6);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        for i in 0..segs {
            let (mut a, mut b) = (pts[i], pts[(i + 1) % n]);
            let d = dir(i);
            if st.cap == 2 && !closed {
                if i == 0 {
                    a = (a.0 - d.0 * r, a.1 - d.1 * r);
                }
                if i == segs - 1 {
                    b = (b.0 + d.0 * r, b.1 + d.1 * r);
                }
            }
            let (nx, ny) = (-d.1 * r, d.0 * r);
            emit(vec![(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]);
        }
        let joints: Vec<usize> = if closed { (0..n).collect() } else { (1..n - 1).collect() };
        for j in joints {
            let (d0, d1) = (dir((j + n - 1) % n), dir(j));
            let cross = d0.0 * d1.1 - d0.1 * d1.0;
            let dot = d0.0 * d1.0 + d0.1 * d1.1;
            if cross.abs() < 1e-3 && dot > 0. {
                continue;
            }
            let p = pts[j];
            if st.join == 1 {
                emit(circle(p));
                continue;
            }
            // Outer side of the turn.
            let s = if cross > 0. { -1. } else { 1. };
            let a = (p.0 - d0.1 * r * s, p.1 + d0.0 * r * s);
            let b = (p.0 - d1.1 * r * s, p.1 + d1.0 * r * s);
            let sin_half = ((1. - dot) / 2.).max(0.).sqrt();
            let cos_half = ((1. + dot) / 2.).max(0.).sqrt();
            if st.join == 0 && cos_half > 1e-3 && 1. / cos_half <= st.miter {
                let t = r * sin_half / cos_half;
                emit(vec![p, a, (a.0 + d0.0 * t, a.1 + d0.1 * t), b]);
            } else {
                emit(vec![p, a, b]);
            }
        }
        if !closed && st.cap == 1 {
            emit(circle(pts[0]));
            emit(circle(pts[n - 1]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn svg_path_data() {
        let p = Path::parse("M15 5l-7 7 7 7");
        assert_eq!(p.segs, vec![Seg::Move(15., 5.), Seg::Line(8., 12.), Seg::Line(15., 19.)]);
        // Compact flags and implicit numbers, as minifiers emit them.
        let p = Path::parse("M20 11a8 8 0 10.6 4");
        assert!((p.cur.0 - 20.6).abs() < 1e-3 && (p.cur.1 - 15.).abs() < 1e-3);
        assert_eq!(Path::parse("M0 0h10v10H0z").segs.len(), 5);
        assert_eq!(Path::parse("M1.5.5-1-2").segs, vec![Seg::Move(1.5, 0.5), Seg::Line(-1., -2.)]);
        assert_eq!(Path::parse("M0 0L10 zzz").segs.len(), 1);
    }
    #[test]
    fn dash_splits() {
        let mut p = Path::new();
        p.move_to(0., 0.);
        p.line_to(10., 0.);
        assert_eq!(dashes(p.flatten(&Mat::ID), &[2., 2.], 0.).len(), 3);
    }
}
