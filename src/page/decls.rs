//! Declarations as all browsers write them: `margin: 1px 0px 0px` for `margin:0;margin-top:1px`. Styles are kept as text, so
//! parts are put together here whenever a script writes or reads one.
use super::js::{covers, usual};
use crate::css::parse::{split_comma, trim, Decl, Tok};
use crate::dom::Atom;

/// Shorthands whose parts are next to each other, and the longest ones first, as `border` has parts that are shorthands.
const PARTS: &[(&str, &[&str])] = &[
    ("margin", &["margin-top", "margin-right", "margin-bottom", "margin-left"]),
    ("padding", &["padding-top", "padding-right", "padding-bottom", "padding-left"]),
    ("inset", &["top", "right", "bottom", "left"]),
    ("border-width", &["border-top-width", "border-right-width", "border-bottom-width", "border-left-width"]),
    ("border-style", &["border-top-style", "border-right-style", "border-bottom-style", "border-left-style"]),
    ("border-color", &["border-top-color", "border-right-color", "border-bottom-color", "border-left-color"]),
    ("scroll-margin", &["scroll-margin-top", "scroll-margin-right", "scroll-margin-bottom", "scroll-margin-left"]),
    ("scroll-padding", &["scroll-padding-top", "scroll-padding-right", "scroll-padding-bottom", "scroll-padding-left"]),
    ("border-radius", &["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"]),
    ("border-image", &["border-image-source", "border-image-slice", "border-image-width", "border-image-outset", "border-image-repeat"]),
    ("overflow", &["overflow-x", "overflow-y"]),
    ("gap", &["row-gap", "column-gap"]),
    ("place-items", &["align-items", "justify-items"]),
    ("place-content", &["align-content", "justify-content"]),
    ("place-self", &["align-self", "justify-self"]),
    ("background-position", &["background-position-x", "background-position-y"]),
    ("flex-flow", &["flex-direction", "flex-wrap"]),
    ("position-try", &["position-try-order", "position-try-fallbacks"]),
    ("margin-block", &["margin-block-start", "margin-block-end"]),
    ("margin-inline", &["margin-inline-start", "margin-inline-end"]),
    ("padding-block", &["padding-block-start", "padding-block-end"]),
    ("padding-inline", &["padding-inline-start", "padding-inline-end"]),
    ("inset-block", &["inset-block-start", "inset-block-end"]),
    ("inset-inline", &["inset-inline-start", "inset-inline-end"]),
    ("outline", &["outline-color", "outline-style", "outline-width"]),
    ("list-style", &["list-style-position", "list-style-image", "list-style-type"]),
    ("grid-area", &["grid-row-start", "grid-column-start", "grid-row-end", "grid-column-end"]),
    ("grid-row", &["grid-row-start", "grid-row-end"]),
    ("grid-column", &["grid-column-start", "grid-column-end"]),
    ("flex", &["flex-grow", "flex-shrink", "flex-basis"]),
    ("border-top", &["border-top-width", "border-top-style", "border-top-color"]),
    ("border-right", &["border-right-width", "border-right-style", "border-right-color"]),
    ("border-bottom", &["border-bottom-width", "border-bottom-style", "border-bottom-color"]),
    ("border-left", &["border-left-width", "border-left-style", "border-left-color"]),
];
const SIDES: [&str; 4] = ["border-top", "border-right", "border-bottom", "border-left"];
type Words = Vec<Tok>;

/// The parts of shorthands that are not put together from them here, in the order in which others list them.
const LISTED: &[(&str, &[&str])] = &[
    ("background", &["background-image", "background-position-x", "background-position-y", "background-size", "background-repeat", "background-attachment", "background-origin", "background-clip", "background-color"]),
    ("font", &["font-style", "font-variant-caps", "font-variant-ligatures", "font-variant-numeric", "font-variant-east-asian", "font-variant-alternates", "font-size-adjust", "font-language-override", "font-kerning", "font-optical-sizing", "font-feature-settings", "font-variation-settings", "font-variant-position", "font-variant-emoji", "font-weight", "font-stretch", "font-size", "line-height", "font-family"]),
    ("transition", &["transition-behavior", "transition-duration", "transition-timing-function", "transition-delay", "transition-property"]),
    ("animation", &["animation-duration", "animation-timing-function", "animation-delay", "animation-iteration-count", "animation-direction", "animation-fill-mode", "animation-play-state", "animation-name"]),
    ("columns", &["column-width", "column-count"]),
    ("column-rule", &["column-rule-width", "column-rule-style", "column-rule-color"]),
    ("text-emphasis", &["text-emphasis-style", "text-emphasis-color"]),
];
/// The parts that `short` is known here to have.
pub fn parts(short: &str) -> &'static [&'static str] {
    PARTS.iter().chain(LISTED).find(|x| x.0 == short).map_or(&[], |x| x.1)
}
pub fn wide(t: &Tok) -> bool {
    matches!(t, Tok::Ident(w) if ["inherit", "initial", "unset", "revert", "revert-layer"].iter().any(|k| w.eq_ignore_ascii_case(k)))
}
fn words(t: &[Tok]) -> Words {
    t.iter().filter(|t| **t != Tok::Ws).cloned().collect()
}
pub fn spread(l: &[Tok]) -> Words {
    l.iter().enumerate().flat_map(|(i, t)| (i > 0).then_some(Tok::Ws).into_iter().chain([t.clone()])).collect()
}
fn word(s: &str) -> Tok {
    Tok::Ident(s.into())
}
fn a(d: &Decl, p: &str, v: Words) -> Decl {
    Decl { prop: Atom::new(p), value: v.into(), ..d.clone() }
}
/// The words on both sides of a stroke.
fn halves(l: &[Tok]) -> (&[Tok], Option<&[Tok]>) {
    match l.iter().position(|t| *t == Tok::Delim('/')) {
        Some(i) => (&l[..i], Some(&l[i + 1..])),
        None => (l, None),
    }
}
/// What is at each of four sides.
fn around(l: &[Tok]) -> Option<[Tok; 4]> {
    let at = |i: usize| l[if i < l.len() { i } else if i == 3 && l.len() > 1 { 1 } else { 0 }].clone();
    (1..=4).contains(&l.len()).then(|| [at(0), at(1), at(2), at(3)])
}
/// No more words for four sides than it takes.
pub fn fewest(mut l: Words) -> Words {
    while let n @ 2..=4 = l.len() {
        if l[n - 1] != l[if n == 2 { 0 } else { n - 3 }] {
            break;
        }
        l.pop();
    }
    l
}

