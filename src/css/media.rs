//! Media queries: which ones apply, and how they read.
use super::cascade::Env;
use super::parse::{name_css, split_comma, to_css, trim, Tok};
use super::values::{density, length_px, num, number, Cx, Rgba};
use std::cmp::Ordering::*;
use std::fmt::Write;

/// One query of the list. What could not be understood reads and counts as `not all`.
pub struct Query {
    /// `not` or `only`.
    pre: Option<bool>,
    kind: Option<String>,
    cond: Option<Cond>,
}
enum Cond {
    Not(Box<Cond>),
    /// With `and`, or else with `or`.
    Join(bool, Vec<Cond>),
    Group(Box<Cond>),
    Is(Feature),
    /// What a later standard may know. Whether it applies is not known, and neither with `not`.
    Other(String),
}
struct Feature {
    /// Without `min-` and `max-`.
    name: String,
    text: String,
    test: Test,
    /// Whether almost the same is the same: sizes need not be whole, and are rounded on the way.
    near: bool,
}
enum Test {
    Some,
    Word(String),
    /// What the value has to be for each comparison, the value itself is on the left.
    Num(Vec<(Cmp, f32)>),
}
#[derive(Clone, Copy, PartialEq)]
enum Cmp {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Length,
    Ratio,
    Density,
    Plain,
    Whole,
    Words(&'static [&'static str]),
}

/// The type of a feature, and what it is here.
fn feature(name: &str) -> Option<Kind> {
    Some(match name {
        "width" | "height" | "device-width" | "device-height" => Kind::Length,
        "aspect-ratio" | "device-aspect-ratio" => Kind::Ratio,
        "resolution" => Kind::Density,
        "-webkit-device-pixel-ratio" => Kind::Plain,
        "color" | "color-index" | "monochrome" | "grid" | "-webkit-transform-3d" => Kind::Whole,
        "orientation" => Kind::Words(&["portrait", "landscape"]),
        "scan" => Kind::Words(&["interlace", "progressive"]),
        "update" => Kind::Words(&["none", "slow", "fast"]),
        "overflow-block" => Kind::Words(&["none", "scroll", "paged"]),
        "overflow-inline" => Kind::Words(&["none", "scroll"]),
        "color-gamut" => Kind::Words(&["srgb", "p3", "rec2020"]),
        "dynamic-range" | "video-dynamic-range" => Kind::Words(&["standard", "high"]),
        "pointer" | "any-pointer" => Kind::Words(&["none", "coarse", "fine"]),
        "hover" | "any-hover" => Kind::Words(&["none", "hover"]),
        "scripting" => Kind::Words(&["none", "initial-only", "enabled"]),
        "forced-colors" => Kind::Words(&["none", "active"]),
        "prefers-color-scheme" => Kind::Words(&["light", "dark"]),
        "prefers-contrast" => Kind::Words(&["no-preference", "more", "less", "custom"]),
        "prefers-reduced-motion" | "prefers-reduced-transparency" => Kind::Words(&["no-preference", "reduce"]),
        "display-mode" => Kind::Words(&["fullscreen", "standalone", "minimal-ui", "browser", "picture-in-picture", "window-controls-overlay"]),
        _ => return None,
    })
}
/// The value of a feature that is a number.
fn amount(name: &str, e: &Env) -> f32 {
    match name {
        "width" | "device-width" => e.vw,
        "height" | "device-height" => e.vh,
        "aspect-ratio" | "device-aspect-ratio" => e.vw / e.vh.max(1.),
        "resolution" | "-webkit-device-pixel-ratio" => e.dpr,
        "color" => 8.,
        "-webkit-transform-3d" => 1.,
        _ => 0.,
    }
}
/// The value of a feature that is a word.
fn word(name: &str, e: &Env) -> &'static str {
    match name {
        "orientation" if e.vw > e.vh => "landscape",
        "orientation" => "portrait",
        "update" => "fast",
        "pointer" | "any-pointer" => "fine",
        "overflow-block" | "overflow-inline" => "scroll",
        "color-gamut" => "srgb",
        "dynamic-range" | "video-dynamic-range" => "standard",
        "hover" | "any-hover" => "hover",
        "scripting" => "enabled",
        "prefers-color-scheme" if e.dark => "dark",
        "prefers-color-scheme" => "light",
        "prefers-reduced-motion" if e.reduced_motion => "reduce",
        "prefers-contrast" | "prefers-reduced-transparency" | "prefers-reduced-motion" => "no-preference",
        "display-mode" => "browser",
        _ => "none",
    }
}

fn cx(vw: f32, vh: f32) -> Cx {
    Cx { em: 16., rem: 16., lh: 19., vw, vh, cqw: vw, zoom: 1., ch: 0.5, color: Rgba::BLACK, dark: false, binds: vec![] }
}

