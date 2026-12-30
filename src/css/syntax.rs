//! What `@property` and `CSS.registerProperty` say that a custom property takes, and values computed by it:
//! `1em` in a property that is a `<length>` is inherited as pixels.
use super::parse::{split_comma, trim, Tok};
use super::style::{cx_for, Style};
use super::values::{angle, color, length, number, time, Cx, Len};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Type(&'static str),
    Word(Rc<str>),
}
/// One way to write a value: how it is made up, and `+` or `#` if it is a list.
#[derive(Clone, Debug, PartialEq)]
struct Part(Kind, Option<char>);

#[derive(Clone, Debug, PartialEq)]
pub struct Syntax(Vec<Part>);

const TYPES: [&str; 15] = [
    "length", "number", "percentage", "length-percentage", "string", "color", "image", "url", "integer", "angle", "time", "resolution", "transform-function", "transform-list", "custom-ident",
];

fn reserved(s: &str) -> bool {
    ["initial", "inherit", "unset", "revert", "revert-layer", "default"].iter().any(|k| s.eq_ignore_ascii_case(k))
}

impl Syntax {
    /// `Some(None)` is `*`: anything goes, and stays as it is written.
    #[allow(clippy::option_option)]
    pub fn parse(s: &str) -> Option<Option<Syntax>> {
        let s = s.trim();
        if s == "*" {
            return Some(None);
        }
        let parts = s.split('|').take(256).map(|p| {
            let p = p.trim();
            let many = p.chars().last().filter(|c| "+#".contains(*c));
            let p = if many.is_some() { &p[..p.len() - 1] } else { p };
            let kind = match p.strip_prefix('<') {
                Some(t) => Kind::Type(TYPES.iter().find(|k| t.strip_suffix('>') == Some(k))?),
                None => match &super::parse::tokenize(p)[..] {
                    [Tok::Ident(i)] if !reserved(i) => Kind::Word(i.clone()),
                    _ => return None,
                },
            };
            (kind != Kind::Type("transform-list") || many.is_none()).then_some(Part(kind, many))
        });
        parts.collect::<Option<Vec<_>>>().map(|p| Some(Syntax(p)))
    }

    /// The computed value, if it is one of this kind.
    pub fn compute(&self, v: &[Tok], cx: &Cx) -> Option<Rc<[Tok]>> {
        let v = trim(v);
        self.0.iter().find_map(|Part(kind, many)| {
            let items: Vec<&[Tok]> = match many {
                Some('#') => split_comma(v),
                None if *kind != Kind::Type("transform-list") => vec![v],
                _ => v.split(|t| *t == Tok::Ws).filter(|t| !t.is_empty()).collect(),
            };
            let mut out = vec![];
            for (i, t) in items.iter().enumerate() {
                match many {
                    _ if i == 0 => {}
                    Some('#') => out.extend([Tok::Comma, Tok::Ws]),
                    _ => out.push(Tok::Ws),
                }
                let [t] = trim(t) else { return None };
                out.push(one(kind, t, cx)?);
            }
            (!out.is_empty()).then(|| out.into())
        })
    }
}

fn one(kind: &Kind, t: &Tok, cx: &Cx) -> Option<Tok> {
    let kind = match kind {
        Kind::Word(w) => return matches!(t, Tok::Ident(i) if i == w).then(|| t.clone()),
        Kind::Type(k) => *k,
    };
    let func = |ends: &[&str]| matches!(t, Tok::Func(n, _) if ends.iter().any(|e| n.to_ascii_lowercase().ends_with(e)));
    let len = |pct: bool| match length(t, cx)? {
        Len::Px(p) => Some(Tok::Dim(p, "px".into())),
        Len::Pct(p) if pct => Some(Tok::Pct(p * 100.)),
        _ if pct => Some(absolute(t, cx)),
        _ => None,
    };
    let fine = match kind {
        "length" => return len(false),
        "length-percentage" => return len(true),
        "percentage" => return len(true).filter(|t| matches!(t, Tok::Pct(_))),
        "number" => return number(t, cx).map(|n| Tok::Num(if let Tok::Num(n) = t { *n } else { n as f64 })),
        "integer" => {
            return match t {
                Tok::Num(n) => (n.fract() == 0.).then(|| t.clone()),
                _ => number(t, cx).map(|n| Tok::Num((n as f64 + 0.5).floor())),
            }
        }
        "angle" => return angle(t, cx).filter(|_| !matches!(t, Tok::Num(_))).map(|a| Tok::Dim(a, "deg".into())),
        "time" => return time(t, cx).map(|a| Tok::Dim(a, "s".into())),
        "resolution" => matches!(t, Tok::Dim(n, u) if *n >= 0. && ["dpi", "dpcm", "dppx", "x"].iter().any(|k| u.eq_ignore_ascii_case(k))),
        "string" => matches!(t, Tok::Str(_)),
        // Names and numbers of the old kind all become `rgb()`; `currentcolor` goes on meaning the element that uses it.
        "color" => {
            let c = color(t, cx)?;
            let old = match t {
                Tok::Ident(i) => !i.eq_ignore_ascii_case("currentcolor"),
                Tok::Func(n, a) => ["rgb", "rgba", "hsl", "hsla", "hwb"].contains(&&**n) && !a.first().is_some_and(|t| t.is_ident("from")),
                _ => true,
            };
            return if old { super::parse::tokenize(&c.to_css()).pop() } else { Some(absolute(t, cx)) };
        }
        "url" => matches!(t, Tok::Url(_)) || func(&["url", "src"]),
        "image" => matches!(t, Tok::Url(_)) || func(&["url", "src", "gradient", "image", "image-set", "cross-fade", "element", "paint"]),
        "custom-ident" => matches!(t, Tok::Ident(i) if !reserved(i)),
        _ => matches!(t, Tok::Func(..)) && super::style::supports_decl(&super::parse::Decl { prop: crate::dom::Atom::new("transform"), value: [t.clone()].into(), important: false, var: false }),
    };
    fine.then(|| absolute(t, cx))
}