/// Width, style and color of a border.
fn line(l: &[Tok]) -> Option<[Option<Tok>; 3]> {
    let mut out = [None, None, None];
    for t in l {
        let i = match t {
            Tok::Num(_) | Tok::Dim(..) => 0,
            Tok::Func(n, _) if matches!(&**n, "calc" | "min" | "max" | "clamp") => 0,
            Tok::Ident(w) if ["thin", "medium", "thick"].iter().any(|k| w.eq_ignore_ascii_case(k)) => 0,
            Tok::Ident(w) if ["none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset"].iter().any(|k| w.eq_ignore_ascii_case(k)) => 1,
            Tok::Comma | Tok::Delim(_) => return None,
            _ => 2,
        };
        if out[i].replace(t.clone()).is_some() {
            return None;
        }
    }
    Some(out)
}
fn whole_line(l: &[Tok]) -> Option<[Tok; 3]> {
    let [w, s, c] = line(l)?;
    Some([w.unwrap_or_else(|| word("medium")), s.unwrap_or_else(|| word("none")), c.unwrap_or_else(|| word("currentcolor"))])
}
fn short_line(l: &[Tok]) -> Words {
    let l: Words = l.iter().zip(["medium", "none", "currentcolor"]).filter(|(t, k)| !t.is_ident(k)).map(|(t, _)| t.clone()).collect();
    if l.is_empty() { vec![word("medium")] } else { l }
}

/// The parts of `border-image` if there is none.
fn no_image() -> Vec<Words> {
    vec![vec![word("none")], vec![Tok::Pct(100.)], vec![Tok::Num(1.)], vec![Tok::Num(0.)], vec![word("stretch")]]
}
/// The parts of a shorthand, if they can be told from its words.
fn split(d: &Decl) -> Option<Vec<Decl>> {
    let (p, l) = (d.prop.as_str(), words(&d.value));
    if d.var || l.is_empty() {
        return None;
    }
    if p == "border" {
        let v = if let [t] = &l[..] { wide(t).then(|| [t.clone(), t.clone(), t.clone()]) } else { None };
        let v = v.or_else(|| whole_line(&l))?;
        let all = |e: usize| PARTS[3 + e].1.iter().map(move |k| (*k, e));
        let mut out: Vec<Decl> = (0..3).flat_map(all).map(|(k, e)| a(d, k, vec![v[e].clone()])).collect();
        out.extend(split(&a(d, "border-image", vec![if wide(&v[0]) { v[0].clone() } else { word("none") }]))?);
        return Some(out);
    }
    let parts = PARTS.iter().find(|x| x.0 == p)?.1;
    if let [t] = &l[..] {
        if wide(t) {
            return Some(parts.iter().map(|k| a(d, k, vec![t.clone()])).collect());
        }
    }
    let plain = !l.iter().any(|t| matches!(t, Tok::Comma | Tok::Delim(_)));
    let v: Vec<Words> = match p {
        "border-radius" => {
            let (x, y) = halves(&l);
            let (x, y) = (around(x)?, if let Some(y) = y { Some(around(y)?) } else { None });
            (0..4).map(|i| match &y {
                Some(y) if y[i] != x[i] => spread(&[x[i].clone(), y[i].clone()]),
                _ => vec![x[i].clone()],
            }).collect()
        }
        "outline" | "list-style" => return None,
        "position-try" => {
            let n = l[0].is_ident("normal") || matches!(&l[0], Tok::Ident(w) if w.to_ascii_lowercase().starts_with("most-"));
            vec![vec![if n { l[0].clone() } else { word("normal") }], l[n as usize..].split(|t| *t == Tok::Comma).map(spread).collect::<Vec<_>>().join(&[Tok::Comma, Tok::Ws][..])]
        }
        "border-image" => match &l[..] {
            [t] if t.is_ident("none") => no_image(),
            _ => return None,
        },
        "grid-row" | "grid-column" | "grid-area" => {
            let given: Vec<&[Tok]> = l.split(|t| *t == Tok::Delim('/')).collect();
            // One that is missing is as its other side if that is a name.
            let or = |i: usize, of: &Words| given.get(i).map(|v| spread(v)).unwrap_or_else(|| if named(of) { of.clone() } else { vec![word("auto")] });
            let first = spread(given[0]);
            if parts.len() == 2 {
                vec![first.clone(), or(1, &first)]
            } else {
                let second = or(1, &first);
                vec![first.clone(), second.clone(), or(2, &first), or(3, &second)]
            }
        }
        _ if !plain => return None,
        _ if p.starts_with("border-") && parts.len() == 3 => whole_line(&l)?.map(|t| vec![t]).into(),
        "flex" => match &l[..] {
            [t] if t.is_ident("none") => vec![vec![Tok::Num(0.)], vec![Tok::Num(0.)], vec![word("auto")]],
            [t] if t.is_ident("auto") => vec![vec![Tok::Num(1.)], vec![Tok::Num(1.)], vec![word("auto")]],
            [g, s, b] => vec![vec![g.clone()], vec![s.clone()], vec![b.clone()]],
            _ => return None,
        },
        "flex-flow" => {
            let turns = |t: &&Tok| matches!(t, Tok::Ident(w) if w.to_ascii_lowercase().contains("wrap"));
            vec![vec![l.iter().find(|t| !turns(t)).cloned().unwrap_or_else(|| word("row"))], vec![l.iter().find(turns).cloned().unwrap_or_else(|| word("nowrap"))]]
        }
        "background-position" => match &l[..] {
            [x, y] => vec![vec![x.clone()], vec![y.clone()]],
            _ => return None,
        },
        _ if parts.len() == 2 => match &l[..] {
            [x] => vec![vec![x.clone()], vec![x.clone()]],
            [x, y] => vec![vec![x.clone()], vec![y.clone()]],
            _ => return None,
        },
        _ => around(&l)?.map(|t| vec![t]).into(),
    };
    Some(parts.iter().zip(v).map(|(k, v)| a(d, k, v)).collect())
}