/// A number of the given type, and how it reads.
fn amount_of(t: &[&Tok], k: Kind, cx: &Cx) -> Option<(f32, String)> {
    let plain = |t: &Tok| match t {
        Tok::Num(_) | Tok::Func(..) => number(t, cx),
        _ => None,
    };
    let text = |t: &Tok| match t {
        Tok::Num(n) => num(*n as f32),
        Tok::Dim(n, u) => num(*n) + &u.to_ascii_lowercase(),
        t => to_css(std::slice::from_ref(t)),
    };
    Some(match (k, t) {
        (Kind::Length, [t]) => (length_px(t, cx)?, text(t)),
        (Kind::Density, [t @ (Tok::Dim(..) | Tok::Func(..))]) => (density(t, cx)?, text(t)),
        (Kind::Plain, [t]) => (plain(t)?, text(t)),
        (Kind::Whole, [t]) => (plain(t).filter(|n| n.fract() == 0.)?, text(t)),
        (Kind::Ratio, [a, r @ ..]) => {
            let (b, bt) = match r {
                [] => (1., "1".into()),
                [Tok::Delim('/'), b] => (plain(b)?, text(b)),
                _ => return None,
            };
            let v = plain(a).filter(|a| *a >= 0. && b >= 0.)?;
            (v / b, format!("{} / {bt}", text(a)))
        }
        _ => return None,
    })
}

/// What stands within the brackets of a feature.
fn test(t: &[Tok], cx: &Cx) -> Option<Cond> {
    let w: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    let name = |t: &Tok| match t {
        Tok::Ident(n) => Some(n.to_ascii_lowercase()),
        _ => None,
    };
    if let [n] = w[..] {
        let n = name(n)?;
        feature(&n)?;
        return Some(Cond::Is(Feature { text: n.clone(), name: n, test: Test::Some, near: false }));
    }
    if let [n, Tok::Colon, v @ ..] = &w[..] {
        let n = name(n)?;
        // `-webkit-min-device-pixel-ratio` has it in the middle.
        let (web, bare) = n.strip_prefix("-webkit-").map_or(("", &n[..]), |r| ("-webkit-", r));
        let (cmp, bare) = match (bare.strip_prefix("min-"), bare.strip_prefix("max-")) {
            (Some(b), _) => (Cmp::Ge, b),
            (_, Some(b)) => (Cmp::Le, b),
            _ => (Cmp::Eq, bare),
        };
        let base = format!("{web}{bare}");
        let (text, test) = match feature(&base)? {
            Kind::Words(l) => {
                let [v] = v else { return None };
                let v = name(v)?;
                (cmp == Cmp::Eq && l.contains(&&v[..])).then_some(())?;
                (format!("{n}: {v}"), Test::Word(v))
            }
            k => {
                let (v, s) = amount_of(v, k, cx)?;
                if matches!(&base[..], "grid" | "-webkit-transform-3d") && (cmp != Cmp::Eq || v != 0. && v != 1.) {
                    return None;
                }
                (format!("{n}: {s}"), Test::Num(vec![(cmp, v)]))
            }
        };
        return Some(Cond::Is(Feature { name: base, text, test, near: true }));
    }
    // `(400px <= width < 700px)`
    let (mut parts, mut ops) = (vec![vec![]], vec![]);
    let mut it = t.iter().peekable();
    while let Some(t) = it.next() {
        match t {
            Tok::Delim(c @ ('<' | '>' | '=')) => {
                let eq = *c != '=' && it.next_if(|t| **t == Tok::Delim('=')).is_some();
                ops.push(match (c, eq) {
                    ('<', false) => Cmp::Lt,
                    ('<', true) => Cmp::Le,
                    ('>', false) => Cmp::Gt,
                    ('>', true) => Cmp::Ge,
                    _ => Cmp::Eq,
                });
                parts.push(vec![]);
            }
            Tok::Ws => {}
            t => parts.last_mut()?.push(t),
        }
    }
    let at = parts.iter().position(|p| matches!(p[..], [Tok::Ident(_)]))?;
    let n = name(parts[at][0])?;
    let k = feature(&n).filter(|k| !matches!(k, Kind::Words(_)) && n != "grid" && !n.starts_with('-'))?;
    let down = |c: &Cmp| matches!(c, Cmp::Gt | Cmp::Ge);
    match &ops[..] {
        [_] => {}
        [a, b] if at == 1 && *a != Cmp::Eq && *b != Cmp::Eq && down(a) == down(b) => {}
        _ => return None,
    }
    let (mut l, mut text) = (vec![], String::new());
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            text += match ops[i - 1] {
                Cmp::Lt => " < ",
                Cmp::Le => " <= ",
                Cmp::Eq => " = ",
                Cmp::Ge => " >= ",
                Cmp::Gt => " > ",
            };
        }
        if i == at {
            text += &n;
            continue;
        }
        let (v, t) = amount_of(p, k, cx)?;
        text += &t;
        l.push(if i < at {
            let turned = match ops[i] {
                Cmp::Lt => Cmp::Gt,
                Cmp::Le => Cmp::Ge,
                Cmp::Eq => Cmp::Eq,
                Cmp::Ge => Cmp::Le,
                Cmp::Gt => Cmp::Lt,
            };
            (turned, v)
        } else {
            (ops[i - 1], v)
        });
    }
    Some(Cond::Is(Feature { name: n, text, test: Test::Num(l), near: false }))
}

