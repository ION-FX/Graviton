//! Typed CSS values: lengths with `calc()`, colors, gradients, easing.
use super::parse::{split_comma, trim, Tok};
use std::rc::Rc;

/// Everything needed to resolve relative units.
/// Measures of a font for the units that go by them, in parts of its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Units {
    /// How wide `0` is.
    pub ch: f32,
    /// How high `x` is.
    pub ex: f32,
    pub cap: f32,
    /// How wide the letters of Chinese are.
    pub ic: f32,
    /// A line: above the letters, below them, and between two.
    pub line: [f32; 3],
}
impl Units {
    /// As long as nobody has asked the font.
    pub const ABOUT: Units = Units { ch: 0.5, ex: 0.5, cap: 0.7, ic: 1., line: [0.9, 0.3, 0.] };
    /// How high a line is for a size.
    pub fn line(&self, size: f32) -> f32 {
        self.line.iter().map(|v| (v * size).round()).sum()
    }
}
#[derive(Clone, Debug)]
pub struct Cx {
    pub em: f32,
    /// What is known of the font, and of the one of the root element with the height of its lines.
    pub font: Units,
    pub root: (Units, f32),
    pub rem: f32,
    pub lh: f32,
    pub vw: f32,
    pub vh: f32,
    /// Width of the closest size container, or of the window.
    pub cqw: f32,
    pub zoom: f32,
    pub color: Rgba,
    pub dark: bool,
    /// Channel keywords while parsing relative colors (`rgb(from red r g b)`).
    pub binds: Vec<(&'static str, f32)>,
}

impl Cx {
    /// Where there is no element to go by, only a window of this size.
    pub const fn plain(vw: f32, vh: f32) -> Cx {
        Cx { em: 16., rem: 16., lh: 19., vw, vh, cqw: vw, zoom: 1., font: Units::ABOUT, root: (Units::ABOUT, 19.), color: Rgba::BLACK, dark: false, binds: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Calc {
    /// px + percentage (as a fraction).
    Lin(f32, f32),
    Min(Vec<Calc>),
    Max(Vec<Calc>),
    Sum(Vec<Calc>),
    Scale(Box<Calc>, f32),
    /// Goes by where another box is, and by its size.
    Ask(Box<super::anchor::Ask>),
}

impl Calc {
    pub fn eval(&self, base: f32) -> f32 {
        match self {
            Calc::Lin(p, f) => p + f * base,
            Calc::Min(v) => v.iter().map(|c| c.eval(base)).fold(f32::INFINITY, f32::min),
            Calc::Max(v) => v.iter().map(|c| c.eval(base)).fold(f32::NEG_INFINITY, f32::max),
            Calc::Sum(v) => v.iter().map(|c| c.eval(base)).sum(),
            Calc::Scale(c, k) => c.eval(base) * k,
            Calc::Ask(a) => a.or.as_ref().map_or(0., |c| c.eval(base)),
        }
    }
    /// With a length for each anchor that `f` finds, or what is there instead. `None` if there is nothing.
    fn fill(&self, f: &mut dyn FnMut(&super::anchor::Ask) -> Option<f32>) -> Option<Calc> {
        let mut all = |v: &[Calc]| v.iter().map(|c| c.fill(f)).collect::<Option<Vec<_>>>();
        Some(match self {
            Calc::Lin(..) => self.clone(),
            Calc::Min(v) => Calc::Min(all(v)?),
            Calc::Max(v) => Calc::Max(all(v)?),
            Calc::Sum(v) => all(v)?.into_iter().reduce(|a, b| a.add(b, 1.))?,
            Calc::Scale(c, k) => c.fill(f)?.scale(*k),
            Calc::Ask(a) => match f(a) {
                Some(v) => Calc::Lin(v, 0.),
                None => a.or.as_ref()?.fill(f)?,
            },
        })
    }
    fn asks(&self) -> bool {
        match self {
            Calc::Lin(..) => false,
            Calc::Min(v) | Calc::Max(v) | Calc::Sum(v) => v.iter().any(|c| c.asks()),
            Calc::Scale(c, _) => c.asks(),
            Calc::Ask(_) => true,
        }
    }
    /// The same about another side or size of the anchors.
    fn turn(&mut self, f: &dyn Fn(super::anchor::What) -> super::anchor::What) {
        match self {
            Calc::Lin(..) => {}
            Calc::Min(v) | Calc::Max(v) | Calc::Sum(v) => v.iter_mut().for_each(|c| c.turn(f)),
            Calc::Scale(c, _) => c.turn(f),
            Calc::Ask(a) => {
                a.what = f(a.what);
                a.or.iter_mut().for_each(|c| c.turn(f));
            }
        }
    }
    fn to_css(&self) -> String {
        let all = |v: &[Calc], by: &str| v.iter().map(|c| c.to_css()).collect::<Vec<_>>().join(by);
        match self {
            Calc::Lin(p, 0.) => format!("{}px", num(*p)),
            Calc::Lin(0., f) => format!("{}%", num(f * 100.)),
            Calc::Lin(p, f) => format!("{}% {} {}px", num(f * 100.), if *p < 0. { '-' } else { '+' }, num(p.abs())),
            Calc::Min(v) => format!("min({})", all(v, ", ")),
            Calc::Max(v) => format!("max({})", all(v, ", ")),
            Calc::Sum(v) => all(v, " + "),
            Calc::Scale(c, k) => format!("{} * ({})", num(*k), c.to_css()),
            Calc::Ask(a) => a.to_css(),
        }
    }
    fn has_pct(&self) -> bool {
        match self {
            Calc::Lin(_, f) => *f != 0.,
            Calc::Min(v) | Calc::Max(v) | Calc::Sum(v) => v.iter().any(|c| c.has_pct()),
            Calc::Scale(c, _) => c.has_pct(),
            // Not known yet either.
            Calc::Ask(_) => true,
        }
    }
    fn add(self, o: Calc, sign: f32) -> Calc {
        match (self, o) {
            (Calc::Lin(a, b), Calc::Lin(c, d)) => Calc::Lin(a + c * sign, b + d * sign),
            (a, b) => Calc::Sum(vec![a, b.scale(sign)]),
        }
    }
    fn scale(self, k: f32) -> Calc {
        match self {
            Calc::Lin(a, b) => Calc::Lin(a * k, b * k),
            c if k == 1. => c,
            c => Calc::Scale(Box::new(c), k),
        }
    }
}

thread_local!(static CALCS: std::cell::RefCell<Calcs> = std::cell::RefCell::default());
#[derive(Default)]
struct Calcs {
    /// How many `CalcRef` there are, and the expression.
    list: Vec<(u32, Calc)>,
    free: Vec<u32>,
}
/// Like `Rc<Calc>` in half the space: styles have dozens of lengths, and hardly any is one of these.
pub struct CalcRef(u32, std::marker::PhantomData<*const ()>);
impl CalcRef {
    fn new(c: Calc) -> CalcRef {
        CALCS.with_borrow_mut(|l| {
            let i = l.free.pop().unwrap_or_else(|| {
                l.list.push((0, Calc::Lin(0., 0.)));
                l.list.len() as u32 - 1
            });
            l.list[i as usize] = (1, c);
            CalcRef(i, std::marker::PhantomData)
        })
    }
    fn with<T>(&self, f: impl FnOnce(&Calc) -> T) -> T {
        CALCS.with_borrow(|l| f(&l.list[self.0 as usize].1))
    }
}
impl Clone for CalcRef {
    fn clone(&self) -> CalcRef {
        CALCS.with_borrow_mut(|l| l.list[self.0 as usize].0 += 1);
        CalcRef(self.0, self.1)
    }
}
impl Drop for CalcRef {
    fn drop(&mut self) {
        // The thread may be ending, with the list gone already.
        let old = CALCS.try_with(|l| {
            let l = &mut *l.borrow_mut();
            let x = &mut l.list[self.0 as usize];
            x.0 -= 1;
            (x.0 == 0).then(|| {
                l.free.push(self.0);
                std::mem::replace(&mut x.1, Calc::Lin(0., 0.))
            })
        });
        drop(old);
    }
}
impl PartialEq for CalcRef {
    fn eq(&self, o: &CalcRef) -> bool {
        self.0 == o.0 || CALCS.with_borrow(|l| l.list[self.0 as usize].1 == l.list[o.0 as usize].1)
    }
}
impl std::fmt::Debug for CalcRef {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.with(|c| c.fmt(f))
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Len {
    #[default]
    Auto,
    Px(f32),
    Pct(f32),
    Calc(CalcRef),
    MinContent,
    MaxContent,
    FitContent,
    /// All of the room, with the margins inside it.
    Stretch,
}

const _: () = assert!(size_of::<Len>() == 8);
impl Len {
    pub const ZERO: Len = Len::Px(0.);
    /// Resolves against `base`; `None` for auto/intrinsic, or percentages of an indefinite size.
    pub fn resolve(&self, base: Option<f32>) -> Option<f32> {
        match self {
            Len::Px(p) => Some(*p),
            Len::Pct(f) => base.map(|b| b * f),
            Len::Stretch => base,
            Len::Calc(c) => base.map(|b| c.with(|c| c.eval(b))),
            _ => None,
        }
    }
    pub fn px(&self, base: f32) -> f32 {
        self.resolve(Some(base)).unwrap_or(0.)
    }
    pub fn is_auto(&self) -> bool {
        matches!(self, Len::Auto)
    }
    pub fn has_pct(&self) -> bool {
        matches!(self, Len::Pct(_) | Len::Calc(_) | Len::Stretch)
    }
    /// See `Calc::fill`. Without a length it is `auto`, and that is told.
    pub fn fill(&mut self, f: &mut dyn FnMut(&super::anchor::Ask) -> Option<f32>) -> bool {
        if !self.asks() {
            return true;
        }
        let c = self.to_calc().and_then(|c| c.fill(f));
        let some = c.is_some();
        *self = c.map_or(Len::Auto, Len::from_calc);
        some
    }
    /// Whether it is only known with an anchor.
    pub fn asks(&self) -> bool {
        matches!(self, Len::Calc(c) if c.with(|c| c.asks()))
    }
    pub fn turn(&mut self, f: &dyn Fn(super::anchor::What) -> super::anchor::What) {
        if self.asks() {
            if let Some(mut c) = self.to_calc() {
                c.turn(f);
                *self = Len::from_calc(c);
            }
        }
    }
    pub(super) fn from_calc(c: Calc) -> Len {
        // `calc(infinity * 1px)` is a common way to ask for a pill shape; sums must stay finite.
        let fin = |p: f32| if p.is_nan() { 0. } else { p.clamp(-33554432., 33554432.) };
        match c {
            Calc::Lin(p, 0.) => Len::Px(fin(p)),
            Calc::Lin(0., f) => Len::Pct(f),
            c if !c.has_pct() => Len::Px(fin(c.eval(0.))),
            c => Len::Calc(CalcRef::new(c)),
        }
    }
    /// `100%` without it.
    pub fn rest(&self) -> Option<Len> {
        Some(Len::from_calc(Calc::Lin(0., 1.).add(self.to_calc()?, -1.)))
    }
    pub(super) fn to_calc(&self) -> Option<Calc> {
        Some(match self {
            Len::Px(p) => Calc::Lin(*p, 0.),
            Len::Pct(f) => Calc::Lin(0., *f),
            Len::Calc(c) => c.with(|c| c.clone()),
            _ => return None,
        })
    }
    /// Whether there is something between them.
    pub fn mixes(&self, o: &Len) -> bool {
        let any = |l: &Len| matches!(l, Len::Px(_) | Len::Pct(_) | Len::Calc(_));
        any(self) && any(o)
    }
    pub fn lerp(&self, o: &Len, t: f32) -> Len {
        match (self, o) {
            (Len::Px(a), Len::Px(b)) => Len::Px(a + (b - a) * t),
            (Len::Pct(a), Len::Pct(b)) => Len::Pct(a + (b - a) * t),
            _ => match (self.to_calc(), o.to_calc()) {
                (Some(a), Some(b)) => Len::from_calc(a.scale(1. - t).add(b.scale(t), 1.)),
                _ => {
                    if t < 0.5 {
                        self.clone()
                    } else {
                        o.clone()
                    }
                }
            },
        }
    }
    pub fn to_css(&self) -> String {
        match self {
            Len::Auto => "auto".into(),
            Len::Px(p) => format!("{}px", num(*p)),
            Len::Pct(f) => format!("{}%", num(f * 100.)),
            Len::Calc(c) => c.with(|c| match c {
                Calc::Min(_) | Calc::Max(_) | Calc::Ask(_) => c.to_css(),
                c => format!("calc({})", c.to_css()),
            }),
            Len::MinContent => "min-content".into(),
            Len::MaxContent => "max-content".into(),
            Len::FitContent => "fit-content".into(),
            Len::Stretch => "stretch".into(),
        }
    }
}

/// Formats like browsers do: at most four decimals, no trailing zeros.
pub fn num(v: f32) -> String {
    let r = (v as f64 * 10000.).round() / 10000.;
    if r == 0. {
        "0".into()
    } else {
        r.to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Num,
    Len,
    Angle,
    Time,
}

#[derive(Clone, Debug)]
pub struct Val {
    pub kind: Kind,
    pub c: Calc,
}
impl Val {
    fn n(v: f32) -> Val {
        Val { kind: Kind::Num, c: Calc::Lin(v, 0.) }
    }
    fn scalar(&self) -> Option<f32> {
        match self.c {
            Calc::Lin(p, 0.) => Some(p),
            _ if !self.c.has_pct() => Some(self.c.eval(0.)),
            _ => None,
        }
    }
}

/// Whether sizes have been given in parts of a container.
pub static OF_CONTAINERS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

thread_local! {
    /// Somebody asked for a unit that takes the font, like `ch`.
    pub static FONT_USED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Or for one that takes the font of the root element, like `rch`.
    pub static ROOT_USED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
fn unit(n: f32, u: &str, cx: &Cx) -> Option<Val> {
    if u.starts_with("cq") {
        OF_CONTAINERS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let z = cx.zoom;
    let l = |v: f32| Some(Val { kind: Kind::Len, c: Calc::Lin(v, 0.) });
    let by = |v: f32| {
        FONT_USED.set(true);
        l(n * v)
    };
    let root = |v: f32| {
        ROOT_USED.set(true);
        l(n * v * z)
    };
    match u {
        "px" => l(n * z),
        "em" => l(n * cx.em),
        "rem" => l(n * cx.rem * z),
        "vw" | "svw" | "lvw" | "dvw" | "vi" => l(n * cx.vw / 100.),
        "cqw" | "cqi" => l(n * cx.cqw / 100.),
        "vh" | "svh" | "lvh" | "dvh" | "vb" | "cqh" | "cqb" => l(n * cx.vh / 100.),
        "vmin" => l(n * cx.vw.min(cx.vh) / 100.),
        "cqmin" => l(n * cx.cqw.min(cx.vh) / 100.),
        "vmax" => l(n * cx.vw.max(cx.vh) / 100.),
        "cqmax" => l(n * cx.cqw.max(cx.vh) / 100.),
        "ch" => by(cx.em * cx.font.ch),
        "ex" => by(cx.em * cx.font.ex),
        "cap" => by(cx.em * cx.font.cap),
        "ic" => by(cx.em * cx.font.ic),
        "lh" => by(cx.lh),
        "rch" => root(cx.rem * cx.root.0.ch),
        "rex" => root(cx.rem * cx.root.0.ex),
        "rcap" => root(cx.rem * cx.root.0.cap),
        "ric" => root(cx.rem * cx.root.0.ic),
        "rlh" => root(cx.root.1),
        "pt" => l(n * z * 4. / 3.),
        "pc" => l(n * z * 16.),
        "in" => l(n * z * 96.),
        "cm" => l(n * z * 96. / 2.54),
        "mm" => l(n * z * 9.6 / 2.54),
        "q" => l(n * z * 2.4 / 2.54),
        "deg" => Some(Val { kind: Kind::Angle, c: Calc::Lin(n, 0.) }),
        "rad" => Some(Val { kind: Kind::Angle, c: Calc::Lin(n.to_degrees(), 0.) }),
        "grad" => Some(Val { kind: Kind::Angle, c: Calc::Lin(n * 0.9, 0.) }),
        "turn" => Some(Val { kind: Kind::Angle, c: Calc::Lin(n * 360., 0.) }),
        "s" => Some(Val { kind: Kind::Time, c: Calc::Lin(n, 0.) }),
        "ms" => Some(Val { kind: Kind::Time, c: Calc::Lin(n / 1000., 0.) }),
        "dppx" | "x" => Some(Val::n(n)),
        "dpi" => Some(Val::n(n / 96.)),
        "dpcm" => Some(Val::n(n * 2.54 / 96.)),
        _ => None,
    }
}

/// Evaluates a single numeric token, including math functions.
pub fn val(t: &Tok, cx: &Cx) -> Option<Val> {
    match t {
        Tok::Num(n) => Some(Val::n(*n as f32)),
        Tok::Pct(p) => Some(Val { kind: Kind::Len, c: Calc::Lin(0., p / 100.) }),
        Tok::Dim(n, u) => unit(*n, u, cx),
        Tok::Paren(a) => sum(a, cx),
        Tok::Ident(i) => {
            if let Some((_, v)) = cx.binds.iter().find(|(n, _)| i.eq_ignore_ascii_case(n)) {
                return Some(Val::n(*v));
            }
            match &**i {
                "pi" => Some(Val::n(std::f32::consts::PI)),
                "e" => Some(Val::n(std::f32::consts::E)),
                "infinity" => Some(Val::n(1e9)),
                "-infinity" => Some(Val::n(-1e9)),
                _ => None,
            }
        }
        Tok::Func(n, a) => {
            let args = || split_comma(a).into_iter().map(|t| sum(t, cx)).collect::<Option<Vec<Val>>>();
            let scalars = || args()?.iter().map(|v| v.scalar()).collect::<Option<Vec<f32>>>();
            Some(match &**n {
                "calc" | "-webkit-calc" => sum(a, cx)?,
                "min" | "max" => {
                    let v = args()?;
                    let kind = v.first()?.kind;
                    let pct = v.iter().any(|x| x.c.has_pct());
                    let cs: Vec<Calc> = v.into_iter().map(|x| x.c).collect();
                    let c = if &**n == "min" { Calc::Min(cs) } else { Calc::Max(cs) };
                    Val { kind, c: if pct { c } else { Calc::Lin(c.eval(0.), 0.) } }
                }
                "clamp" => {
                    let parts = split_comma(a);
                    let get = |i: usize, d: f32| if matches!(parts.get(i), Some([x]) if x.is_ident("none")) { Some(Val::n(d)) } else { sum(parts.get(i)?, cx) };
                    let (lo, v, hi) = (get(0, -1e9)?, get(1, 0.)?, get(2, 1e9)?);
                    let pct = [&lo, &v, &hi].iter().any(|x| x.c.has_pct());
                    let c = Calc::Max(vec![lo.c, Calc::Min(vec![v.c, hi.c])]);
                    Val { kind: v.kind, c: if pct { c } else { Calc::Lin(c.eval(0.), 0.) } }
                }
                "abs" => {
                    let v = sum(a, cx)?;
                    Val { kind: v.kind, c: Calc::Lin(v.scalar()?.abs(), 0.) }
                }
                "sign" => Val::n(sum(a, cx)?.scalar()?.signum()),
                "round" | "mod" | "rem" => {
                    let mut parts = split_comma(a);
                    let mut how = "nearest".to_string();
                    if let Some([Tok::Ident(i)]) = parts.first() {
                        how = i.to_string();
                        parts.remove(0);
                    }
                    let x = sum(parts.first()?, cx)?;
                    let step = parts.get(1).map_or(Some(1.), |p| sum(p, cx)?.scalar())?;
                    // Percentages are not known yet; not rounded is close enough.
                    let Some(v) = x.scalar() else { return Some(x) };
                    let r = match (&**n, how.as_str()) {
                        ("mod", _) => v.rem_euclid(step),
                        ("rem", _) => v % step,
                        (_, "up") => (v / step).ceil() * step,
                        (_, "down") => (v / step).floor() * step,
                        (_, "to-zero") => (v / step).trunc() * step,
                        _ => (v / step).round() * step,
                    };
                    Val { kind: x.kind, c: Calc::Lin(r, 0.) }
                }
                "sin" | "cos" | "tan" => {
                    let v = sum(a, cx)?;
                    let s = v.scalar()?;
                    let r = if v.kind == Kind::Angle { s.to_radians() } else { s };
                    Val::n(match &**n {
                        "sin" => r.sin(),
                        "cos" => r.cos(),
                        _ => r.tan(),
                    })
                }
                "asin" | "acos" | "atan" => {
                    let s = sum(a, cx)?.scalar()?;
                    let r = match &**n {
                        "asin" => s.asin(),
                        "acos" => s.acos(),
                        _ => s.atan(),
                    };
                    Val { kind: Kind::Angle, c: Calc::Lin(r.to_degrees(), 0.) }
                }
                "atan2" => {
                    let s = scalars()?;
                    Val { kind: Kind::Angle, c: Calc::Lin(s.first()?.atan2(*s.get(1)?).to_degrees(), 0.) }
                }
                "pow" => {
                    let s = scalars()?;
                    Val::n(s.first()?.powf(*s.get(1)?))
                }
                "sqrt" => Val::n(sum(a, cx)?.scalar()?.sqrt()),
                "hypot" => Val { kind: args()?.first()?.kind, c: Calc::Lin(scalars()?.iter().map(|v| v * v).sum::<f32>().sqrt(), 0.) },
                "exp" => Val::n(sum(a, cx)?.scalar()?.exp()),
                "log" => Val::n(scalars()?.first()?.ln()),
                "anchor" | "anchor-size" => Val { kind: Kind::Len, c: Calc::Ask(Box::new(super::anchor::ask(n, a, cx)?)) },
                _ => return None,
            })
        }
        _ => None,
    }
}

fn sum(t: &[Tok], cx: &Cx) -> Option<Val> {
    let t = trim(t);
    let mut acc: Option<Val> = None;
    let mut sign = 1.;
    let mut st = 0;
    let mut i = 0;
    let push = |acc: &mut Option<Val>, v: Val, sign: f32| {
        *acc = Some(match acc.take() {
            None => Val { kind: v.kind, c: v.c.scale(sign) },
            Some(a) => Val { kind: if a.kind == Kind::Num { v.kind } else { a.kind }, c: a.c.add(v.c, sign) },
        });
    };
    while i <= t.len() {
        let op = match t.get(i) {
            // Binary +/- need surrounding whitespace; unary ones are part of the number.
            Some(Tok::Delim(c @ ('+' | '-'))) if i > st => Some(if *c == '+' { 1. } else { -1. }),
            None => Some(1.),
            _ => None,
        };
        if let Some(s) = op {
            let v = product(trim(&t[st..i]), cx)?;
            push(&mut acc, v, sign);
            sign = s;
            st = i + 1;
        }
        i += 1;
    }
    acc
}

fn product(t: &[Tok], cx: &Cx) -> Option<Val> {
    let mut acc: Option<Val> = None;
    let mut div = false;
    let mut neg = false;
    let mut expect = true;
    for t in t {
        match t {
            Tok::Ws => {}
            Tok::Delim('-') if expect => neg = !neg,
            Tok::Delim('*') => (div, expect) = (false, true),
            Tok::Delim('/') => (div, expect) = (true, true),
            t => {
                if !expect {
                    return None;
                }
                let mut v = val(t, cx)?;
                if std::mem::take(&mut neg) {
                    v.c = v.c.scale(-1.);
                }
                acc = Some(match acc {
                    None => v,
                    Some(a) if div => {
                        let d = v.scalar()?;
                        // Typed division (`len / len`) yields a number.
                        let kind = if a.kind == v.kind { Kind::Num } else { a.kind };
                        Val { kind, c: a.c.scale(if d == 0. { 1e9 } else { 1. / d }) }
                    }
                    Some(a) if v.kind == Kind::Num => Val { kind: a.kind, c: a.c.scale(v.scalar()?) },
                    Some(a) => Val { kind: v.kind, c: v.c.scale(a.scalar()?) },
                });
                expect = false;
            }
        }
    }
    acc
}

/// How many dots there are to a pixel, as in `2x`.
pub fn density(t: &Tok, cx: &Cx) -> Option<f32> {
    let v = val(t, cx)?;
    (v.kind == Kind::Num).then(|| v.scalar()).flatten()
}
pub fn number(t: &Tok, cx: &Cx) -> Option<f32> {
    // `e` and `pi` mean something in sums only, or an animation could not have that name.
    if matches!(t, Tok::Dim(..)) || matches!(t, Tok::Ident(i) if !cx.binds.iter().any(|b| i.eq_ignore_ascii_case(b.0))) {
        return None;
    }
    let v = val(t, cx)?;
    (v.kind == Kind::Num).then(|| v.scalar()).flatten()
}
/// `<number>` or `<percentage>` as a fraction.
pub fn num_or_pct(t: &Tok, cx: &Cx) -> Option<f32> {
    if let Tok::Pct(p) = t {
        return Some(p / 100.);
    }
    let v = val(t, cx)?;
    match v.kind {
        Kind::Num => v.scalar(),
        Kind::Len => match v.c {
            Calc::Lin(0., f) => Some(f),
            _ => None,
        },
        _ => None,
    }
}
pub fn angle(t: &Tok, cx: &Cx) -> Option<f32> {
    let v = val(t, cx)?;
    let s = v.scalar()?;
    (v.kind == Kind::Angle || v.kind == Kind::Num && s == 0.).then_some(s)
}
pub fn time(t: &Tok, cx: &Cx) -> Option<f32> {
    let v = val(t, cx)?;
    (v.kind == Kind::Time).then(|| v.scalar()).flatten()
}
/// `<length-percentage>`; unitless zero allowed.
pub fn length(t: &Tok, cx: &Cx) -> Option<Len> {
    if let Tok::Pct(p) = t {
        // `0%` is not `0px`: `flex: 1 1 0%` in a column without a height goes by the content.
        return Some(Len::Pct(p / 100.));
    }
    let v = val(t, cx)?;
    match v.kind {
        Kind::Len => Some(Len::from_calc(v.c)),
        Kind::Num if v.scalar() == Some(0.) => Some(Len::ZERO),
        _ => None,
    }
}
pub fn length_px(t: &Tok, cx: &Cx) -> Option<f32> {
    match length(t, cx)? {
        Len::Px(p) => Some(p),
        _ => None,
    }
}
/// Whether it is a plain number below zero. What `calc()` gives is limited instead of refused.
pub fn negative(t: &Tok) -> bool {
    matches!(t, Tok::Pct(n) | Tok::Dim(n, _) if *n < 0.) || matches!(t, Tok::Num(n) if *n < 0.)
}
/// Sizing keywords on top of `length`.
pub fn size(t: &Tok, cx: &Cx) -> Option<Len> {
    match t {
        Tok::Ident(i) => match i.to_ascii_lowercase().as_str() {
            "auto" => Some(Len::Auto),
            "min-content" | "-webkit-min-content" => Some(Len::MinContent),
            "max-content" | "-webkit-max-content" => Some(Len::MaxContent),
            "fit-content" | "-webkit-fit-content" => Some(Len::FitContent),
            "stretch" | "-webkit-fill-available" => Some(Len::Stretch),
            _ => None,
        },
        Tok::Func(n, _) if &**n == "fit-content" => Some(Len::FitContent),
        t => length(t, cx),
    }
}

// ---------------------------------------------------------------- colors

/// Unpremultiplied sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const BLACK: Rgba = Rgba { r: 0., g: 0., b: 0., a: 1. };
    pub const WHITE: Rgba = Rgba { r: 1., g: 1., b: 1., a: 1. };
    pub const CLEAR: Rgba = Rgba { r: 0., g: 0., b: 0., a: 0. };
    pub fn u8(r: u8, g: u8, b: u8, a: f32) -> Rgba {
        Rgba { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a }
    }
    /// Premultiplied 0xAARRGGBB.
    pub fn premul(self) -> u32 {
        let a = self.a.clamp(0., 1.);
        let c = |v: f32| (v.clamp(0., 1.) * a * 255. + 0.5) as u32;
        ((a * 255. + 0.5) as u32) << 24 | c(self.r) << 16 | c(self.g) << 8 | c(self.b)
    }
    pub fn lerp(self, o: Rgba, t: f32) -> Rgba {
        // Interpolate premultiplied so fades to transparent keep their hue.
        let a = self.a + (o.a - self.a) * t;
        if a <= 0. {
            return Rgba { a: 0., ..self };
        }
        let c = |x: f32, y: f32| (x * self.a + (y * o.a - x * self.a) * t) / a;
        Rgba { r: c(self.r, o.r), g: c(self.g, o.g), b: c(self.b, o.b), a }
    }
    pub fn mul_alpha(self, k: f32) -> Rgba {
        Rgba { a: self.a * k, ..self }
    }
    pub fn to_css(self) -> String {
        let c = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
        // Two decimals are enough for most of what 8 bits can hold.
        let a = (self.a * 100.).round() / 100.;
        let a = if c(a) == c(self.a) && (a - self.a).abs() < 0.0021 { a } else { (self.a * 1000.).round() / 1000. };
        if self.a >= 1. {
            format!("rgb({}, {}, {})", c(self.r), c(self.g), c(self.b))
        } else {
            format!("rgba({}, {}, {}, {})", c(self.r), c(self.g), c(self.b), num(a))
        }
    }
}

fn to_lin(c: f32) -> f32 {
    if c.abs() <= 0.04045 {
        c / 12.92
    } else {
        ((c.abs() + 0.055) / 1.055).powf(2.4).copysign(c)
    }
}
fn from_lin(c: f32) -> f32 {
    if c.abs() <= 0.0031308 {
        c * 12.92
    } else {
        (1.055 * c.abs().powf(1. / 2.4) - 0.055).copysign(c)
    }
}

pub fn oklab_to_rgb(l: f32, a: f32, b: f32) -> [f32; 3] {
    let x = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let y = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let z = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        from_lin(4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z),
        from_lin(-1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z),
        from_lin(-0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z),
    ]
}
pub fn rgb_to_oklab(c: Rgba) -> [f32; 3] {
    let (r, g, b) = (to_lin(c.r), to_lin(c.g), to_lin(c.b));
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_84 * g + 0.629_978_7 * b).cbrt();
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s]
}
fn lab_to_rgb(l: f32, a: f32, b: f32) -> [f32; 3] {
    let fy = (l + 16.) / 116.;
    let f = |t: f32| if t.powi(3) > 0.008856 { t.powi(3) } else { (116. * t - 16.) / 903.3 };
    // D50 white, Bradford-adapted straight to linear sRGB.
    let (x, y, z) = (0.96422 * f(fy + a / 500.), if l > 8. { fy.powi(3) } else { l / 903.3 }, 0.82521 * f(fy - b / 200.));
    [
        from_lin(3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z),
        from_lin(-0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z),
        from_lin(0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z),
    ]
}
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let a = s * l.min(1. - l);
    let f = |n: f32| {
        let k = (n + h.rem_euclid(360.) / 30.) % 12.;
        l - a * (k - 3.).min(9. - k).clamp(-1., 1.)
    };
    [f(0.), f(8.), f(4.)]
}
fn rgb_to_hsl(c: Rgba) -> [f32; 3] {
    let (mx, mn) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
    let l = (mx + mn) / 2.;
    let d = mx - mn;
    if d == 0. {
        return [0., 0., l];
    }
    let s = d / (1. - (2. * l - 1.).abs()).max(1e-6);
    let h = if mx == c.r { ((c.g - c.b) / d).rem_euclid(6.) } else if mx == c.g { (c.b - c.r) / d + 2. } else { (c.r - c.g) / d + 4. };
    [h * 60., s, l]
}

pub fn parse_hex(h: &str) -> Option<Rgba> {
    if !h.is_ascii() {
        return None;
    }
    let d: Vec<u8> = h.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    let two = |i: usize| d[i] * 16 + d[i + 1];
    Some(match d.len() {
        3 | 4 => Rgba::u8(d[0] * 17, d[1] * 17, d[2] * 17, d.get(3).map_or(1., |a| (a * 17) as f32 / 255.)),
        6 => Rgba::u8(two(0), two(2), two(4), 1.),
        8 => Rgba::u8(two(0), two(2), two(4), two(6) as f32 / 255.),
        _ => return None,
    })
}

/// What buttons are made of.
const FACE: u8 = if cfg!(windows) { 240 } else { 239 };
/// Whether fields and buttons have this colour behind them by themselves.
pub fn of_fields(c: Rgba) -> bool {
    [(255, 1.), (43, 1.), (FACE, 1.), (76, 1.), (239, 0.3), (59, 0.3)].iter().any(|v| c == Rgba::u8(v.0, v.0, v.0, v.1)) || c == Rgba::u8(19, 1, 1, 0.3)
}
pub fn color(t: &Tok, cx: &Cx) -> Option<Rgba> {
    match t {
        Tok::Hash(h) | Tok::HashNo(h) => parse_hex(h),
        Tok::Ident(i) => {
            let i = i.to_ascii_lowercase();
            match i.as_str() {
                "currentcolor" => Some(cx.color),
                "transparent" => Some(Rgba::CLEAR),
                // With the names from CSS 2, which old pages and widgets use.
                "canvas" | "window" | "background" | "menu" | "scrollbar" | "infobackground" | "appworkspace" | "activecaption" | "inactivecaption" => Some(if cx.dark { Rgba::u8(18, 18, 18, 1.) } else { Rgba::WHITE }),
                "field" => Some(if cx.dark { Rgba::u8(43, 43, 43, 1.) } else { Rgba::WHITE }),
                "canvastext" | "fieldtext" | "buttontext" | "buttonborder" | "windowtext" | "windowframe" | "menutext" | "infotext" | "captiontext" | "activeborder" | "inactiveborder" | "threedshadow" | "threeddarkshadow" | "threedlightshadow"
                | "threedhighlight" => Some(if cx.dark { Rgba::WHITE } else { Rgba::BLACK }),
                "buttonface" | "threedface" | "buttonhighlight" | "buttonshadow" => Some(if cx.dark { Rgba::u8(76, 76, 76, 1.) } else { Rgba::u8(FACE, FACE, FACE, 1.) }),
                "graytext" | "inactivecaptiontext" => Some(Rgba::u8(128, 128, 128, 1.)),
                "highlight" => Some(Rgba::u8(0, 120, 215, 1.)),
                "highlighttext" => Some(Rgba::WHITE),
                "-webkit-focus-ring-color" => Some(if cx.dark { Rgba::WHITE } else { Rgba::u8(16, 16, 16, 1.) }),
                "linktext" | "-webkit-link" => Some(if cx.dark { Rgba::u8(158, 158, 255, 1.) } else { Rgba::u8(0, 0, 238, 1.) }),
                "visitedtext" => Some(if cx.dark { Rgba::u8(208, 173, 240, 1.) } else { Rgba::u8(85, 26, 139, 1.) }),
                "activetext" => Some(Rgba::u8(255, 0, 0, 1.)),
                "accentcolor" => Some(Rgba::u8(0, 117, 255, 1.)),
                "accentcolortext" => Some(Rgba::WHITE),
                "mark" => Some(Rgba::u8(255, 255, 0, 1.)),
                "marktext" => Some(Rgba::BLACK),
                "selecteditem" => Some(if cx.dark { Rgba::u8(153, 200, 255, 1.) } else { Rgba::u8(25, 103, 210, 1.) }),
                "selecteditemtext" => Some(if cx.dark { Rgba::u8(59, 59, 59, 1.) } else { Rgba::WHITE }),
                _ => NAMED.binary_search_by(|(n, _)| (*n).cmp(&i)).ok().map(|k| {
                    let v = NAMED[k].1;
                    Rgba::u8((v >> 16) as u8, (v >> 8) as u8, v as u8, 1.)
                }),
            }
        }
        Tok::Func(n, a) => color_fn(n, a, cx),
        _ => None,
    }
}

fn color_fn(name: &str, a: &[Tok], cx: &Cx) -> Option<Rgba> {
    if name == "color-mix" {
        let p = split_comma(a);
        let way: Vec<&Tok> = p.first()?.iter().filter(|t| **t != Tok::Ws).collect();
        let oklab = Tok::Ident("oklab".into());
        // Without `in …` it is the default one.
        let (space, p) = if way.first()?.is_ident("in") { (*way.get(1)?, &p[1..]) } else { (&oklab, &p[..]) };
        let get = |s: &[Tok]| -> Option<(Rgba, Option<f32>)> {
            let v: Vec<&Tok> = s.iter().filter(|t| **t != Tok::Ws).collect();
            let c = v.iter().find_map(|t| color(t, cx))?;
            let w = v.iter().find_map(|t| if color(t, cx).is_none() { num_or_pct(t, cx) } else { None });
            Some((c, w))
        };
        let ((c1, w1), (c2, w2)) = (get(p.first()?)?, get(p.get(1)?)?);
        let (w1, w2) = match (w1, w2) {
            (None, None) => (0.5, 0.5),
            (Some(a), None) => (a, 1. - a),
            (None, Some(b)) => (1. - b, b),
            (Some(a), Some(b)) => (a, b),
        };
        let tot = w1 + w2;
        if tot <= 0. {
            return None;
        }
        let t = w2 / tot;
        let mut out = match space {
            Tok::Ident(s) => match s.to_ascii_lowercase().as_str() {
                "srgb" => c1.lerp(c2, t),
                "srgb-linear" | "xyz" | "xyz-d65" | "xyz-d50" => {
                    let lin = |c: Rgba| Rgba { r: to_lin(c.r), g: to_lin(c.g), b: to_lin(c.b), a: c.a };
                    let c = lin(c1).lerp(lin(c2), t);
                    Rgba { r: from_lin(c.r), g: from_lin(c.g), b: from_lin(c.b), a: c.a }
                }
                s @ ("hsl" | "hwb" | "lch" | "oklch") => mix_hue(s, c1, c2, t, way.get(2).copied()),
                _ => mix_oklab(c1, c2, t),
            },
            _ => return None,
        };
        out.a *= tot.min(1.);
        return Some(out);
    }
    if name == "light-dark" {
        let p = split_comma(a);
        return color(p.get(cx.dark as usize)?.first()?, cx);
    }
    let a = trim(a);
    // Relative color syntax binds the origin's channels as keywords.
    let mut cx2;
    let mut cx = cx;
    let mut a = a;
    let mut default_alpha = 1.;
    if a.first().is_some_and(|t| t.is_ident("from")) {
        let r = trim(&a[1..]);
        let o = color(r.first()?, cx)?;
        cx2 = cx.clone();
        cx2.binds = match name {
            "rgb" | "rgba" => vec![("r", o.r * 255.), ("g", o.g * 255.), ("b", o.b * 255.)],
            "hsl" | "hsla" => {
                let h = rgb_to_hsl(o);
                vec![("h", h[0]), ("s", h[1] * 100.), ("l", h[2] * 100.)]
            }
            "oklab" => {
                let l = rgb_to_oklab(o);
                vec![("l", l[0]), ("a", l[1]), ("b", l[2])]
            }
            "oklch" => {
                let l = rgb_to_oklab(o);
                vec![("l", l[0]), ("c", l[1].hypot(l[2])), ("h", l[2].atan2(l[1]).to_degrees())]
            }
            "color" => vec![("r", o.r), ("g", o.g), ("b", o.b)],
            _ => return None,
        };
        cx2.binds.push(("alpha", o.a));
        default_alpha = o.a;
        cx = &cx2;
        a = trim(&r[1..]);
    }
    let mut space = None;
    if name == "color" {
        let Some(Tok::Ident(s)) = a.first() else { return None };
        space = Some(s.clone());
        a = trim(&a[1..]);
    }
    let v: Vec<&Tok> = a.iter().filter(|t| !matches!(t, Tok::Ws | Tok::Comma | Tok::Delim('/'))).collect();
    if v.len() < 3 || v.len() > 4 {
        return None;
    }
    // `pct` is what 100% means for the channel.
    let ch = |i: usize, pct: f32| -> Option<f32> {
        let t = v[i];
        if t.is_ident("none") {
            return Some(0.);
        }
        if let Tok::Pct(p) = t {
            return Some(p / 100. * pct);
        }
        let x = val(t, cx)?;
        match x.c {
            Calc::Lin(0., f) if x.kind == Kind::Len => Some(f * pct),
            _ => x.scalar(),
        }
    };
    let alpha = if v.len() == 4 { if v[3].is_ident("none") { 0. } else { num_or_pct(v[3], cx)? } } else { default_alpha };
    let rgb = match name {
        "rgb" | "rgba" => [ch(0, 255.)? / 255., ch(1, 255.)? / 255., ch(2, 255.)? / 255.],
        "hsl" | "hsla" => hsl_to_rgb(ch(0, 360.)?, (ch(1, 100.)? / 100.).clamp(0., 1.), (ch(2, 100.)? / 100.).clamp(0., 1.)),
        "hwb" => {
            let (w, b) = (ch(1, 100.)? / 100., ch(2, 100.)? / 100.);
            if w + b >= 1. {
                [w / (w + b); 3]
            } else {
                hsl_to_rgb(ch(0, 360.)?, 1., 0.5).map(|c| c * (1. - w - b) + w)
            }
        }
        "oklab" => oklab_to_rgb(ch(0, 1.)?, ch(1, 0.4)?, ch(2, 0.4)?),
        "oklch" => {
            let (c, h) = (ch(1, 0.4)?, ch(2, 360.)?.to_radians());
            oklab_to_rgb(ch(0, 1.)?, c * h.cos(), c * h.sin())
        }
        "lab" => lab_to_rgb(ch(0, 100.)?, ch(1, 125.)?, ch(2, 125.)?),
        "lch" => {
            let (c, h) = (ch(1, 150.)?, ch(2, 360.)?.to_radians());
            lab_to_rgb(ch(0, 100.)?, c * h.cos(), c * h.sin())
        }
        "color" => {
            let c = [ch(0, 1.)?, ch(1, 1.)?, ch(2, 1.)?];
            match space.as_deref() {
                Some("srgb-linear") => c.map(from_lin),
                Some("display-p3") => {
                    let l = c.map(to_lin);
                    [
                        from_lin(1.224_940_2 * l[0] - 0.224_940_2 * l[1]),
                        from_lin(-0.042_056_955 * l[0] + 1.042_056_9 * l[1]),
                        from_lin(-0.019_637_555 * l[0] - 0.078_636_04 * l[1] + 1.098_273_6 * l[2]),
                    ]
                }
                Some("srgb") => c,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(Rgba { r: rgb[0].clamp(0., 1.), g: rgb[1].clamp(0., 1.), b: rgb[2].clamp(0., 1.), a: alpha.clamp(0., 1.) })
}

/// Mixes by hue, which goes around: from red to blue by way of purple, not grey.
fn mix_hue(space: &str, a: Rgba, b: Rgba, t: f32, way: Option<&Tok>) -> Rgba {
    let al = a.a + (b.a - a.a) * t;
    if al <= 0. {
        return Rgba::CLEAR;
    }
    // Hue, how much of it there is, and light. `hwb` counts white and black instead.
    let split = |c: Rgba| match space {
        "hsl" => rgb_to_hsl(c),
        "hwb" => [rgb_to_hsl(c)[0], c.r.min(c.g).min(c.b), 1. - c.r.max(c.g).max(c.b)],
        _ => {
            let l = rgb_to_oklab(c);
            [l[2].atan2(l[1]).to_degrees(), l[1].hypot(l[2]), l[0]]
        }
    };
    let grey = |c: Rgba| c.a == 0. || c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b) < 1e-3;
    let (x, y) = (split(a), split(b));
    // Without a hue of its own it takes that of the other.
    let (h, z) = (if grey(a) { y[0] } else { x[0] }, if grey(b) { x[0] } else { y[0] });
    let mut d = (z - h).rem_euclid(360.);
    let is = |k: &str| way.is_some_and(|w| w.is_ident(k));
    if d != 0. && (is("decreasing") || !is("increasing") && (d > 180.) != is("longer")) {
        d -= 360.;
    }
    let m = |i: usize| (x[i] * a.a * (1. - t) + y[i] * b.a * t) / al;
    let (h, p, q) = (h + d * t, m(1), m(2));
    let c = match space {
        "hsl" => hsl_to_rgb(h, p, q),
        "hwb" if p + q >= 1. => [p / (p + q); 3],
        "hwb" => hsl_to_rgb(h, 1., 0.5).map(|c| c * (1. - p - q) + p),
        _ => oklab_to_rgb(q, p * h.to_radians().cos(), p * h.to_radians().sin()),
    };
    Rgba { r: c[0].clamp(0., 1.), g: c[1].clamp(0., 1.), b: c[2].clamp(0., 1.), a: al }
}

pub fn mix_oklab(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let al = a.a + (b.a - a.a) * t;
    if al <= 0. {
        return Rgba::CLEAR;
    }
    let (x, y) = (rgb_to_oklab(a), rgb_to_oklab(b));
    let m = |i: usize| (x[i] * a.a * (1. - t) + y[i] * b.a * t) / al;
    let c = oklab_to_rgb(m(0), m(1), m(2));
    Rgba { r: c[0].clamp(0., 1.), g: c[1].clamp(0., 1.), b: c[2].clamp(0., 1.), a: al }
}

// ---------------------------------------------------------------- images

#[derive(Clone, Debug, PartialEq)]
pub enum GradKind {
    /// Angle in degrees, or a corner (dx, dy) that depends on the box aspect.
    Linear(f32),
    Corner(f32, f32),
    Radial { circle: bool, size: RadSize, pos: (Len, Len) },
    Conic { from: f32, pos: (Len, Len) },
}
#[derive(Clone, Debug, PartialEq)]
pub enum RadSize {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    Fixed(Len, Len),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradKind,
    pub stops: Vec<(Rgba, Option<Len>)>,
    pub repeat: bool,
    pub oklab: bool,
    /// What is between the brackets, as a page reads it.
    pub text: Rc<str>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    Url(Rc<str>),
    Gradient(Rc<Gradient>),
}

/// `<position>`: one to four components.
pub fn position(t: &[Tok], cx: &Cx) -> Option<(Len, Len)> {
    let v: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    let side = |t: &Tok| -> Option<(u8, f32)> {
        let Tok::Ident(i) = t else { return None };
        Some(match i.to_ascii_lowercase().as_str() {
            "left" => (0, 0.),
            "right" => (0, 1.),
            "top" => (1, 0.),
            "bottom" => (1, 1.),
            "center" => (2, 0.5),
            _ => return None,
        })
    };
    let one = |t: &Tok| side(t).map(|(_, f)| Len::Pct(f)).or_else(|| length(t, cx));
    match v.len() {
        1 => match side(v[0]) {
            Some((1, f)) => Some((Len::Pct(0.5), Len::Pct(f))),
            _ => Some((one(v[0])?, Len::Pct(0.5))),
        },
        2 => {
            let (a, b) = (one(v[0])?, one(v[1])?);
            if matches!(side(v[0]), Some((1, _))) || matches!(side(v[1]), Some((0, _))) {
                Some((b, a))
            } else {
                Some((a, b))
            }
        }
        3 | 4 => {
            let (mut x, mut y) = (Len::Pct(0.5), Len::Pct(0.5));
            let mut i = 0;
            while i < v.len() {
                let (ax, f) = side(v[i])?;
                let mut l = Len::Pct(f);
                if let Some(o) = v.get(i + 1).and_then(|t| length(t, cx)) {
                    l = if f == 1. { Len::from_calc(Calc::Lin(0., 1.).add(o.to_calc()?, -1.)) } else { o };
                    i += 1;
                }
                match ax {
                    0 => x = l,
                    1 => y = l,
                    _ => {}
                }
                i += 1;
            }
            Some((x, y))
        }
        _ => None,
    }
}

/// Whether pictures of a type can be shown.
pub fn shows(mime: &str) -> bool {
    matches!(mime.trim().to_ascii_lowercase().as_str(), "" | "image/webp" | "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/svg+xml" | "image/bmp" | "image/x-icon")
}

pub fn image(t: &Tok, cx: &Cx) -> Option<Image> {
    match t {
        Tok::Url(u) => Some(Image::Url(u.clone())),
        Tok::Func(n, a) => {
            let old = n.starts_with("-webkit-");
            let n = n.strip_prefix("-webkit-").unwrap_or(n);
            if old && n == "gradient" {
                return first_gradient(a, cx).map(|g| Image::Gradient(Rc::new(g)));
            }
            if n == "image-set" {
                // The first of a kind that can be shown.
                let known = |t: &Tok| !matches!(t, Tok::Func(n, a) if &**n == "type" && !matches!(trim(a), [Tok::Str(s)] if shows(s)));
                return split_comma(a).into_iter().find(|o| o.iter().all(known))?.iter().find_map(|t| match t {
                    Tok::Str(s) => Some(Image::Url(s.clone())),
                    t => image(t, cx),
                });
            }
            let (n, repeat) = n.strip_prefix("repeating-").map_or((n, false), |n| (n, true));
            gradient(n, a, repeat, old, cx).map(|g| Image::Gradient(Rc::new(g)))
        }
        _ => None,
    }
}

/// `-webkit-gradient(linear, <from>, <to>, from(red), color-stop(50%, green), to(blue))`.
fn first_gradient(a: &[Tok], cx: &Cx) -> Option<Gradient> {
    let p = split_comma(a);
    if !matches!(p[0], [t] if t.is_ident("linear")) {
        return None;
    }
    let (from, to) = (position(p.get(1)?, cx)?, position(p.get(2)?, cx)?);
    let way = |a: &Len, b: &Len| (b.px(1.) - a.px(1.)).clamp(-1., 1.).round();
    let kind = match (way(&from.0, &to.0), way(&from.1, &to.1)) {
        (0., -1.) => GradKind::Linear(0.),
        (0., _) => GradKind::Linear(180.),
        (x, 0.) => GradKind::Linear(180. - 90. * x),
        (x, y) => GradKind::Corner(x, y),
    };
    let mut stops = vec![];
    for s in &p[3..] {
        let [Tok::Func(n, a)] = s else { return None };
        let a = split_comma(a);
        let (at, c) = match &**n {
            "from" => (0., a[0]),
            "to" => (1., a[0]),
            "color-stop" => (num_or_pct(a[0].first()?, cx)?, *a.get(1)?),
            _ => return None,
        };
        stops.push((color(c.first()?, cx)?, Some(Len::Pct(at))));
    }
    stops.sort_by(|a, b| a.1.as_ref().map_or(0., |l| l.px(1.)).total_cmp(&b.1.as_ref().map_or(0., |l| l.px(1.))));
    (!stops.is_empty()).then_some(Gradient { kind, stops, repeat: false, oklab: false, text: gradient_text(a, cx) })
}

/// With `old`, the words and angles of the days of `-webkit-linear-gradient(top, …)`.
fn gradient_text(a: &[Tok], cx: &Cx) -> Rc<str> {
    let parts = split_comma(a);
    // From the top to the bottom is how it goes anyway.
    let skip = parts.len() > 2 && matches!(trim(parts[0]), [Tok::Dim(180., u)] if &**u == "deg") || matches!(trim(parts[0]), [t, Tok::Ws, b] if t.is_ident("to") && b.is_ident("bottom"));
    let one = |t: &Tok| match color(t, cx) {
        Some(c) => c.to_css(),
        None => match length(t, cx) {
            Some(l) => l.to_css(),
            None => super::parse::to_css(std::slice::from_ref(t)),
        },
    };
    let l: Vec<String> = parts[skip as usize..].iter().map(|p| trim(p).iter().map(one).collect::<String>()).collect();
    l.join(", ").into()
}
fn gradient(n: &str, a: &[Tok], repeat: bool, old: bool, cx: &Cx) -> Option<Gradient> {
    let mut parts = split_comma(a);
    // `center, circle cover` used to be what is `circle farthest-corner at center` now.
    let round: Vec<Tok>;
    if old && n == "radial-gradient" {
        let at = parts[0];
        let mut h = vec![];
        if position(at, cx).is_some() {
            parts.remove(0);
        }
        let shape = ["circle", "ellipse", "cover", "contain", "closest-side", "closest-corner", "farthest-side", "farthest-corner"];
        if parts.first().is_some_and(|p| p.iter().any(|t| shape.iter().any(|k| t.is_ident(k)))) {
            h.extend(parts.remove(0).iter().map(|t| match t {
                t if t.is_ident("cover") => Tok::Ident("farthest-corner".into()),
                t if t.is_ident("contain") => Tok::Ident("closest-side".into()),
                t => t.clone(),
            }));
        }
        if position(at, cx).is_some() {
            h.extend([Tok::Ws, Tok::Ident("at".into()), Tok::Ws]);
            h.extend_from_slice(at);
        }
        round = h;
        if !round.is_empty() {
            parts.insert(0, &round);
        }
    }
    let head: Vec<Tok> = parts.first()?.to_vec();
    // Pull `in <space>` out of the prelude.
    let mut oklab = false;
    let mut h: Vec<Tok> = vec![];
    let mut i = 0;
    while i < head.len() {
        if head[i].is_ident("in") {
            oklab = head.get(i + 2).is_some_and(|t| t.is_ident("oklab") || t.is_ident("oklch") || t.is_ident("lab") || t.is_ident("lch"));
            i += 3;
            while head.get(i + 1).is_some_and(|t| ["longer", "shorter", "hue", "increasing", "decreasing"].iter().any(|k| t.is_ident(k))) {
                i += 2;
            }
        } else {
            h.push(head[i].clone());
            i += 1;
        }
    }
    let had_space = h.len() != head.len();
    let h = trim(&h);
    let mut used = had_space;
    let kind = match n {
        "linear-gradient" => {
            let mut k = GradKind::Linear(180.);
            let side = |t: &Tok| ["left", "right", "top", "bottom"].iter().any(|k| t.is_ident(k));
            if h.first().is_some_and(|t| t.is_ident("to") || old && side(t)) {
                let (mut dx, mut dy) = (0., 0.);
                for t in &h[!side(&h[0]) as usize..] {
                    match t {
                        Tok::Ident(i) => match i.to_ascii_lowercase().as_str() {
                            "left" => dx = -1.,
                            "right" => dx = 1.,
                            "top" => dy = -1.,
                            "bottom" => dy = 1.,
                            _ => return None,
                        },
                        Tok::Ws => {}
                        _ => return None,
                    }
                }
                if side(&h[0]) {
                    // It said where to start.
                    (dx, dy) = (-dx, -dy);
                }
                k = match (dx, dy) {
                    (0., -1.) => GradKind::Linear(0.),
                    (1., 0.) => GradKind::Linear(90.),
                    (0., 1.) => GradKind::Linear(180.),
                    (-1., 0.) => GradKind::Linear(270.),
                    _ => GradKind::Corner(dx, dy),
                };
                used = true;
            } else if let Some(a) = h.first().and_then(|t| angle(t, cx)) {
                k = GradKind::Linear(if old { 90. - a } else { a });
                used = true;
            }
            k
        }
        "radial-gradient" | "conic-gradient" => {
            let at = h.iter().position(|t| t.is_ident("at"));
            let pos = match at {
                Some(i) => {
                    used = true;
                    position(&h[i + 1..], cx)?
                }
                None => (Len::Pct(0.5), Len::Pct(0.5)),
            };
            let pre: Vec<&Tok> = h[..at.unwrap_or(h.len())].iter().filter(|t| **t != Tok::Ws).collect();
            if n == "conic-gradient" {
                let mut from = 0.;
                if pre.first().is_some_and(|t| t.is_ident("from")) {
                    from = angle(pre.get(1)?, cx)?;
                    used = true;
                }
                GradKind::Conic { from, pos }
            } else {
                let mut circle = None;
                let mut size = RadSize::FarthestCorner;
                let mut lens = vec![];
                for t in pre {
                    match t {
                        t if t.is_ident("circle") => circle = Some(true),
                        t if t.is_ident("ellipse") => circle = Some(false),
                        t if t.is_ident("closest-side") => size = RadSize::ClosestSide,
                        t if t.is_ident("farthest-side") => size = RadSize::FarthestSide,
                        t if t.is_ident("closest-corner") => size = RadSize::ClosestCorner,
                        t if t.is_ident("farthest-corner") => size = RadSize::FarthestCorner,
                        t => match length(t, cx) {
                            Some(l) => lens.push(l),
                            None => {
                                lens.clear();
                                break;
                            }
                        },
                    }
                    used = true;
                }
                if let Some(l) = lens.first() {
                    circle = circle.or(Some(lens.len() == 1));
                    size = RadSize::Fixed(l.clone(), lens.get(1).unwrap_or(l).clone());
                }
                GradKind::Radial { circle: circle.unwrap_or(false), size, pos }
            }
        }
        _ => return None,
    };
    if used {
        parts.remove(0);
    }
    let mut stops: Vec<(Rgba, Option<Len>)> = vec![];
    let mut hints = vec![];
    let conic = n == "conic-gradient";
    for p in parts {
        let v: Vec<&Tok> = p.iter().filter(|t| **t != Tok::Ws).collect();
        let pos = |t: &Tok| length(t, cx).or_else(|| if conic { angle(t, cx).map(|a| Len::Pct(a / 360.)) } else { None });
        let Some(ci) = v.iter().position(|t| color(t, cx).is_some()) else {
            // A position alone says where the colours around it are mixed half and half.
            let [t] = v[..] else { return None };
            hints.push(stops.len());
            stops.push((Rgba::CLEAR, Some(pos(t)?)));
            continue;
        };
        let c = color(v[ci], cx)?;
        let ps: Vec<Len> = v.iter().enumerate().filter(|(i, _)| *i != ci).map(|(_, t)| pos(t)).collect::<Option<_>>()?;
        if ps.is_empty() {
            stops.push((c, None));
        }
        stops.extend(ps.into_iter().map(|p| (c, Some(p))));
    }
    if stops.is_empty() {
        return None;
    }
    for i in hints {
        let (a, b) = (stops.get(i.checked_sub(1)?)?.0, stops.get(i + 1)?.0);
        stops[i].0 = if oklab { mix_oklab(a, b, 0.5) } else { a.lerp(b, 0.5) };
    }
    Some(Gradient { kind, stops, repeat, oklab, text: gradient_text(a, cx) })
}

impl Gradient {
    /// Fills in missing positions; returns offsets along a line of length `len`, normalised to 0..1.
    pub fn resolve(&self, len: f32) -> Vec<(f32, Rgba)> {
        let n = self.stops.len();
        let l = len.max(1e-3);
        let mut pos: Vec<Option<f32>> = self.stops.iter().map(|(_, p)| p.as_ref().map(|p| p.px(len) / l)).collect();
        if pos[0].is_none() {
            pos[0] = Some(0.);
        }
        if pos[n - 1].is_none() {
            pos[n - 1] = Some(1.);
        }
        let mut mx = f32::MIN;
        for p in pos.iter_mut().flatten() {
            *p = p.max(mx);
            mx = *p;
        }
        let mut i = 0;
        while i < n {
            if pos[i].is_none() {
                let e = (i..n).find(|&k| pos[k].is_some()).unwrap();
                let (a, b) = (pos[i - 1].unwrap(), pos[e].unwrap());
                let cnt = (e - i + 1) as f32;
                for k in i..e {
                    pos[k] = Some(a + (b - a) * (k - i + 1) as f32 / cnt);
                }
                i = e;
            }
            i += 1;
        }
        let v: Vec<(f32, Rgba)> = pos.into_iter().zip(&self.stops).map(|(p, (c, _))| (p.unwrap(), *c)).collect();
        if !self.oklab {
            return v;
        }
        let mut out = vec![v[0]];
        for w in v.windows(2) {
            for k in 1..=8 {
                let t = k as f32 / 8.;
                out.push((w[0].0 + (w[1].0 - w[0].0) * t, mix_oklab(w[0].1, w[1].1, t)));
            }
        }
        out
    }
}

// ---------------------------------------------------------------- easing

#[derive(Clone, Debug, PartialEq)]
pub enum Easing {
    Bezier(f32, f32, f32, f32),
    Steps(u32, bool),
    Linear(Vec<(f32, f32)>),
}

impl Easing {
    pub const EASE: Easing = Easing::Bezier(0.25, 0.1, 0.25, 1.);
    pub fn parse(t: &Tok, cx: &Cx) -> Option<Easing> {
        match t {
            Tok::Ident(i) => Some(match i.to_ascii_lowercase().as_str() {
                "ease" => Easing::EASE,
                "linear" => Easing::Linear(vec![(0., 0.), (1., 1.)]),
                "ease-in" => Easing::Bezier(0.42, 0., 1., 1.),
                "ease-out" => Easing::Bezier(0., 0., 0.58, 1.),
                "ease-in-out" => Easing::Bezier(0.42, 0., 0.58, 1.),
                "step-start" => Easing::Steps(1, true),
                "step-end" => Easing::Steps(1, false),
                _ => return None,
            }),
            Tok::Func(n, a) => {
                let p = split_comma(a);
                match &**n {
                    "cubic-bezier" => {
                        let v: Vec<f32> = p.iter().filter_map(|t| number(t.first()?, cx)).collect();
                        (v.len() == 4).then(|| Easing::Bezier(v[0], v[1], v[2], v[3]))
                    }
                    "steps" => Some(Easing::Steps(number(p.first()?.first()?, cx)?.max(1.) as u32, p.get(1).and_then(|t| t.first()).is_some_and(|t| t.is_ident("start") || t.is_ident("jump-start")))),
                    "linear" => {
                        let mut v: Vec<(Option<f32>, f32)> = vec![];
                        for s in p {
                            let y = s.iter().find_map(|t| if matches!(t, Tok::Pct(_)) { None } else { number(t, cx) })?;
                            let xs: Vec<f32> = s.iter().filter_map(|t| if let Tok::Pct(p) = t { Some(p / 100.) } else { None }).collect();
                            if xs.is_empty() {
                                v.push((None, y));
                            }
                            v.extend(xs.into_iter().map(|x| (Some(x), y)));
                        }
                        let n = v.len();
                        if n < 2 {
                            return None;
                        }
                        v[0].0.get_or_insert(0.);
                        v[n - 1].0.get_or_insert(1.);
                        let mut out: Vec<(f32, f32)> = vec![];
                        for i in 0..n {
                            let x = v[i].0.unwrap_or_else(|| {
                                let e = (i..n).find(|&k| v[k].0.is_some()).unwrap();
                                let prev = out[i - 1].0;
                                prev + (v[e].0.unwrap() - prev) / (e - i + 1) as f32
                            });
                            out.push((x, v[i].1));
                        }
                        Some(Easing::Linear(out))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn at(&self, x: f32) -> f32 {
        match self {
            Easing::Linear(p) => {
                let i = p.iter().rposition(|q| q.0 <= x).unwrap_or(0).min(p.len() - 2);
                let (a, b) = (p[i], p[i + 1]);
                if b.0 == a.0 {
                    b.1
                } else {
                    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
                }
            }
            Easing::Steps(n, start) => {
                let n = *n as f32;
                (((x * n).floor() + *start as u8 as f32) / n).min(1.)
            }
            Easing::Bezier(x1, y1, x2, y2) => {
                if x <= 0. || x >= 1. {
                    return x.clamp(0., 1.);
                }
                let f = |a: f32, b: f32, t: f32| {
                    let u = 1. - t;
                    3. * u * u * t * a + 3. * u * t * t * b + t * t * t
                };
                let (mut lo, mut hi) = (0., 1.);
                for _ in 0..22 {
                    let m = (lo + hi) / 2.;
                    if f(*x1, *x2, m) < x {
                        lo = m
                    } else {
                        hi = m
                    }
                }
                f(*y1, *y2, (lo + hi) / 2.)
            }
        }
    }
}

/// Sorted for binary search.
static NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff), ("beige", 0xf5f5dc), ("bisque", 0xffe4c4),
    ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff), ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0),
    ("chartreuse", 0x7fff00), ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c), ("cyan", 0x00ffff),
    ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9), ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b),
    ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f), ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000), ("darksalmon", 0xe9967a),
    ("darkseagreen", 0x8fbc8f), ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1), ("darkviolet", 0x9400d3),
    ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969), ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0),
    ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff), ("gainsboro", 0xdcdcdc), ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080),
    ("green", 0x008000), ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4), ("indianred", 0xcd5c5c), ("indigo", 0x4b0082),
    ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa), ("lavenderblush", 0xfff0f5), ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6),
    ("lightcoral", 0xf08080), ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899), ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32), ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000),
    ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd), ("mediumorchid", 0xba55d3), ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970), ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1),
    ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080), ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23), ("orange", 0xffa500),
    ("orangered", 0xff4500), ("orchid", 0xda70d6), ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd), ("powderblue", 0xb0e0e6), ("purple", 0x800080),
    ("rebeccapurple", 0x663399), ("red", 0xff0000), ("rosybrown", 0xbc8f8f), ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460),
    ("seagreen", 0x2e8b57), ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd), ("slategray", 0x708090),
    ("slategrey", 0x708090), ("snow", 0xfffafa), ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4), ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8),
    ("tomato", 0xff6347), ("turquoise", 0x40e0d0), ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