/// A name for a line of a grid.
fn named(v: &Words) -> bool {
    matches!(&v[..], [Tok::Ident(w)] if !w.eq_ignore_ascii_case("auto"))
}
/// The other way around: one value for the parts of `p`.
fn join(p: &str, v: &[Words]) -> Option<Words> {
    if v.iter().any(|v| v.iter().any(wide)) {
        return v.iter().all(|x| *x == v[0]).then(|| v[0].clone());
    }
    let one = || v.iter().map(|v| if let [t] = &v[..] { Some(t.clone()) } else { None }).collect::<Option<Words>>();
    Some(match p {
        "border-radius" => {
            let at = |i: usize| v.iter().map(|v| words(v)).map(|v| v.get(i).or(v.first()).cloned()).collect::<Option<Words>>();
            let (x, y) = (fewest(at(0)?), fewest(at(1)?));
            let mut out = x.clone();
            if x != y {
                out.push(Tok::Delim('/'));
                out.extend(y);
            }
            spread(&out)
        }
        "grid-row" | "grid-column" | "grid-area" => {
            let mut v = v.to_vec();
            while v.len() > 1 {
                let (of, y) = (&v[if v.len() == 2 { 0 } else { v.len() - 3 }], &v[v.len() - 1]);
                if !if named(of) { of == y } else { matches!(&y[..], [t] if t.is_ident("auto")) } {
                    break;
                }
                v.pop();
            }
            v.join(&[Tok::Ws, Tok::Delim('/'), Tok::Ws][..])
        }
        "border-image" => {
            let plain: Vec<bool> = v.iter().zip(no_image()).map(|(v, k)| *v == k).collect();
            let mut l: Words = if plain[0] { vec![] } else { v[0].clone() };
            // Each of those with strokes between them needs the ones in front of it.
            if !(plain[1] && plain[2] && plain[3]) {
                l.extend(v[1].iter().cloned());
            }
            if !(plain[2] && plain[3]) {
                l.push(Tok::Delim('/'));
                l.extend(v[2].iter().cloned());
            }
            if !plain[3] {
                l.push(Tok::Delim('/'));
                l.extend(v[3].iter().cloned());
            }
            if !plain[4] {
                l.extend(v[4].iter().cloned());
            }
            if l.is_empty() { vec![word("none")] } else { spread(&words(&l)) }
        }
        "outline" => {
            let l: Words = one()?.into_iter().zip(["auto", "none", "medium"]).filter(|(t, k)| !t.is_ident(k)).map(|(t, _)| t).collect();
            if l.is_empty() { vec![word("medium")] } else { spread(&l) }
        }
        "list-style" => {
            let l: Words = one()?.into_iter().zip(["outside", "none", ""]).filter(|(t, k)| !t.is_ident(k)).map(|(t, _)| t).collect();
            spread(&l)
        }
        "flex" | "background-position" => spread(&one()?),
        "position-try" => {
            let plain = matches!(&v[0][..], [t] if t.is_ident("normal"));
            if plain { v[1].clone() } else { v.join(&Tok::Ws) }
        }
        "flex-flow" => {
            let l: Words = one()?.into_iter().zip(["row", "nowrap"]).filter(|(t, k)| !t.is_ident(k)).map(|(t, _)| t).collect();
            if l.is_empty() { vec![word("row")] } else { spread(&l) }
        }
        _ if p.starts_with("border-") && v.len() == 3 => spread(&short_line(&one()?)),
        _ => spread(&fewest(if p.starts_with("place-") { v.iter().map(|v| words(v)).map(|v| if let [t] = &v[..] { Some(t.clone()) } else { None }).collect::<Option<Words>>()? } else { one()? })),
    })
}