/// `(…)` or what has the form of a function.
fn group(t: &Tok, cx: &Cx, deep: u32) -> Option<Cond> {
    match t {
        Tok::Paren(p) => {
            let p = trim(p);
            if p.is_empty() {
                return Some(Cond::Other("()".into()));
            }
            if deep > 40 {
                return None;
            }
            if let Some(c) = test(p, cx) {
                return Some(c);
            }
            let nested = matches!(p[0], Tok::Paren(_) | Tok::Func(..)) || p[0].is_ident("not");
            Some(nested.then(|| condition(p, cx, true, deep + 1)).flatten().map_or_else(|| Cond::Other(format!("({})", to_css(p))), |c| Cond::Group(c.into())))
        }
        Tok::Func(..) => Some(Cond::Other(to_css(std::slice::from_ref(t)))),
        _ => None,
    }
}
fn condition(t: &[Tok], cx: &Cx, or: bool, deep: u32) -> Option<Cond> {
    let w: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    if w.first()?.is_ident("not") {
        let [_, t] = w[..] else { return None };
        return Some(Cond::Not(group(t, cx, deep)?.into()));
    }
    let first = group(w[0], cx, deep)?;
    if w.len() == 1 {
        return Some(first);
    }
    let and = w[1].is_ident("and");
    let mut l = vec![first];
    for p in w[1..].chunks(2) {
        let [j, t] = p else { return None };
        (j.is_ident(if and { "and" } else { "or" }) && (and || or)).then_some(())?;
        l.push(group(t, cx, deep)?);
    }
    Some(Cond::Join(and, l))
}

impl Query {
    fn parse(t: &[Tok], cx: &Cx) -> Option<Query> {
        if matches!(t.first()?, Tok::Paren(_) | Tok::Func(..)) || t[0].is_ident("not") && matches!(trim(&t[1..]).first(), Some(Tok::Paren(_) | Tok::Func(..))) {
            return Some(Query { pre: None, kind: None, cond: Some(condition(t, cx, true, 0)?) });
        }
        let pre = if t[0].is_ident("not") { Some(false) } else { t[0].is_ident("only").then_some(true) };
        let t = trim(&t[pre.is_some() as usize..]);
        let Tok::Ident(kind) = t.first()? else { return None };
        let kind = kind.to_ascii_lowercase();
        if matches!(&kind[..], "only" | "not" | "and" | "or" | "layer") {
            return None;
        }
        let cond = match trim(&t[1..]) {
            [] => None,
            [and, r @ ..] if and.is_ident("and") => Some(condition(trim(r), cx, false, 0)?),
            _ => return None,
        };
        Some(Query { pre, kind: Some(kind), cond })
    }
    fn on(&self, e: &Env) -> bool {
        let kind = self.kind.as_deref().is_none_or(|k| k == "all" || k == "screen");
        let all = match self.cond.as_ref().map(|c| c.on(e)) {
            // One of a `not` in front as well.
            Some(None) if kind => return false,
            c => kind && c.flatten() != Some(false),
        };
        all != (self.pre == Some(false))
    }
    fn text(&self, s: &mut String) {
        match self.pre {
            Some(true) => *s += "only ",
            Some(false) => *s += "not ",
            None => {}
        }
        match &self.kind {
            Some(k) if k != "all" || self.pre.is_some() || self.cond.is_none() => {
                *s += &name_css(k);
                if self.cond.is_some() {
                    *s += " and ";
                }
            }
            _ => {}
        }
        if let Some(c) = &self.cond {
            c.text(s);
        }
    }
}
impl Cond {
    fn on(&self, e: &Env) -> Option<bool> {
        match self {
            Cond::Not(c) => c.on(e).map(|b| !b),
            Cond::Group(c) => c.on(e),
            Cond::Other(_) => None,
            // One that decides is enough.
            Cond::Join(and, l) => l.iter().map(|c| c.on(e)).reduce(|a, b| if a == Some(!and) || b == Some(!and) { Some(!and) } else { a.and(b) })?,
            Cond::Is(f) => Some(match &f.test {
                Test::Some => match feature(&f.name)? {
                    Kind::Words(_) => !matches!(word(&f.name, e), "none" | "no-preference"),
                    _ => amount(&f.name, e) != 0.,
                },
                Test::Word(v) => word(&f.name, e) == v,
                Test::Num(l) => {
                    let is = amount(&f.name, e);
                    l.iter().all(|(c, v)| {
                        let o = if f.near && (is - v).abs() < 0.01 { Equal } else { is.partial_cmp(v).unwrap_or(Less) };
                        match c {
                            Cmp::Lt => o == Less,
                            Cmp::Le => o != Greater,
                            Cmp::Eq => o == Equal,
                            Cmp::Ge => o != Less,
                            Cmp::Gt => o == Greater,
                        }
                    })
                }
            }),
        }
    }
    fn text(&self, s: &mut String) {
        match self {
            Cond::Not(c) => {
                *s += "not ";
                c.text(s);
            }
            Cond::Group(c) => {
                s.push('(');
                c.text(s);
                s.push(')');
            }
            Cond::Join(and, l) => l.iter().enumerate().for_each(|(i, c)| {
                if i > 0 {
                    *s += if *and { " and " } else { " or " };
                }
                c.text(s);
            }),
            Cond::Is(f) => write!(s, "({})", f.text).unwrap(),
            Cond::Other(t) => *s += t,
        }
    }
}

