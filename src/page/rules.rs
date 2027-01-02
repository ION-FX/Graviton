//! The rules of a style sheet as scripts read them: `b { top: 0px; }` for `b{TOP:0}`. They are kept as they were written,
//! and what is here only has to tidy up what counts, as `valid_rules` has thrown out the rest.
use super::doc::split_rules;
use super::js::{place_text, style_text, write_decls};
use crate::css::media;
use crate::css::parse::{before_block, name_css, parse_decls, split_comma, to_css, tokenize, trim, valid_rules, Tok};
use crate::css::select::parse_nth;
use crate::css::values::num;

/// What is around a rule.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum In {
    Sheet,
    /// Another rule with a selector: there can be declarations between the rules, and selectors begin with `&`.
    Style,
    /// `@scope`, with declarations as well.
    Scope,
    Frames,
}
impl From<u32> for In {
    fn from(n: u32) -> In {
        [In::Sheet, In::Style, In::Scope, In::Frames][n.min(3) as usize]
    }
}

/// Where that ends which begins at `i`: a comment, a string, a character that is escaped, all that is in a pair of brackets, or one byte.
fn end_of(b: &[u8], i: usize) -> usize {
    let (mut i, mut open) = (i, 0);
    loop {
        match b.get(i) {
            None => return b.len(),
            Some(b'/') if b.get(i + 1) == Some(&b'*') => {
                i = b[i + 2..].windows(2).position(|w| w == b"*/").map_or(b.len(), |e| i + e + 4);
            }
            Some(q @ (b'"' | b'\'')) => {
                i += 1;
                while i < b.len() && b[i] != *q {
                    i += 1 + (b[i] == b'\\') as usize;
                }
                i += 1;
            }
            Some(b'\\') => i += 2,
            Some(c) => {
                open += matches!(c, b'(' | b'[' | b'{') as i32 - matches!(c, b')' | b']' | b'}') as i32;
                i += 1;
            }
        }
        if open <= 0 {
            return i.min(b.len());
        }
    }
}

/// What is in the block of a rule: first its own declarations, if only as nothing, then the rules in it. Declarations that come
/// after one of these are like a rule, which begins with a semicolon.
pub fn block(css: &str, at: In) -> Vec<String> {
    let b = css.as_bytes();
    let (mut out, mut i) = (vec![String::from(";")], 0);
    while i < b.len() {
        if b[i].is_ascii_whitespace() || b[i] == b';' {
            i += 1;
            continue;
        }
        if b[i..].starts_with(b"/*") {
            i = end_of(b, i);
            continue;
        }
        let st = i;
        // The value of such a one can have blocks in it.
        let own = b[i..].starts_with(b"--") && css[i..].split_once(':').is_some_and(|(n, _)| !n.contains(['{', ';', '(', '[', '"', '\'']));
        while i < b.len() && b[i] != b';' && (own || b[i] != b'{') {
            i = end_of(b, i);
        }
        let Some(t) = css.get(st..i) else { continue };
        if b.get(i) == Some(&b'{') {
            i = end_of(b, i);
            out.extend(css.get(st..i).map(String::from));
        } else if t.starts_with('@') {
            out.push(format!("{t};"));
        } else {
            match out.last_mut() {
                Some(l) if l.starts_with(';') => *l += &format!("{t};"),
                _ => out.push(format!(";{t};")),
            }
        }
    }
    let first = out.remove(0);
    let (mut l, mut rules) = (vec![first], vec![]);
    // One by one, as what is invalid must not take the declarations next to it along.
    for t in out {
        if !t.starts_with(';') {
            rules.extend(valid_rules(vec![t], true));
        } else if at != In::Sheet && style_text(&t[1..]) != "" {
            rules.push(t);
        }
    }
    l.append(&mut rules);
    l
}

/// What is before the block of a rule, and what is in there.
fn halves(t: &str) -> (&str, Option<&str>) {
    let Some(pre) = before_block(t) else { return (t.trim().trim_end_matches(';').trim(), None) };
    let (at, b) = (pre.len(), t.as_bytes());
    let end = end_of(b, at);
    // At the end of a sheet nothing has to be closed.
    let end = if end > at + 1 && b[end - 1] == b'}' { end - 1 } else { end };
    (pre.trim(), Some(t.get(at + 1..end).unwrap_or("")))
}

fn braces(s: &str) -> String {
    if s.is_empty() { "{ }".into() } else { format!("{{ {s} }}") }
}
/// Rules below each other, as they stand in the block of another one.
fn lines(l: &[String], at: In, deep: u32) -> String {
    l.iter().map(|t| format!("  {}\n", inner(t, at, deep + 1))).collect()
}