/// Puts `d` into a shorthand of another kind, like the color into `background`.
fn put(x: &Decl, d: &Decl) -> Option<Words> {
    let (short, long, v) = (x.prop.as_str(), d.prop.as_str(), words(&d.value));
    if x.var || d.var || x.important != d.important || v.iter().any(wide) || x.value.iter().any(wide) || d.value.contains(&Tok::Comma) && long != "font-family" {
        return None;
    }
    match short {
        "background" if !x.value.contains(&Tok::Comma) => {
            let mut b = Layer::of(&words(&x.value))?;
            match &long[11..] {
                "color" => b.color = v.into_iter().next(),
                "image" => b.image = v.into_iter().next(),
                "position" => b.place = v,
                "size" => b.size = v,
                "repeat" => b.repeat = v,
                "attachment" => b.attachment = v.into_iter().next(),
                _ => return None,
            }
            Some(b.text())
        }
        "font" => {
            let mut f = Font::of(&x.value)?;
            match long {
                "font-size" => f.size = v.into_iter().next()?,
                "line-height" => f.line = v.into_iter().next().filter(|t| !t.is_ident("normal")),
                "font-family" => f.family = trim(&d.value).to_vec(),
                "font-weight" => f.weight = v.into_iter().next(),
                "font-variant" if matches!(&v[..], [t] if t.is_ident("small-caps")) => f.more.insert(0, word("small-caps")),
                "font-style" if v.len() == 1 => f.style = v.into_iter().next(),
                _ => return None,
            }
            Some(f.text())
        }
        "outline" => {
            let mut l = words(&x.value);
            let i = ["outline-width", "outline-style", "outline-color"].iter().position(|k| *k == long)?;
            if l.iter().any(|t| t.is_ident("auto")) {
                return None;
            }
            let mut at = line(&l)?;
            at[i] = v.into_iter().next();
            l = at.into_iter().rev().flatten().collect();
            Some(spread(&l))
        }
        "text-decoration" => {
            let i = ["text-decoration-line", "text-decoration-thickness", "text-decoration-style", "text-decoration-color"].iter().position(|k| *k == long)?;
            Some(under(&x.value, Some((i, v))))
        }
        "list-style" => {
            let (mut at, i) = ([None, None, None], ["list-style-position", "list-style-image", "list-style-type"].iter().position(|k| *k == long)?);
            for t in words(&x.value) {
                let i = match &t {
                    t if t.is_ident("inside") || t.is_ident("outside") => 0,
                    Tok::Url(_) | Tok::Func(..) => 1,
                    _ => 2,
                };
                at[i] = Some(t);
            }
            at[i] = v.into_iter().next();
            let l: Words = at.into_iter().zip(["outside", "none", ""]).filter_map(|(t, k)| t.filter(|t| !t.is_ident(k))).collect();
            (!l.is_empty()).then(|| spread(&l))
        }
        "animation" if !x.value.contains(&Tok::Comma) => {
            let (mut t, v) = (Move::of(&words(&x.value)), v.into_iter().next());
            if matches!(&words(&x.value)[..], [t] if t.is_ident("none")) {
                return None;
            }
            match &long[10..] {
                "name" => t.name = v,
                "duration" => t.times = [v, t.times[1].take()],
                "delay" => t.times = [t.times[0].take().or(Some(Tok::Dim(0., "s".into()))), v],
                "timing-function" => t.curve = v,
                "iteration-count" => t.more[0] = v,
                "direction" => t.more[1] = v,
                "fill-mode" => t.more[2] = v,
                "play-state" => t.more[3] = v,
                _ => return None,
            }
            Some(t.text(false))
        }
        "transition" if !x.value.contains(&Tok::Comma) => {
            let mut t = Move::of(&words(&x.value));
            let v = v.into_iter().next();
            if x.value.iter().any(|t| t.is_ident("none")) {
                return None;
            }
            match long {
                "transition-property" => t.name = v,
                "transition-duration" => t.times = [v, t.times[1].take()],
                "transition-delay" => t.times = [t.times[0].take().or(Some(Tok::Dim(0., "s".into()))), v],
                "transition-timing-function" => t.curve = v,
                _ => return None,
            }
            Some(t.text(true))
        }
        _ => None,
    }
}