/// Whether one of the queries applies. An empty list always does.
pub fn matches(t: &[Tok], e: &Env) -> bool {
    let t = trim(t);
    t.is_empty() || split_comma(t).iter().any(|q| Query::parse(q, &cx(e.vw, e.vh)).is_some_and(|q| q.on(e)))
}
/// Each of the queries the way scripts read it.
pub fn texts(t: &[Tok]) -> Vec<String> {
    let t = trim(t);
    if t.is_empty() {
        return vec![];
    }
    let one = |q: &&[Tok]| {
        let mut s = String::new();
        match Query::parse(q, &cx(0., 0.)) {
            Some(q) => q.text(&mut s),
            None => s += "not all",
        }
        s
    };
    split_comma(t).iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How a list of queries reads, and whether it applies.
    fn of(q: &str) -> (String, bool) {
        let t = super::super::parse::tokenize(q);
        (texts(&t).join(", "), matches(&t, &Env { vw: 1000., vh: 600., dpr: 1., dark: true, reduced_motion: false }))
    }
    #[test]
    fn queries() {
        for (q, text, on) in [
            ("", "", true),
            ("SCREEN", "screen", true),
            ("print, all and (Min-Width: 400PX)", "print, (min-width: 400px)", true),
            ("not all and (min-width:2000px)", "not all and (min-width: 2000px)", true),
            ("only screen and (max-width:999px)", "only screen and (max-width: 999px)", false),
            ("(400px<=width<1000px)", "(400px <= width < 1000px)", false),
            ("(1000px >= width) and (height = 600px)", "(1000px >= width) and (height = 600px)", true),
            ("(width > 1px < 5px)", "(width > 1px < 5px)", false),
            ("(width < 5px > 1px)", "(width < 5px > 1px)", false),
            ("(aspect-ratio: 5/3)", "(aspect-ratio: 5 / 3)", true),
            ("(min-aspect-ratio: 2)", "(min-aspect-ratio: 2 / 1)", false),
            ("(-webkit-min-device-pixel-ratio: 1) and (min-resolution: 1dppx)", "(-webkit-min-device-pixel-ratio: 1) and (min-resolution: 1dppx)", true),
            ("(prefers-color-scheme:DARK)", "(prefers-color-scheme: dark)", true),
            ("(hover) and (not (pointer:coarse))", "(hover) and (not (pointer: coarse))", true),
            ("(hover) or (monochrome)", "(hover) or (monochrome)", true),
            // Words and numbers that there are not.
            ("(hover: 3)", "(hover: 3)", false),
            ("(min-hover: hover)", "(min-hover: hover)", false),
            ("(grid: 2)", "(grid: 2)", false),
            ("(color: 0.5)", "(color: 0.5)", false),
            // What is not known does not apply, and not either with `not`, but one of two is enough.
            ("(what: ever)", "(what: ever)", false),
            ("not (what: ever)", "not (what: ever)", false),
            ("(hover) or (what: ever)", "(hover) or (what: ever)", true),
            ("(hover) and (width) or (height)", "not all", false),
            ("screen and (hover) or (height)", "not all", false),
            ("and", "not all", false),
            ("screen (hover)", "not all", false),
            ("()", "()", false),
            ("(scan: progressive)", "(scan: progressive)", false),
        ] {
            assert_eq!(of(q), (text.to_string(), on), "{q}");
        }
        // However deep: an answer, and no crash.
        of(&("(".repeat(5000) + "hover" + &")".repeat(5000)));
        of(&("(not ".repeat(3000) + "(hover)" + &")".repeat(3000)));
    }
}
