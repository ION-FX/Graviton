//! Animations that a drawing has in its markup: `<animate>`, `<animateTransform>`, `<animateMotion>` and `<set>`. What
//! they make of attributes is kept beside those, as scripts do not see it there: see `Dom::drawn`.
use crate::css::parse::tokenize;
use crate::css::values::{color, Cx, Easing, Rgba};
use crate::dom::{Atom, Dom, NodeId, Ns};
use crate::gfx::path::Path;
use crate::gfx::Mat;
use crate::util::HashMap;
use std::rc::Rc;

/// With more of them on a page, the others stand still.
const MANY: usize = 2000;
/// How many points all the lines may have together that something moves along, and how long the values may be that others are
/// put on top of in one go.
const POINTS: usize = 500_000;
const LONG: usize = 1 << 20;
/// So many starts are worked off at a time, as a page can make them follow each other without an end.
const STARTS: usize = 500;

/// Whether an element of a drawing is an animation.
pub fn is_one(tag: &str) -> bool {
    matches!(tag, "animate" | "animateTransform" | "animateMotion" | "set")
}

/// A moment as it is written, in seconds.
#[derive(Clone, Debug, PartialEq)]
enum When {
    At(f64),
    /// So long after the one with this name starts, or ends.
    Of(Rc<str>, bool, f64),
}
/// `1:30`, `2.5s`, `-300ms` or just `3`.
fn clock(s: &str) -> Option<f64> {
    let s = s.trim();
    let (back, s) = s.strip_prefix('-').map_or((false, s.strip_prefix('+').unwrap_or(s)), |s| (true, s));
    let plain = |s: &str| s.parse::<f64>().ok().filter(|_| s.starts_with(|c: char| c.is_ascii_digit() || c == '.'));
    let s = s.trim();
    let v = if s.contains(':') {
        s.split(':').try_fold(0., |sum, p| Some(sum * 60. + plain(p)?))?
    } else {
        let i = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
        plain(s[..i].trim())? * match &s[i..] { "h" => 3600., "min" => 60., "s" | "" => 1., "ms" => 0.001, _ => return None }
    };
    Some(if back { -v } else { v }).filter(|v| v.is_finite())
}
fn moments(s: &str) -> Vec<When> {
    let one = |m: &str| {
        let m = m.trim();
        let (at, end, len) = match (m.rfind(".begin"), m.rfind(".end")) {
            (Some(i), _) => (i, false, 6),
            (_, Some(i)) => (i, true, 4),
            _ => return clock(m).map(When::At),
        };
        let off = m[at + len..].trim();
        Some(When::Of(m[..at].replace('\\', "").into(), end, if off.is_empty() { 0. } else { clock(off)? }))
    };
    s.split(';').take(100).filter_map(one).collect()
}