/// The words of a line under a text, with others for one of its four parts.
fn under(l: &[Tok], other: Option<(usize, Words)>) -> Words {
    let mut at: [Words; 4] = Default::default();
    for t in words(l) {
        at[match &t {
            Tok::Ident(w) if matches!(&**w, "none" | "underline" | "overline" | "line-through" | "blink" | "spelling-error" | "grammar-error") => 0,
            Tok::Ident(w) if matches!(&**w, "solid" | "double" | "dotted" | "dashed" | "wavy") => 2,
            Tok::Ident(w) if matches!(&**w, "auto" | "from-font") => 1,
            Tok::Num(_) | Tok::Dim(..) | Tok::Pct(_) => 1,
            _ => 3,
        }].push(t);
    }
    if let Some((i, v)) = other {
        at[i] = v;
    }
    at.iter_mut().zip(["", "auto", "solid", "currentcolor"]).for_each(|(v, k)| v.retain(|t| !t.is_ident(k)));
    let l = at.concat();
    if l.is_empty() { vec![word("none")] } else { spread(&l) }
}

/// One of the pictures of a background.
#[derive(Default)]
struct Layer {
    image: Option<Tok>,
    place: Words,
    size: Words,
    repeat: Words,
    attachment: Option<Tok>,
    boxes: Words,
    color: Option<Tok>,
}
impl Layer {
    fn of(l: &[Tok]) -> Option<Layer> {
        let (mut b, mut slash) = (Layer::default(), false);
        for t in l {
            let w = if let Tok::Ident(w) = t { w.to_ascii_lowercase() } else { String::new() };
            let size = matches!(t, Tok::Num(_) | Tok::Dim(..) | Tok::Pct(_)) || matches!(t, Tok::Func(n, _) if matches!(&**n, "calc" | "min" | "max" | "clamp"));
            if slash && b.size.len() < 2 && (size || matches!(&w[..], "auto" | "cover" | "contain")) {
                b.size.push(t.clone());
                continue;
            }
            match t {
                Tok::Delim('/') if !slash && !b.place.is_empty() => slash = true,
                Tok::Comma | Tok::Delim(_) => return None,
                _ if size || matches!(&w[..], "left" | "right" | "top" | "bottom" | "center") => b.place.push(t.clone()),
                Tok::Url(_) => if b.image.replace(t.clone()).is_some() { return None },
                Tok::Func(n, _) if ["gradient", "image", "url", "cross-fade", "element", "paint"].iter().any(|k| n.to_ascii_lowercase().contains(k)) => if b.image.replace(t.clone()).is_some() { return None },
                _ => match &w[..] {
                    "none" => if b.image.replace(t.clone()).is_some() { return None },
                    "repeat" | "repeat-x" | "repeat-y" | "no-repeat" | "space" | "round" => b.repeat.push(t.clone()),
                    "scroll" | "fixed" | "local" => b.attachment = Some(t.clone()),
                    "border-box" | "padding-box" | "content-box" | "text" => b.boxes.push(t.clone()),
                    _ => if b.color.replace(t.clone()).is_some() { return None },
                },
            }
        }
        Some(b)
    }
    fn text(self) -> Words {
        let part = |p: &str, v: Words| {
            let mut d = Decl { prop: Atom::new(p), value: spread(&v).into(), important: false, var: false };
            if !v.is_empty() {
                usual(&mut d);
            }
            words(&d.value)
        };
        let is = |v: &[Tok], k: &str| matches!(v, [t] if t.is_ident(k));
        let mut size = part("background-size", self.size);
        if is(&size, "auto") || size.iter().all(|t| t.is_ident("auto")) {
            size.clear();
        }
        let mut place = part("background-position", self.place);
        if place.is_empty() && !size.is_empty() {
            place = vec![Tok::Pct(0.), Tok::Pct(0.)];
        } else if size.is_empty() && place == [Tok::Pct(0.), Tok::Pct(0.)] {
            place.clear();
        }
        let mut repeat = part("background-repeat", self.repeat);
        if is(&repeat, "repeat") {
            repeat.clear();
        }
        let mut out: Words = self.image.iter().filter(|t| !t.is_ident("none")).cloned().collect();
        out.extend(place);
        if !size.is_empty() {
            out.push(Tok::Delim('/'));
            out.extend(size);
        }
        out.extend(repeat);
        out.extend(self.attachment.filter(|t| !t.is_ident("scroll")));
        out.extend(fewest(self.boxes));
        out.extend(self.color);
        if out.is_empty() {
            out.push(word("none"));
        }
        spread(&out)
    }
}