#[cfg(test)]
mod tests {
    use super::super::parse::tokenize;
    use super::*;
    fn cx() -> Cx {
        Cx { em: 20., rem: 16., lh: 24., vw: 1000., vh: 500., cqw: 1000., zoom: 1., font: Units::ABOUT, root: (Units::ABOUT, 24.), color: Rgba::BLACK, dark: false, binds: vec![] }
    }
    fn len(s: &str) -> f32 {
        length(&tokenize(s)[0], &cx()).unwrap_or_else(|| panic!("{s}")).px(200.)
    }
    fn col(s: &str) -> String {
        color(&tokenize(s)[0], &cx()).unwrap_or_else(|| panic!("{s}")).to_css()
    }
    #[test]
    fn lengths() {
        for (s, v) in [
            ("10px", 10.), ("2em", 40.), ("50%", 100.), ("10vw", 100.), ("calc(100% - 2 * (1rem + 4px))", 160.), ("min(50%, 30px)", 30.), ("clamp(10px, 50%, 80px)", 80.),
            ("calc(1px * -1)", -1.), ("calc(-1 * 5px)", -5.), ("max(1px, 2px + 3px)", 5.), ("calc(calc(1px*2)/4)", 0.5), ("calc(infinity * 1px)", 33554432.), ("calc(1rem / 2 + -3px)", 5.), ("0", 0.),
        ] {
            assert!((len(s) - v).abs() < 0.01, "{s} = {}", len(s));
        }
    }
    #[test]
    fn colors() {
        for (s, v) in [
            ("#abc", "rgb(170, 187, 204)"), ("red", "rgb(255, 0, 0)"), ("rgba(1,2,3,.5)", "rgba(1, 2, 3, 0.5)"), ("rgb(100% 0 0 / 50%)", "rgba(255, 0, 0, 0.5)"),
            ("hsl(120 100% 50%)", "rgb(0, 255, 0)"), ("oklch(0.628 0.2577 29.23)", "rgb(255, 0, 0)"), ("lab(100% 0 0)", "rgb(255, 255, 255)"), ("color-mix(in srgb, red 25%, blue)", "rgb(64, 0, 191)"),
            ("color-mix(in srgb, red 22%, transparent)", "rgba(255, 0, 0, 0.22)"), ("rgb(from red r g b / .5)", "rgba(255, 0, 0, 0.5)"), ("hwb(0 0% 0%)", "rgb(255, 0, 0)"),
            ("color-mix(in hsl, red, blue)", "rgb(255, 0, 255)"), ("color-mix(in hsl longer hue, red, blue)", "rgb(0, 255, 0)"), ("color-mix(in oklch, transparent, red)", "rgba(255, 0, 0, 0.5)"), ("#ff000080", "rgba(255, 0, 0, 0.5)"),
        ] {
            assert_eq!(col(s), v, "{s}");
        }
    }
    #[test]
    fn gradients() {
        let g = |s: &str| match image(&tokenize(s)[0], &cx()) {
            Some(Image::Gradient(g)) => g,
            _ => panic!("{s}"),
        };
        assert_eq!(g("linear-gradient(red, blue)").kind, GradKind::Linear(180.));
        assert_eq!(g("linear-gradient(to right in oklab, red 10%, blue)").kind, GradKind::Linear(90.));
        assert_eq!(g("linear-gradient(red,green,blue)").resolve(1.)[1].0, 0.5);
        assert!(matches!(&g("radial-gradient(120% 90% at 70% 110%, red 0%, transparent 60%)").kind, GradKind::Radial { circle: false, size: RadSize::Fixed(..), .. }));
        assert_eq!(g("-webkit-linear-gradient(top, red, blue)").kind, GradKind::Linear(180.));
        assert_eq!(g("-webkit-linear-gradient(left top, red, blue)").kind, GradKind::Corner(1., 1.));
        assert_eq!(g("-webkit-linear-gradient(45deg, red, blue)").kind, GradKind::Linear(45.));
        assert_eq!(g("-webkit-linear-gradient(0deg, red, blue)").kind, GradKind::Linear(90.));
        assert_eq!(g("-webkit-gradient(linear, left top, left bottom, from(red), color-stop(50%, lime), to(blue))").stops.len(), 3);
        assert_eq!(g("-webkit-gradient(linear, 0 0, 100% 0, from(red), to(blue))").kind, GradKind::Linear(90.));
        assert!(matches!(&g("-webkit-radial-gradient(center, circle cover, red, blue)").kind, GradKind::Radial { circle: true, size: RadSize::FarthestCorner, .. }));
        assert_eq!(g("linear-gradient(red, 30%, blue)").stops[1].1, Some(Len::Pct(0.3)));
        assert!(matches!(&g("radial-gradient(circle, red, transparent 65%)").kind, GradKind::Radial { circle: true, .. }));
    }
    #[test]
    fn easing() {
        assert!((Easing::EASE.at(0.5) - 0.8024).abs() < 0.01);
        assert_eq!(Easing::Steps(4, false).at(0.3), 0.25);
    }
}