/// A value of an attribute, so that one can be turned into another step by step.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    Text(Rc<str>),
    Color(Rgba),
    /// Numbers, and what is before each of them and after the last one.
    Nums(Vec<f32>, Rc<[String]>),
}
impl Val {
    fn of(attr: &str, s: &str) -> Val {
        let s = s.trim();
        if matches!(attr, "fill" | "stroke" | "color" | "stop-color" | "flood-color" | "lighting-color") {
            let c = tokenize(s).first().and_then(|t| color(t, &Cx::plain(0., 0.)));
            return c.map_or_else(|| Val::Text(s.into()), Val::Color);
        }
        if s.contains(['#', '"']) || matches!(attr, "href" | "xlink:href" | "class" | "font-family") {
            return Val::Text(s.into());
        }
        let b = s.as_bytes();
        let (mut nums, mut words, mut word, mut i) = (vec![], vec![], String::new(), 0);
        // In an arc, two of the seven numbers are just 0 or 1 and need no space after them.
        let mut arc = None;
        while i < b.len() {
            let digit = |k: usize| b.get(k).is_some_and(u8::is_ascii_digit);
            let sign = matches!(b[i], b'+' | b'-') as usize;
            let begins = digit(i + sign) || b.get(i + sign) == Some(&b'.') && digit(i + sign + 1);
            // The 2 in `mix2` is a part of a word.
            if !begins || attr != "d" && word.ends_with(|c: char| c.is_alphabetic() || c == '-' || c == '_') && sign == 0 {
                let c = s[i..].chars().next().unwrap_or(' ');
                if c.is_alphabetic() && attr == "d" {
                    arc = c.eq_ignore_ascii_case(&'a').then_some(0);
                }
                word.push(c);
                i += c.len_utf8();
                continue;
            }
            let from = i;
            i += sign;
            if let Some(3 | 4) = arc.map(|n: u32| n % 7) {
                i += 1;
            } else {
                while digit(i) {
                    i += 1;
                }
                if b.get(i) == Some(&b'.') {
                    i += 1;
                    while digit(i) {
                        i += 1;
                    }
                }
                if matches!(b.get(i), Some(b'e' | b'E')) {
                    let sign = matches!(b.get(i + 1), Some(b'+' | b'-')) as usize;
                    if digit(i + 1 + sign) {
                        i += 1 + sign;
                        while digit(i) {
                            i += 1;
                        }
                    }
                }
            }
            arc = arc.map(|n| n + 1);
            nums.push(s[from..i].parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(0.));
            words.push(std::mem::take(&mut word).trim_matches([' ', ',', '\n', '\t', '\r']).to_string());
        }
        if nums.is_empty() {
            return Val::Text(s.into());
        }
        words.push(word.trim().to_string());
        Val::Nums(nums, words.into())
    }
    fn mixes(&self, o: &Val) -> bool {
        match (self, o) {
            (Val::Color(_), Val::Color(_)) => true,
            (Val::Nums(a, x), Val::Nums(b, y)) => a.len() == b.len() && x == y,
            _ => false,
        }
    }
    fn mix(&self, o: &Val, t: f32) -> Val {
        match (self, o) {
            (Val::Color(a), Val::Color(b)) => Val::Color(a.lerp(*b, t)),
            (Val::Nums(a, x), Val::Nums(b, _)) if self.mixes(o) => Val::Nums(a.iter().zip(b).map(|(a, b)| a + (b - a) * t).collect(), x.clone()),
            _ => if t < 0.5 { self } else { o }.clone(),
        }
    }
    /// With `k` times another one on top.
    fn plus(self, o: &Val, k: f32) -> Val {
        match (self, o) {
            (Val::Nums(a, x), Val::Nums(b, y)) if a.len() == b.len() && x == *y => Val::Nums(a.iter().zip(b).map(|(a, b)| a + b * k).collect(), x),
            (Val::Color(a), Val::Color(b)) => {
                let sum = |a: f32, b: f32| (a + b * k).clamp(0., 1.);
                Val::Color(Rgba { r: sum(a.r, b.r), g: sum(a.g, b.g), b: sum(a.b, b.b), a: a.a })
            }
            (v, _) => v,
        }
    }
    fn far(&self, o: &Val) -> f32 {
        match (self, o) {
            (Val::Nums(a, _), Val::Nums(b, _)) => a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt(),
            _ => 0.,
        }
    }
    fn show(&self) -> String {
        match self {
            Val::Text(t) => t.to_string(),
            Val::Color(c) => c.to_css(),
            Val::Nums(n, words) => {
                let mut out = String::new();
                for (i, (v, w)) in n.iter().zip(words.iter()).enumerate() {
                    out += if i > 0 && w.is_empty() { " " } else { w };
                    out += &((*v as f64 * 1e5).round() / 1e5).to_string();
                }
                out + words.last().map_or("", |w| w)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Plain,
    /// What is done to the coordinates.
    Turn(&'static str),
    /// Along a line, and how far it is turned on the way: by an angle, and whether as the line goes.
    Along(Rc<[(f32, f32)]>, f32, bool),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Jumps,
    Even,
    /// As fast all the way.
    Paced,
    Eased,
}

/// An animation, and where it is.
struct Anim {
    n: NodeId,
    id: Option<Rc<str>>,
    src: Vec<(Atom, Rc<str>)>,
    /// What is changed, and the drawing that it is in, as that has the clock.
    to: NodeId,
    root: NodeId,
    attr: Atom,
    kind: Kind,
    begins: Vec<When>,
    ends: Vec<When>,
    /// How long it takes once, and with all rounds.
    dur: f64,
    all: f64,
    /// Whether it can start again: 0 always, 1 when it is over, 2 never.
    again: u8,
    stays: bool,
    sums: bool,
    grows: bool,
    mode: Mode,
    /// It begins with what the attribute has without it.
    open: bool,
    vals: Vec<Val>,
    times: Vec<f32>,
    eases: Vec<Easing>,
    /// When it is to start, and from when to when it runs or ran last, by the clock of the drawing.
    due: Vec<f64>,
    stops: Vec<f64>,
    now: Option<(f64, f64)>,
}

fn list(s: Option<&str>) -> Vec<&str> {
    let mut v: Vec<&str> = s.map_or(vec![], |s| s.split(';').map(str::trim).collect());
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// Lines that things move along, each of them only once: by the element that they are from.
#[derive(Default)]
struct Ways(HashMap<NodeId, Rc<[(f32, f32)]>>, usize);
impl Ways {
    fn of(&mut self, from: NodeId, d: &str) -> Option<Rc<[(f32, f32)]>> {
        if let Some(p) = self.0.get(&from) {
            return Some(p.clone());
        }
        if self.1 > POINTS {
            return None;
        }
        let all: Rc<[(f32, f32)]> = Path::parse(d).flatten(&Mat::ID).into_iter().flat_map(|(mut p, closed)| {
            let first = p.first().copied().filter(|_| closed);
            p.extend(first);
            p
        }).collect();
        self.1 += all.len();
        self.0.insert(from, all.clone());
        Some(all)
    }
}

impl Anim {
    fn of(d: &Dom, n: NodeId, ways: &mut Ways) -> Option<Anim> {
        let get = |k: &str| d.attr(n, k).map(str::trim);
        let tag = d.tag(n);
        let to = match get("href").or(get("xlink:href")) {
            Some(h) => d.by_id(h.strip_prefix('#')?),
            None => d.n(n).parent,
        };
        let (mut root, mut p) = (0, n);
        while p != 0 {
            if d.tag(p) == "svg" {
                root = p;
            }
            p = d.n(p).parent;
        }
        if root == 0 || d.el(to)?.ns != Ns::Svg {
            return None;
        }
        let kind = match tag {
            "animateTransform" => Kind::Turn(["translate", "scale", "rotate", "skewX", "skewY"].into_iter().find(|t| *t == get("type").unwrap_or("translate"))?),
            "animateMotion" => {
                let far = d.children(n).find(|&k| d.tag(k) == "mpath").and_then(|k| d.attr(k, "href").or(d.attr(k, "xlink:href"))).and_then(|h| h.strip_prefix('#')).map(|i| d.by_id(i));
                let way = far.and_then(|f| Some((f, d.attr(f, "d")?))).or(get("path").map(|p| (n, p)));
                let turn = get("rotate").unwrap_or("0");
                let pts = match way {
                    Some((from, w)) => ways.of(from, w)?,
                    None => Rc::default(),
                };
                Kind::Along(pts, match turn { "auto" => 0., "auto-reverse" => 180., v => v.parse().ok().filter(|v: &f32| v.is_finite()).unwrap_or(0.) }, turn.starts_with("auto"))
            }
            _ => Kind::Plain,
        };
        let attr = match kind {
            Kind::Along(..) => "transform",
            _ => get("attributeName").filter(|a| !a.is_empty())?,
        };
        let val = |s: &str| match &kind {
            Kind::Plain => Val::of(attr, s),
            k => {
                let Val::Nums(mut v, _) = Val::of("d", s) else { return Val::Text(s.into()) };
                let (most, rest) = match k {
                    Kind::Turn("rotate") => (3, 0.),
                    Kind::Turn("scale") => (2, v[0]),
                    Kind::Turn("skewX" | "skewY") => (1, 0.),
                    _ => (2, 0.),
                };
                v.resize(most, rest);
                Val::Nums(v, vec![String::new(); most + 1].into())
            }
        };
        let (from, goal, by) = (get("from"), get("to"), get("by"));
        let (mut open, mut sums) = (false, get("additive") == Some("sum"));
        let vals: Vec<Val> = match (get("values"), from, goal, by) {
            _ if tag == "set" => vec![val(goal?)],
            (Some(v), ..) => list(Some(v)).into_iter().map(val).collect(),
            (_, Some(a), Some(b), _) => vec![val(a), val(b)],
            (_, Some(a), None, Some(b)) => vec![val(a), val(a).plus(&val(b), 1.)],
            (_, None, Some(b), _) => {
                open = kind == Kind::Plain;
                let b = val(b);
                if open { vec![b] } else { vec![b.clone().plus(&b, -1.), b] }
            }
            (_, None, None, Some(b)) => {
                sums = true;
                let b = val(b);
                vec![b.clone().plus(&b, -1.), b]
            }
            _ => vec![],
        };
        let along = matches!(&kind, Kind::Along(p, ..) if !p.is_empty());
        if vals.is_empty() && !along {
            return None;
        }
        let numbers = |k: &str| list(get(k)).into_iter().filter_map(|v| v.parse::<f32>().ok()).map(|v| v.clamp(0., 1.)).collect::<Vec<_>>();
        let count = vals.len() + open as usize;
        let times = Some(numbers("keyTimes")).filter(|t| t.len() == count && t.is_sorted() && t.first() == Some(&0.)).unwrap_or_default();
        let ease = |s: &str| {
            let v: Vec<f32> = s.split([' ', ',', '\n', '\t']).filter_map(|v| v.parse().ok()).collect();
            (v.len() == 4 && v.iter().all(|v| (0. ..=1.).contains(v))).then(|| Easing::Bezier(v[0], v[1], v[2], v[3]))
        };
        let eases: Vec<Easing> = list(get("keySplines")).into_iter().filter_map(ease).collect();
        let mode = match get("calcMode") {
            _ if tag == "set" || vals.windows(2).any(|v| !v[0].mixes(&v[1])) => Mode::Jumps,
            Some("discrete") => Mode::Jumps,
            Some("spline") if eases.len() + 1 == count => Mode::Eased,
            Some("paced") => Mode::Paced,
            None if tag == "animateMotion" => Mode::Paced,
            _ => Mode::Even,
        };
        let dur = get("dur").and_then(clock).filter(|d| *d > 0.).unwrap_or(f64::INFINITY);
        let times_over = get("repeatCount").map(|c| if c == "indefinite" { f64::INFINITY } else { c.parse().ok().filter(|c| *c > 0.).unwrap_or(1.) });
        let most = get("repeatDur").map(|c| clock(c).filter(|c| *c > 0.).unwrap_or(f64::INFINITY));
        let all = match (times_over, most) {
            (None, None) => dur,
            (c, m) => c.map_or(f64::INFINITY, |c| c * dur).min(m.unwrap_or(f64::INFINITY)),
        };
        let begins = moments(get("begin").unwrap_or("0"));
        let ends = get("end").map_or(vec![], moments);
        let mut due: Vec<f64> = begins.iter().filter_map(|w| if let When::At(t) = w { Some(*t) } else { None }).collect();
        due.sort_by(f64::total_cmp);
        let stops = ends.iter().filter_map(|w| if let When::At(t) = w { Some(*t) } else { None }).collect();
        Some(Anim {
            n, to, root, kind, begins, ends, dur, all, sums, mode, open, vals, times, eases, due, stops, now: None,
            id: get("id").map(Into::into),
            src: d.el(n)?.attrs.clone(),
            attr: Atom::new(attr),
            again: match get("restart") { Some("whenNotActive") => 1, Some("never") => 2, _ => 0 },
            stays: get("fill") == Some("freeze"),
            grows: get("accumulate") == Some("sum"),
        })
    }

    /// Whether it looks the same as long as it runs.
    fn still(&self) -> bool {
        self.dur.is_infinite() || self.vals.len() + self.open as usize == 1 && !matches!(self.kind, Kind::Along(..))
    }
    /// How far it is through a round, and how many it has behind it.
    fn place(&self, t: f64) -> Option<(f32, f64)> {
        let (from, end) = self.now?;
        let pos = if t < end { t - from } else if self.stays { end - from } else { return None };
        if self.dur.is_infinite() {
            return Some((0., 0.));
        }
        let (n, p) = ((pos / self.dur).floor(), pos % self.dur / self.dur);
        // At the end of a round that is the last one, it is through, and not at the beginning of another.
        Some(if t >= end && p < 1e-9 && n > 0. { (1., n - 1.) } else { (p as f32, n) })
    }
    fn value(&self, p: f32, base: Option<Val>) -> Option<Val> {
        let first = base.filter(|_| self.open);
        let n = self.vals.len() + first.is_some() as usize;
        let at = |i: usize| match &first {
            Some(f) => if i == 0 { f } else { &self.vals[i - 1] },
            None => &self.vals[i],
        };
        if n < 2 {
            return self.vals.first().cloned();
        }
        let jumps = self.mode == Mode::Jumps || !at(0).mixes(at(1));
        let (i, t) = if self.mode == Mode::Paced && !jumps {
            let far: Vec<f32> = (1..n).map(|i| at(i - 1).far(at(i))).collect();
            let mut left = far.iter().sum::<f32>() * p;
            let i = far.iter().position(|f| { let here = left <= *f; left -= if here { 0. } else { *f }; here }).unwrap_or(n - 2);
            (i, if far[i] > 0. { (left / far[i]).min(1.) } else { p })
        } else if !self.times.is_empty() {
            let i = self.times.iter().rposition(|t| *t <= p).unwrap_or(0).min(if jumps { n - 1 } else { n - 2 });
            let z = self.times.get(i + 1).copied().unwrap_or(1.);
            (i, if z > self.times[i] { ((p - self.times[i]) / (z - self.times[i])).min(1.) } else { 1. })
        } else {
            let k = if jumps { n } else { n - 1 };
            let i = ((p * k as f32) as usize).min(k - 1);
            (i, p * k as f32 - i as f32)
        };
        if jumps {
            return Some(at(i).clone());
        }
        Some(at(i).mix(at(i + 1), self.eases.get(i).filter(|_| self.mode == Mode::Eased).map_or(t, |e| e.at(t))))
    }
    /// Where it is on its line, and where that goes.
    fn on_way(pts: &[(f32, f32)], p: f32) -> Option<((f32, f32), f32)> {
        let far = |w: &[(f32, f32)]| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        let mut left = pts.windows(2).map(far).sum::<f32>() * p;
        let mut way = None;
        for w in pts.windows(2) {
            let l = far(w);
            if l > 0. {
                let k = (left / l).min(1.);
                way = Some(((w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k), (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0).to_degrees()));
                if left <= l {
                    break;
                }
                left -= l;
            }
        }
        way.or(pts.first().map(|p| (*p, 0.)))
    }
}

/// The time of a drawing: when it began, and where it stands if it is stopped.
#[derive(Clone, Copy)]
struct Clock {
    from: f64,
    held: Option<f64>,
}
#[derive(Default)]
pub struct Smil {
    list: Vec<Anim>,
    /// All that are on the page, also those that do nothing.
    here: Vec<NodeId>,
    seen: u32,
    clocks: HashMap<NodeId, Clock>,
    /// What properties were like before they were changed, where no attribute says so.
    bases: HashMap<(NodeId, Atom), String>,
    now: f64,
}
/// What a script wants of an animation or of a drawing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ask {
    Time,
    Go(f64),
    Hold(bool),
    Begin(f64),
    End(f64),
    Start,
}

impl Smil {
    /// Takes note of animations that have come, gone or changed.
    pub fn look(&mut self, d: &mut Dom, now: f64) {
        self.now = self.now.max(now);
        if d.smils.is_empty() && self.list.is_empty() {
            return;
        }
        let all = std::mem::take(&mut d.smils);
        let mut all: Vec<NodeId> = all.into_iter().filter(|&n| d.el(n).is_some_and(|e| e.ns == Ns::Svg && is_one(e.tag.as_str()))).collect();
        all.sort_unstable();
        all.dedup();
        let here: Vec<NodeId> = all.iter().copied().filter(|&n| d.connected(n)).take(MANY).collect();
        d.smils = all;
        if self.seen == d.smil_news && here == self.here {
            return;
        }
        self.seen = d.smil_news;
        self.here.clone_from(&here);
        let mut ways = Ways::default();
        let mut old: HashMap<NodeId, Anim> = std::mem::take(&mut self.list).into_iter().map(|a| (a.n, a)).collect();
        for n in here {
            let Some(mut a) = Anim::of(d, n, &mut ways) else { continue };
            if let Some(o) = old.remove(&n).filter(|o| o.src == a.src && (o.to, o.root) == (a.to, a.root)) {
                (a.due, a.stops, a.now) = (o.due, o.stops, o.now);
            } else {
                // It may go by one that has started already.
                let past = self.list.iter().filter_map(|b| Some((b.id.clone()?, b.now?)));
                for (id, (from, end)) in past {
                    a.hear(&id, from, end);
                }
            }
            self.list.push(a);
        }
        self.clocks.retain(|r, _| self.list.iter().any(|a| a.root == *r));
        for a in &self.list {
            self.clocks.entry(a.root).or_insert(Clock { from: self.now, held: None });
        }
    }
    fn time(&self, root: NodeId) -> f64 {
        self.clocks.get(&root).map_or(0., |c| c.held.unwrap_or(self.now - c.from))
    }

    /// Starts what is due, in the order of time.
    fn start(&mut self) {
        for _ in 0..STARTS {
            let next = self.list.iter().enumerate().filter_map(|(i, a)| Some((i, *a.due.first()?)).filter(|n| n.1 <= self.time(a.root)));
            let Some((i, t)) = next.min_by(|a, b| a.1.total_cmp(&b.1)) else { return };
            let a = &mut self.list[i];
            a.due.remove(0);
            let busy = a.now.is_some_and(|n| t < n.1);
            if a.again == 2 && a.now.is_some() || a.again == 1 && busy || a.now.is_some_and(|n| t < n.0) {
                continue;
            }
            let stop = a.stops.iter().copied().filter(|s| *s > t).fold(f64::INFINITY, f64::min);
            let end = (t + a.all).min(stop);
            a.now = Some((t, end));
            if let Some(id) = a.id.clone() {
                let root = a.root;
                self.list.iter_mut().filter(|b| b.root == root).for_each(|b| b.hear(&id, t, end));
            }
        }
    }

    /// How long until something looks different; nothing if that is not to be expected.
    pub fn next(&self, shown: impl Fn(NodeId) -> bool) -> Option<f64> {
        let wait = |a: &Anim| {
            if self.clocks.get(&a.root).is_none_or(|c| c.held.is_some()) || !shown(a.root) {
                return None;
            }
            let t = self.time(a.root);
            let due = a.due.first().map(|d| (d - t).max(0.));
            let run = a.now.filter(|n| t < n.1).map(|n| if a.still() { n.1 - t } else { 0. });
            due.into_iter().chain(run).filter(|w| w.is_finite()).min_by(f64::total_cmp)
        };
        self.list.iter().filter_map(wait).min_by(f64::total_cmp)
    }

    /// Puts everything where it is now. `look` has the value of a property.
    pub fn run(&mut self, d: &mut Dom, now: f64, look: impl Fn(NodeId, &str) -> Option<String>) {
        self.look(d, now);
        if self.list.is_empty() && d.swayed.is_empty() {
            return;
        }
        self.start();
        let mut on: Vec<(f64, usize, f32, f64)> = self.list.iter().enumerate().filter_map(|(i, a)| a.place(self.time(a.root)).map(|(p, n)| (a.now.map_or(0., |n| n.0), i, p, n))).collect();
        on.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut new: Vec<(NodeId, Atom, String)> = vec![];
        let mut ways: Vec<(NodeId, String)> = vec![];
        let mut read = 0;
        for (_, i, p, rounds) in on {
            let a = &self.list[i];
            if let Kind::Along(pts, turn, as_it_goes) = &a.kind {
                let at = match a.value(p, None) {
                    Some(Val::Nums(v, _)) if pts.is_empty() && v.len() == 2 => Some(((v[0], v[1]), 0.)),
                    _ => Anim::on_way(pts, p),
                };
                if let Some(((x, y), way)) = at {
                    ways.retain(|w| w.0 != a.to);
                    ways.push((a.to, format!("translate({x} {y}) rotate({})", turn + if *as_it_goes { way } else { 0. })));
                }
                continue;
            }
            let was = new.iter().position(|v| (v.0, v.1) == (a.to, a.attr));
            let name = a.attr.as_str();
            let fresh = !d.swayed.get(&a.to).is_some_and(|l| l.iter().any(|v| v.0 == a.attr));
            let mut base = || match was {
                Some(i) => Some(new[i].2.clone()),
                None => d.attr(a.to, name).map(str::to_string).or_else(|| {
                    if fresh && !self.bases.contains_key(&(a.to, a.attr)) {
                        if let Some(v) = look(a.to, name) {
                            self.bases.insert((a.to, a.attr), v.strip_suffix("px").unwrap_or(&v).to_string());
                        }
                    }
                    self.bases.get(&(a.to, a.attr)).cloned()
                }),
            };
            let builds = |a: &Anim| a.open || a.sums;
            let from = if builds(a) { base() } else { None };
            // One that comes later needs to know what there was before this one.
            if !builds(a) && fresh && was.is_none() && self.list.iter().any(|b| b.to == a.to && b.attr == a.attr && builds(b)) {
                base();
            }
            read += from.as_ref().map_or(0, |f| f.len());
            if read > LONG {
                break;
            }
            let Some(mut v) = a.value(p, from.as_deref().map(|b| Val::of(name, b))) else { continue };
            if let Some(last) = a.vals.last().filter(|_| a.grows && rounds > 0.) {
                v = v.plus(last, rounds as f32);
            }
            let text = match a.kind {
                Kind::Turn(t) => {
                    let own = format!("{t}({})", v.show());
                    from.filter(|_| a.sums).map_or(own.clone(), |b| format!("{b} {own}"))
                }
                _ => from.filter(|_| a.sums && !a.open).map_or(v.clone(), |b| v.plus(&Val::of(name, &b), 1.)).show(),
            };
            match was {
                Some(i) => new[i].2 = text,
                None => new.push((a.to, a.attr, text)),
            }
        }
        let turn = Atom::new("transform");
        for (n, way) in ways {
            match new.iter_mut().find(|v| (v.0, v.1) == (n, turn)) {
                Some(v) => v.2 = format!("{way} {}", v.2),
                None => new.push((n, turn, format!("{way} {}", d.attr(n, "transform").unwrap_or("")))),
            }
        }
        let gone: Vec<(NodeId, Atom)> = d.swayed.iter().flat_map(|(n, l)| l.iter().map(|v| (*n, v.0))).filter(|k| !new.iter().any(|v| (v.0, v.1) == *k)).collect();
        gone.into_iter().for_each(|(n, a)| d.sway(n, a, None));
        new.into_iter().for_each(|(n, a, v)| d.sway(n, a, Some(v.into())));
        // What is not changed any more may look different the next time.
        self.bases.retain(|(n, a), _| d.swayed.get(n).is_some_and(|l| l.iter().any(|v| v.0 == *a)));
    }

    pub fn ask(&mut self, n: NodeId, what: Ask) -> f64 {
        let root = self.list.iter().find(|a| a.n == n).map_or(n, |a| a.root);
        let t = self.time(root);
        let now = self.now;
        let clock = self.clocks.get_mut(&root);
        let own = self.list.iter_mut().find(|a| a.n == n);
        match what {
            Ask::Time => return t,
            Ask::Start => return own.and_then(|a| a.now).map_or(f64::NAN, |n| n.0),
            Ask::Go(to) => {
                let Some(c) = clock else { return 0. };
                (c.from, c.held) = (now - to, c.held.map(|_| to));
                // Everything begins anew, as what has been may be yet to come.
                for a in self.list.iter_mut().filter(|a| a.root == root) {
                    let at = |l: &[When]| l.iter().filter_map(|w| if let When::At(t) = w { Some(*t) } else { None }).collect::<Vec<_>>();
                    (a.due, a.stops, a.now) = (at(&a.begins), at(&a.ends), None);
                    a.due.sort_by(f64::total_cmp);
                }
            }
            Ask::Hold(on) => {
                if let Some(c) = clock {
                    match (on, c.held) {
                        (true, None) => c.held = Some(t),
                        (false, Some(h)) => (c.from, c.held) = (now - h, None),
                        _ => {}
                    }
                }
            }
            Ask::Begin(after) => {
                if let Some(a) = own {
                    a.put(t + after);
                }
            }
            Ask::End(after) => {
                if let Some(a) = own {
                    a.stop(t + after);
                }
            }
        }
        0.
    }
}
impl Anim {
    fn put(&mut self, t: f64) {
        if self.due.len() < 1000 && t.is_finite() {
            self.due.insert(self.due.partition_point(|d| *d <= t), t);
        }
    }
    fn stop(&mut self, t: f64) {
        if let Some(n) = self.now.as_mut().filter(|n| n.0 <= t) {
            n.1 = n.1.min(t);
        }
        if self.stops.len() < 1000 {
            self.stops.push(t);
        }
    }
    /// The one with this name runs from then to then.
    fn hear(&mut self, id: &str, from: f64, end: f64) {
        let of = |l: &[When]| l.iter().filter_map(|w| match w {
            When::Of(i, at_end, off) if **i == *id => Some(if *at_end { end } else { from } + off).filter(|t| t.is_finite()),
            _ => None,
        }).collect::<Vec<_>>();
        let (begins, ends) = (of(&self.begins), of(&self.ends));
        begins.into_iter().for_each(|t| self.put(t));
        ends.into_iter().for_each(|t| self.stop(t));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(s: &str) -> (Dom, Smil) {
        let mut d = crate::html::parse_document(format!("<!doctype html><svg id=s>{s}</svg>"));
        let mut m = Smil::default();
        m.look(&mut d, 0.);
        (d, m)
    }
    /// What is drawn of an attribute of `#a` at some moments.
    fn at(s: &str, attr: &str, times: &[f64]) -> Vec<String> {
        let (mut d, mut m) = page(s);
        times.iter().map(|t| {
            m.run(&mut d, *t, |_, _| None);
            d.drawn(d.by_id("a"), attr).unwrap_or("-").to_string()
        }).collect()
    }

    #[test]
    fn clocks_and_moments() {
        for (s, v) in [("2s", Some(2.)), ("250ms", Some(0.25)), ("1:30", Some(90.)), ("-1.5", Some(-1.5)), ("+ 2min", Some(120.)), (".5s", Some(0.5)), ("indefinite", None), ("click", None), ("", None), ("1e999", None), ("inf", None)] {
            assert_eq!(clock(s), v, "{s}");
        }
        assert_eq!(moments("0; a.end+.25s ;b-c.begin;x.click"), [When::At(0.), When::Of("a".into(), true, 0.25), When::Of("b-c".into(), false, 0.)]);
    }

    #[test]
    fn values_between() {
        let c = |a: &str| format!("<circle id=a r=5 opacity=.5>{a}</circle>");
        assert_eq!(at(&c("<animate attributeName=r values='0;10' dur=2s repeatCount=indefinite />"), "r", &[0., 1., 1.5, 2., 5.]), ["0", "5", "7.5", "0", "5"]);
        assert_eq!(at(&c("<animate attributeName=r from=2 to=4 dur=1s fill=freeze begin=1s />"), "r", &[0., 1., 1.5, 9.]), ["5", "2", "3", "4"]);
        assert_eq!(at(&c("<animate attributeName=r to=10 dur=1s />"), "r", &[0.5, 2.]), ["7.5", "5"]);
        assert_eq!(at(&c("<animate attributeName=r by=10 dur=1s />"), "r", &[0.5]), ["10"]);
        assert_eq!(at(&c("<set attributeName=r to=9 begin=1s dur=1s />"), "r", &[0., 1., 2.]), ["5", "9", "5"]);
        assert_eq!(at(&c("<animate attributeName=r values='1;2;3;4' dur=4s calcMode=discrete />"), "r", &[0., 1., 2.5, 3.9]), ["1", "2", "3", "4"]);
        assert_eq!(at(&c("<animate attributeName=r values='0;10;0' keyTimes='0;.2;1' dur=10s />"), "r", &[1., 2., 6.]), ["5", "10", "5"]);
        assert_eq!(at(&c("<animate attributeName=r values='0;1;10' calcMode=paced dur=10s />"), "r", &[5.]), ["5"]);
        assert_eq!(at(&c("<animate attributeName=r values='0;10' dur=1s repeatCount=3 accumulate=sum fill=freeze />"), "r", &[1.5, 9.]), ["15", "30"]);
        assert_eq!(at(&c("<animate attributeName=fill values='#000;#fff' dur=2s />"), "fill", &[1.]), ["rgb(128, 128, 128)"]);
        assert_eq!(at(&c("<animate attributeName=visibility values='visible;hidden' dur=2s />"), "visibility", &[0.9, 1.1]), ["visible", "hidden"]);
        assert_eq!(at("<path id=a d='M0 0'><animate attributeName=d values='M0 0a1 1 0 01 4 0;M10 0a1 1 0 01 8 0' dur=2s /></path>", "d", &[1.]), ["M5 0a1 1 0 0 1 6 0"]);
    }

    #[test]
    fn coordinates() {
        let g = |a: &str| format!("<g id=a transform='scale(2)'>{a}</g>");
        assert_eq!(at(&g("<animateTransform attributeName=transform type=rotate values='0 12 12;360 12 12' dur=1s />"), "transform", &[0.25]), ["rotate(90 12 12)"]);
        assert_eq!(at(&g("<animateTransform attributeName=transform type=translate from=0 to='8 4' additive=sum dur=1s />"), "transform", &[0.5]), ["scale(2) translate(4 2)"]);
        assert_eq!(at(&g("<animateMotion path='M0 0H10V10' dur=2s rotate=auto />"), "transform", &[0.5, 1.5]), ["translate(5 0) rotate(0) scale(2)", "translate(10 5) rotate(90) scale(2)"]);
    }

    #[test]
    fn one_after_the_other() {
        let s = "<circle id=a r=1><animate id=x attributeName=r values='2;2' begin='0;y.end+1s' dur=1s /><animate id=y attributeName=r values='3;3' begin=x.end dur=1s /></circle>";
        assert_eq!(at(s, "r", &[0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 30.5]), ["2", "3", "1", "2", "3", "1", "2"]);
        // Nobody is kept waiting by one that follows itself at once.
        let (mut d, mut m) = page("<circle id=a r=1><set id=x attributeName=r to=2 begin='0;x.begin' dur=1s /></circle>");
        m.run(&mut d, 5., |_, _| None);
    }

    #[test]
    fn what_scripts_can_do() {
        let (mut d, mut m) = page("<circle id=a r=1><animate id=x attributeName=r values='0;10' begin=indefinite dur=10s /></circle>");
        let (x, s) = (d.by_id("x"), d.by_id("s"));
        let mut r = |m: &mut Smil, t: f64| {
            m.run(&mut d, t, |_, _| None);
            d.drawn(d.by_id("a"), "r").unwrap().to_string()
        };
        assert_eq!((r(&mut m, 1.), m.next(|_| true)), ("1".into(), None));
        m.ask(x, Ask::Begin(0.));
        assert_eq!((r(&mut m, 2.), m.next(|_| true), m.ask(x, Ask::Start)), ("1".into(), Some(0.), 1.));
        m.ask(s, Ask::Hold(true));
        assert_eq!((r(&mut m, 4.), m.next(|_| true), m.ask(s, Ask::Time)), ("1".into(), None, 2.));
        m.ask(s, Ask::Hold(false));
        assert_eq!(r(&mut m, 6.), "3");
        m.ask(x, Ask::End(0.));
        assert_eq!((r(&mut m, 7.), m.next(|_| false)), ("1".into(), None));
    }

    #[test]
    fn what_changes_meanwhile() {
        // Moved to something else, it leaves alone what it was for.
        let (mut d, mut m) = page("<circle id=a r=1><animate id=x attributeName=r values='2;2' dur=9s /></circle><circle id=b r=1 /><animate href='#c' attributeName=r values='3;3' dur=9s /><circle id=c r=1 />");
        let r = |d: &Dom, n: &str| d.drawn(d.by_id(n), "r").unwrap_or("-").to_string();
        m.run(&mut d, 1., |_, _| None);
        assert_eq!((r(&d, "a"), r(&d, "b"), r(&d, "c")), ("2".into(), "1".into(), "3".into()));
        let (a, b, c, x) = (d.by_id("a"), d.by_id("b"), d.by_id("c"), d.by_id("x"));
        d.append(b, x);
        d.set_attr(a, "id", "c");
        d.detach(c);
        m.run(&mut d, 2., |_, _| None);
        assert_eq!((d.drawn(a, "r"), d.drawn(b, "r"), d.drawn(c, "r")), (Some("3"), Some("2"), Some("1")));

        // What there is without it counts anew every time.
        let (mut d, mut m) = page("<circle id=a><set id=y attributeName=opacity to=.9 dur=1s /><animate id=x attributeName=opacity to=1 begin='y.end;5s' dur=1s /></circle>");
        let mut at = |t: f64, now: &str| {
            m.run(&mut d, t, |_, _| Some(now.into()));
            d.drawn(d.by_id("a"), "opacity").unwrap_or("-").to_string()
        };
        assert_eq!([at(0.5, "0.2"), at(1.5, "0.9"), at(3., "0.2"), at(5.5, "0.8")], ["0.9", "0.6", "-", "0.9"]);
    }

    #[test]
    fn not_too_much() {
        // A line is there only once, and there are not too many points in all of them.
        let many = |s: &str| format!("<path id=p d='M0 0{}'/>{}", "q0 9999 9999 9999".repeat(200), s.repeat(50));
        let (_, m) = page(&many("<g><animateMotion dur=9s><mpath href='#p'/></animateMotion></g>"));
        let line = |a: &Anim| if let Kind::Along(p, ..) = &a.kind { p.clone() } else { Rc::default() };
        assert!(m.list.len() == 50 && m.list.iter().all(|a| line(a).len() > 5000 && Rc::ptr_eq(&line(a), &line(&m.list[0]))));
        let (_, m) = page(&many(&format!("<g><animateMotion dur=9s path='M0 0{}'/></g>", "q0 9999 9999 9999".repeat(200))));
        assert!(m.list.len() < 50 && m.list.iter().map(|a| line(a).len()).sum::<usize>() < POINTS + 20_000);
        // One that does nothing does not keep the others from being known.
        let (mut d, mut m) = page("<circle id=a r=1><animate/><animate attributeName=r values='2;2' dur=9s /></circle>");
        let was = m.list[0].src.as_ptr();
        m.run(&mut d, 1., |_, _| None);
        assert_eq!((m.list.len(), m.list[0].src.as_ptr()), (1, was));
    }
}
