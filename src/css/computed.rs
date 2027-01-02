//! Serialises computed styles for `getComputedStyle`.
use super::style::*;
use super::parse::name_css;
use super::values::*;
use crate::dom::Atom;
use crate::gfx::forms;
use std::rc::Rc;

/// Properties listed when a script enumerates a style declaration.
pub const NAMES: &[&str] = &[
    "-webkit-text-fill-color", "-webkit-text-stroke-color", "-webkit-text-stroke-width", "accent-color", "align-content", "align-items", "align-self", "alignment-baseline", "animation-composition",
    "animation-delay", "animation-direction", "animation-duration", "animation-fill-mode", "animation-iteration-count", "animation-name", "animation-play-state", "animation-timing-function", "appearance",
    "aspect-ratio", "backdrop-filter", "backface-visibility", "background-attachment", "background-blend-mode", "background-clip", "background-color", "background-image", "background-origin", "background-position",
    "background-repeat", "background-size", "baseline-shift", "block-size", "border-block-end-color", "border-block-end-style", "border-block-end-width", "border-block-start-color", "border-block-start-style",
    "border-block-start-width", "border-bottom-color", "border-bottom-left-radius", "border-bottom-right-radius", "border-bottom-style", "border-bottom-width", "border-collapse", "border-end-end-radius",
    "border-end-start-radius", "border-image-outset", "border-image-repeat", "border-image-slice", "border-image-source", "border-image-width", "border-inline-end-color", "border-inline-end-style",
    "border-inline-end-width", "border-inline-start-color", "border-inline-start-style", "border-inline-start-width", "border-left-color", "border-left-style", "border-left-width", "border-right-color",
    "border-right-style", "border-right-width", "border-spacing", "border-start-end-radius", "border-start-start-radius", "border-top-color", "border-top-left-radius", "border-top-right-radius", "border-top-style",
    "border-top-width", "bottom", "box-shadow", "box-sizing", "break-after", "break-before", "break-inside", "caption-side", "caret-color", "clear", "clip", "clip-path", "clip-rule", "color", "color-interpolation",
    "color-interpolation-filters", "color-scheme", "column-count", "column-fill", "column-gap", "column-rule-color", "column-rule-style", "column-rule-width", "column-span", "column-width", "contain",
    "contain-intrinsic-block-size", "contain-intrinsic-height", "contain-intrinsic-inline-size", "contain-intrinsic-width", "container-name", "container-type", "content", "content-visibility", "counter-increment",
    "counter-reset", "counter-set", "cursor", "cx", "cy", "d", "direction", "display", "dominant-baseline", "empty-cells", "field-sizing", "fill", "fill-opacity", "fill-rule", "filter", "flex-basis",
    "flex-direction", "flex-grow", "flex-shrink", "flex-wrap", "float", "flood-color", "flood-opacity", "font-family", "font-feature-settings", "font-kerning", "font-language-override", "font-optical-sizing",
    "font-palette", "font-size", "font-size-adjust", "font-stretch", "font-style", "font-synthesis-small-caps", "font-synthesis-style", "font-synthesis-weight", "font-variant-alternates", "font-variant-caps",
    "font-variant-east-asian", "font-variant-emoji", "font-variant-ligatures", "font-variant-numeric", "font-variant-position", "font-variation-settings", "font-weight", "forced-color-adjust", "grid-auto-columns",
    "grid-auto-flow", "grid-auto-rows", "grid-column-end", "grid-column-start", "grid-row-end", "grid-row-start", "grid-template-areas", "grid-template-columns", "grid-template-rows", "height", "hyphens",
    "image-orientation", "image-rendering", "inline-size", "inset-block-end", "inset-block-start", "inset-inline-end", "inset-inline-start", "isolation", "justify-content", "justify-items", "justify-self", "left",
    "letter-spacing", "lighting-color", "line-break", "line-height", "list-style-image", "list-style-position", "list-style-type", "margin-block-end", "margin-block-start", "margin-bottom", "margin-inline-end",
    "margin-inline-start", "margin-left", "margin-right", "margin-top", "marker-end", "marker-mid", "marker-start", "mask-clip", "mask-composite", "mask-image", "mask-mode", "mask-origin", "mask-repeat",
    "mask-size", "mask-type", "math-style", "max-block-size", "max-height", "max-inline-size", "max-width", "min-block-size", "min-height", "min-inline-size", "min-width", "mix-blend-mode", "object-fit",
    "object-position", "opacity", "order", "outline-color", "outline-offset", "outline-style", "outline-width", "overflow-anchor", "overflow-block", "overflow-inline", "overflow-wrap", "overflow-x", "overflow-y",
    "overscroll-behavior-block", "overscroll-behavior-inline", "overscroll-behavior-x", "overscroll-behavior-y", "padding-block-end", "padding-block-start", "padding-bottom", "padding-inline-end",
    "padding-inline-start", "padding-left", "padding-right", "padding-top", "paint-order", "perspective", "perspective-origin", "pointer-events", "position", "print-color-adjust", "quotes", "r", "resize", "right", "rotate", "row-gap",
    "rx", "ry", "scale", "scroll-behavior", "scroll-margin-block-end", "scroll-margin-block-start", "scroll-margin-bottom", "scroll-margin-inline-end", "scroll-margin-inline-start", "scroll-margin-left",
    "scroll-margin-right", "scroll-margin-top", "scroll-padding-block-end", "scroll-padding-block-start", "scroll-padding-bottom", "scroll-padding-inline-end", "scroll-padding-inline-start", "scroll-padding-left",
    "scroll-padding-right", "scroll-padding-top", "scroll-snap-align", "scroll-snap-stop", "scroll-snap-type", "scrollbar-color", "scrollbar-gutter", "scrollbar-width", "shape-outside", "shape-rendering",
    "stop-color", "stop-opacity", "stroke", "stroke-dasharray", "stroke-dashoffset", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-opacity", "stroke-width", "tab-size", "table-layout",
    "text-align", "text-align-last", "text-anchor", "text-box-edge", "text-box-trim", "text-decoration-color", "text-decoration-line", "text-decoration-skip-ink", "text-decoration-style", "text-decoration-thickness", "text-emphasis-color",
    "text-emphasis-position", "text-emphasis-style", "text-indent", "text-justify", "text-overflow", "text-rendering", "text-shadow", "text-transform", "text-underline-offset", "text-underline-position",
    "text-wrap-mode", "text-wrap-style", "top", "touch-action", "transform", "transform-box", "transform-origin", "transform-style", "transition-behavior", "transition-delay", "transition-duration",
    "transition-property", "transition-timing-function", "translate", "unicode-bidi", "user-select", "vector-effect", "vertical-align", "view-transition-name", "visibility", "white-space-collapse", "width",
    "will-change", "word-break", "word-spacing", "writing-mode", "x", "y", "z-index", "zoom",
];
const SHORT: &[&str] = &[
    "animation", "background", "border", "border-bottom", "border-color", "border-left", "border-radius", "border-right", "border-style", "border-top", "border-width", "flex", "flex-flow", "font", "font-variant", "gap", "grid", "grid-area", "grid-column",
    "grid-row", "grid-template", "grid-template-areas", "grid-auto-flow", "grid-auto-rows", "grid-auto-columns", "grid-column-start", "grid-column-end", "grid-row-start", "grid-row-end", "grid-gap", "inset", "inset-block", "inset-inline",
    "list-style", "margin", "margin-block", "margin-inline", "margin-block-start", "margin-block-end", "margin-inline-start", "margin-inline-end", "mask", "mask-image", "mask-size", "mask-position", "mask-repeat", "mask-clip", "mask-origin", "mask-composite", "outline", "overflow",
    "padding", "padding-block", "padding-inline", "padding-block-start", "padding-block-end", "padding-inline-start", "padding-inline-end", "place-content", "place-items", "place-self", "text-decoration", "transition", "columns",
    "column-count", "column-width", "inline-size", "block-size", "min-inline-size", "max-inline-size", "min-block-size", "max-block-size", "background-position-x", "background-position-y", "tab-size", "stroke-linecap",
    "stroke-linejoin", "stroke-miterlimit", "stroke-opacity", "stop-color", "stop-opacity", "text-anchor", "fill-rule", "word-wrap", "text-wrap", "list-style-image", "container", "container-type", "container-name", "counter-reset",
    "counter-increment", "border-image", "border-block", "border-inline", "backface-visibility", "transform-style", "contain-intrinsic-size", "contain-intrinsic-inline-size", "contain-intrinsic-block-size", "paint-order", "-webkit-text-stroke-width", "-webkit-text-stroke-color",
];