/// A rule the way all browsers write it.
pub fn rule(t: &str, at: In) -> String {
    inner(t, at, 0)
}
fn inner(t: &str, at: In, deep: u32) -> String {
    // Nobody writes that many rules into each other, but somebody can have them written.
    if deep > 50 {
        return t.into();
    }
    if let Some(t) = t.strip_prefix(';') {
        return style_text(t);
    }
    let Some(r) = t.strip_prefix('@') else {
        let (pre, body) = halves(t);
        let body = body.unwrap_or("");
        if at == In::Frames {
            return format!("{} {}", key(pre), braces(&style_text(body)));
        }
        let (sel, l) = (selectors(pre, at), block(body, In::Style));
        let own = style_text(&l[0][1..]);
        return match &l[1..] {
            [] => format!("{sel} {}", braces(&own)),
            kids => format!("{sel} {{\n{}{}}}", if own.is_empty() { own } else { format!("  {own}\n") }, lines(kids, In::Style, deep)),
        };
    };
    let n = r.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(r.len());
    let (name, (pre, body)) = (r[..n].to_ascii_lowercase(), halves(&r[n..]));
    let toks = tokenize(pre);
    let p = trim(&toks);
    let group = |head: String, at: In| {
        let l = block(body.unwrap_or(""), at);
        let own = if at == In::Sheet { String::new() } else { style_text(&l[0][1..]) };
        format!("{head} {{\n{}{}}}", if own.is_empty() { own } else { format!("  {own}\n") }, lines(&l[1..], at, deep))
    };
    let gap = |s: &str| if s.is_empty() { String::new() } else { format!(" {s}") };
    match (&name[..], body) {
        ("media", Some(_)) => group(format!("@media {}", media::texts(p).join(", ")), at),
        ("supports", Some(_)) => group(format!("@supports {pre}"), at),
        ("container", Some(_)) => group(format!("@container{}", gap(&container(p))), at),
        ("layer", _) => {
            let names = split_comma(p).iter().filter(|n| !n.is_empty()).map(|n| to_css(n)).collect::<Vec<_>>().join(", ");
            if body.is_some() { group(format!("@layer{}", gap(&names)), at) } else { format!("@layer {names};") }
        }
        ("scope", Some(_)) => {
            let mut head = String::from("@scope");
            for t in p {
                match t {
                    Tok::Paren(a) => head += &format!(" ({})", list(a, false)),
                    t if t.is_ident("to") => head += " to",
                    _ => {}
                }
            }
            group(head, In::Scope)
        }
        ("starting-style", Some(_)) => group("@starting-style".into(), at),
        ("keyframes" | "-webkit-keyframes", Some(b)) => {
            let n = match p.first() {
                Some(Tok::Ident(n) | Tok::Str(n)) => name_css(n),
                _ => String::new(),
            };
            let l: String = split_rules(b).iter().filter(|t| t.contains('{')).map(|t| rule(t, In::Frames) + "\n").collect();
            format!("@keyframes {n} {{\n{l}}}")
        }
        ("page", Some(b)) => {
            let sel = split_comma(p).iter().map(|s| to_css(trim(s))).collect::<Vec<_>>().join(", ");
            format!("@page{} {}", gap(&sel), braces(&descriptors(&block(b, In::Sheet)[0][1..])))
        }
        ("namespace", None) => {
            let url = match p.last() {
                Some(Tok::Str(u) | Tok::Url(u)) => quoted(u),
                _ => return t.into(),
            };
            format!("@namespace{} url({url});", if let Tok::Ident(n) = &p[0] { gap(&name_css(n)) } else { String::new() })
        }
        ("import", None) => {
            let Some(Tok::Str(u) | Tok::Url(u)) = p.first() else { return t.into() };
            let (mut s, mut rest) = (format!("@import url({})", quoted(u)), trim(&p[1..]));
            while let Some(t) = rest.first() {
                match t {
                    Tok::Func(n, a) if matches!(&**n, "layer" | "supports") => s += &format!(" {n}({})", to_css(trim(a))),
                    t if t.is_ident("layer") => s += " layer",
                    _ => break,
                }
                rest = trim(&rest[1..]);
            }
            s + &gap(&media::texts(rest).join(", ")) + ";"
        }
        ("font-face" | "property" | "counter-style" | "font-palette-values" | "view-transition", Some(b)) => format!("@{name}{} {}", gap(&to_css(p)), braces(&descriptors(b))),
        ("position-try", Some(b)) => format!("@{name}{} {}", gap(&if let [Tok::Ident(n)] = trim(p) { name_css(n) } else { to_css(p) }), braces(&place_text(b))),
        _ => t.into(),
    }
}