struct Font {
    style: Option<Tok>,
    weight: Option<Tok>,
    /// What else is before the size.
    more: Words,
    size: Tok,
    line: Option<Tok>,
    family: Words,
}
impl Font {
    fn of(v: &[Tok]) -> Option<Font> {
        let mut f = Font { style: None, weight: None, more: vec![], size: Tok::Ws, line: None, family: vec![] };
        for (i, t) in v.iter().enumerate() {
            match t {
                Tok::Ws => continue,
                Tok::Num(_) => f.weight = Some(t.clone()),
                Tok::Ident(w) => match &*w.to_ascii_lowercase() {
                    "normal" => {}
                    "italic" | "oblique" => f.style = Some(t.clone()),
                    "bold" | "bolder" | "lighter" => f.weight = Some(t.clone()),
                    "small-caps" => f.more.push(t.clone()),
                    w if w.ends_with("condensed") || w.ends_with("expanded") => f.more.push(t.clone()),
                    w if w.contains("small") || w.contains("large") || w == "medium" => f.size = t.clone(),
                    // One of the system has no parts.
                    _ => return None,
                },
                Tok::Dim(_, u) if f.style.is_some() && !u.eq_ignore_ascii_case("px") && matches!(&**u, "deg" | "rad" | "turn" | "grad") => return None,
                Tok::Dim(..) | Tok::Pct(_) | Tok::Func(..) => f.size = t.clone(),
                _ => return None,
            }
            if f.size != Tok::Ws {
                let mut rest = trim(&v[i + 1..]);
                if rest.first() == Some(&Tok::Delim('/')) {
                    rest = trim(&rest[1..]);
                    f.line = rest.first().cloned().filter(|t| !t.is_ident("normal"));
                    rest = trim(rest.get(1..)?);
                }
                f.family = rest.to_vec();
                return (!f.family.is_empty()).then_some(f);
            }
        }
        None
    }
    fn text(self) -> Words {
        let dull = |t: &Tok| t.is_ident("normal") || *t == Tok::Num(400.);
        let mut l: Words = self.style.into_iter().filter(|t| !dull(t)).collect();
        let caps = self.more.iter().position(|t| t.is_ident("small-caps"));
        l.extend(caps.map(|i| self.more[i].clone()));
        l.extend(self.weight.filter(|t| !dull(t)));
        l.extend(self.more.into_iter().filter(|t| !t.is_ident("small-caps")));
        l.push(self.size);
        if let Some(h) = self.line {
            l.extend([Tok::Delim('/'), h]);
        }
        let mut l = spread(&l);
        l.push(Tok::Ws);
        l.extend(self.family);
        l
    }
}

/// One transition or animation.
#[derive(Default)]
struct Move {
    times: [Option<Tok>; 2],
    curve: Option<Tok>,
    /// How often, which way and so on, in the order of the standard.
    more: [Option<Tok>; 4],
    name: Option<Tok>,
}
impl Move {
    fn of(l: &[Tok]) -> Move {
        let mut m = Move::default();
        for t in l {
            let w = if let Tok::Ident(w) = t { w.to_ascii_lowercase() } else { String::new() };
            let at = match t {
                Tok::Dim(..) => if m.times[0].is_none() { &mut m.times[0] } else { &mut m.times[1] },
                Tok::Func(n, _) if matches!(&**n, "cubic-bezier" | "steps" | "linear") => &mut m.curve,
                Tok::Num(_) => &mut m.more[0],
                _ => match &w[..] {
                    "ease" | "linear" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end" if m.curve.is_none() => &mut m.curve,
                    "infinite" if m.more[0].is_none() => &mut m.more[0],
                    "normal" | "reverse" | "alternate" | "alternate-reverse" if m.more[1].is_none() => &mut m.more[1],
                    "forwards" | "backwards" | "both" | "none" if m.more[2].is_none() => &mut m.more[2],
                    "running" | "paused" if m.more[3].is_none() => &mut m.more[3],
                    _ => &mut m.name,
                },
            };
            *at = Some(t.clone());
        }
        m
    }
    /// A transition has its name in front, and an animation at the end.
    fn text(self, first: bool) -> Words {
        let none = |t: &Tok| matches!(t, Tok::Dim(v, _) if *v == 0.);
        let [time, wait] = self.times;
        let wait = wait.filter(|t| !none(t));
        let mut l: Words = vec![];
        if first {
            l.extend(self.name.clone().filter(|t| !t.is_ident("all")));
        }
        l.extend(time.filter(|t| !none(t) || wait.is_some()));
        l.extend(self.curve.filter(|t| !t.is_ident("ease")));
        l.extend(wait);
        for (t, k) in self.more.into_iter().zip(["", "normal", "none", "running"]) {
            l.extend(t.filter(|t| !t.is_ident(k) && *t != Tok::Num(1.)));
        }
        if !first {
            l.extend(self.name);
        }
        if l.is_empty() {
            l.push(word(if first { "all" } else { "none" }));
        }
        spread(&l)
    }
}

/// The words of `v` the way all have them, if that is not about their number: a border is as wide as it is before its color.
pub fn order(p: &str, v: &[Tok]) -> Option<Words> {
    let l = words(v);
    if l.is_empty() || l.iter().any(wide) {
        return None;
    }
    let each = |f: &dyn Fn(&[Tok]) -> Option<Words>| -> Option<Words> {
        let mut out = vec![];
        for (i, p) in split_comma(v).into_iter().enumerate() {
            if i > 0 {
                out.extend([Tok::Comma, Tok::Ws]);
            }
            out.extend(f(&words(p))?);
        }
        Some(out)
    };
    match p {
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => Some(spread(&short_line(&whole_line(&l)?))),
        "background" => each(&|l| Some(Layer::of(l)?.text())),
        "transition" => each(&|l| if let [_] = l { Some(l.to_vec()) } else { Some(Move::of(l).text(true)) }),
        "animation" => each(&|l| if let [_] = l { Some(l.to_vec()) } else { Some(Move::of(l).text(false)) }),
        "mask" => each(&|l| Layer::of(l).filter(|b| b.boxes.is_empty() && b.color.is_none() && b.attachment.is_none()).map(|b| b.text())),
        "font" => Some(Font::of(v)?.text()),
        "text-decoration" => Some(under(v, None)),
        "list-style" if l.len() > 1 => {
            let rank = |t: &Tok| match t {
                t if t.is_ident("inside") || t.is_ident("outside") => 0,
                Tok::Url(_) | Tok::Func(..) => 1,
                _ => 2,
            };
            let mut l: Words = l.into_iter().filter(|t| !t.is_ident("outside")).collect();
            l.sort_by_key(rank);
            Some(spread(&l))
        }
        "flex" => None,
        "flex-flow" if l[..] == [word("nowrap")] => Some(vec![word("row")]),
        _ if l.len() > 1 && PARTS.iter().any(|x| x.0 == p) => {
            let d = Decl { prop: Atom::new(p), value: v.into(), important: false, var: false };
            join(p, &split(&d)?.iter().map(|d| trim(&d.value).to_vec()).collect::<Vec<_>>())
        }
        _ => None,
    }
}