fn blank(v: (bool, Option<f32>)) -> String {
    format!("{}{}", if v.0 { "auto " } else { "" }, v.1.map_or("none".into(), px))
}

/// Those of the names with a prefix that other browsers know, too, and that mean something here.
const WEBKIT: &[&str] = &[
    "align-content", "align-items", "align-self", "animation", "animation-delay", "animation-direction", "animation-duration", "animation-fill-mode", "animation-iteration-count", "animation-name", "animation-play-state",
    "animation-timing-function", "app-region", "appearance", "backface-visibility", "background-clip", "background-origin", "background-size", "border-bottom-left-radius", "border-bottom-right-radius", "border-image",
    "border-radius", "border-top-left-radius", "border-top-right-radius", "box-align", "box-direction", "box-flex", "box-ordinal-group", "box-orient", "box-pack", "box-shadow", "box-sizing", "clip-path", "column-break-after",
    "column-break-before", "column-break-inside", "column-count", "column-gap", "column-rule", "column-rule-color", "column-rule-style", "column-rule-width", "column-span", "column-width", "columns", "filter", "flex", "flex-basis",
    "flex-direction", "flex-flow", "flex-grow", "flex-shrink", "flex-wrap", "font-feature-settings", "font-smoothing", "justify-content", "line-clamp", "locale", "margin-after", "margin-before", "margin-end", "margin-start", "mask",
    "mask-clip", "mask-composite", "mask-image", "mask-origin", "mask-position", "mask-repeat", "mask-size", "opacity", "order", "padding-after", "padding-before", "padding-end", "padding-start", "perspective", "perspective-origin",
    "print-color-adjust", "shape-outside", "tap-highlight-color", "text-fill-color", "text-size-adjust", "text-stroke", "text-stroke-color", "text-stroke-width", "transform", "transform-origin", "transform-style", "transition",
    "transition-delay", "transition-duration", "transition-property", "transition-timing-function", "user-select",
];

/// All names that styles have for scripts, in the order of the alphabet and those with a prefix last.
pub fn names() -> Vec<String> {
    let all = NAMES.iter().chain(SHORT).chain(super::props::NAMES).copied().chain(super::kept::names());
    let mut l: Vec<String> = all.filter(|p| !p.starts_with('-')).map(String::from).collect();
    l.sort_unstable();
    l.dedup();
    l.extend(WEBKIT.iter().map(|p| format!("-webkit-{p}")));
    l
}

/// Used geometry of the element's box: border box size, padding, border, margin, insets.
pub struct Used {
    pub w: f32,
    pub h: f32,
    pub pad: [f32; 4],
    pub bw: [f32; 4],
    pub m: [f32; 4],
    pub inset: [f32; 4],
    pub grid: Option<Rc<crate::layout::Grid>>,
    /// It is part of lines, where a width and a height mean nothing.
    pub line: bool,
}