/// Declarations that are no style, like those of `@font-face`: all that anybody has written counts.
pub fn descriptors(s: &str) -> String {
    let mut l: Vec<crate::css::parse::Decl> = vec![];
    for mut d in parse_decls(&tokenize(s)) {
        if d.prop.as_str() == "src" {
            d.value = d.value.iter().map(local).collect();
        }
        // The last one counts, where the first one was.
        match l.iter_mut().find(|x| x.prop == d.prop) {
            Some(x) => *x = d,
            None => l.push(d),
        }
    }
    l.iter_mut().for_each(super::js::usual);
    let first = |l: &mut Vec<crate::css::parse::Decl>, n: &[&str]| l.sort_by_key(|d| n.iter().position(|n| *n == d.prop.as_str()));
    if l.iter().any(|d| d.prop.as_str() == "syntax") {
        first(&mut l, &["syntax", "inherits", "initial-value"]);
    } else if l.iter().any(|d| matches!(d.prop.as_str(), "symbols" | "additive-symbols")) {
        first(&mut l, &["system", "symbols", "additive-symbols", "negative", "prefix", "suffix", "range", "pad", "speak-as", "fallback"]);
    }
    let text = write_decls(&l);
    if text.contains("unicode-range") { ranges(&text) } else { text }
}
/// The name in `local()` is a string.
fn local(t: &Tok) -> Tok {
    match t {
        Tok::Func(n, a) if &**n == "local" && !matches!(trim(a), [Tok::Str(_)]) => Tok::Func(n.clone(), [Tok::Str(to_css(trim(a)).into())].into()),
        t => t.clone(),
    }
}
/// `U+1??` as `U+100-1FF`.
fn ranges(s: &str) -> String {
    s.split(' ').map(|w| {
        let (r, end) = w.split_at(w.trim_end_matches([',', ';']).len());
        if !r.get(..2).is_some_and(|u| u.eq_ignore_ascii_case("u+")) {
            return w.into();
        }
        let r = r.to_ascii_uppercase();
        if r.ends_with('?') { format!("{}-{}{end}", r.replace('?', "0"), r[2..].replace('?', "F")) } else { r + end }
    }).collect::<Vec<_>>().join(" ")
}

/// Where a keyframe is: `0%` for `from`.
pub fn key(s: &str) -> String {
    let one = |t: &[Tok]| match t {
        [t] if t.is_ident("from") => "0%".into(),
        [t] if t.is_ident("to") => "100%".into(),
        [Tok::Pct(p)] => format!("{}%", num(*p)),
        t => to_css(t),
    };
    split_comma(&tokenize(s)).iter().map(|t| one(trim(t))).collect::<Vec<_>>().join(", ")
}

/// The condition of `@container`, with its name.
pub fn container(t: &[Tok]) -> String {
    fn all(t: &[Tok]) -> String {
        t.iter().filter(|t| **t != Tok::Ws).map(|t| match t {
            Tok::Ident(n) if ["and", "or", "not"].iter().any(|k| n.eq_ignore_ascii_case(k)) => n.to_ascii_lowercase(),
            Tok::Ident(n) => name_css(n),
            Tok::Paren(a) => format!("({})", one(trim(a))),
            Tok::Func(n, a) => format!("{n}({})", one(trim(a))),
            t => to_css(std::slice::from_ref(t)),
        }).collect::<Vec<_>>().join(" ")
    }
    fn one(t: &[Tok]) -> String {
        if t.iter().any(|t| matches!(t, Tok::Paren(_))) && !t.iter().any(|t| matches!(t, Tok::Colon | Tok::Delim(_))) {
            return all(t);
        }
        let mut s = String::new();
        for (i, t) in t.iter().enumerate() {
            match t {
                Tok::Ws => {}
                Tok::Colon => s += ": ",
                Tok::Delim('=') if s.ends_with(['<', '>']) => s += "= ",
                Tok::Delim(c @ ('<' | '>' | '=')) => s += &format!(" {c}"),
                t => {
                    if i > 0 && !s.ends_with([' ', '(']) {
                        s.push(' ');
                    }
                    match t {
                        Tok::Ident(n) if !n.starts_with("--") => s += &n.to_ascii_lowercase(),
                        t => s += &to_css(std::slice::from_ref(t)),
                    }
                }
            }
        }
        s.trim().into()
    }
    all(t)
}

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\0' => out.push('\u{fffd}'),
            '\x01'..='\x1f' | '\x7f' => out += &format!("\\{:x} ", c as u32),
            '"' | '\\' => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out + "\""
}