/// Whether others take all properties as set by `all`.
fn all(p: &str) -> bool {
    !p.starts_with("--") && !matches!(p, "direction" | "unicode-bidi")
}

/// Brings in order what stands for the same or for parts of each other. Each of `l` has gone through `usual`.
/// `stay`: what is said anew keeps its place, as if a script has done so, and not a text.
pub fn pack(l: Vec<Decl>, stay: bool) -> Vec<Decl> {
    let over = |x: &Decl, y: &Decl| covers(x.prop.as_str(), y.prop.as_str()) || x.prop.as_str() == "all" && all(y.prop.as_str());
    let mut out: Vec<Decl> = Vec::with_capacity(l.len());
    for d in l {
        if out.iter().any(|x| x.important && !d.important && over(x, &d)) {
            continue;
        }
        out.retain(|x| !over(&d, x) || x.important && !d.important);
        // The last one that sets a part of it can only be one of these, as what it covers has gone.
        if let Some(v) = out.iter().rposition(|x| over(x, &d)).and_then(|i| Some((i, put(&out[i], &d)?))) {
            out[v.0].value = v.1.into();
            continue;
        }
        out.push(d);
    }
    let there = |l: &[Decl], p: &str| l.iter().any(|d| d.prop.as_str() == p);
    // A border is one thing, as soon as a part of it is not as the rest or all sides are there.
    let lines = |p: &str| p == "border" || SIDES.contains(&p) || matches!(p, "border-width" | "border-style" | "border-color");
    let cut = |l: &[Decl], i: usize| {
        let p = l[i].prop.as_str();
        PARTS.iter().any(|x| x.0 == p) | (p == "border") && (l[i + 1..].iter().any(|d| over(&l[i], d)) || p == "grid-row" && there(l, "grid-column") || p == "grid-column" && there(l, "grid-row") || lines(p) && (SIDES.iter().all(|s| there(l, s)) || l[i + 1..].iter().chain(&l[..i]).any(|d| {
            let q = d.prop.as_str();
            lines(q) && p.starts_with("border-") && PARTS.iter().find(|x| x.0 == p).is_some_and(|x| x.1.iter().any(|k| covers(q, k)))
        })))
    };
    let which: Vec<bool> = (0..out.len()).map(|i| cut(&out, i)).collect();
    if which.contains(&true) {
        let mut all: Vec<Decl> = vec![];
        for (d, cut) in out.into_iter().zip(which) {
            for d in if cut { split(&d).unwrap_or_else(|| vec![d]) } else { vec![d] } {
                match all.iter().position(|x| x.prop == d.prop) {
                    Some(i) if all[i].important && !d.important => {}
                    Some(i) if stay => all[i] = d,
                    Some(i) => {
                        all.remove(i);
                        all.push(d);
                    }
                    None => all.push(d),
                }
            }
        }
        out = all;
    }
    for (short, parts) in PARTS {
        let Some(at) = parts.iter().map(|k| out.iter().position(|d| d.prop.as_str() == *k)).collect::<Option<Vec<usize>>>() else { continue };
        let (first, same) = (&out[at[0]], |d: &Decl| d.important == out[at[0]].important && !d.var);
        if !at.iter().all(|i| same(&out[*i])) {
            continue;
        }
        let Some(v) = join(short, &at.iter().map(|i| trim(&out[*i].value).to_vec()).collect::<Vec<_>>()) else { continue };
        let (d, to) = (a(first, short, v), at.iter().copied().min().unwrap_or(0));
        out[to] = d;
        let mut n = 0;
        out.retain(|_| (n == to || !at.contains(&n), n += 1).0);
    }
    // All of a border, if each side is the same.
    if let Some(at) = ["border-width", "border-style", "border-color", "border-image"].iter().map(|k| out.iter().position(|d| d.prop.as_str() == *k)).collect::<Option<Vec<usize>>>() {
        let one = |i: usize| if let [t] = &words(&out[i].value)[..] { Some(t.clone()) } else { None };
        let l: Option<Words> = at.iter().map(|i| one(*i)).collect();
        if let Some(l) = l.filter(|l| (l[3].is_ident("none") && !l.iter().any(wide) || l.iter().all(|t| wide(t) && *t == l[0])) && at.iter().all(|i| out[*i].important == out[at[0]].important && !out[*i].var)) {
            let v = if wide(&l[0]) { vec![l[0].clone()] } else { spread(&short_line(&l[..3])) };
            let (d, to) = (a(&out[at[0]], "border", v), at.iter().copied().min().unwrap_or(0));
            out[to] = d;
            let mut n = 0;
            out.retain(|_| (n == to || !at.contains(&n), n += 1).0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::js::style_text;

    /// What Firefox and Chrome both make of these.
    #[test]
    fn styles_as_text() {
        for (from, to) in [
            ("margin:0;margin-top:1px", "margin: 1px 0px 0px;"),
            ("margin-top:1px;color:red;margin-right:2px;margin-bottom:3px;margin-left:4px", "margin: 1px 2px 3px 4px; color: red;"),
            ("margin:1px;margin-left:2px!important", "margin-top: 1px; margin-right: 1px; margin-bottom: 1px; margin-left: 2px !important;"),
            ("margin:1px!important;margin-left:2px", "margin: 1px !important;"),
            ("margin:inherit;margin-top:1px", "margin-right: inherit; margin-bottom: inherit; margin-left: inherit; margin-top: 1px;"),
            ("margin-top:var(--a);margin-right:1px;margin-bottom:1px;margin-left:1px", "margin-top: var(--a); margin-right: 1px; margin-bottom: 1px; margin-left: 1px;"),
            ("position:absolute;top:0;left:0;right:0;bottom:0;z-index:1", "position: absolute; inset: 0px; z-index: 1;"),
            ("overflow-x:hidden;overflow-y:auto", "overflow: hidden auto;"),
            ("border-radius:1px/2px;border-top-left-radius:0", "border-radius: 0px 1px 1px / 0px 2px 2px;"),
            ("border:solid 1px red;border-color:blue", "border: 1px solid blue;"),
            ("border:1px solid red;border-top:0", "border-width: 0px 1px 1px; border-style: none solid solid; border-color: currentcolor red red; border-image: none;"),
            ("border-top-width:1px;border-top-style:solid;border-top-color:red", "border-top: 1px solid red;"),
            ("border:1px solid red;border-image-width:2", "border-width: 1px; border-style: solid; border-color: red; border-image: 100% / 2;"),
            ("border:1px solid red;border-radius:2px", "border: 1px solid red; border-radius: 2px;"),
            ("border-right:0;border-left:0", "border-right: 0px; border-left: 0px;"),
            ("font-family:a;font:12px/1 serif", "font: 12px / 1 serif;"),
            ("font:12px a;font-weight:bold", "font: bold 12px a;"),
            ("background:red;background-color:blue", "background: blue;"),
            ("background:#fff url(data:,) no-repeat center/cover", "background: url(\"data:,\") center center / cover no-repeat rgb(255, 255, 255);"),
            ("background:url(data:,);background-size:cover", "background: url(\"data:,\") 0% 0% / cover;"),
            ("background:none", "background: none;"),
            ("flex:1;flex-grow:2", "flex: 2 1 0%;"),
            ("flex-direction:row;flex-wrap:wrap", "flex-flow: wrap;"),
            ("grid-row:1/2;grid-column:1/2", "grid-area: 1 / 1 / 2 / 2;"),
            ("transition:none", "transition: none;"),
            ("transition:opacity .3s ease 0s;transition-delay:1s", "transition: opacity 0.3s 1s;"),
            ("animation:x 1s ease-in 2s 3 alternate both paused", "animation: 1s ease-in 2s 3 alternate both paused x;"),
            ("animation:none", "animation: none;"),
            ("text-decoration:underline;text-decoration-color:red", "text-decoration: underline red;"),
            ("transform:translate(0,1px)rotate(0)", "transform: translate(0px, 1px) rotate(0deg);"),
            ("color:red;all:unset", "all: unset;"),
            ("--a:0;direction:rtl;all:unset", "--a: 0; direction: rtl; all: unset;"),
        ] {
            assert_eq!(style_text(from), to, "{from}");
            // It is the same the second time around.
            assert_eq!(style_text(to), to, "{from} again");
        }
    }

    /// Nothing that a page can write gets lost or is a reason to stop.
    #[test]
    fn odd_styles() {
        let parts = ["border", "border-top", "margin", "inset", "font", "background", "flex", "grid-area", "grid-row", "transition", "animation", "list-style", "outline", "text-decoration", "border-radius", "mask", "overflow", "gap", "background-position"];
        let words = ["", "0", "1px", "/", ",", "/ /", "a", "auto", "none", "inherit", "1px 2px 3px 4px 5px", "red / 1px", "url(a) url(b)", "a / b / c / d / e", "var(--x)", "calc(1px + 1%)", "\"s\"", "()", "1px / 2px 3px", "normal", "1", "1 1", "12px", "12px/", "12px / 1"];
        for p in parts {
            for a in words {
                for b in words {
                    let t = format!("{p}: {a}; margin-top: 2px; border-top-color: red; font-size: 3px; background-size: 1px; {p}: {b} {a}; top: 1px");
                    let one = style_text(&t);
                    assert_eq!(style_text(&one), one, "{t}");
                }
            }
        }
    }
}