/// What it starts as, if all that is said of a property holds: `None` if there is no such property.
#[allow(clippy::option_option)]
pub fn initial(syntax: &Option<Syntax>, v: Option<Rc<[Tok]>>) -> Option<Option<Rc<[Tok]>>> {
    let Some(s) = syntax else { return Some(v) };
    let v = v.filter(|v| alone(v))?;
    s.compute(&v, &cx_for(&Style::default(), 16., 1280., 800., false)).map(Some)
}

/// The same with lengths that go by a font or the window in pixels.
fn absolute(t: &Tok, cx: &Cx) -> Tok {
    match t {
        Tok::Dim(_, u) if !u.eq_ignore_ascii_case("px") => match length(t, cx) {
            Some(Len::Px(p)) => Tok::Dim(p, "px".into()),
            _ => t.clone(),
        },
        Tok::Func(n, a) => Tok::Func(n.clone(), a.iter().map(|t| absolute(t, cx)).collect()),
        Tok::Paren(a) => Tok::Paren(a.iter().map(|t| absolute(t, cx)).collect()),
        _ => t.clone(),
    }
}

/// Whether it means the same on every element, as an `initial-value` has to.
fn alone(v: &[Tok]) -> bool {
    v.iter().all(|t| match t {
        Tok::Dim(_, u) => !["em", "rem", "ex", "rex", "ch", "rch", "cap", "rcap", "ic", "ric", "lh", "rlh"].iter().any(|k| u.eq_ignore_ascii_case(k)) && !u.to_ascii_lowercase().starts_with("cq"),
        Tok::Func(n, a) => &**n != "var" && alone(a),
        Tok::Paren(a) => alone(a),
        Tok::Ident(i) => !reserved(i) || i.eq_ignore_ascii_case("default"),
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::super::parse::{to_css, tokenize};
    use super::*;
    #[test]
    fn values_of_a_kind() {
        let cx = Cx { em: 20., ..cx_for(&Style::default(), 16., 1000., 500., false) };
        let get = |s: &str, v: &str| Syntax::parse(s).unwrap().unwrap().compute(&tokenize(v), &cx).map(|t| to_css(&t)).unwrap_or("-".into());
        for (s, v, want) in [
            ("<length>", "calc(1em / 2)", "10px"),
            ("<length>", "0", "0px"),
            ("<length>", "10%", "-"),
            ("<length-percentage>", "10%", "10%"),
            ("<length-percentage>", "calc(10% + 1em)", "calc(10% + 20px)"),
            ("<length>+", "1px 2em", "1px 40px"),
            ("<length>#", "1px, 2rem", "1px, 32px"),
            ("<angle>", "0.5turn", "180deg"),
            ("<angle>", "0", "-"),
            ("<number>", "calc(1 + 2)", "3"),
            ("<number>", "1px", "-"),
            ("<integer>", "1.5", "-"),
            ("<color>", "blue", "rgb(0, 0, 255)"),
            ("<color>", "currentcolor", "currentcolor"),
            ("<color>", "blau", "-"),
            ("small | <integer>", "small", "small"),
            ("small | <integer>", "7", "7"),
            ("small | <integer>", "large", "-"),
            ("<time>", "200ms", "0.2s"),
        ] {
            assert_eq!(get(s, v), want, "{s} {v}");
        }
        assert_eq!(Syntax::parse("*"), Some(None));
        ["", "<size>", "<length", "a b", "inherit", "<transform-list>+", "a|"].iter().for_each(|s| assert_eq!(Syntax::parse(s), None, "{s}"));
        assert!(alone(&tokenize("calc(1px + 2vw)")) && !alone(&tokenize("calc(1px + 2em)")) && !alone(&tokenize("inherit")));
    }
}