/// The selectors of a rule.
pub fn selectors(s: &str, at: In) -> String {
    list(&tokenize(s), at == In::Style)
}
/// `amp`: each of them is about what is in the element around, even if it does not say so.
fn list(t: &[Tok], amp: bool) -> String {
    let named = |t: &[Tok]| t.iter().any(has_amp);
    split_comma(t).into_iter().map(|t| if amp && !named(t) { format!("& {}", complex(trim(t))) } else { complex(trim(t)) }).collect::<Vec<_>>().join(", ")
}
fn has_amp(t: &Tok) -> bool {
    match t {
        Tok::Delim(c) => *c == '&',
        Tok::Func(_, a) => a.iter().any(has_amp),
        _ => false,
    }
}
fn complex(t: &[Tok]) -> String {
    let (mut s, mut i) = (String::new(), 0);
    let comb = |t: &Tok| matches!(t, Tok::Ws | Tok::Delim('>' | '+' | '~'));
    while i < t.len() {
        if comb(&t[i]) {
            let n = t[i..].iter().take_while(|t| comb(t)).count();
            let c = t[i..i + n].iter().find_map(|t| if let Tok::Delim(c) = t { Some(*c) } else { None });
            s += &match c {
                Some(c) if s.is_empty() => format!("{c} "),
                Some(c) => format!(" {c} "),
                None => " ".into(),
            };
            i += n;
            continue;
        }
        let bar = |i: usize| t.get(i) == Some(&Tok::Delim('|')) && matches!(t.get(i + 1), Some(Tok::Ident(_) | Tok::Delim('*')));
        match &t[i] {
            // Any element in any namespace is what there is without a word.
            Tok::Delim('*') if bar(i + 1) => i += 1,
            Tok::Delim('*') if t.get(i + 1).is_some_and(|t| !comb(t)) => {}
            Tok::Ident(n) => s += &name_css(n),
            Tok::Hash(n) => s += &format!("#{}", name_css(n)),
            Tok::Square(a) => s += &attribute(trim(a)),
            Tok::Colon => {
                let two = t.get(i + 1) == Some(&Tok::Colon);
                i += 1 + two as usize;
                match t.get(i) {
                    Some(Tok::Ident(n)) => {
                        let n = n.to_ascii_lowercase();
                        // Those that were there before there were two colons.
                        let old = matches!(&n[..], "before" | "after" | "first-line" | "first-letter");
                        s += &format!("{}{n}", if two || old { "::" } else { ":" });
                    }
                    Some(Tok::Func(n, a)) => s += &format!("{}{}({})", if two { "::" } else { ":" }, n.to_ascii_lowercase(), arguments(&n.to_ascii_lowercase(), trim(a))),
                    _ => {}
                }
            }
            t => s += &to_css(std::slice::from_ref(t)),
        }
        i += 1;
    }
    s
}
fn arguments(name: &str, a: &[Tok]) -> String {
    match name {
        "is" | "where" | "not" | "has" | "-webkit-any" | "-moz-any" | "matches" | "host" | "host-context" | "slotted" | "cue" => list(a, false),
        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
            let of = a.iter().position(|t| t.is_ident("of"));
            let n = &a[..of.unwrap_or(a.len())];
            let s = match parse_nth(n) {
                Some((0, b)) => b.to_string(),
                Some((a, b)) => {
                    let a = match a {
                        1 => "n".into(),
                        -1 => "-n".into(),
                        a => format!("{a}n"),
                    };
                    if b == 0 { a } else { format!("{a}{b:+}") }
                }
                None => to_css(trim(n)),
            };
            of.map_or(s.clone(), |i| format!("{s} of {}", list(&a[i + 1..], false)))
        }
        "lang" => split_comma(a).iter().map(|l| match trim(l) {
            [Tok::Ident(l) | Tok::Str(l)] => name_css(l),
            l => to_css(l),
        }).collect::<Vec<_>>().join(", "),
        _ => to_css(a),
    }
}
fn attribute(t: &[Tok]) -> String {
    let l: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    let value = l.iter().position(|t| **t == Tok::Delim('='));
    let mut s = String::from("[");
    for (i, t) in l.iter().enumerate() {
        match (value, t) {
            (Some(at), Tok::Str(v) | Tok::Ident(v)) if i == at + 1 => s += &quoted(v),
            (Some(at), Tok::Ident(v)) if i > at => s += &format!(" {}", v.to_ascii_lowercase()),
            (_, Tok::Ident(n)) => s += &name_css(n),
            (_, t) => s += &to_css(std::slice::from_ref(*t)),
        }
    }
    s + "]"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Firefox and Chrome both make of these.
    #[test]
    fn rules_as_text() {
        for (from, to) in [
            ("b{TOP:0}", "b { top: 0px; }"),
            ("a{}", "a { }"),
            ("a>b,c~d  e{color:RED}", "a > b, c ~ d e { color: red; }"),
            ("a:HOVER:before,b::AFTER,*.c,*|d,*>*{top:0}", "a:hover::before, b::after, .c, d, * > * { top: 0px; }"),
            ("a[href='x'],a[href=x I],[b~=c]{top:0}", "a[href=\"x\"], a[href=\"x\" i], [b~=\"c\"] { top: 0px; }"),
            ("li:nth-child(odd),li:nth-child(0n+4),li:nth-child(-n+3 of .b,c),li:nth-last-child(+5n - 2){top:0}", "li:nth-child(2n+1), li:nth-child(4), li:nth-child(-n+3 of .b, c), li:nth-last-child(5n-2) { top: 0px; }"),
            ("a:not(.b,#c):is(d,e):has(>b,+c){top:0}", "a:not(.b, #c):is(d, e):has(> b, + c) { top: 0px; }"),
            (".\\31 a,.a\\:b{top:0}", ".\\31 a, .a\\:b { top: 0px; }"),
            ("@media SCREEN and (min-width:1px){a{top:0}b{}}", "@media screen and (min-width: 1px) {\n  a { top: 0px; }\n  b { }\n}"),
            ("@media print{}", "@media print {\n}"),
            ("@supports (display:grid){a{top:0}}", "@supports (display:grid) {\n  a { top: 0px; }\n}"),
            ("@container q (min-width:1px){a{top:0}}", "@container q (min-width: 1px) {\n  a { top: 0px; }\n}"),
            ("@layer a,b;", "@layer a, b;"),
            ("@scope (.a) to (.b){c{top:0}}", "@scope (.a) to (.b) {\n  c { top: 0px; }\n}"),
            ("@keyframes x{from{top:0}33.30%{top:1px}to{top:2px}}", "@keyframes x {\n0% { top: 0px; }\n33.3% { top: 1px; }\n100% { top: 2px; }\n}"),
            ("@font-face{font-family:\"q\";src:url(a) format(\"woff\"),local(b)}", "@font-face { font-family: q; src: url(\"a\") format(\"woff\"), local(\"b\"); }"),
            ("@page :first{margin:1px}", "@page :first { margin: 1px; }"),
            ("@property --x{inherits:true;syntax:\"<length>\";initial-value:1px}", "@property --x { syntax: \"<length>\"; inherits: true; initial-value: 1px; }"),
            ("@namespace svg url(http://x);", "@namespace svg url(\"http://x\");"),
            ("@import url(a.css) screen;", "@import url(\"a.css\") screen;"),
            ("a{color:red;&:hover{color:blue}b,.c &{top:0}left:0}", "a {\n  color: red;\n  &:hover { color: blue; }\n  & b, .c & { top: 0px; }\n  left: 0px;\n}"),
            ("a{@media print{top:0;b{left:0}}}", "a {\n  @media print {\n  top: 0px;\n  & b { left: 0px; }\n}\n}"),
        ] {
            assert_eq!(rule(from, In::Sheet), to, "{from}");
            assert_eq!(rule(to, In::Sheet), to, "{from} again");
        }
    }

    /// The parts of a block, whatever is in there.
    #[test]
    fn blocks() {
        let l = |t: &str| block(t, In::Style);
        assert_eq!(l("color:red;--a:{b{c}};b{top:0}left:0;right:0;@media print{top:0}"), [";color:red;--a:{b{c}};", "b{top:0}", ";left:0;right:0;", "@media print{top:0}"]);
        assert_eq!(l("/*;{*/content:\"}{\";a{}/*b{*/"), [";content:\"}{\";", "a{}"]);
        for t in ["a{".repeat(20000), "@media{".repeat(20000), "(".repeat(20000), ":is(".repeat(20000), "a{}".repeat(2000)] {
            rule(&t, In::Sheet);
            selectors(&t, In::Style);
        }
        for t in ["{", "}", "a{", "\"", "'\\", "/*", "@", "@media", "@media{", ";;", "--a:{", "(", "a(;)b{}", "\\", "å{ö:ä}", "a{b{c{d{", "]}{[", "@x;@y{}"] {
            for u in ["", "a{}", "top:0", "}", "\"", "\\"] {
                let t = format!("{t}{u}");
                block(&t, In::Style);
                for at in [In::Sheet, In::Style, In::Scope, In::Frames] {
                    rule(&t, at);
                }
                selectors(&t, In::Style);
            }
        }
    }
}