fn px(v: f32) -> String {
    let r = (v * 10000.).round() / 10000.;
    format!("{}px", num(if r == 0. { 0. } else { r }))
}
fn four(v: [String; 4]) -> String {
    if v[1] == v[3] {
        if v[0] == v[2] {
            return if v[0] == v[1] { v[0].clone() } else { format!("{} {}", v[0], v[1]) };
        }
        return format!("{} {} {}", v[0], v[1], v[2]);
    }
    v.join(" ")
}
fn list<T>(v: &[T], f: impl Fn(&T) -> String) -> String {
    v.iter().map(f).collect::<Vec<_>>().join(", ")
}
fn shadow(v: &[Shadow], boxed: bool) -> String {
    if v.is_empty() {
        return "none".into();
    }
    list(v, |s| format!("{} {} {} {}{}{}", s.color.to_css(), px(s.x), px(s.y), px(s.blur), if boxed { format!(" {}", px(s.spread)) } else { String::new() }, if s.inset { " inset" } else { "" }))
}
fn filter(v: &[FOp]) -> String {
    if v.is_empty() {
        return "none".into();
    }
    v.iter()
        .map(|f| match f {
            FOp::Blur(r) => format!("blur({})", px(*r)),
            FOp::Brightness(k) => format!("brightness({})", num(*k)),
            FOp::Contrast(k) => format!("contrast({})", num(*k)),
            FOp::Saturate(k) => format!("saturate({})", num(*k)),
            FOp::Grayscale(k) => format!("grayscale({})", num(*k)),
            FOp::Sepia(k) => format!("sepia({})", num(*k)),
            FOp::Invert(k) => format!("invert({})", num(*k)),
            FOp::Hue(d) => format!("hue-rotate({}deg)", num(*d)),
            FOp::Opacity(k) => format!("opacity({})", num(*k)),
            FOp::Svg(id) => format!("url(\"#{}\")", crate::dom::Atom::text(*id)),
            FOp::Drop(s) => format!("drop-shadow({} {} {} {})", s.color.to_css(), px(s.x), px(s.y), px(s.blur)),
        })
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn image(i: &Option<Image>) -> String {
    match i {
        None => "none".into(),
        Some(Image::Url(u)) => format!("url(\"{u}\")"),
        Some(Image::Gradient(g)) => format!(
            "{}{}-gradient({})",
            if g.repeat { "repeating-" } else { "" },
            match g.kind {
                GradKind::Linear(_) | GradKind::Corner(..) => "linear",
                GradKind::Radial { .. } => "radial",
                GradKind::Conic { .. } => "conic",
            },
            g.text
        ),
    }
}
/// A number with the six digits that matrices have.
/// Six digits that count.
fn digits(v: f32) -> String {
    if v.abs() < 1e-6 {
        return "0".into();
    }
    let s = format!("{:.*}", (5 - v.abs().log10().floor() as i32).clamp(0, 10) as usize, v);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').into() } else { s }
}
fn bg_size(b: &BgSize) -> String {
    match b {
        BgSize::Cover => "cover".into(),
        BgSize::Contain => "contain".into(),
        BgSize::Len(a, b) if a.is_auto() && b.is_auto() => "auto".into(),
        BgSize::Len(a, b) => format!("{} {}", a.to_css(), b.to_css()),
    }
}
pub fn ease(e: &Easing) -> String {
    match e {
        Easing::Linear(_) => "linear".into(),
        Easing::Bezier(a, b, c, d) => match (*a, *b, *c, *d) {
            (0.25, 0.1, 0.25, 1.) => "ease".into(),
            (0.42, 0., 1., 1.) => "ease-in".into(),
            (0., 0., 0.58, 1.) => "ease-out".into(),
            (0.42, 0., 0.58, 1.) => "ease-in-out".into(),
            _ => format!("cubic-bezier({}, {}, {}, {})", num(*a), num(*b), num(*c), num(*d)),
        },
        Easing::Steps(n, start) => if *start { format!("steps({n}, start)") } else { format!("steps({n})") },
    }
}
fn words(on: u16, l: &forms::Words) -> String {
    if on == 0 {
        return "normal".into();
    }
    l.iter().enumerate().filter(|w| on >> w.0 & 1 != 0).map(|w| w.1 .0).collect::<Vec<_>>().join(" ")
}
/// Settings by their names in order, each once.
fn named(l: &Option<std::rc::Rc<[(forms::Name, u32)]>>, val: impl Fn(u32) -> String) -> String {
    let Some(l) = l else { return "normal".into() };
    let l: std::collections::BTreeMap<_, _> = l.iter().copied().collect();
    l.into_iter().map(|(n, v)| format!("\"{}\"{}", String::from_utf8_lossy(&n), val(v))).collect::<Vec<_>>().join(", ")
}
fn track(t: &Track) -> String {
    match t {
        Track::Len(l) => l.to_css(),
        Track::Fr(f) => format!("{}fr", num(*f)),
        Track::MinMax(a, b) => format!("minmax({}, {})", track(a), track(b)),
        Track::Fit(l) => format!("fit-content({})", l.to_css()),
        Track::Auto(fit, l) => format!("repeat(auto-{}, {})", if *fit { "fit" } else { "fill" }, track_list(l.list.iter().map(track), &l.names)),
    }
}
/// Sizes of tracks with the names of the lines between them.
fn track_list(l: impl Iterator<Item = String>, names: &[(Atom, usize)]) -> String {
    let mut out: Vec<String> = vec![];
    let mut at = 0;
    let mut line = |out: &mut Vec<String>, i: usize| {
        let from = at;
        while names.get(at).is_some_and(|n| n.1 <= i) {
            at += 1;
        }
        if at > from {
            out.push(format!("[{}]", names[from..at].iter().map(|n| n.0.as_str()).collect::<Vec<_>>().join(" ")));
        }
    };
    let mut i = 0;
    for t in l {
        line(&mut out, i);
        out.push(t);
        i += 1;
    }
    line(&mut out, i);
    out.join(" ")
}

/// The value of a property that is only kept, when it is as it starts.
fn kept(s: &Style, p: &str, used: Option<&Used>) -> String {
    if let Some(r) = super::kept::rule(p).filter(|r| !r.initial.is_empty()) {
        return r.initial.into();
    }
    let v: Vec<String> = super::kept::parts(p).iter().map(|p| value(s, p, used)).collect();
    if let ("text-box", [trim, edge]) = (p, &v[..]) {
        return match (trim.as_str(), edge.as_str()) {
            ("none", "auto") => "normal".into(),
            (t, "auto") => t.into(),
            ("trim-both", e) => e.into(),
            _ => v.join(" "),
        };
    }
    match &v[..] {
        [order, rest] if p == "position-try" => if order == "normal" { rest.clone() } else { v.join(" ") },
        [a, b, c, d] => four([a.clone(), b.clone(), c.clone(), d.clone()]),
        [a, b] if a == b => a.clone(),
        _ if p == "border-image" => format!("{} {} / {} / {} {}", v[0], v[1], v[2], v[3], v[4]),
        v => v.join(" "),
    }
}
/// Value of one property. `used` is present when the element has a box.
pub fn value(s: &Style, p: &str, used: Option<&Used>) -> String {
    if let Some(v) = s.kept(p).filter(|_| p != "perspective-origin") {
        // A colour that is the one of the text is so for each element that it is handed on to.
        return if v.contains(super::kept::OWN) { v.replace(super::kept::OWN, &s.color.to_css()) } else { v.to_string() };
    }
    let col = |c: Option<Rgba>| c.unwrap_or(s.color).to_css();
    let sides = |a: [f32; 4]| four(a.map(px));
    let size = |l: &Len, own: Option<f32>, none: &str| own.map(px).unwrap_or_else(|| if l.is_auto() { none.into() } else { l.to_css() });
    let content = |v: f32, a: f32, b: f32| if s.border_box { v } else { (v - a - b).max(0.) };
    let w = used.map(|u| content(u.w, u.pad[1] + u.pad[3], u.bw[1] + u.bw[3]));
    let h = used.map(|u| content(u.h, u.pad[0] + u.pad[2], u.bw[0] + u.bw[2]));
    let side = |i: usize, kind: u8| match (kind, used) {
        (0, Some(u)) => px(u.m[i]),
        (1, Some(u)) => px(u.pad[i]),
        (2, Some(u)) if s.position != Position::Static => px(u.inset[i]),
        (0, _) => s.margin[i].to_css(),
        (1, _) => s.padding[i].to_css(),
        _ => s.inset[i].to_css(),
    };
    let (start, end) = if s.rtl { (1, 3) } else { (3, 1) };
    let ix = |x: &str| match x {
        "top" | "block-start" => 0,
        "right" => 1,
        "bottom" | "block-end" => 2,
        "inline-start" => start,
        "inline-end" => end,
        _ => 3,
    };
    let rad = |i: usize| {
        let (a, b) = (s.radius[i].0.to_css(), s.radius[i].1.to_css());
        if a == b { a } else { format!("{a} {b}") }
    };
    let pair = |a: String, b: String| if a == b { a } else { format!("{a} {b}") };
    if let Some(x) = p.strip_prefix("margin-") {
        return match x {
            "inline" => pair(side(start, 0), side(end, 0)),
            "block" => pair(side(0, 0), side(2, 0)),
            _ => side(ix(x), 0),
        };
    }
    if let Some(x) = p.strip_prefix("padding-") {
        return match x {
            "inline" => pair(side(start, 1), side(end, 1)),
            "block" => pair(side(0, 1), side(2, 1)),
            _ => side(ix(x), 1),
        };
    }
    if p.starts_with("border-inline-") || p.starts_with("border-block-") {
        let side = p.replacen("inline-start", "left", 1).replacen("inline-end", "right", 1).replacen("block-start", "top", 1).replacen("block-end", "bottom", 1);
        return if side == p { String::new() } else { value(s, &side, used) };
    }
    if let Some((e, k)) = p.strip_prefix("border-").and_then(|x| x.split_once('-')) {
        let i = ix(e);
        if matches!(e, "top" | "right" | "bottom" | "left") {
            match k {
                "width" => return px(s.border_w[i]),
                "style" => return s.border_s[i].css().into(),
                "color" => return col(s.border_c[i]),
                _ => {}
            }
        }
    }
    let grid = |l: &crate::css::style::Line| match l {
        Line::Auto => "auto".to_string(),
        Line::Num(n) => n.to_string(),
        Line::Span(n) => format!("span {n}"),
        Line::Name(a) => a.as_str().to_string(),
        Line::Nth(a, n) => format!("{n} {}", a.as_str()),
        Line::SpanTo(a, 1) => format!("span {}", a.as_str()),
        Line::SpanTo(a, n) => format!("span {n} {}", a.as_str()),
    };
    match p {
        "paint-order" => if s.ink.line_first { "stroke" } else { "normal" }.into(),
        "-webkit-text-stroke-width" => px(s.ink.text_line),
        "-webkit-text-stroke-color" => s.ink.text_line_c.unwrap_or(s.color).to_css(),
        "accent-color" => s.ink.accent.map_or("auto".into(), |c| c.to_css()),
        "align-content" => s.align_content.css().into(),
        "align-items" => s.align_items.css().into(),
        "align-self" => if s.align_self == Align::Normal { "auto".into() } else { s.align_self.css().into() },
        "justify-content" => s.justify_content.css().into(),
        "justify-items" => s.justify_items.css().into(),
        "justify-self" => if s.justify_self == Align::Normal { "auto".into() } else { s.justify_self.css().into() },
        "animation-name" => if s.animation.is_empty() { "none".into() } else { list(&s.animation, |a| if a.name.as_str().is_empty() { "none".into() } else { name_css(a.name.as_str()) }) },
        "animation-duration" => if s.animation.is_empty() { "0s".into() } else { list(&s.animation, |a| format!("{}s", num(a.dur))) },
        "animation-delay" => if s.animation.is_empty() { "0s".into() } else { list(&s.animation, |a| format!("{}s", num(a.delay))) },
        "animation-iteration-count" => if s.animation.is_empty() { "1".into() } else { list(&s.animation, |a| if a.count.is_infinite() { "infinite".into() } else { num(a.count) }) },
        "animation-timing-function" => if s.animation.is_empty() { "ease".into() } else { list(&s.animation, |a| ease(&a.ease)) },
        "animation-play-state" => if s.animation.iter().any(|a| a.paused) { "paused".into() } else { "running".into() },
        "animation-direction" => if s.animation.is_empty() { "normal".into() } else { list(&s.animation, |a| match (a.reverse, a.alternate) { (true, true) => "alternate-reverse", (true, _) => "reverse", (_, true) => "alternate", _ => "normal" }.into()) },
        "animation" => if s.animation.is_empty() { "none".into() } else { list(&s.animation, |a| format!("{}s {} {}s {} {}", num(a.dur), ease(&a.ease), num(a.delay), if a.count.is_infinite() { "infinite".into() } else { num(a.count) }, a.name.as_str())) },
        "animation-fill-mode" => if s.animation.is_empty() { "none".into() } else { list(&s.animation, |a| match (a.fill_fwd, a.fill_back) { (true, true) => "both", (true, _) => "forwards", (_, true) => "backwards", _ => "none" }.into()) },
        "transition-property" => if s.transition.is_empty() { "all".into() } else { list(&s.transition, |a| if a.prop.as_str().is_empty() { "none".into() } else { a.prop.as_str().into() }) },
        "transition-duration" => if s.transition.is_empty() { "0s".into() } else { list(&s.transition, |a| format!("{}s", num(a.dur))) },
        "transition-delay" => if s.transition.is_empty() { "0s".into() } else { list(&s.transition, |a| format!("{}s", num(a.delay))) },
        "transition-timing-function" => if s.transition.is_empty() { "ease".into() } else { list(&s.transition, |a| ease(&a.ease)) },
        "transition" => if s.transition.is_empty() { "all".into() } else { list(&s.transition, |a| {
            // Only what is not as it is without a word about it.
            let (p, e) = (a.prop.as_str(), ease(&a.ease));
            let l = [if p == "all" { String::new() } else { p.into() }, if a.dur == 0. && a.delay == 0. { String::new() } else { format!("{}s", num(a.dur)) }, if e == "ease" { String::new() } else { e }, if a.delay == 0. { String::new() } else { format!("{}s", num(a.delay)) }];
            let l: Vec<String> = l.into_iter().filter(|w| !w.is_empty()).collect();
            if l.is_empty() { "all".into() } else { l.join(" ") }
        }) },
        "appearance" | "-webkit-appearance" => if s.appearance { "auto".into() } else { "none".into() },
        "aspect-ratio" => s.aspect_by.map_or("auto".into(), |r| format!("{}{} / {}", if s.aspect_auto { "auto " } else { "" }, num(r[0]), num(r[1]))),
        "backdrop-filter" => filter(&s.backdrop),
        "filter" => filter(&s.filter),
        "background-attachment" => if s.bg_fixed { "fixed".into() } else { "scroll".into() },
        "background-clip" => list(&s.bg_clip, |b| b.css().into()),
        "mask-clip" => list(&s.mask_clip, |b| b.css().into()),
        "mask-origin" => list(&s.mask_origin, |b| b.css().into()),
        "mask-composite" => list(&s.mask_comp, |b| b.css().into()),
        "background-origin" => list(&s.bg_origin, |b| b.css().into()),
        "background-color" => s.bg_color.to_css(),
        "background" => {
            let v = |p| value(s, p, None);
            format!("{} {} {} {} {} / {} {} {}", s.bg_color.to_css(), v("background-image"), v("background-repeat"), v("background-attachment"), v("background-position"), v("background-size"), v("background-origin"), v("background-clip"))
        }
        "background-image" => if s.bg_image.is_empty() { "none".into() } else { list(&s.bg_image, image) },
        "background-position" => if s.bg_pos.is_empty() { "0% 0%".into() } else { list(&s.bg_pos, |p| format!("{} {}", p.0.to_css(), p.1.to_css())) },
        "background-size" => if s.bg_size.is_empty() { "auto".into() } else { list(&s.bg_size, bg_size) },
        "background-repeat" => if s.bg_repeat.is_empty() { "repeat".into() } else { list(&s.bg_repeat, |r| match r { (Repeat::Yes, Repeat::No) => "repeat-x".into(), (Repeat::No, Repeat::Yes) => "repeat-y".into(), r => pair(r.0.css().into(), r.1.css().into()) }) },
        "border-width" => sides(s.border_w),
        "border-style" => four(s.border_s.map(|b| b.css().to_string())),
        "border-color" => four(s.border_c.map(col)),
        "border" | "border-top" => format!("{} {} {}", px(s.border_w[0]), s.border_s[0].css(), col(s.border_c[0])),
        "border-right" => format!("{} {} {}", px(s.border_w[1]), s.border_s[1].css(), col(s.border_c[1])),
        "border-bottom" => format!("{} {} {}", px(s.border_w[2]), s.border_s[2].css(), col(s.border_c[2])),
        "border-left" => format!("{} {} {}", px(s.border_w[3]), s.border_s[3].css(), col(s.border_c[3])),
        "border-top-left-radius" => rad(0),
        "border-top-right-radius" => rad(1),
        "border-bottom-right-radius" => rad(2),
        "border-bottom-left-radius" => rad(3),
        "border-radius" => {
            let (a, b) = (four([0, 1, 2, 3].map(|i| s.radius[i].0.to_css())), four([0, 1, 2, 3].map(|i| s.radius[i].1.to_css())));
            if a == b { a } else { format!("{a} / {b}") }
        }
        "border-collapse" => if s.border_collapse { "collapse".into() } else { "separate".into() },
        "caption-side" => if s.caption_bottom { "bottom".into() } else { "top".into() },
        "border-spacing" => pair(px(s.ink.border_spacing.0), px(s.ink.border_spacing.1)),
        "top" => side(0, 2),
        "right" => side(1, 2),
        "bottom" => side(2, 2),
        "left" => side(3, 2),
        "inset" => four([side(0, 2), side(1, 2), side(2, 2), side(3, 2)]),
        "margin" => four([side(0, 0), side(1, 0), side(2, 0), side(3, 0)]),
        "padding" => four([side(0, 1), side(1, 1), side(2, 1), side(3, 1)]),
        "box-shadow" => shadow(&s.shadow, true),
        "text-shadow" => shadow(&s.ink.text_shadow, false),
        "box-sizing" => if s.border_box { "border-box".into() } else { "content-box".into() },
        "clear" => s.clear.css().into(),
        "clip" => s.clip.map_or("auto".into(), |v| format!("rect({})", v.map(|v| v.map_or("auto".into(), px)).join(", "))),
        "clip-path" => {
            let at = |p: &(Len, Len)| format!("at {} {}", p.0.to_css(), p.1.to_css());
            match &s.clip_path {
                ClipPath::None => "none".into(),
                ClipPath::Inset(v, r) => format!("inset({}{})", four([0, 1, 2, 3].map(|i| v[i].to_css())), if *r == Len::ZERO { String::new() } else { format!(" round {}", r.to_css()) }),
                ClipPath::Circle(r, p) => format!("circle({}{})", r.as_ref().map_or(String::new(), |r| r.to_css() + " "), at(p)),
                ClipPath::Ellipse(a, b, p) => format!("ellipse({} {} {})", a.to_css(), b.to_css(), at(p)),
                ClipPath::Polygon(v) => format!("polygon({})", list(v, |p| format!("{} {}", p.0.to_css(), p.1.to_css()))),
                ClipPath::Path(d) => format!("path({d:?})"),
                ClipPath::Url(a) => format!("url(\"#{}\")", a.as_str()),
            }
        }
        "color" => s.color.to_css(),
        "grid-row-gap" => value(s, "row-gap", used),
        "grid-column-gap" => value(s, "column-gap", used),
        "column-gap" | "row-gap" | "gap" => {
            let g = |l: &Len| if l.is_auto() { "normal".to_string() } else { l.to_css() };
            match p {
                "column-gap" => g(&s.col_gap),
                "row-gap" => g(&s.row_gap),
                _ => pair(g(&s.row_gap), g(&s.col_gap)),
            }
        }
        "content" if s.content.as_ref().is_some_and(|c| c.is_empty()) => "none".into(),
        "content" => s.content.as_ref().map_or("normal".into(), |c| c.iter().map(|c| match c { Content::Str(s) => format!("{s:?}"), Content::Attr(a) => format!("attr({})", a.as_str()), Content::Counter(a, None, _) => format!("counter({})", a.as_str()), Content::Counter(a, Some(s), _) => format!("counters({}, {s:?})", a.as_str()), Content::Quote(open, sign) => format!("{}{}-quote", if *sign { "" } else { "no-" }, if *open { "open" } else { "close" }), Content::Img(i) => image(&Some(i.clone())) }).collect::<Vec<_>>().join(" ")),
        "cursor" => s.cursor.css().into(),
        "direction" => if s.rtl { "rtl".into() } else { "ltr".into() },
        "unicode-bidi" => s.bidi.css().into(),
        "display" => s.display.words().get(s.display_as as usize).copied().unwrap_or(s.display.css()).into(),
        "fill" | "stroke" => match if p == "fill" { s.ink.fill } else { s.ink.stroke } {
            SvgPaint::None => "none".into(),
            SvgPaint::Color(c) => c.to_css(),
            SvgPaint::Current => s.color.to_css(),
            SvgPaint::Url(a) => format!("url(\"#{}\")", a.as_str()),
        },
        "fill-opacity" => num(s.ink.fill_opacity),
        "stroke-opacity" => num(s.ink.stroke_opacity),
        "stroke-width" => s.ink.stroke_width.to_css(),
        "stroke-dasharray" => if s.ink.stroke_dash.is_empty() { "none".into() } else { list(&s.ink.stroke_dash, |v| px(*v)) },
        "stroke-dashoffset" => px(s.ink.stroke_offset),
        "flex-basis" => if s.basis.is_auto() { "auto".into() } else { s.basis.to_css() },
        "flex-direction" => s.flex_dir.css().into(),
        "flex-wrap" => s.flex_wrap.css().into(),
        "flex-grow" => num(s.grow),
        "flex-flow" => format!("{} {}", s.flex_dir.css(), s.flex_wrap.css()),
        "grid-auto-flow" => match (s.grid_flow_col, s.grid_dense) { (c, true) => if c { "column dense" } else { "dense" }, (c, _) => if c { "column" } else { "row" } }.into(),
        "grid-auto-columns" | "grid-auto-rows" => {
            let t = if p.ends_with("columns") { &s.auto_cols } else { &s.auto_rows };
            if t.is_empty() { "auto".into() } else { t.iter().map(track).collect::<Vec<_>>().join(" ") }
        }
        "grid-area" => format!("{} / {} / {} / {}", grid(&s.grid_row[0]), grid(&s.grid_col[0]), grid(&s.grid_row[1]), grid(&s.grid_col[1])),
        "place-content" => pair(s.align_content.css().into(), s.justify_content.css().into()),
        "place-items" => pair(s.align_items.css().into(), s.justify_items.css().into()),
        "place-self" => pair(value(s, "align-self", None), value(s, "justify-self", None)),
        "flex-shrink" => num(s.shrink),
        "flex" => format!("{} {} {}", num(s.grow), num(s.shrink), if s.basis.is_auto() { "auto".into() } else { s.basis.to_css() }),
        "float" => s.float.css().into(),
        "font-family" => list(&s.font_family, |f| if f.contains(' ') { format!("\"{f}\"") } else { f.to_string() }),
        "font-size" => px(s.font_size),
        "font-style" => if s.italic { "italic".into() } else { "normal".into() },
        "font-weight" => s.font_weight.to_string(),
        "font-variant" => {
            let f = &s.ink.forms;
            let all = [(f.ligatures, forms::LIGATURES), (f.caps, forms::CAPS), (f.numeric, forms::NUMERIC), (f.east_asian, forms::EAST_ASIAN), (f.place, forms::PLACE)];
            let v: Vec<String> = all.iter().filter(|a| a.0 != 0).map(|a| words(a.0, a.1)).collect();
            if v.is_empty() { "normal".into() } else { v.join(" ") }
        }
        "font-variant-ligatures" => words(s.ink.forms.ligatures, forms::LIGATURES),
        "font-variant-caps" => words(s.ink.forms.caps, forms::CAPS),
        "font-variant-numeric" => words(s.ink.forms.numeric, forms::NUMERIC),
        "font-variant-east-asian" => words(s.ink.forms.east_asian, forms::EAST_ASIAN),
        "font-variant-position" => words(s.ink.forms.place, forms::PLACE),
        "font-feature-settings" | "-webkit-font-feature-settings" => named(&s.ink.forms.feats, |v| if v == 1 { String::new() } else { format!(" {v}") }),
        "font-variation-settings" => named(&s.ink.forms.axes, |v| format!(" {}", num(f32::from_bits(v)))),
        "font-stretch" => format!("{}%", num(100. + s.ink.forms.wide as f32 / 10.)),
        "font-kerning" => if s.ink.forms.no_kern { "none" } else { "auto" }.into(),
        "font-optical-sizing" => if s.ink.forms.no_size { "none" } else { "auto" }.into(),
        "quotes" => match &s.ink.quotes {
            None => "auto".into(),
            Some(q) if q.is_empty() => "none".into(),
            Some(q) => q.iter().map(|q| format!("{q:?}")).collect::<Vec<_>>().join(" "),
        },
        // What this cannot say leaves it empty.
        "font" => {
            let f = &s.ink.forms;
            let wide = match f.wide {
                -500 => "ultra-condensed ",
                -375 => "extra-condensed ",
                -250 => "condensed ",
                -125 => "semi-condensed ",
                0 => "",
                125 => "semi-expanded ",
                250 => "expanded ",
                500 => "extra-expanded ",
                1000 => "ultra-expanded ",
                _ => return String::new(),
            };
            let plain = forms::Forms { caps: f.caps, wide: f.wide, ..Default::default() };
            if *f != plain || !matches!(value(s, "font-variant-caps", None).as_str(), "normal" | "small-caps") {
                return String::new();
            }
            let line = value(s, "line-height", None);
            format!(
                "{}{}{}{wide}{}{} {}",
                if s.italic { "italic " } else { "" },
                if f.caps != 0 { "small-caps " } else { "" },
                if s.font_weight != 400 { format!("{} ", s.font_weight) } else { String::new() },
                px(s.font_size),
                if line == "normal" { String::new() } else { format!(" / {line}") },
                value(s, "font-family", None)
            )
        }
        "grid-template-columns" | "grid-template-rows" => {
            // Scripts count the columns by this.
            let real = used.and_then(|u| u.grid.as_ref()).map(|g| if p.ends_with("columns") { &g.cols } else { &g.rows }).filter(|t| !t.sizes.is_empty());
            if let Some(t) = real {
                let names: Vec<(Atom, usize)> = t.names.iter().map(|n| (n.0, n.1 + t.before)).collect();
                return track_list(t.sizes.iter().map(|v| px(*v)), &names);
            }
            let t = if p.ends_with("columns") { &s.grid_cols } else { &s.grid_rows };
            if t.list.is_empty() && t.names.is_empty() { "none".into() } else { track_list(t.list.iter().map(track), &t.names) }
        }
        "grid-template-areas" if s.grid_areas.is_empty() => "none".into(),
        "grid-template-areas" => s.grid_areas.iter().map(|r| format!("\"{}\"", r.iter().map(|a| a.as_str()).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>().join(" "),
        "grid-column-start" => grid(&s.grid_col[0]),
        "grid-column-end" => grid(&s.grid_col[1]),
        "grid-row-start" => grid(&s.grid_row[0]),
        "grid-row-end" => grid(&s.grid_row[1]),
        "grid-column" => format!("{} / {}", grid(&s.grid_col[0]), grid(&s.grid_col[1])),
        "grid-row" => format!("{} / {}", grid(&s.grid_row[0]), grid(&s.grid_row[1])),
        "width" | "inline-size" => size(&s.width, w.filter(|_| !used.is_some_and(|u| u.line)), "auto"),
        "height" | "block-size" => size(&s.height, h.filter(|_| !used.is_some_and(|u| u.line)), "auto"),
        "min-width" => if s.min_w.is_auto() { "0px".into() } else { s.min_w.to_css() },
        "min-height" => if s.min_h.is_auto() { "0px".into() } else { s.min_h.to_css() },
        "max-width" => if s.max_w.is_auto() { "none".into() } else { s.max_w.to_css() },
        "max-height" => if s.max_h.is_auto() { "none".into() } else { s.max_h.to_css() },
        "isolation" => if s.isolate { "isolate".into() } else { "auto".into() },
        "letter-spacing" => if s.letter_spacing == 0. { "normal".into() } else { px(s.letter_spacing) },
        "word-spacing" => px(s.word_spacing),
        "line-height" => match s.line_height {
            LineHeight::Normal => "normal".into(),
            LineHeight::Mul(k) => px(k * s.font_size),
            LineHeight::Px(v) => px(v),
        },
        "list-style-type" => s.ink.mark.as_ref().map_or(s.list_style.css().into(), |m| format!("{m:?}")),
        "list-style" => format!("{} none {}", value(s, "list-style-position", used), value(s, "list-style-type", used)),
        "border-start-start-radius" => rad(s.rtl as usize),
        "border-start-end-radius" => rad(!s.rtl as usize),
        "border-end-end-radius" => rad(2 + s.rtl as usize),
        "border-end-start-radius" => rad(3 - s.rtl as usize),
        "column-count" => s.columns.0.map_or("auto".into(), |n| n.to_string()),
        "column-width" => if s.columns.1.is_auto() { "auto".into() } else { s.columns.1.to_css() },
        "container-name" => s.container_name.map_or("none".into(), |a| name_css(a.as_str())),
        "container-type" => if s.container_high { "size" } else if s.container { "inline-size" } else { "normal" }.into(),
        "counter-reset" | "counter-increment" => {
            let l = if p == "counter-reset" { &s.counter_reset } else { &s.counter_inc };
            if l.is_empty() { "none".into() } else { l.iter().map(|c| format!("{} {}", name_css(c.0.as_str()), c.1)).collect::<Vec<_>>().join(" ") }
        }
        "fill-rule" | "clip-rule" => if if p == "fill-rule" { s.ink.fill_evenodd } else { s.ink.clip_evenodd } { "evenodd" } else { "nonzero" }.into(),
        "image-rendering" => if s.ink.pixelated { "pixelated" } else { "auto" }.into(),
        "mask-repeat" => if s.mask_repeat.is_empty() { "repeat".into() } else { list(&s.mask_repeat, |r| match r { (Repeat::Yes, Repeat::No) => "repeat-x".into(), (Repeat::No, Repeat::Yes) => "repeat-y".into(), r => pair(r.0.css().into(), r.1.css().into()) }) },
        "mask-size" => if s.mask_size.is_empty() { "auto".into() } else { list(&s.mask_size, bg_size) },
        "overflow-inline" => value(s, "overflow-x", used),
        "overflow-block" => value(s, "overflow-y", used),
        "scrollbar-width" => if s.scrollbar_none { "none" } else { "auto" }.into(),
        "stop-color" => s.stop_color.to_css(),
        "stop-opacity" => num(s.stop_opacity),
        "stroke-linecap" => ["butt", "round", "square"][s.ink.stroke_cap as usize % 3].into(),
        "stroke-linejoin" => ["miter", "round", "bevel"][s.ink.stroke_join as usize % 3].into(),
        "stroke-miterlimit" => num(s.ink.stroke_miter),
        "text-anchor" => ["start", "middle", "end"][s.ink.text_anchor as usize % 3].into(),
        "text-decoration-thickness" => s.deco_thick.map_or("auto".into(), px),
        "text-underline-offset" => s.deco_offset.map_or("auto".into(), px),
        "text-wrap-mode" => if s.ws_wrap { "wrap" } else { "nowrap" }.into(),
        "text-wrap-style" => if s.balance { "balance" } else { "auto" }.into(),
        "text-wrap" => match (s.ws_wrap, value(s, "text-wrap-style", used)) {
            (true, v) => if v == "auto" { "wrap".into() } else { v },
            (_, v) => if v == "auto" { "nowrap".into() } else { format!("nowrap {v}") },
        },
        "transform-box" => if s.fill_box { "fill-box" } else { "view-box" }.into(),
        "vector-effect" => if s.thin { "non-scaling-stroke" } else { "none" }.into(),
        "white-space-collapse" => match (s.ws_pre, s.ws_lines) { (true, _) => "preserve", (_, true) => "preserve-breaks", _ => "collapse" }.into(),
        "tab-size" => if s.ink.tab_size < 0. { px(-s.ink.tab_size) } else { num(s.ink.tab_size) },
        "background-position-x" | "background-position-y" => if s.bg_pos.is_empty() { "0%".into() } else { list(&s.bg_pos, |a| if p.ends_with('x') { a.0.to_css() } else { a.1.to_css() }) },
        "mask-image" => if s.mask_image.is_empty() { "none".into() } else { list(&s.mask_image, image) },
        "-webkit-line-clamp" => if s.line_clamp == 0 { "none".into() } else { s.line_clamp.to_string() },
        "-webkit-text-fill-color" => col(s.ink.text_fill),
        "caret-color" | "column-rule-color" | "text-emphasis-color" => s.color.to_css(),
        "grid-gap" => value(s, "gap", used),
        "inset-block-start" => side(0, 2),
        "inset-inline-end" => side(1, 2),
        "inset-block-end" => side(2, 2),
        "inset-inline-start" => side(3, 2),
        "min-inline-size" => value(s, "min-width", used),
        "max-inline-size" => value(s, "max-width", used),
        "min-block-size" => value(s, "min-height", used),
        "max-block-size" => value(s, "max-height", used),
        "list-style-position" => if s.list_inside { "inside".into() } else { "outside".into() },
        "mix-blend-mode" => s.blend.css().into(),
        "object-fit" => s.object_fit.css().into(),
        "object-position" => format!("{} {}", s.object_pos.0.to_css(), s.object_pos.1.to_css()),
        "opacity" => num(s.opacity),
        "order" => s.order.to_string(),
        "outline" => format!("{} {} {}", col(s.outline_c), value(s, "outline-style", used), px(s.outline_w)),
        "outline-color" => col(s.outline_c),
        "outline-style" => if s.outline_s == BorderStyle::Hidden { "auto" } else { s.outline_s.css() }.into(),
        "outline-width" => px(s.outline_w),
        "outline-offset" => px(s.outline_off),
        "overflow-x" => s.overflow_x.css().into(),
        "overflow-y" => s.overflow_y.css().into(),
        "overflow" => pair(s.overflow_x.css().into(), s.overflow_y.css().into()),
        "overflow-wrap" | "word-wrap" => s.overflow_wrap.css().into(),
        "pointer-events" => if s.pointer_events { "auto".into() } else { "none".into() },
        "position" => s.position.css().into(),
        "table-layout" => if s.table_fixed { "fixed".into() } else { "auto".into() },
        "text-align" => s.text_align.css().into(),
        "text-decoration-color" => col(s.deco_color),
        "text-decoration-style" => s.deco_style.css().into(),
        "text-decoration" => {
            let (line, style, thick) = (value(s, "text-decoration-line", None), value(s, "text-decoration-style", None), value(s, "text-decoration-thickness", None));
            let (style, thick, color) = (Some(style).filter(|v| v != "solid"), Some(thick).filter(|v| v != "auto"), s.deco_color.map(|c| c.to_css()));
            let l: Vec<String> = [Some(line).filter(|l| l != "none" || style.is_none() && thick.is_none() && color.is_none()), thick, style, color].into_iter().flatten().collect();
            l.join(" ")
        }
        "-webkit-text-stroke" => format!("{} {}", value(s, "-webkit-text-stroke-width", None), value(s, "-webkit-text-stroke-color", None)),
        "container" => match (value(s, "container-name", None), value(s, "container-type", None)) {
            (n, t) if t == "normal" => n,
            (n, t) => format!("{n} / {t}"),
        },
        "text-decoration-line" => {
            let v: Vec<_> = [(UNDERLINE, "underline"), (OVERLINE, "overline"), (LINE_THROUGH, "line-through")].iter().filter(|x| s.deco_line & x.0 != 0).map(|x| x.1).collect();
            if v.is_empty() { "none".into() } else { v.join(" ") }
        }
        "text-indent" => s.text_indent.to_css(),
        "text-overflow" => if s.text_overflow { "ellipsis".into() } else { "clip".into() },
        "text-transform" => s.text_transform.css().into(),
        "transform" => {
            if s.transform.is_empty() {
                return "none".into();
            }
            let (w, h) = used.map_or((0., 0.), |u| (u.w, u.h));
            let m = crate::layout::ops_matrix(&s.transform, w, h);
            let r = digits;
            format!("matrix({}, {}, {}, {}, {}, {})", r(m.0[0]), r(m.0[1]), r(m.0[2]), r(m.0[3]), r(m.0[4]), r(m.0[5]))
        }
        "transform-origin" => match used {
            Some(u) => format!("{} {}", px(s.pivot().0.px(u.w)), px(s.pivot().1.px(u.h))),
            None => format!("{} {}", s.pivot().0.to_css(), s.pivot().1.to_css()),
        },
        "translate" => s.translate.as_ref().map_or("none".into(), |t| if t.1 == Len::ZERO { t.0.to_css() } else { format!("{} {}", t.0.to_css(), t.1.to_css()) }),
        "rotate" => s.rotate.map_or("none".into(), |(on, a)| format!("{}{}deg", ["", "x ", "y "][on as usize], num(a))),
        "scale" => s.scale.map_or("none".into(), |v| pair(num(v.0), num(v.1))),
        "perspective-origin" => {
            let p = s.kept(p).map_or((Len::Pct(0.5), Len::Pct(0.5)), |v| position(&super::parse::tokenize(v), &super::style::cx_for(s, 16., 0., 0., false)).unwrap_or_default());
            match used {
                Some(u) => format!("{} {}", px(p.0.px(u.w)), px(p.1.px(u.h))),
                None => format!("{} {}", p.0.to_css(), p.1.to_css()),
            }
        }
        "perspective" => s.perspective.map_or("none".into(), px),
        "content-visibility" => s.skip.css().into(),
        "contain" => {
            use hold::*;
            let one = |b: u8, n: &'static str| (s.contain & b != 0).then_some(n);
            match s.contain {
                0 => "none".into(),
                m if m == LAYOUT | STYLE | PAINT => "content".into(),
                m if m == SIZE | LAYOUT | STYLE | PAINT => "strict".into(),
                _ => [one(SIZE, "size"), one(INLINE, "inline-size"), one(LAYOUT, "layout"), one(STYLE, "style"), one(PAINT, "paint")].into_iter().flatten().collect::<Vec<_>>().join(" "),
            }
        }
        "contain-intrinsic-width" | "contain-intrinsic-inline-size" => blank(s.blank[0]),
        "contain-intrinsic-height" | "contain-intrinsic-block-size" => blank(s.blank[1]),
        "contain-intrinsic-size" => pair(blank(s.blank[0]), blank(s.blank[1])),
        "user-select" | "-webkit-user-select" => if s.user_select { "auto".into() } else { "none".into() },
        "vertical-align" => s.valign_len.as_ref().map_or(s.vertical_align.css().into(), |l| l.to_css()),
        "visibility" => if s.visible { "visible".into() } else { "hidden".into() },
        "white-space" if s.kept("white-space-collapse").is_some_and(|v| &**v == "break-spaces") => if s.ws_wrap { "break-spaces" } else { "break-spaces nowrap" }.into(),
        "white-space" => match (s.ws_pre, s.ws_lines, s.ws_wrap) {
            (true, _, true) => "pre-wrap",
            (true, _, false) => "pre",
            (false, true, _) => "pre-line",
            (false, false, false) => "nowrap",
            _ => "normal",
        }
        .into(),
        "backface-visibility" => if s.back_hidden { "hidden" } else { "visible" }.into(),
        "transform-style" => if s.deep { "preserve-3d" } else { "flat" }.into(),
        "will-change" => s.will_text.as_ref().map_or("auto".into(), |t| t.to_string()),
        "word-break" => s.word_break.css().into(),
        "z-index" => s.z.map_or("auto".into(), |z| z.to_string()),
        "zoom" => num(s.zoom),
        _ => kept(s, p, used),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_are_sorted() {
        assert!(super::NAMES.windows(2).all(|w| w[0] < w[1]), "{:?}", super::NAMES.windows(2).find(|w| w[0] >= w[1]));
    }
    /// Tracks are told with the names of their lines, and those of areas in quotes. What is no list of tracks counts for
    /// nothing.
    #[test]
    fn tracks_and_areas() {
        use super::*;
        let told = |p: &str, v: &str| {
            let base = Style::default();
            let mut s = base.clone();
            let cx = cx_for(&s, 16., 800., 600., false);
            let known = s.set(Atom::new(p), &crate::css::parse::tokenize(v), &base, &cx);
            if known { value(&s, p, None) } else { "no".into() }
        };
        let cols = |v| told("grid-template-columns", v);
        assert_eq!(cols("[a  b] 10px [c] repeat(2, [d] 1fr [e]) minmax(5px,auto)[f]"), "[a b] 10px [c d] 1fr [e d] 1fr [e] minmax(5px, auto) [f]");
        assert_eq!(cols("10px repeat(auto-fill, [x] 20px) [y]"), "10px repeat(auto-fill, [x] 20px) [y]");
        for v in ["[a]", "[a] [b] 10px", "[span] 10px", "-1px", "minmax(1fr, 10px)", "repeat(0, 10px)", "repeat(auto-fill, auto)", "repeat(auto-fill, 10px) auto", "repeat(auto-fill, 10px) repeat(auto-fit, 10px)", "10px none", "repeat(2, repeat(2, 10px))"] {
            assert_eq!(cols(v), "no", "{v}");
        }
        let areas = |v| told("grid-template-areas", v);
        assert_eq!([areas("none"), areas("'a  a b' '. ... b'")], ["none", "\"a a b\" \". . b\""]);
        for v in ["'a' 'a b'", "'a b a'", "'a b' 'b b'", "','", "''"] {
            assert_eq!(areas(v), "no", "{v}");
        }
        let line = |v| told("grid-column-start", v);
        assert_eq!([line("2 a"), line("a -1"), line("span a"), line("a 3 span"), line("span 2")], ["2 a", "-1 a", "span a", "span 3 a", "span 2"]);
        assert_eq!([line("0"), line("span -1"), line("span"), line("a b"), line("1.5")], ["no"; 5]);
        // Left and right are for one direction only.
        assert_eq!([told("justify-items", "legacy"), told("justify-items", "left legacy"), told("justify-items", "legacy end"), told("justify-self", "legacy"), told("align-self", "legacy center")], ["normal", "legacy left", "no", "no", "no"]);
        assert_eq!([told("justify-self", "right"), told("align-self", "right"), told("align-items", "last baseline"), told("align-items", "safe end"), told("grid-row-gap", "5px")], ["right", "no", "last baseline", "safe end", "5px"]);
    }
}
