//! HTML parser: tokenizer plus tree construction following the HTML Standard's
//! insertion modes. It can pause at `</script>` so scripts run at the right time.
use crate::dom::*;
use crate::html_entities::ENTITIES;
use crate::util::HashMap;
use std::rc::Rc;

#[derive(Debug)]
enum Tok {
    Start { name: String, attrs: Vec<(String, String)>, self_close: bool },
    End(String),
    Text(String),
    Comment(String),
    Doctype(String),
    Eof,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    /// Within `<noscript>` in the head of a page without scripts.
    InNoscript,
    AfterHead,
    InBody,
    InTable,
    InColgroup,
    InTableBody,
    InRow,
    InCell,
    InCaption,
    InTemplate,
    AfterBody,
    AfterHtml,
}

pub enum Step {
    Script(NodeId),
    /// There is an `<html>` now, and nothing else yet. Only for those who want to know that.
    Root,
    /// The rest of the text has not arrived yet.
    More,
    Done,
}

pub struct Parser {
    src: String,
    pos: usize,
    stack: Vec<NodeId>,
    /// Active formatting elements; 0 is a marker.
    fmt: Vec<NodeId>,
    /// The attributes that they were written with, for those that scripts may have changed since.
    written_with: HashMap<NodeId, Vec<(Atom, Rc<str>)>>,
    mode: Mode,
    /// How to go on within each open `<template>`.
    inner: Vec<Mode>,
    head: NodeId,
    form: NodeId,
    /// For a piece of a document: an element like the one that it is for.
    ctx: NodeId,
    fragment: bool,
    /// Whether templates can be the shadow trees of what they are in.
    shades: bool,
    /// In standards mode without saying so.
    modern: bool,
    /// Whether `<noscript>` is just text.
    pub scripting: bool,
    skip_lf: bool,
    /// More text is going to follow.
    open: bool,
    /// How far an end tag has been looked for in vain.
    seen: usize,
    /// How much of the text was written by scripts.
    written: usize,
    /// Where they write.
    ins: usize,
    /// The text so far ends with half a line end.
    cr: bool,
    /// Whether to stop as soon as there is an `<html>`.
    root: bool,
    /// Where the text of the last `<script>` begins: its line and column, from 1, or nothing if a script has written it.
    script_at: Option<(i32, i32)>,
    /// For that: up to where the text has been looked at, and the line and column there.
    looked: (usize, i32, i32),
    /// What scripts have written of the text that has not been looked at: where, and how much.
    wrote: Vec<(usize, usize)>,
    /// What is read now has been written by a script.
    writing: bool,
    /// There was a `<plaintext>`: all that follows is its text, whenever it comes and whoever writes it.
    plain: bool,
}

/// Lines end with `\n` however they were written. `cr` keeps whether there was half a line end at the
/// end of the piece before.
pub fn lines(s: String, cr: &mut bool) -> String {
    if s.is_empty() {
        return s;
    }
    let rest = std::mem::replace(cr, s.ends_with('\r')) && s.starts_with('\n');
    if rest || s.contains('\r') { s[rest as usize..].replace("\r\n", "\n").replace('\r', "\n") } else { s }
}

pub fn decode_entities(s: &str, attr: bool) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while let Some(off) = s[i..].find('&') {
        out.push_str(&s[i..i + off]);
        i += off;
        if b.get(i + 1) == Some(&b'#') {
            let hex = matches!(b.get(i + 2), Some(b'x' | b'X'));
            let st = i + 2 + hex as usize;
            let end = s[st..].find(|c: char| !(if hex { c.is_ascii_hexdigit() } else { c.is_ascii_digit() })).map_or(s.len(), |e| st + e);
            if end > st {
                let n = u32::from_str_radix(&s[st..end], if hex { 16 } else { 10 }).unwrap_or(0xfffd);
                let n = match n {
                    0x80..=0x9f => "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ".chars().nth(n as usize - 0x80).unwrap(),
                    0 => '\u{fffd}',
                    n => char::from_u32(n).unwrap_or('\u{fffd}'),
                };
                out.push(n);
                i = end + (b.get(end) == Some(&b';')) as usize;
                continue;
            }
        } else {
            let end = s[i + 1..].find(|c: char| !c.is_ascii_alphanumeric()).map_or(s.len(), |e| i + 1 + e);
            let name = &s[i + 1..end];
            let semi = b.get(end) == Some(&b';');
            let look = |k: &str| ENTITIES.binary_search_by(|(n, _)| (*n).cmp(k)).ok().map(|x| ENTITIES[x].1);
            if semi {
                if let Some(v) = look(&format!("{name};")) {
                    out.push_str(v);
                    i = end + 1;
                    continue;
                }
            }
            // Legacy names without a semicolon: longest prefix wins.
            let legacy = (2..=name.len().min(6)).rev().find_map(|l| look(&name[..l]).map(|v| (l, v)));
            if let Some((l, v)) = legacy {
                let next = b.get(i + 1 + l);
                if !(attr && next.is_some_and(|c| *c == b'=' || c.is_ascii_alphanumeric())) {
                    out.push_str(v);
                    i += 1 + l;
                    continue;
                }
            }
        }
        out.push('&');
        i += 1;
    }
    out.push_str(&s[i..]);
    out
}

/// Zero bytes only vanish in the text of the body.
fn whole(s: String) -> String {
    if s.contains('\0') { s.replace('\0', "\u{fffd}") } else { s }
}

/// The tag that starts at `p`, and where it ends. `Eof` if it does not.
fn tag(s: &str, p: usize) -> (Tok, usize) {
    let b = s.as_bytes();
    let end = b.get(p + 1) == Some(&b'/');
    let mut i = p + 1 + end as usize;
    let st = i;
    while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'/' | b'>') {
        i += 1;
    }
    let name = s[st..i].to_ascii_lowercase();
    let mut attrs: Vec<(String, String)> = vec![];
    let mut self_close = false;
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            self_close = b[i] == b'/';
            i += 1;
        }
        if i >= b.len() {
            return (Tok::Eof, b.len());
        }
        if b[i] == b'>' {
            self_close &= b[i - 1] == b'/';
            i += 1;
            break;
        }
        self_close = false;
        let st = i;
        i += 1;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'/' | b'>' | b'=') {
            i += 1;
        }
        let k = s[st..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut v = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let e = s[i + 1..].find(q as char).map_or(b.len(), |x| i + 1 + x);
                    v = decode_entities(&s[i + 1..e], true);
                    i = (e + 1).min(b.len());
                }
                Some(_) => {
                    let st = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    v = decode_entities(&s[st..i], true);
                }
                None => {}
            }
        }
        if attrs.iter().any(|(n, _)| *n == k) {
            if matches!(name.as_str(), "script" | "style" | "link") && !attrs.iter().any(|a| a.0 == TWICE) {
                attrs.push((TWICE.into(), String::new()));
            }
        } else {
            attrs.push(if k.contains('\0') || v.contains('\0') { (whole(k), whole(v)) } else { (k, v) });
        }
    }
    (if end { Tok::End(name) } else { Tok::Start { name, attrs, self_close } }, i)
}

/// Stands among the attributes if one of them was there twice, see `Dom::twice`. No name can have a zero in it.
pub const TWICE: &str = "\0twice";
/// Elements with nothing but text up to their end tag.
const RAW: &[&str] = &["script", "style", "title", "textarea", "noscript", "xmp", "iframe", "noembed", "noframes"];

/// Finds scripts, links and base addresses in a text that is still growing, without building a tree.
#[derive(Default)]
pub struct Scan {
    pos: usize,
    /// How far the end of what starts at `pos` has been looked for in vain.
    seen: usize,
    /// Within how many `<template>`s.
    depth: usize,
    /// What is open from an `<svg>` or `<math>` on. In there a `<script>` or `<style>` holds tags and
    /// comments like anything else, so nothing is what its name says, and nothing is reported.
    foreign: Vec<String>,
    /// Something came that only the parser can follow. Nothing more is reported: better too little
    /// than a script that the page does not have.
    lost: bool,
}
impl Scan {
    /// How much of the text is not needed any more; the next one starts after that.
    pub fn cut(&mut self) -> usize {
        let n = std::mem::take(&mut self.pos);
        self.seen = self.seen.saturating_sub(n);
        n
    }
    /// Goes on with `s`, which starts with what there was the last time. `f` gets the position after
    /// the tag, name, attributes and, for scripts, the text inside.
    pub fn run(&mut self, s: &str, mut f: impl FnMut(usize, &str, &[(String, String)], &str)) {
        let b = s.as_bytes();
        while let Some(o) = s.get(self.pos..).and_then(|r| r.find('<')) {
            if self.lost {
                break;
            }
            let p = self.pos + o;
            if p != self.pos {
                (self.pos, self.seen) = (p, p);
            }
            let from = self.seen.max(p);
            let rest = &b[p..];
            if rest.starts_with(b"<!--") {
                // `<!-->` and `<!--->` are complete.
                let e = if rest[4..].starts_with(b">") || rest[4..].starts_with(b"->") { Some(p + 4) } else { comment_end(b, from.max(p + 4)) };
                match e {
                    Some(e) => self.pos = e,
                    None => return self.seen = from.max(b.len().saturating_sub(3)),
                }
                continue;
            }
            if rest.len() < 4 {
                return;
            }
            let c = rest[1];
            if !c.is_ascii_alphabetic() && c != b'/' && c != b'!' && c != b'?' {
                self.pos = p + 1;
                continue;
            }
            if !self.foreign.is_empty() && c == b'!' && b"<![CDATA[".starts_with(&rest[..rest.len().min(9)]) {
                // Within `<svg>` and `<math>` this is text up to its end, whatever it looks like.
                if rest.len() < 9 {
                    return;
                }
                match find(b, from.max(p + 9), b"]]>") {
                    Some(e) => self.pos = e + 3,
                    None => return self.seen = from.max(b.len().saturating_sub(2)),
                }
                continue;
            }
            if !c.is_ascii_alphabetic() && !(c == b'/' && rest[2].is_ascii_alphabetic()) {
                match find(b, from, b">") {
                    Some(e) => self.pos = e + 1,
                    None => return self.seen = b.len(),
                }
                continue;
            }
            if !self.foreign.is_empty() {
                // Every tag is read as the parser reads it, and only what is open is kept.
                let (t, end) = tag(s, p);
                match t {
                    Tok::Eof => return,
                    // These end `<svg>` and `<math>`, whatever is open in them.
                    Tok::Start { name, attrs, .. } if LEAVES.contains(&name.as_str()) || name == "font" && attrs.iter().any(|a| matches!(a.0.as_str(), "color" | "face" | "size")) => self.foreign.clear(),
                    Tok::End(name) if matches!(name.as_str(), "p" | "br") => self.foreign.clear(),
                    Tok::Start { name, self_close: false, .. } => {
                        if matches!(name.as_str(), "foreignobject" | "desc" | "title" | "annotation-xml" | "mi" | "mo" | "mn" | "ms" | "mtext") {
                            // In these it is HTML again. Text alone, with the end tag right after it, can be followed.
                            let Some(k) = find(b, from.max(end), b"<") else { return self.seen = b.len() };
                            if b.len() < k + name.len() + 3 {
                                return;
                            }
                            if b[k + 1] != b'/' || !has_name(&b[k + 2..], name.as_bytes()) {
                                self.lost = true;
                                break;
                            }
                        }
                        // The parser does not follow the same rules any deeper, and nobody needs that.
                        if self.foreign.len() >= DEPTH {
                            self.lost = true;
                            break;
                        }
                        self.foreign.push(name);
                    }
                    Tok::End(name) => match self.foreign.iter().rposition(|n| *n == name) {
                        Some(i) => self.foreign.truncate(i),
                        // It may end something around the `<svg>`, which only the parser knows.
                        None => {
                            self.lost = true;
                            break;
                        }
                    },
                    _ => {}
                }
                self.pos = end;
                continue;
            }
            // The name ends where it does for the parser.
            let st = 1 + (c == b'/') as usize;
            let n = rest[st..].iter().position(|c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>')).map_or(rest.len(), |n| n + st);
            let name = s[p + 1..p + n].to_ascii_lowercase();
            let of_use = matches!(name.as_str(), "link" | "base" | "meta" | "video" | "template" | "/template" | "svg" | "math") || RAW.contains(&name.as_str());
            let (attrs, end, alone) = if of_use {
                match tag(s, p) {
                    (Tok::Eof, _) => return,
                    (Tok::Start { attrs, self_close, .. }, i) => (attrs, i, self_close),
                    (_, i) => (vec![], i, false),
                }
            } else {
                match skip(b, p + n) {
                    Some(i) => (vec![], i, false),
                    None => return,
                }
            };
            match name.as_str() {
                "template" => self.depth += 1,
                "/template" => self.depth = self.depth.saturating_sub(1),
                "link" | "base" | "meta" | "video" if self.depth == 0 => f(end, &name, &attrs, ""),
                "svg" | "math" if !alone => self.foreign.push(name.clone()),
                // Nothing ends `<plaintext>`. And after a `<col>` in a `<template>` the parser leaves tags
                // out, also those that would have text in them.
                "plaintext" => {
                    self.lost = true;
                    break;
                }
                "col" if self.depth > 0 => {
                    self.lost = true;
                    break;
                }
                n if RAW.contains(&n) => {
                    let Some(e) = raw_end(b, end, self.seen, name.as_bytes()) else {
                        // The end tag may have come in part.
                        return self.seen = end.max(b.len().saturating_sub(name.len() + 2));
                    };
                    self.pos = e;
                    if name == "script" && self.depth == 0 {
                        f(end, &name, &attrs, &s[end..e]);
                    }
                    continue;
                }
                _ => {}
            }
            self.pos = end;
        }
        if self.lost {
            // None of the text is needed any more.
            (self.pos, self.seen) = (s.len(), s.len());
        }
    }
}

fn find(b: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    let mut i = from;
    loop {
        i += b.get(i..)?.iter().position(|c| *c == what[0])?;
        if b[i..].starts_with(what) {
            return Some(i);
        }
        i += 1;
    }
}
/// After the end of a comment whose text goes on at `from`.
fn comment_end(b: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    loop {
        i = find(b, i, b"--")?;
        match &b[i + 2..] {
            [b'>', ..] => return Some(i + 3),
            [b'!', b'>', ..] => return Some(i + 4),
            _ => i += 1,
        }
    }
}
/// After a tag whose name ends at `i`. It ends exactly where `tag` ends it: one `>` more or less in
/// an attribute, and what follows would be something else here than for the parser.
fn skip(b: &[u8], mut i: usize) -> Option<usize> {
    loop {
        while b.get(i).is_some_and(|c| c.is_ascii_whitespace() || *c == b'/') {
            i += 1;
        }
        if *b.get(i)? == b'>' {
            return Some(i + 1);
        }
        // The name of an attribute, whatever it begins with.
        i += 1;
        while b.get(i).is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b'/' | b'>' | b'=')) {
            i += 1;
        }
        while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
            i += 1;
        }
        if b.get(i) == Some(&b'=') {
            i += 1;
            while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
                i += 1;
            }
            match *b.get(i)? {
                q @ (b'"' | b'\'') => i += 2 + b[i + 1..].iter().position(|c| *c == q)?,
                _ => {
                    while b.get(i).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'>') {
                        i += 1;
                    }
                }
            }
        }
    }
}
fn has_name(r: &[u8], tag: &[u8]) -> bool {
    r.len() > tag.len() && r[..tag.len()].eq_ignore_ascii_case(tag) && (r[tag.len()].is_ascii_whitespace() || matches!(r[tag.len()], b'/' | b'>'))
}
/// Where the end tag of an element starts whose raw text starts at `st`. Up to `seen` there is none.
fn raw_end(b: &[u8], st: usize, seen: usize, tag: &[u8]) -> Option<usize> {
    let mut i = st.max(seen);
    loop {
        i = find(b, i, b"</")?;
        if has_name(&b[i + 2..], tag) {
            return if tag == b"script" { script_end(b, st) } else { Some(i) };
        }
        i += 1;
    }
}
/// A script may have `<!--` and after that another `<script>` with an end tag of its own.
fn script_end(b: &[u8], mut i: usize) -> Option<usize> {
    let (mut comment, mut inner) = (false, false);
    loop {
        i += b.get(i..)?.iter().position(|c| matches!(c, b'<' | b'-'))?;
        let r = &b[i..];
        if r.starts_with(b"</") && has_name(&r[2..], b"script") {
            if !std::mem::take(&mut inner) {
                return Some(i);
            }
        } else if !comment && r.starts_with(b"<!--") {
            comment = true;
            // `<!-->` is over at once.
            i += 1;
        } else if comment && r.starts_with(b"-->") {
            (comment, inner) = (false, false);
        } else if comment && r[0] == b'<' && has_name(&r[1..], b"script") {
            inner = true;
        }
        i += 1;
    }
}

const SVG_TAGS: &[&str] = &[
    "altGlyph", "altGlyphDef", "altGlyphItem", "glyphRef", "animateMotion", "animateTransform", "clipPath", "feBlend", "feColorMatrix", "feComponentTransfer", "feComposite", "feConvolveMatrix", "feDiffuseLighting", "feDisplacementMap", "feDistantLight", "feDropShadow", "feFlood",
    "feFuncA", "feFuncB", "feFuncG", "feFuncR", "feGaussianBlur", "feImage", "feMerge", "feMergeNode", "feMorphology", "feOffset", "fePointLight", "feSpecularLighting", "feSpotLight", "feTile", "feTurbulence", "foreignObject",
    "linearGradient", "radialGradient", "textPath",
];
const SVG_ATTRS: &[&str] = &[
    "attributeName", "attributeType", "baseFrequency", "baseProfile", "calcMode", "clipPathUnits", "diffuseConstant", "edgeMode", "filterUnits", "glyphRef", "gradientTransform", "gradientUnits", "kernelMatrix", "kernelUnitLength",
    "keyPoints", "keySplines", "keyTimes", "lengthAdjust", "limitingConeAngle", "markerHeight", "markerUnits", "markerWidth", "maskContentUnits", "maskUnits", "numOctaves", "pathLength", "patternContentUnits", "patternTransform",
    "patternUnits", "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha", "preserveAspectRatio", "primitiveUnits", "refX", "refY", "repeatCount", "repeatDur", "requiredExtensions", "requiredFeatures", "specularConstant",
    "specularExponent", "spreadMethod", "startOffset", "stdDeviation", "stitchTiles", "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY", "textLength", "viewBox", "viewTarget", "xChannelSelector",
    "yChannelSelector", "zoomAndPan",
];
const SPECIAL: &[&str] = &[
    "address", "applet", "area", "article", "aside", "base", "basefont", "bgsound", "blockquote", "body", "br", "button", "caption", "center", "col", "colgroup", "dd", "details", "dir", "div", "dl", "dt", "embed", "fieldset",
    "figcaption", "figure", "footer", "form", "frame", "frameset", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hgroup", "hr", "html", "iframe", "img", "input", "li", "link", "listing", "main", "marquee", "menu", "meta",
    "nav", "noembed", "noframes", "noscript", "object", "ol", "p", "param", "plaintext", "pre", "script", "search", "section", "select", "source", "style", "summary", "table", "tbody", "td", "template", "textarea", "tfoot", "th",
    "thead", "title", "tr", "track", "ul", "wbr", "xmp",
];
/// HTML elements that end `<svg>` and `<math>`.
const LEAVES: &[&str] = &[
    "b", "big", "blockquote", "body", "br", "center", "code", "dd", "div", "dl", "dt", "em", "embed", "h1", "h2", "h3", "h4", "h5", "h6", "head", "hr", "i", "img", "li", "listing", "menu", "meta", "nobr", "ol", "p", "pre", "ruby", "s",
    "small", "span", "strong", "strike", "sub", "sup", "table", "tt", "u", "ul", "var",
];
/// Whether the content of a foreign element is HTML again.
fn holds_html(e: &Element) -> bool {
    match e.ns {
        Ns::Svg => matches!(e.tag.as_str(), "foreignObject" | "desc" | "title"),
        Ns::MathMl => e.tag.as_str() == "annotation-xml" && e.attrs.iter().any(|(k, v)| k.as_str() == "encoding" && matches!(v.to_ascii_lowercase().as_str(), "text/html" | "application/xhtml+xml")),
        Ns::Html | Ns::Other => false,
    }
}
/// Whether an attribute of a new element is something for the page to look at, see `Dom::fresh`.
fn looked_at(k: &str) -> bool {
    k.starts_with("on") || matches!(k, "style" | "nonce")
}
const FORMATTING: &[&str] = &["a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"];
const CLOSES_P: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div", "dl", "fieldset", "figcaption", "figure", "footer", "header", "hgroup", "main", "menu", "nav", "ol", "p", "search", "section", "summary", "ul",
    "h1", "h2", "h3", "h4", "h5", "h6", "pre", "listing", "form", "li", "dd", "dt", "plaintext", "hr", "xmp",
];
/// Elements that their end tag closes together with what is still open in them.
const BLOCKS: &[&str] = &[
    "address", "article", "aside", "blockquote", "button", "center", "details", "dialog", "dir", "div", "dl", "fieldset", "figcaption", "figure", "footer", "header", "hgroup", "listing", "main", "menu", "nav", "ol", "pre", "search",
    "section", "select", "summary", "ul",
];
/// Whether a doctype, in lower case, is one of those that old pages have.
/// What a doctype says, as `Data::Doctype` has it.
fn doctype_of(d: &str, lower: bool) -> String {
    let d = d.trim_start();
    let (name, mut rest) = d.split_at(d.find(|c: char| c.is_ascii_whitespace()).unwrap_or(d.len()));
    let mut out = if lower { name.to_ascii_lowercase() } else { name.to_string() };
    rest = rest.trim_start();
    let public = rest.get(..6).is_some_and(|k| k.eq_ignore_ascii_case("public"));
    if public || rest.get(..6).is_some_and(|k| k.eq_ignore_ascii_case("system")) {
        rest = &rest[6..];
        let mut id = || {
            rest = rest.trim_start();
            let q = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (v, r) = rest[1..].split_once(q).unwrap_or((&rest[1..], ""));
            rest = r;
            Some(v)
        };
        let (a, b) = (id().unwrap_or(""), id().unwrap_or(""));
        let (p, s) = if public { (a, b) } else { ("", a) };
        if !p.is_empty() || !s.is_empty() {
            out += &format!("\0{p}\0{s}");
        }
    }
    out
}
fn quirky(d: &str) -> bool {
    let Some(rest) = d.strip_prefix("html").filter(|r| !r.starts_with(|c: char| !c.is_ascii_whitespace())) else { return true };
    let mut q = rest.split(['"', '\'']);
    let (kind, id, sys) = (q.next().unwrap_or("").trim(), q.next().unwrap_or(""), q.nth(1));
    if kind != "public" {
        return kind == "system" && id == "http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd" || !matches!(kind, "" | "system");
    }
    let old = ["-//ietf//dtd html", "-//w3c//dtd html 3", "-//w3c//dtd html 4.0 ", "-//w3c//dtd html experimental", "-//w3c//dtd w3 html", "-//w3o//dtd w3 html", "-//netscape comm", "-//microsoft//dtd internet explorer", "-//softquad", "-//sun microsystems", "-//spyglass", "-//webtechs", "-//metrius", "-//o'reilly", "-//sq//dtd html", "+//silmaril", "-//as//dtd html 3.0", "-//advasoft"];
    let bare = ["-//w3c//dtd html 4.01 frameset//", "-//w3c//dtd html 4.01 transitional//"];
    old.iter().any(|o| id.starts_with(o)) || sys.is_none() && bare.iter().any(|o| id.starts_with(o)) || matches!(id, "html" | "-/w3c/dtd html 4.0 transitional/en")
}
/// The mode between the two, in which only the height of lines differs.
fn nearly(d: &str) -> bool {
    let mut q = d.split(['"', '\'']);
    let (kind, id, sys) = (q.next().unwrap_or("").trim(), q.next().unwrap_or(""), q.nth(1));
    let is = |l: [&str; 2]| l.iter().any(|o| id.starts_with(o));
    kind == "html public" && (is(["-//w3c//dtd xhtml 1.0 frameset//", "-//w3c//dtd xhtml 1.0 transitional//"]) || sys.is_some() && is(["-//w3c//dtd html 4.01 frameset//", "-//w3c//dtd html 4.01 transitional//"]))
}
const DEPTH: usize = 512;
/// What a `<template shadowrootmode>` says about the shadow tree that it stands for.
fn declared(attrs: &[(String, String)]) -> Option<u8> {
    let get = |k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.as_str());
    let mode = get("shadowrootmode")?;
    let closed = mode.eq_ignore_ascii_case("closed");
    let bits = [("shadowrootdelegatesfocus", shade::FOCUS), ("shadowrootclonable", shade::CLONABLE), ("shadowrootserializable", shade::SERIAL)];
    let how = bits.iter().filter(|b| get(b.0).is_some()).fold(shade::DECLARED, |a, b| a | b.1);
    (closed || mode.eq_ignore_ascii_case("open")).then_some(if closed { how | shade::CLOSED } else { how })
}
const SCOPE: &[&str] = &["applet", "caption", "html", "table", "td", "th", "marquee", "object", "select", "template"];
/// Whether an element is one of those in `l`, or one that holds HTML or text within `<svg>` or `<math>`.
fn among(dom: &Dom, n: NodeId, l: &[&str]) -> bool {
    dom.el(n).is_some_and(|e| match e.ns {
        Ns::Html => l.contains(&e.tag.as_str()),
        Ns::Svg => holds_html(e),
        Ns::MathMl => matches!(e.tag.as_str(), "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"),
        Ns::Other => false,
    })
}

impl Parser {
    pub fn new(src: String) -> Parser {
        let mut cr = false;
        Parser { src: lines(src, &mut cr), cr, pos: 0, stack: vec![], fmt: vec![], written_with: HashMap::default(), mode: Mode::Initial, inner: vec![], head: 0, form: 0, ctx: 0, fragment: false, shades: false, modern: false, scripting: true, skip_lf: false, open: false, seen: 0, written: 0, ins: 0, root: false, script_at: None, looked: (0, 1, 1), wrote: vec![], writing: false, plain: false }
    }

    /// How far it has got in the text that came from the server, or a bit less. After `<plaintext>`
    /// that is beyond everything, as nothing that follows is a tag.
    pub fn at(&self) -> usize {
        if self.plain { usize::MAX } else { self.pos.saturating_sub(self.written) }
    }
    /// The text is of a page, or a script trusts it as much.
    pub fn with_shades(mut self) -> Parser {
        self.shades = true;
        self
    }
    /// A page without a doctype, which other pages need, as the text in `srcdoc`.
    pub fn modern(mut self, on: bool) -> Parser {
        self.modern = on;
        self
    }
    /// Stops once before anything is in the document.
    pub fn root_first(mut self) -> Parser {
        self.root = true;
        self
    }
    /// For a text of which only the beginning is there.
    pub fn open(mut self) -> Parser {
        self.open = true;
        self
    }
    /// Whether the end of this element has not come yet.
    pub fn holds(&self, n: NodeId) -> bool {
        self.stack.contains(&n)
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    /// More text has arrived; `last` if it is the end.
    pub fn push(&mut self, s: &str, last: bool) {
        if self.cr || s.contains('\r') { self.src += &lines(s.into(), &mut self.cr) } else { self.src += s }
        self.open &= !last;
    }
    /// Whether everything that belongs to the tag or text at the current place is there.
    fn whole(&mut self) -> bool {
        let (b, p) = (self.src.as_bytes(), self.pos);
        let Some(r) = b.get(p..).filter(|r| !r.is_empty()) else { return false };
        if r[0] != b'<' {
            return r.contains(&b'<');
        }
        // The longest beginning to tell apart is `<![CDATA[`.
        if r.len() < 9 && !r.contains(&b'>') {
            return false;
        }
        if r.starts_with(b"<!--") {
            let from = self.seen.max(p + 4);
            let ok = r[4..].starts_with(b">") || r[4..].starts_with(b"->") || comment_end(b, from).is_some();
            if !ok {
                self.seen = from.max(b.len().saturating_sub(3));
            }
            return ok;
        }
        if r.starts_with(b"<![CDATA[") {
            // Whether it is one or just a comment depends on where it is.
            return find(b, p, b"]]>").is_some();
        }
        if !r[1].is_ascii_alphabetic() {
            return r[1] != b'/' && r[1] != b'!' && r[1] != b'?' || r.contains(&b'>');
        }
        let n = r[1..].iter().position(|c| c.is_ascii_whitespace() || matches!(c, b'/' | b'>')).map_or(r.len(), |n| n + 1);
        if !RAW.iter().any(|t| r[1..n].eq_ignore_ascii_case(t.as_bytes())) {
            return skip(b, p + n).is_some();
        }
        let (Tok::Start { name, .. }, end) = tag(&self.src, p) else { return false };
        let from = self.seen.max(end);
        match raw_end(b, end, from, name.as_bytes()) {
            Some(e) => find(b, e, b">").is_some(),
            None => {
                self.seen = from.max(b.len().saturating_sub(name.len() + 2));
                false
            }
        }
    }

    /// `document.write`: the text comes right after the current script and what that has written before.
    pub fn write(&mut self, s: &str) {
        let s = lines(s.into(), &mut false);
        let at = self.ins.max(self.pos);
        self.src.insert_str(at, &s);
        match self.wrote.iter().position(|w| at <= w.0 + w.1) {
            Some(i) => {
                let inside = self.wrote[i].0 <= at;
                if inside { self.wrote[i].1 += s.len() } else { self.wrote.insert(i, (at, s.len())) }
                self.wrote[i + 1..].iter_mut().for_each(|w| w.0 += s.len());
            }
            None => self.wrote.push((at, s.len())),
        }
        self.ins = at + s.len();
        self.written += s.len();
        self.seen = 0;
    }
    /// Where the text of the script that has just ended began in the page, if it was there from the start.
    pub fn script_at(&self) -> Option<(i32, i32)> {
        self.script_at
    }
    fn look(&mut self) {
        let (mut from, mut line, mut col) = self.looked;
        // Without what scripts have written. Columns count as strings of scripts do.
        while from < self.pos {
            let w = self.wrote.first().copied().filter(|w| w.0 < self.pos);
            let to = w.map_or(self.pos, |w| w.0.max(from));
            let t = &self.src[from..to];
            line += t.matches('\n').count() as i32;
            let (rest, old) = t.rfind('\n').map_or((t, col), |i| (&t[i + 1..], 1));
            col = old + rest.encode_utf16().count() as i32;
            from = to;
            if let Some(w) = w {
                from = (w.0 + w.1).min(self.pos).max(from);
                if from == w.0 + w.1 {
                    self.wrote.remove(0);
                } else {
                    self.wrote[0] = (from, w.0 + w.1 - from);
                }
            }
        }
        self.looked = (self.pos, line, col);
    }
    /// A script starts, which may write. Returns what `script_ends` wants to have.
    pub fn script_starts(&mut self) -> usize {
        let left = self.src.len() - self.ins.max(self.pos);
        self.ins = self.pos;
        left
    }
    /// The one around it goes on writing where it was.
    pub fn script_ends(&mut self, left: usize) {
        self.ins = self.src.len().saturating_sub(left).max(self.pos);
    }
    /// Goes on until the end of what has been written.
    pub fn run_written(&mut self, dom: &mut Dom) -> Step {
        let rest = self.src.split_off(self.ins);
        let open = std::mem::replace(&mut self.open, true);
        let was = std::mem::replace(&mut self.writing, true);
        let r = self.go_on(dom);
        self.writing = was;
        // Text is only held back if there may be something else at the end of it.
        if matches!(r, Step::More) && !self.src[self.pos..].contains(['<', '&']) {
            let t = self.src[self.pos..].to_string();
            self.pos = self.src.len();
            self.text(dom, t);
        }
        self.pause(dom);
        self.src += &rest;
        (self.open, self.seen) = (open, 0);
        r
    }

    pub fn parse_fragment(dom: &mut Dom, ctx: &str, ns: Ns, html: &str, shades: bool) -> NodeId {
        let frag = dom.alloc(Data::Fragment);
        let root = dom.element("html", Ns::Html);
        let mut p = Parser::new(html.into());
        (p.fragment, p.shades) = (true, shades);
        p.stack.push(root);
        p.ctx = dom.element(ctx, ns);
        if p.ctx_is(dom, "template") {
            p.inner.push(Mode::InTemplate);
        }
        if ns == Ns::Html && (RAW.contains(&ctx) || ctx == "plaintext") {
            let t = if matches!(ctx, "title" | "textarea") { decode_entities(&p.src, false) } else { std::mem::take(&mut p.src) };
            p.pos = p.src.len();
            if !t.is_empty() {
                p.insert_text(dom, &t, false);
            }
        }
        p.reset_mode(dom);
        while !matches!(p.run(dom), Step::Done) {}
        let kids: Vec<_> = dom.children(root).collect();
        for k in kids {
            dom.append(frag, k);
        }
        dom.free(root);
        dom.free(p.ctx);
        frag
    }

    // ---- tokenizer ----

    fn raw_until(&mut self, tag: &str) -> String {
        let b = self.src.as_bytes();
        let i = raw_end(b, self.pos, 0, tag.as_bytes()).unwrap_or(b.len());
        let s = self.src[self.pos..i].to_string();
        self.pos = i;
        s
    }

    fn next(&mut self, cdata: bool) -> Tok {
        let s = &self.src;
        let b = s.as_bytes();
        let p = self.pos;
        if p >= b.len() {
            return Tok::Eof;
        }
        // A `<` that starts no tag belongs to the text. Taking it along as soon as there is more than
        // space keeps text full of them from being put together piece by piece.
        let lone = |i: usize| b[i] == b'<' && !b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, b'!' | b'?' | b'/'));
        if b[p] != b'<' || lone(p) {
            let next = |i: usize| s[i..].find('<').map_or(b.len(), |k| i + k);
            let mut end = next(p + lone(p) as usize);
            // What follows the last `<` may be there only in part, and be a tag or half a character.
            let part = |e: usize| self.open && e == b.len();
            if part(end) {
                end = p + 1;
            }
            let solid = !b[p..end].iter().all(|c| c.is_ascii_whitespace());
            while solid && end < b.len() && lone(end) && !part(next(end + 1)) {
                end = next(end + 1);
            }
            self.pos = end;
            return Tok::Text(decode_entities(&s[p..end], false));
        }
        let c = b.get(p + 1).copied().unwrap_or(0);
        if c == b'!' {
            if s[p..].starts_with("<!--") {
                let rest = &s[p + 4..];
                if let Some(r) = rest.strip_prefix('>').or(rest.strip_prefix("->")) {
                    self.pos = b.len() - r.len();
                    return Tok::Comment(String::new());
                }
                let mut e = 0;
                let l = loop {
                    let Some(k) = rest[e..].find("--") else {
                        // What the text ends with may have been the beginning of the end.
                        e = ["--!", "--", "-"].iter().find_map(|x| rest.strip_suffix(x)).unwrap_or(rest).len();
                        break rest.len() - e;
                    };
                    e += k;
                    match &rest.as_bytes()[e + 2..] {
                        [b'>', ..] => break 3,
                        [b'!', b'>', ..] => break 4,
                        [] | [b'!'] => break rest.len() - e,
                        _ => e += 1,
                    }
                };
                let t = rest[..e].replace('\0', "\u{fffd}");
                self.pos = p + 4 + e + l;
                return Tok::Comment(t);
            }
            if cdata && s[p..].starts_with("<![CDATA[") {
                let e = s[p + 9..].find("]]>").map_or(b.len(), |i| p + 9 + i);
                let t = s[p + 9..e].to_string();
                self.pos = (e + 3).min(b.len());
                return Tok::Text(t);
            }
            let e = s[p..].find('>').map_or(b.len(), |i| p + i);
            let t = s[p + 2..e].to_string();
            self.pos = (e + 1).min(b.len());
            return if t.len() >= 7 && t.is_char_boundary(7) && t[..7].eq_ignore_ascii_case("doctype") { Tok::Doctype(t[7..].trim().into()) } else { Tok::Comment(t) };
        }
        if c == b'?' || (c == b'/' && !b.get(p + 2).is_some_and(|c| c.is_ascii_alphabetic())) {
            let e = s[p..].find('>').map_or(b.len(), |i| p + i);
            let t = s[(p + if c == b'?' { 1 } else { 2 }).min(e)..e].to_string();
            self.pos = (e + 1).min(b.len());
            if e == p + 2 && c == b'/' {
                // `</>` is nothing at all.
                return Tok::Text(String::new());
            }
            return Tok::Comment(t);
        }
        let (t, i) = tag(s, p);
        self.pos = i;
        t
    }

    // ---- tree construction ----

    fn cur(&self) -> NodeId {
        *self.stack.last().unwrap_or(&0)
    }

    /// The same, but for a piece of a document what is around it.
    fn around(&self) -> NodeId {
        if self.fragment && self.stack.len() == 1 { self.ctx } else { self.cur() }
    }

    fn ctx_is(&self, dom: &Dom, tag: &str) -> bool {
        self.ctx != 0 && dom.is_html(self.ctx, tag)
    }

    /// Where new nodes go, honouring foster parenting for stray table content.
    fn place(&self, dom: &Dom, foster: bool) -> (NodeId, NodeId) {
        let cur = self.cur();
        if foster && matches!(dom.tag(cur), "table" | "tbody" | "thead" | "tfoot" | "tr") {
            let i = self.stack.iter().rposition(|&n| dom.is_html(n, "table"));
            let t = self.stack.iter().rposition(|&n| dom.is_html(n, "template"));
            if let Some(ti) = t.filter(|&t| i.map_or(true, |i| t > i)) {
                return (dom.el(self.stack[ti]).unwrap().content, 0);
            }
            if let Some(i) = i {
                let table = self.stack[i];
                let p = dom.n(table).parent;
                return if p != 0 { (p, table) } else { (self.stack[i.max(1) - 1], 0) };
            }
            return (self.stack[0], 0);
        }
        match dom.el(cur) {
            Some(e) if e.content != 0 => (e.content, 0),
            None if cur == 0 => (dom.root, 0),
            // Deeper than this the tree goes on beside instead of below, as in other browsers.
            // Everything that walks through it by calling itself relies on that.
            _ if self.stack.len() > DEPTH && dom.n(cur).parent != 0 => (dom.n(cur).parent, 0),
            _ => (cur, 0),
        }
    }

    fn insert_el(&mut self, dom: &mut Dom, name: &str, ns: Ns, attrs: Vec<(String, String)>, foster: bool) -> NodeId {
        let tag = if ns == Ns::Svg { SVG_TAGS.iter().find(|t| t.eq_ignore_ascii_case(name)).copied().unwrap_or(name) } else { name };
        let el = dom.element(tag, ns);
        let e = dom.el_mut(el).unwrap();
        e.attrs.reserve_exact(attrs.len());
        for (k, v) in &attrs {
            if k == TWICE {
                continue;
            }
            let k = match ns {
                Ns::Svg => SVG_ATTRS.iter().find(|t| t.eq_ignore_ascii_case(k)).copied().unwrap_or(k),
                Ns::MathMl if k == "definitionurl" => "definitionURL",
                _ => k,
            };
            e.give(k, v);
        }
        if matches!(tag, "img" | "video" | "audio" | "iframe" | "object" | "embed" | "input" | "source" | "style" | "link" | "base" | "meta") || tag.contains('-') || attrs.iter().any(|a| looked_at(&a.0)) {
            dom.fresh.push(el);
        }
        if attrs.iter().any(|a| a.0 == TWICE) {
            dom.twice.insert(el, ());
        }
        let (p, b) = self.place(dom, foster);
        dom.insert(p, el, b);
        dom.note(el, true);
        if self.form != 0 && !self.fragment && self.inner.is_empty() && matches!(tag, "button" | "fieldset" | "img" | "input" | "object" | "output" | "select" | "textarea") && !dom.contains(self.form, el) {
            dom.owners.insert(el, self.form);
        }
        self.stack.push(el);
        el
    }

    fn insert_text(&mut self, dom: &mut Dom, s: &str, foster: bool) {
        if s.is_empty() {
            return;
        }
        let (p, b) = self.place(dom, foster);
        let prev = if b != 0 { dom.n(b).prev } else { dom.n(p).last };
        if matches!(dom.n(prev).data, Data::Text(_)) {
            return dom.push_text(prev, s);
        }
        let t = dom.text(s);
        dom.insert(p, t, b);
        dom.note(t, true);
    }

    fn in_scope(&self, dom: &Dom, name: &str, extra: &[&str]) -> bool {
        // Mostly there is none at all, which is quick to see.
        let Some(i) = self.stack.iter().rposition(|&n| dom.is_html(n, name)) else { return false };
        !self.stack[i + 1..].iter().any(|&n| among(dom, n, SCOPE) || among(dom, n, extra))
    }

    fn in_table_scope(&self, dom: &Dom, name: &str) -> bool {
        self.stack.iter().rev().find(|&&n| dom.is_html(n, name) || ["html", "table", "template"].iter().any(|t| dom.is_html(n, t))).is_some_and(|&n| dom.tag(n) == name)
    }

    fn pop_to(&mut self, dom: &Dom, name: &str) {
        while let Some(n) = self.stack.pop() {
            if dom.is_html(n, name) {
                break;
            }
        }
    }

    fn implied(&mut self, dom: &Dom, except: &str) {
        while matches!(dom.tag(self.cur()), "dd" | "dt" | "li" | "optgroup" | "option" | "p" | "rb" | "rp" | "rt" | "rtc") && dom.tag(self.cur()) != except {
            self.stack.pop();
        }
    }

    fn close_p(&mut self, dom: &Dom) {
        if self.in_scope(dom, "p", &["button"]) {
            self.implied(dom, "p");
            self.pop_to(dom, "p");
        }
    }

    fn clear_to(&mut self, dom: &Dom, tags: &[&str]) {
        while self.stack.len() > 1 && !tags.iter().chain(&["html", "template"]).any(|t| dom.is_html(self.cur(), t)) {
            self.stack.pop();
        }
    }

    fn clear_fmt(&mut self) {
        while let Some(n) = self.fmt.pop() {
            if n == 0 {
                break;
            }
        }
    }

    /// Another one of a formatting element, for what still belongs into it after the element around it has ended. It is
    /// made from what was written, whatever scripts have done to the first one, and looked at like any other new element.
    fn again(&self, dom: &mut Dom, n: NodeId) -> NodeId {
        let c = match self.written_with.get(&n) {
            None => dom.clone_node(n, false),
            Some(l) => {
                let c = dom.element(dom.el(n).unwrap().tag.as_str(), Ns::Html);
                let e = dom.el_mut(c).unwrap();
                l.iter().for_each(|(k, v)| e.give(k.as_str(), v));
                c
            }
        };
        if dom.el(c).unwrap().attrs.iter().any(|a| looked_at(a.0.as_str())) {
            dom.fresh.push(c);
        }
        c
    }

    /// From here on scripts may run, and change what is there.
    fn pause(&mut self, dom: &Dom) {
        let mut l = std::mem::take(&mut self.written_with);
        self.written_with = self.fmt.iter().filter(|n| **n != 0).map(|n| (*n, l.remove(n).unwrap_or_else(|| dom.el(*n).unwrap().attrs.clone()))).collect();
    }

    fn reconstruct(&mut self, dom: &mut Dom, foster: bool) {
        let open = |p: &Self, n: NodeId| n == 0 || p.stack.contains(&n);
        if self.fmt.last().map_or(true, |&n| open(self, n)) {
            return;
        }
        let mut i = self.fmt.len() - 1;
        while i > 0 && !open(self, self.fmt[i - 1]) {
            i -= 1;
        }
        while i < self.fmt.len() {
            let c = self.again(dom, self.fmt[i]);
            let (p, b) = self.place(dom, foster);
            dom.insert(p, c, b);
            dom.note(c, true);
            self.stack.push(c);
            self.fmt[i] = c;
            i += 1;
        }
    }

    fn any_other_end(&mut self, dom: &Dom, name: &str) {
        let Some(i) = self.stack.iter().rposition(|&n| dom.is_html(n, name)) else { return };
        if !self.stack[i + 1..].iter().any(|&n| among(dom, n, SPECIAL)) {
            self.stack.truncate(i.max(self.fragment as usize));
        }
    }

    /// The adoption agency algorithm (mis-nested formatting like `<b><p></b>`).
    fn adopt(&mut self, dom: &mut Dom, name: &str) {
        if dom.is_html(self.cur(), name) && !self.fmt.contains(&self.cur()) {
            self.stack.pop();
            return;
        }
        for _ in 0..8 {
            let Some(fi) = self.fmt.iter().rposition(|&n| n == 0 || dom.tag(n) == name).filter(|&i| self.fmt[i] != 0) else {
                return self.any_other_end(dom, name);
            };
            let fe = self.fmt[fi];
            let Some(si) = self.stack.iter().position(|&n| n == fe) else {
                self.fmt.remove(fi);
                return;
            };
            if !self.in_scope(dom, name, &[]) {
                return;
            }
            let Some(bi) = (si + 1..self.stack.len()).find(|&i| among(dom, self.stack[i], SPECIAL)) else {
                self.stack.truncate(si);
                self.fmt.remove(fi);
                return;
            };
            let furthest = self.stack[bi];
            let common = self.stack[si - 1];
            let mut bookmark = fi;
            let mut last = furthest;
            let mut idx = bi;
            let mut inner = 0;
            loop {
                inner += 1;
                idx -= 1;
                let mut node = self.stack[idx];
                if node == fe {
                    break;
                }
                let mut fpos = self.fmt.iter().position(|&n| n == node);
                if inner > 3 {
                    if let Some(p) = fpos.take() {
                        self.fmt.remove(p);
                        if p < bookmark {
                            bookmark -= 1;
                        }
                    }
                }
                let Some(fp) = fpos else {
                    self.stack.remove(idx);
                    continue;
                };
                let c = self.again(dom, node);
                self.fmt[fp] = c;
                self.stack[idx] = c;
                node = c;
                if last == furthest {
                    bookmark = fp + 1;
                }
                // Nobody hears of what comes into the new one, as that is not in the page yet.
                dom.note(last, false);
                dom.append(node, last);
                last = node;
            }
            dom.note(last, false);
            if matches!(dom.tag(common), "table" | "tbody" | "tfoot" | "thead" | "tr") {
                let save = self.stack.split_off(self.stack.iter().position(|&n| n == common).unwrap() + 1);
                let (p, b) = self.place(dom, true);
                self.stack.extend(save);
                dom.insert(p, last, b);
            } else {
                let p = dom.el(common).map_or(common, |e| if e.content != 0 { e.content } else { common });
                dom.append(p, last);
            }
            dom.note(last, true);
            let c = self.again(dom, fe);
            let kids: Vec<_> = dom.children(furthest).collect();
            for k in kids {
                dom.note(k, false);
                dom.append(c, k);
            }
            dom.append(furthest, c);
            dom.note(c, true);
            let p = self.fmt.iter().position(|&n| n == fe).unwrap();
            self.fmt.remove(p);
            if p < bookmark {
                bookmark -= 1;
            }
            self.fmt.insert(bookmark.min(self.fmt.len()), c);
            self.stack.retain(|&n| n != fe);
            let at = self.stack.iter().position(|&n| n == furthest).unwrap();
            self.stack.insert(at + 1, c);
        }
    }

    fn reset_mode(&mut self, dom: &Dom) {
        for i in (0..self.stack.len()).rev() {
            let n = if i == 0 && self.fragment { self.ctx } else { self.stack[i] };
            self.mode = match dom.el(n).filter(|e| e.ns == Ns::Html).map_or("", |e| e.tag.as_str()) {
                "tr" => Mode::InRow,
                "tbody" | "thead" | "tfoot" => Mode::InTableBody,
                "td" | "th" if i > 0 => Mode::InCell,
                "caption" => Mode::InCaption,
                "colgroup" => Mode::InColgroup,
                "table" => Mode::InTable,
                "template" => self.inner.last().copied().unwrap_or(Mode::InBody),
                "head" if i > 0 => Mode::InHead,
                "html" if self.head == 0 => Mode::BeforeHead,
                "html" => Mode::AfterHead,
                "body" => Mode::InBody,
                _ if i == 0 => Mode::InBody,
                _ => continue,
            };
            return;
        }
    }

    pub fn run(&mut self, dom: &mut Dom) -> Step {
        let r = self.go_on(dom);
        self.pause(dom);
        r
    }
    fn go_on(&mut self, dom: &mut Dom) -> Step {
        loop {
            if self.root && !self.stack.is_empty() {
                self.root = false;
                return Step::Root;
            }
            if self.plain {
                // Nothing ends `<plaintext>`: what is there is its text, and so is what arrives or is written later.
                let t = whole(self.src.split_off(self.pos));
                self.ins = self.ins.min(self.pos);
                self.insert_text(dom, &t, false);
            }
            if self.open && !self.whole() {
                return Step::More;
            }
            let foreign = dom.el(self.around()).is_some_and(|e| e.ns != Ns::Html);
            let at = self.pos;
            let t = self.next(foreign);
            if self.open && matches!(t, Tok::Eof) {
                self.pos = at;
                return Step::More;
            }
            if let Tok::Text(s) = t {
                self.text(dom, s);
                continue;
            }
            self.skip_lf = false;
            if let Tok::Eof = t {
                while self.stack.iter().any(|&n| dom.is_html(n, "template")) {
                    self.end_template(dom);
                }
                self.dispatch(dom, t);
                return Step::Done;
            }
            if let Some(s) = self.dispatch(dom, t) {
                return Step::Script(s);
            }
        }
    }

    fn text(&mut self, dom: &mut Dom, mut s: String) {
        if std::mem::take(&mut self.skip_lf) && s.starts_with('\n') {
            s.remove(0);
        }
        self.dispatch(dom, Tok::Text(s));
    }

    fn dispatch(&mut self, dom: &mut Dom, t: Tok) -> Option<NodeId> {
        if let Some(e) = dom.el(self.around()).filter(|e| e.ns != Ns::Html) {
            let math_text = e.ns == Ns::MathMl && matches!(e.tag.as_str(), "mi" | "mo" | "mn" | "ms" | "mtext");
            let html = holds_html(e) || match &t {
                Tok::Start { name, .. } if math_text => !matches!(name.as_str(), "mglyph" | "malignmark"),
                Tok::Start { name, .. } => name == "svg" && e.ns == Ns::MathMl && e.tag.as_str() == "annotation-xml",
                _ => math_text,
            };
            if !(html && matches!(t, Tok::Start { .. } | Tok::Text(_)) || matches!(t, Tok::Eof)) {
                return self.foreign(dom, t);
            }
        }
        self.html(dom, t, false)
    }

    fn foreign(&mut self, dom: &mut Dom, t: Tok) -> Option<NodeId> {
        let leave = match &t {
            Tok::Start { name, attrs, .. } => LEAVES.contains(&name.as_str()) || name == "font" && attrs.iter().any(|a| matches!(a.0.as_str(), "color" | "face" | "size")),
            Tok::End(name) => matches!(name.as_str(), "br" | "p"),
            _ => false,
        };
        if leave {
            while dom.el(self.cur()).is_some_and(|e| e.ns != Ns::Html && !holds_html(e) && !(e.ns == Ns::MathMl && matches!(e.tag.as_str(), "mi" | "mo" | "mn" | "ms" | "mtext"))) {
                self.stack.pop();
            }
            return self.html(dom, t, false);
        }
        match t {
            Tok::Text(s) => self.insert_text(dom, &s.replace('\0', "\u{fffd}"), false),
            Tok::Comment(s) => self.comment(dom, s),
            Tok::Start { name, attrs, self_close } => {
                let ns = dom.el(self.around()).unwrap().ns;
                let el = self.insert_el(dom, &name, ns, attrs, false);
                if name == "script" {
                    self.look();
                    self.script_at = (!self.writing).then_some((self.looked.1, self.looked.2));
                }
                if self_close {
                    self.stack.pop();
                    if name == "script" {
                        return Some(el);
                    }
                }
            }
            Tok::End(name) => {
                for i in (1..self.stack.len()).rev() {
                    let n = self.stack[i];
                    if dom.el(n).is_some_and(|e| e.ns == Ns::Html) {
                        return self.html(dom, Tok::End(name), false);
                    }
                    if dom.tag(n).eq_ignore_ascii_case(&name) {
                        self.stack.truncate(i);
                        if name == "script" {
                            return Some(n);
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn comment(&mut self, dom: &mut Dom, s: String) {
        let c = dom.alloc(Data::Comment(s.into()));
        let (p, b) = if self.mode == Mode::AfterBody { (self.stack[0], 0) } else { self.place(dom, false) };
        dom.insert(p, c, b);
    }

    fn raw(&mut self, dom: &mut Dom, name: &str, attrs: Vec<(String, String)>, foster: bool) -> NodeId {
        let el = self.insert_el(dom, name, Ns::Html, attrs, foster);
        if name == "script" {
            self.look();
            self.script_at = (!self.writing).then_some((self.looked.1, self.looked.2));
        }
        let mut s = whole(self.raw_until(name));
        if matches!(name, "textarea" | "title") {
            s = decode_entities(&s, false);
        }
        if name == "textarea" {
            s = s.strip_prefix('\n').map(String::from).unwrap_or(s);
        }
        if !s.is_empty() {
            let t = dom.text(&s);
            dom.append(el, t);
        }
        self.next(false); // the end tag
        self.stack.pop();
        el
    }

    fn html(&mut self, dom: &mut Dom, t: Tok, foster: bool) -> Option<NodeId> {
        use Mode::*;
        let space = |c: char| c.is_ascii_whitespace();
        // Outside of the body, the space before some text goes where space alone would.
        if let (Tok::Text(s), Initial | BeforeHtml | BeforeHead | InHead | InNoscript | AfterHead | InColgroup | AfterBody | AfterHtml) = (&t, self.mode) {
            let k = s.len() - s.trim_start_matches(space).len();
            if k > 0 && k < s.len() {
                let (a, b) = s.split_at(k);
                let (a, b) = (Tok::Text(a.into()), Tok::Text(b.into()));
                self.html(dom, a, foster);
                return self.html(dom, b, foster);
            }
        }
        let blank = matches!(&t, Tok::Text(s) if s.chars().all(space));
        match self.mode {
            Initial => {
                match t {
                    Tok::Doctype(d) => {
                        let l = d.to_ascii_lowercase();
                        dom.quirks = quirky(&l);
                        dom.thin = dom.quirks || nearly(&l);
                        let n = dom.alloc(Data::Doctype(doctype_of(&d, true).into()));
                        dom.append(dom.root, n);
                        self.mode = BeforeHtml;
                        return None;
                    }
                    Tok::Comment(s) => {
                        let c = dom.alloc(Data::Comment(s.into()));
                        dom.append(dom.root, c);
                        return None;
                    }
                    Tok::Text(_) if blank => return None,
                    _ => {}
                }
                dom.quirks = !self.modern;
                dom.thin = dom.quirks;
                self.mode = BeforeHtml;
                self.html(dom, t, foster)
            }
            BeforeHtml => {
                match t {
                    Tok::Start { name, attrs, .. } if name == "html" => {
                        self.insert_el(dom, "html", Ns::Html, attrs, false);
                        self.mode = BeforeHead;
                        return None;
                    }
                    Tok::Comment(s) => {
                        let c = dom.alloc(Data::Comment(s.into()));
                        dom.append(dom.root, c);
                        return None;
                    }
                    Tok::Doctype(_) => return None,
                    Tok::End(ref n) if !matches!(n.as_str(), "head" | "body" | "html" | "br") => return None,
                    Tok::Text(_) if blank => return None,
                    _ => {}
                }
                self.insert_el(dom, "html", Ns::Html, vec![], false);
                self.mode = BeforeHead;
                self.html(dom, t, foster)
            }
            BeforeHead => {
                match t {
                    Tok::Start { name, attrs, .. } if name == "head" => {
                        self.head = self.insert_el(dom, "head", Ns::Html, attrs, false);
                        self.mode = InHead;
                        return None;
                    }
                    Tok::Start { ref name, .. } if name == "html" => return self.body_tok(dom, t, foster),
                    Tok::Comment(s) => {
                        self.comment(dom, s);
                        return None;
                    }
                    Tok::Doctype(_) => return None,
                    Tok::End(ref n) if !matches!(n.as_str(), "head" | "body" | "html" | "br") => return None,
                    Tok::Text(_) if blank => return None,
                    _ => {}
                }
                self.head = self.insert_el(dom, "head", Ns::Html, vec![], false);
                self.mode = InHead;
                self.html(dom, t, foster)
            }
            InHead => {
                match t {
                    Tok::Text(ref s) if blank => {
                        self.insert_text(dom, s, false);
                        return None;
                    }
                    Tok::Comment(s) => {
                        self.comment(dom, s);
                        return None;
                    }
                    Tok::Doctype(_) => return None,
                    Tok::Start { ref name, .. } if name == "html" => return self.body_tok(dom, t, foster),
                    Tok::Start { ref name, .. } if name == "head" => return None,
                    Tok::Start { ref name, .. } if matches!(name.as_str(), "base" | "basefont" | "bgsound" | "link" | "meta" | "title" | "script" | "style" | "noframes" | "noscript" | "template") => return self.head_tok(dom, t, foster),
                    Tok::End(ref n) if n == "template" => return self.head_tok(dom, t, foster),
                    Tok::End(ref n) if n == "head" => {
                        self.stack.pop();
                        self.mode = AfterHead;
                        return None;
                    }
                    Tok::End(ref n) if !matches!(n.as_str(), "body" | "html" | "br") => return None,
                    _ => {}
                }
                self.stack.pop();
                self.mode = AfterHead;
                self.html(dom, t, foster)
            }
            InNoscript => {
                match t {
                    Tok::Text(ref s) if blank => {
                        self.insert_text(dom, s, false);
                        return None;
                    }
                    Tok::Comment(s) => {
                        self.comment(dom, s);
                        return None;
                    }
                    Tok::Doctype(_) => return None,
                    Tok::Start { ref name, .. } if matches!(name.as_str(), "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style") => return self.head_tok(dom, t, foster),
                    Tok::Start { ref name, .. } if name == "head" || name == "noscript" => return None,
                    Tok::End(ref n) if n != "br" && n != "noscript" => return None,
                    _ => {}
                }
                self.stack.pop();
                self.mode = InHead;
                if matches!(&t, Tok::End(n) if n == "noscript") { None } else { self.html(dom, t, foster) }
            }
            AfterHead => {
                match t {
                    Tok::Text(ref s) if blank => {
                        self.insert_text(dom, s, false);
                        return None;
                    }
                    Tok::Comment(s) => {
                        self.comment(dom, s);
                        return None;
                    }
                    Tok::Doctype(_) => return None,
                    Tok::Start { name, attrs, .. } if name == "body" || name == "frameset" => {
                        self.insert_el(dom, &name, Ns::Html, attrs, false);
                        self.mode = InBody;
                        return None;
                    }
                    Tok::Start { ref name, .. } if name == "html" => return self.body_tok(dom, t, foster),
                    Tok::Start { ref name, .. } if matches!(name.as_str(), "base" | "basefont" | "bgsound" | "link" | "meta" | "title" | "script" | "style" | "noframes" | "template") => {
                        self.stack.push(self.head);
                        let r = self.head_tok(dom, t, foster);
                        let h = self.head;
                        self.stack.retain(|&n| n != h);
                        return r;
                    }
                    Tok::End(ref n) if n == "template" => return self.head_tok(dom, t, foster),
                    Tok::End(ref n) if !matches!(n.as_str(), "body" | "html" | "br") => return None,
                    _ => {}
                }
                self.insert_el(dom, "body", Ns::Html, vec![], false);
                self.mode = InBody;
                self.html(dom, t, foster)
            }
            InBody => self.body_tok(dom, t, foster),
            InTemplate => {
                let next = match &t {
                    Tok::Start { name, .. } => match name.as_str() {
                        "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style" | "template" | "title" => return self.head_tok(dom, t, foster),
                        "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => InTable,
                        "col" => InColgroup,
                        "tr" => InTableBody,
                        "td" | "th" => InRow,
                        _ => InBody,
                    },
                    Tok::End(n) if n != "template" => return None,
                    _ => return self.body_tok(dom, t, foster),
                };
                if let Some(m) = self.inner.last_mut() {
                    *m = next;
                }
                self.mode = next;
                self.html(dom, t, foster)
            }
            AfterBody => match t {
                Tok::Comment(s) => {
                    self.comment(dom, s);
                    None
                }
                Tok::End(ref n) if n == "html" => {
                    if !self.fragment {
                        self.mode = AfterHtml;
                    }
                    None
                }
                Tok::Doctype(_) | Tok::Eof => None,
                Tok::Text(_) if blank => self.body_tok(dom, t, foster),
                _ => {
                    self.mode = InBody;
                    self.html(dom, t, foster)
                }
            },
            AfterHtml => match t {
                Tok::Comment(s) => {
                    let c = dom.alloc(Data::Comment(s.into()));
                    dom.append(dom.root, c);
                    None
                }
                Tok::Doctype(_) | Tok::Eof => None,
                Tok::Text(_) if blank => self.body_tok(dom, t, foster),
                _ => {
                    self.mode = InBody;
                    self.html(dom, t, foster)
                }
            },
            InTable | InTableBody | InRow => self.table_tok(dom, t, blank),
            InColgroup => {
                match t {
                    Tok::Text(ref s) if blank => {
                        self.insert_text(dom, s, false);
                        return None;
                    }
                    Tok::Comment(s) => {
                        self.comment(dom, s);
                        return None;
                    }
                    Tok::Doctype(_) => return None,
                    Tok::Start { name, attrs, .. } if name == "col" => {
                        self.insert_el(dom, &name, Ns::Html, attrs, false);
                        self.stack.pop();
                        return None;
                    }
                    Tok::Start { ref name, .. } if name == "template" => return self.head_tok(dom, t, false),
                    Tok::End(ref n) if n == "template" => return self.head_tok(dom, t, false),
                    Tok::End(ref n) if n == "col" => return None,
                    Tok::Eof => return self.body_tok(dom, t, false),
                    _ => {}
                }
                if !dom.is_html(self.cur(), "colgroup") {
                    return None;
                }
                self.stack.pop();
                self.mode = InTable;
                if matches!(&t, Tok::End(n) if n == "colgroup") { None } else { self.html(dom, t, foster) }
            }
            InCaption => {
                let leave = match &t {
                    Tok::Start { name, .. } => matches!(name.as_str(), "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"),
                    Tok::End(n) => n == "caption" || n == "table",
                    _ => false,
                };
                if matches!(&t, Tok::End(n) if matches!(n.as_str(), "body" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr")) {
                    return None;
                }
                if leave {
                    if !self.in_table_scope(dom, "caption") {
                        return None;
                    }
                    self.pop_to(dom, "caption");
                    self.clear_fmt();
                    self.mode = InTable;
                    if matches!(&t, Tok::End(n) if n == "caption") {
                        return None;
                    }
                    return self.html(dom, t, foster);
                }
                self.body_tok(dom, t, foster)
            }
            InCell => {
                let close = |p: &mut Self, dom: &Dom| {
                    while p.stack.len() > 1 {
                        let n = p.stack.pop().unwrap();
                        if dom.is_html(n, "td") || dom.is_html(n, "th") {
                            break;
                        }
                    }
                    p.clear_fmt();
                    p.mode = InRow;
                };
                match &t {
                    Tok::End(n) if n == "td" || n == "th" => {
                        if self.in_table_scope(dom, n) {
                            close(self, dom);
                        }
                        return None;
                    }
                    Tok::Start { name, .. } if matches!(name.as_str(), "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr") => {
                        close(self, dom);
                        return self.html(dom, t, foster);
                    }
                    Tok::End(n) if matches!(n.as_str(), "table" | "tbody" | "tfoot" | "thead" | "tr") => {
                        if self.in_table_scope(dom, n) {
                            close(self, dom);
                            return self.html(dom, t, foster);
                        }
                        return None;
                    }
                    Tok::End(n) if matches!(n.as_str(), "body" | "caption" | "col" | "colgroup" | "html") => return None,
                    _ => {}
                }
                self.body_tok(dom, t, foster)
            }
        }
    }

    fn table_tok(&mut self, dom: &mut Dom, t: Tok, blank: bool) -> Option<NodeId> {
        use Mode::*;
        match t {
            Tok::Text(ref s) if blank => {
                self.insert_text(dom, s, false);
                None
            }
            Tok::Comment(s) => {
                self.comment(dom, s);
                None
            }
            Tok::Start { name, attrs, self_close } => match name.as_str() {
                "td" | "th" if self.mode == InRow => {
                    self.clear_to(dom, &["tr"]);
                    self.insert_el(dom, &name, Ns::Html, attrs, false);
                    self.fmt.push(0);
                    self.mode = InCell;
                    None
                }
                "tr" if self.mode == InTableBody => {
                    self.clear_to(dom, &["tbody", "thead", "tfoot"]);
                    self.insert_el(dom, &name, Ns::Html, attrs, false);
                    self.mode = InRow;
                    None
                }
                "td" | "th" if self.mode == InTableBody => {
                    self.html(dom, Tok::Start { name: "tr".into(), attrs: vec![], self_close: false }, false);
                    self.html(dom, Tok::Start { name, attrs, self_close }, false)
                }
                "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr" if self.mode != InTable => {
                    if self.leave_part(dom) { self.html(dom, Tok::Start { name, attrs, self_close }, false) } else { None }
                }
                "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                    self.clear_to(dom, &["table"]);
                    if name == "caption" {
                        self.fmt.push(0);
                    }
                    self.insert_el(dom, &name, Ns::Html, attrs, false);
                    self.mode = match name.as_str() {
                        "caption" => InCaption,
                        "colgroup" => InColgroup,
                        _ => InTableBody,
                    };
                    None
                }
                "col" | "td" | "th" | "tr" => {
                    let around = if name == "col" { "colgroup" } else { "tbody" };
                    self.html(dom, Tok::Start { name: around.into(), attrs: vec![], self_close: false }, false);
                    self.html(dom, Tok::Start { name, attrs, self_close }, false)
                }
                "table" => {
                    if !self.in_table_scope(dom, "table") {
                        return None;
                    }
                    self.pop_to(dom, "table");
                    self.reset_mode(dom);
                    self.html(dom, Tok::Start { name, attrs, self_close }, false)
                }
                "style" | "script" | "template" => self.head_tok(dom, Tok::Start { name, attrs, self_close }, false),
                "input" if attrs.iter().any(|(k, v)| k == "type" && v.eq_ignore_ascii_case("hidden")) => {
                    self.insert_el(dom, &name, Ns::Html, attrs, false);
                    self.stack.pop();
                    None
                }
                "form" => {
                    if self.form == 0 && self.inner.is_empty() {
                        self.form = self.insert_el(dom, &name, Ns::Html, attrs, false);
                        self.stack.pop();
                    }
                    None
                }
                _ => self.body_tok(dom, Tok::Start { name, attrs, self_close }, true),
            },
            Tok::End(name) => match name.as_str() {
                "table" => {
                    if self.in_table_scope(dom, "table") {
                        self.pop_to(dom, "table");
                        self.reset_mode(dom);
                    }
                    None
                }
                "tr" => {
                    if self.mode == InRow {
                        self.leave_part(dom);
                    }
                    None
                }
                "tbody" | "thead" | "tfoot" => {
                    if self.in_table_scope(dom, &name) && (self.mode != InRow || self.leave_part(dom)) {
                        self.leave_part(dom);
                    }
                    None
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" => None,
                "template" => self.head_tok(dom, Tok::End(name), false),
                _ => self.body_tok(dom, Tok::End(name), true),
            },
            Tok::Doctype(_) => None,
            t => self.body_tok(dom, t, true),
        }
    }

    /// Closes the open row, or else the open group of rows.
    fn leave_part(&mut self, dom: &Dom) -> bool {
        let row = self.mode == Mode::InRow;
        let tags: &[&str] = if row { &["tr"] } else { &["tbody", "thead", "tfoot"] };
        if !tags.iter().any(|t| self.in_table_scope(dom, t)) {
            return false;
        }
        self.clear_to(dom, tags);
        self.stack.pop();
        self.mode = if row { Mode::InTableBody } else { Mode::InTable };
        true
    }

    fn head_tok(&mut self, dom: &mut Dom, t: Tok, foster: bool) -> Option<NodeId> {
        match t {
            Tok::Start { name, attrs, .. } => match name.as_str() {
                "script" => return Some(self.raw(dom, &name, attrs, foster)),
                "style" | "title" | "noframes" => {
                    self.raw(dom, &name, attrs, foster);
                }
                "noscript" if self.scripting => {
                    self.raw(dom, &name, attrs, foster);
                }
                "noscript" => {
                    self.insert_el(dom, &name, Ns::Html, attrs, foster);
                    self.mode = Mode::InNoscript;
                }
                "template" => {
                    let host = self.cur();
                    match declared(&attrs).filter(|_| self.shades && self.stack.len() > 1 && dom.can_host(host) && dom.el(host).is_some_and(|e| e.shadow == 0)) {
                        // The element is nowhere. What is in it goes to the shadow tree.
                        Some(how) => {
                            let (t, s) = (dom.element("template", Ns::Html), dom.attach(host, how));
                            dom.new_shades.push(s);
                            let old = std::mem::replace(&mut dom.el_mut(t).unwrap().content, s);
                            dom.free(old);
                            self.stack.push(t);
                        }
                        None => {
                            self.insert_el(dom, &name, Ns::Html, attrs, foster);
                        }
                    }
                    self.fmt.push(0);
                    self.mode = Mode::InTemplate;
                    self.inner.push(Mode::InTemplate);
                }
                _ => {
                    self.insert_el(dom, &name, Ns::Html, attrs, foster);
                    self.stack.pop();
                }
            },
            Tok::End(n) if n == "template" => {
                if self.stack.iter().any(|&x| dom.is_html(x, "template")) {
                    self.end_template(dom);
                }
            }
            _ => {}
        }
        None
    }
    fn end_template(&mut self, dom: &mut Dom) {
        let t = self.stack.iter().rev().copied().find(|&n| dom.is_html(n, "template")).unwrap_or(0);
        self.pop_to(dom, "template");
        if let Some(e) = dom.el_mut(t).filter(|e| e.content != 0) {
            let s = e.content;
            if matches!(dom.n(s).data, Data::Shadow { .. }) {
                dom.el_mut(t).unwrap().content = 0;
                dom.free(t);
            }
        }
        self.clear_fmt();
        self.inner.pop();
        self.reset_mode(dom);
    }

    fn body_tok(&mut self, dom: &mut Dom, t: Tok, foster: bool) -> Option<NodeId> {
        match t {
            Tok::Text(s) => {
                if s.is_empty() {
                    return None;
                }
                self.reconstruct(dom, foster);
                self.insert_text(dom, &s.replace('\0', ""), foster);
            }
            Tok::Comment(s) => self.comment(dom, s),
            Tok::Start { name, attrs, self_close } => {
                let n = name.as_str();
                match n {
                    "html" | "body" => {
                        if !self.inner.is_empty() {
                            return None;
                        }
                        let target = if n == "html" { self.stack.first().copied() } else { self.stack.get(1).copied() }.unwrap_or(0);
                        if !self.fragment && target != 0 && dom.is_html(target, n) {
                            for (k, v) in attrs {
                                if dom.attr(target, &k).is_none() {
                                    dom.set_attr(target, &k, &v);
                                    // Only this is looked at. A script may have put something else in the place of a
                                    // handler that was there before.
                                    if looked_at(&k) {
                                        dom.late.push((target, Atom::new(&k)));
                                    }
                                }
                            }
                        }
                        return None;
                    }
                    "noscript" if !self.scripting => {}
                    "base" | "basefont" | "bgsound" | "link" | "meta" | "title" | "script" | "style" | "noframes" | "noscript" | "template" => return self.head_tok(dom, Tok::Start { name, attrs, self_close }, foster),
                    "head" | "caption" | "col" | "colgroup" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr" | "frame" | "frameset" => return None,
                    "textarea" | "xmp" | "iframe" | "noembed" => {
                        if n == "xmp" {
                            self.close_p(dom);
                        }
                        self.reconstruct(dom, foster);
                        self.raw(dom, n, attrs, foster);
                        return None;
                    }
                    "svg" | "math" => {
                        self.reconstruct(dom, foster);
                        self.insert_el(dom, n, if n == "svg" { Ns::Svg } else { Ns::MathMl }, attrs, foster);
                        if self_close {
                            self.stack.pop();
                        }
                        return None;
                    }
                    "image" => return self.body_tok(dom, Tok::Start { name: "img".into(), attrs, self_close }, foster),
                    _ => {}
                }
                if CLOSES_P.contains(&n) || (n == "table" && !dom.quirks) {
                    match n {
                        "li" | "dd" | "dt" => {
                            for i in (0..self.stack.len()).rev() {
                                let tag = dom.tag(self.stack[i]);
                                if tag == n || (n != "li" && matches!(tag, "dd" | "dt")) {
                                    let tag = tag.to_string();
                                    self.implied(dom, &tag);
                                    self.pop_to(dom, &tag);
                                    break;
                                }
                                if among(dom, self.stack[i], SPECIAL) && !matches!(tag, "address" | "div" | "p") {
                                    break;
                                }
                            }
                        }
                        "form" => {
                            if self.form != 0 && self.inner.is_empty() {
                                return None;
                            }
                        }
                        _ => {}
                    }
                    self.close_p(dom);
                    if n.len() == 2 && n.starts_with('h') && n != "hr" && matches!(dom.tag(self.cur()), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                        self.stack.pop();
                    }
                }
                if n == "button" && self.in_scope(dom, "button", &[]) {
                    self.implied(dom, "");
                    self.pop_to(dom, "button");
                }
                if matches!(n, "option" | "optgroup" | "hr") {
                    if self.in_scope(dom, "select", &[]) {
                        self.implied(dom, if n == "option" { "optgroup" } else { "" });
                    } else if n != "hr" && dom.tag(self.cur()) == "option" {
                        self.stack.pop();
                    }
                }
                if n == "select" && self.fragment && self.ctx_is(dom, "select") {
                    return None;
                }
                if matches!(n, "select" | "input") && self.in_scope(dom, "select", &[]) {
                    self.pop_to(dom, "select");
                    if n == "select" {
                        return None;
                    }
                }
                if matches!(n, "rb" | "rtc" | "rp" | "rt") && self.in_scope(dom, "ruby", &[]) {
                    self.implied(dom, if n.starts_with("rb") || n == "rtc" { "" } else { "rtc" });
                }
                if n == "nobr" {
                    self.reconstruct(dom, foster);
                    if self.in_scope(dom, "nobr", &[]) {
                        self.adopt(dom, "nobr");
                    }
                }
                if n == "a" {
                    let m = self.fmt.iter().rposition(|&x| x == 0).map_or(0, |i| i + 1);
                    if let Some(&a) = self.fmt[m..].iter().find(|&&x| dom.tag(x) == "a") {
                        self.adopt(dom, "a");
                        self.fmt.retain(|&x| x != a);
                        self.stack.retain(|&x| x != a);
                    }
                }
                let formatting = FORMATTING.contains(&n);
                let special = CLOSES_P.contains(&n) || matches!(n, "rb" | "rtc" | "rp" | "rt") || SPECIAL.contains(&n) && !matches!(n, "area" | "br" | "embed" | "img" | "wbr" | "input" | "button" | "select" | "applet" | "marquee" | "object");
                if !special {
                    self.reconstruct(dom, foster);
                }
                let el = self.insert_el(dom, n, Ns::Html, attrs, foster);
                match n {
                    _ if formatting => {
                        // Noah's Ark: at most three identical entries.
                        let m = self.fmt.iter().rposition(|&x| x == 0).map_or(0, |i| i + 1);
                        let same: Vec<usize> = (m..self.fmt.len()).filter(|&i| dom.tag(self.fmt[i]) == n && dom.el(self.fmt[i]).unwrap().attrs == dom.el(el).unwrap().attrs).collect();
                        if same.len() >= 3 {
                            self.fmt.remove(same[0]);
                        }
                        self.fmt.push(el);
                    }
                    "applet" | "marquee" | "object" => self.fmt.push(0),
                    "form" if self.inner.is_empty() => self.form = el,
                    // Nothing ends it.
                    "plaintext" => self.plain = true,
                    "pre" | "listing" => self.skip_lf = true,
                    "table" => self.mode = Mode::InTable,
                    "area" | "br" | "embed" | "img" | "wbr" | "input" | "hr" | "param" | "source" | "track" | "keygen" => {
                        self.stack.pop();
                    }
                    _ => {}
                }
            }
            Tok::End(name) => {
                let n = name.as_str();
                match n {
                    "body" | "html" => {
                        if !self.fragment && self.in_scope(dom, "body", &[]) {
                            self.mode = if n == "body" { Mode::AfterBody } else { Mode::AfterHtml };
                        }
                    }
                    "template" => return self.head_tok(dom, Tok::End(name), foster),
                    "p" => {
                        if !self.in_scope(dom, "p", &["button"]) {
                            self.insert_el(dom, "p", Ns::Html, vec![], foster);
                        }
                        self.implied(dom, "p");
                        self.pop_to(dom, "p");
                    }
                    "br" => {
                        self.body_tok(dom, Tok::Start { name: "br".into(), attrs: vec![], self_close: false }, foster);
                    }
                    "form" => {
                        if !self.inner.is_empty() {
                            if self.in_scope(dom, "form", &[]) {
                                self.implied(dom, "");
                                self.pop_to(dom, "form");
                            }
                            return None;
                        }
                        let f = std::mem::take(&mut self.form);
                        if self.stack.contains(&f) && self.in_scope(dom, "form", &[]) {
                            self.implied(dom, "");
                            self.stack.retain(|&x| x != f);
                        }
                    }
                    "li" => {
                        if self.in_scope(dom, "li", &["ol", "ul"]) {
                            self.implied(dom, "li");
                            self.pop_to(dom, "li");
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        if ["h1", "h2", "h3", "h4", "h5", "h6"].iter().any(|h| self.in_scope(dom, h, &[])) {
                            self.implied(dom, "");
                            while let Some(x) = self.stack.pop() {
                                if matches!(dom.tag(x), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                                    break;
                                }
                            }
                        }
                    }
                    "applet" | "marquee" | "object" => {
                        if self.in_scope(dom, n, &[]) {
                            self.pop_to(dom, n);
                            self.clear_fmt();
                        }
                    }
                    _ if FORMATTING.contains(&n) => self.adopt(dom, n),
                    "dd" | "dt" => {
                        if self.in_scope(dom, n, &[]) {
                            self.implied(dom, n);
                            self.pop_to(dom, n);
                        }
                    }
                    _ if BLOCKS.contains(&n) => {
                        if self.in_scope(dom, n, &[]) {
                            self.implied(dom, "");
                            self.pop_to(dom, n);
                        }
                    }
                    _ => self.any_other_end(dom, n),
                }
            }
            _ => {}
        }
        None
    }
}

/// Reads XML into the empty document of `dom`. What is wrong with it is the error.
pub fn parse_xml(dom: &mut Dom, src: String) -> Result<(), &'static str> {
    let s = &lines(src, &mut false)[..];
    let mut p = 0;
    let mut open = vec![dom.root];
    // Which prefix stands for what, and with how many open elements that was said.
    let mut names: Vec<(usize, String, Ns, String)> = vec![];
    let after = |p: usize, end: &str| s[p..].find(end).map(|e| (p + e, p + e + end.len())).ok_or("something has no end");
    while p < s.len() {
        let (rest, top) = (&s[p..], *open.last().unwrap());
        let outside = open.len() == 1;
        if !rest.starts_with('<') {
            let e = rest.find('<').unwrap_or(rest.len());
            let t = &rest[..e];
            p += e;
            if !outside {
                let t = dom.text(&decode_entities(t, false));
                dom.append(top, t);
            } else if !t.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}').is_empty() {
                return Err("text outside of the first element");
            }
        } else if rest.starts_with("<!--") {
            let (e, n) = after(p + 4, "-->")?;
            let c = dom.alloc(Data::Comment(s[p + 4..e].into()));
            dom.append(top, c);
            p = n;
        } else if rest.starts_with("<![CDATA[") && !outside {
            let (e, n) = after(p + 9, "]]>")?;
            let t = dom.text(&s[p + 9..e]);
            dom.odd.insert(t, Odd::Cdata);
            dom.append(top, t);
            p = n;
        } else if rest.starts_with("<?") {
            let (e, n) = after(p + 2, "?>")?;
            let (to, text) = s[p + 2..e].split_once(|c: char| c.is_ascii_whitespace()).unwrap_or((&s[p + 2..e], ""));
            // The first line is none.
            if !to.eq_ignore_ascii_case("xml") {
                let c = dom.alloc(Data::Comment(text.trim_start().into()));
                dom.odd.insert(c, Odd::Pi(to.into()));
                dom.append(top, c);
            }
            p = n;
        } else if rest.starts_with("<!DOCTYPE") && outside {
            let end = rest.find(['[', '>']).ok_or("the doctype has no end")?;
            let d = dom.alloc(Data::Doctype(doctype_of(&rest[9..end], false).into()));
            dom.append(top, d);
            p = if rest.as_bytes()[end] == b'[' { after(after(p, "]")?.1, ">")?.1 } else { p + end + 1 };
        } else if let Some(r) = rest.strip_prefix("</") {
            let (e, n) = after(p + 2, ">")?;
            let name = r[..e - p - 2].trim_end();
            if outside || dom.full_name(top) != name {
                return Err("an end tag without its start");
            }
            open.pop();
            names.retain(|n| n.0 <= open.len());
            p = n;
        } else {
            if outside && dom.html() != 0 {
                return Err("more than one element at the top");
            }
            if !rest[1..].starts_with(|c: char| c.is_alphabetic() || c == '_' || c == ':') {
                return Err("a < that starts nothing");
            }
            let n = skip(s.as_bytes(), p + 1).ok_or("a tag without an end")?;
            let empty = s[..n].ends_with("/>");
            let inside = &s[p + 1..n - 1 - empty as usize];
            let k = inside.find(|c: char| c.is_ascii_whitespace()).unwrap_or(inside.len());
            let (name, mut a) = (&inside[..k], inside[k..].trim_start());
            let mut attrs: Vec<(&str, String)> = vec![];
            while !a.is_empty() {
                let (k, v) = a.split_once('=').ok_or("an attribute without a value")?;
                let (k, v) = (k.trim_end(), v.trim_start());
                let q = v.chars().next().filter(|c| matches!(c, '"' | '\'')).ok_or("an attribute without quotes")?;
                let (v, r) = v[1..].split_once(q).ok_or("an attribute without quotes")?;
                if attrs.iter().any(|a| a.0 == k) {
                    return Err("an attribute that is there twice");
                }
                if let Some(prefix) = k.strip_prefix("xmlns") {
                    let ns = match v {
                        "http://www.w3.org/1999/xhtml" => Ns::Html,
                        "http://www.w3.org/2000/svg" => Ns::Svg,
                        "http://www.w3.org/1998/Math/MathML" => Ns::MathMl,
                        _ => Ns::Other,
                    };
                    names.push((open.len() + 1, prefix.trim_start_matches(':').into(), ns, decode_entities(v, true)));
                }
                attrs.push((k, decode_entities(v, false)));
                a = r.trim_start();
            }
            let (prefix, local) = name.split_once(':').unwrap_or(("", name));
            let of = |prefix: &str| names.iter().rev().find(|n| n.1 == prefix);
            let (ns, space) = of(prefix).map_or((Ns::Other, ""), |n| (n.2, if n.2 == Ns::Other { &*n.3 } else { "" }));
            let el = dom.element(local, ns);
            if !prefix.is_empty() || !space.is_empty() {
                dom.odd.insert(el, Odd::Name { space: space.into(), prefix: prefix.into() });
            }
            let own: Vec<(Atom, Box<str>)> = attrs.iter().filter_map(|(k, _)| {
                let (prefix, _) = k.split_once(':')?;
                let space = match prefix {
                    "xmlns" => XMLNS,
                    "xml" => XML,
                    p => &*of(p)?.3,
                };
                Some((Atom::new(k), space.into()))
            }).collect();
            if !own.is_empty() {
                dom.spaces.insert(el, own);
            }
            let e = dom.el_mut(el).unwrap();
            attrs.iter().for_each(|(k, v)| e.give(k, v));
            if attrs.iter().any(|a| looked_at(a.0)) {
                dom.fresh.push(el);
            }
            let to = dom.el(top).filter(|e| e.content != 0).map_or(top, |e| e.content);
            dom.append(to, el);
            if empty {
                names.retain(|n| n.0 <= open.len());
            } else {
                open.push(el);
                if open.len() > DEPTH * 4 {
                    return Err("too deep");
                }
            }
            p = n;
        }
    }
    match (open.len(), dom.html()) {
        (1, 0) => Err("there is no element"),
        (1, _) => Ok(()),
        _ => Err("an element without an end tag"),
    }
}

pub fn parse_document(src: String) -> Dom {
    let mut dom = Dom::new();
    let mut p = Parser::new(src);
    while !matches!(p.run(&mut dom), Step::Done) {}
    dom
}

#[cfg(test)]
mod tests {
    use super::*;
    fn body(s: &str) -> String {
        let d = parse_document(s.into());
        let mut o = String::new();
        d.serialize(d.body(), false, &mut o);
        o
    }
    #[test]
    fn xml() {
        let run = |s: &str| {
            let mut d = Dom::new();
            parse_xml(&mut d, s.into()).map(|_| {
                let mut o = String::new();
                d.xml(d.root, None, &mut o);
                o
            })
        };
        let same = "<!DOCTYPE rss><rss version=\"2.0\"><!--c--><pubDate>1 &amp; 2</pubDate><dc:x xmlns:dc=\"a\" y=\"&lt;&quot;\">z</dc:x><svg xmlns=\"http://www.w3.org/2000/svg\"><linearGradient id=\"g\"/></svg><e/></rss>";
        assert_eq!(run(same).unwrap(), same);
        assert_eq!(run("\u{feff}<?xml version='1.0'?>\r\n<!DOCTYPE a [<!ENTITY b 'c'>]><a ><![CDATA[<b>&amp;]]></a >\n").unwrap(), "<!DOCTYPE a><a><![CDATA[<b>&amp;]]></a>");
        assert_eq!(run("<s:svg xmlns:s='http://www.w3.org/2000/svg'><s:g/></s:svg>").unwrap(), "<s:svg xmlns:s=\"http://www.w3.org/2000/svg\"><s:g/></s:svg>");
        for bad in ["", "x", "<a>", "<a></b>", "<a/><b/>", "<a b/>", "<a b=c/>", "<a b='1' b='2'/>", "<a><", "<a", "<a>x < y</a>", "</a>", "<a/>x", "<!--", "<a b='"] {
            assert!(run(bad).is_err(), "{bad}");
        }
        // What the page has to look at is found here too.
        let mut d = Dom::new();
        parse_xml(&mut d, "<a><b c='1'/><h:p xmlns:h='http://www.w3.org/1999/xhtml' style='color: red'><h:i onclick='x'/><h:u/></h:p></a>".into()).unwrap();
        assert_eq!(d.fresh.iter().map(|&n| d.tag(n)).collect::<Vec<_>>(), ["p", "i"]);
        let mut d = Dom::new();
        let mut p = Parser::new("<svg><use xlink:href='#a'/></svg><br><p>".into());
        p.run(&mut d);
        let mut o = String::new();
        d.xml(d.body(), Some(HTML), &mut o);
        assert_eq!(o, "<body><svg xmlns=\"http://www.w3.org/2000/svg\"><use xmlns:xlink=\"http://www.w3.org/1999/xlink\" xlink:href=\"#a\"/></svg><br /><p></p></body>");
    }
    #[test]
    fn structure() {
        let d = parse_document("<!doctype html><title>x &amp; y</title><p>a<p>b".into());
        let mut o = String::new();
        d.serialize(d.root, false, &mut o);
        assert_eq!(o, "<!DOCTYPE html><html><head><title>x &amp; y</title></head><body><p>a</p><p>b</p></body></html>");
        assert!(!d.quirks);
    }
    #[test]
    fn empty_input_still_has_skeleton() {
        let d = parse_document(String::new());
        assert!(d.body() != 0);
    }
    #[test]
    fn misnesting() {
        assert_eq!(body("<b>1<p>2</b>3</p>"), "<b>1</b><p><b>2</b>3</p>");
        assert_eq!(body("<a>1<div>2</a>3</div>"), "<a>1</a><div><a>2</a>3</div>");
        assert_eq!(body("<ul><li>a<li>b</ul>c"), "<ul><li>a</li><li>b</li></ul>c");
    }
    #[test]
    fn what_goes_on_in_another_element() {
        let of = |d: &Dom, tag: &str| (1..d.nodes.len() as u32).filter(|&n| d.is_html(n, tag)).collect::<Vec<_>>();
        // All of them are looked at, and each once.
        for html in ["<p><b style=x>1<p>2</b>3", "<b onclick=x><i nonce=x><u>1<p>2</b>3</i>4", "<table><b style=x>1<tr><td>2</table>3"] {
            let d = parse_document(html.into());
            let (mut l, mut fresh) = ([of(&d, "b"), of(&d, "i")].concat(), d.fresh.clone());
            l.sort_unstable();
            fresh.sort_unstable();
            assert!(l.len() > 1 && l == fresh, "{html}: {l:?} {fresh:?}");
        }
        // Scripts change the first one, but not what was written, also where they write themselves.
        let (mut d, mut p) = (Dom::new(), Parser::new("<p><b class=k>1<script></script><p>2<p>3".into()));
        assert!(matches!(p.run(&mut d), Step::Script(_)));
        let b = of(&d, "b")[0];
        d.set_attr(b, "class", "z");
        d.set_attr(b, "onclick", "x");
        p.script_starts();
        p.write("<p>4");
        assert!(matches!(p.run_written(&mut d), Step::More));
        d.set_attr(of(&d, "b")[1], "style", "x");
        assert!(matches!(p.run(&mut d), Step::Done));
        let l = of(&d, "b");
        assert!(l.len() == 4 && d.fresh.is_empty());
        for n in l.into_iter().skip(1) {
            assert!(d.attr(n, "class") == Some("k") && d.attr(n, "onclick").is_none());
        }
    }
    /// The words are those of Chrome, for the same markup.
    #[test]
    fn who_observes_hears_of_every_step() {
        let told = |html: &str| {
            let (mut d, mut p) = (Dom::new(), Parser::new(format!("<!DOCTYPE html><body>{html}")));
            d.news = Some(vec![]);
            assert!(matches!(p.run(&mut d), Step::Done));
            let (mut names, mut count) = (HashMap::<NodeId, String>::default(), HashMap::<&str, u32>::default());
            for n in 1..d.nodes.len() as u32 {
                let name = match &d.n(n).data {
                    Data::Text(t) => t.to_string(),
                    _ => {
                        let c = count.entry(d.tag(n)).or_default();
                        *c += 1;
                        if *c > 1 { format!("{}{c}", d.tag(n)) } else { d.tag(n).into() }
                    }
                };
                names.insert(n, name);
            }
            let of = |n: NodeId, how: &str| if n == 0 { String::new() } else { format!(" {how} {}", names[&n]) };
            let l: Vec<_> = d.news.take().unwrap().iter().map(|n| format!("{} {}{}{}{}", names[&n.parent], if n.came { '+' } else { '-' }, names[&n.node], of(n.prev, "after"), of(n.next, "before"))).collect();
            // The first ones are `html`, `head` and `body`.
            l[3..].join(", ")
        };
        assert_eq!(told("<p><b>1<p>2</b>3</p>"), "body +p, p +b, b +1, body +p2 after p, p2 +b2, b2 +2, p2 +3 after b2");
        assert_eq!(told("<b>1<p>2</b>3</p>4"), "body +b, b +1, b +p after 1, p +2, b -p after 1, body +p after b, p -2, p +b2, p +3 after b2, body +4 after p");
        assert_eq!(
            told("<b>1<i>2<p>3</b>4</i>5</p>"),
            "body +b, b +1, b +i after 1, i +2, i +p after 2, p +3, i -p after 2, body +i2 after b, p -3, p +b2, p +4 after b2, i2 -p, body +p after i2, p -b2 before 4, p -4, p +i3, p +5 after i3"
        );
        assert_eq!(
            told("<b>1<p>2<u>3</u><s>4</s></b>5</p>"),
            "body +b, b +1, b +p after 1, p +2, p +u after 2, u +3, p +s after u, s +4, b -p after 1, body +p after b, p -2 before u, p -u before s, p -s, p +b2, p +5 after b2"
        );
        assert_eq!(
            told("<table><tr><b>1<p>2</b>3<td>4</table>"),
            "body +table, table +tbody, tbody +tr, body +b before table, b +1, b +p after 1, p +2, b -p after 1, body +p after b before table, p -2, p +b2, p +3 after b2, tr +td, td +4"
        );
    }
    #[test]
    fn what_a_second_tag_brings() {
        let of = |html: &str| {
            let mut d = parse_document(html.into());
            let l = std::mem::take(&mut d.late);
            (l.iter().map(|(n, k)| format!("{} {}", d.tag(*n), k.as_str())).collect::<Vec<_>>().join(", "), d.fresh.iter().map(|&n| d.tag(n)).collect::<Vec<_>>().join(", "))
        };
        // Only what was not there before, and only what is to be looked at.
        assert_eq!(of("<body onclick=1><p><body onclick=2 onkeydown=3 title=t style=x><html nonce=n lang=sv>"), ("body onkeydown, body style, html nonce".into(), "body".into()));
        assert_eq!(of("<body><template><body onclick=1></template>"), (String::new(), String::new()));
    }
    #[test]
    fn tables() {
        assert_eq!(body("<table><tr><td>1<td>2</table>x"), "<table><tbody><tr><td>1</td><td>2</td></tr></tbody></table>x");
        assert_eq!(body("<table>oops<tr><td>1</table>"), "oops<table><tbody><tr><td>1</td></tr></tbody></table>");
    }
    #[test]
    fn svg_and_comments() {
        assert_eq!(body("<svg viewbox='0 0 1 1'><lineargradient/><path d=x /></svg><i>y</i>"), "<svg viewBox=\"0 0 1 1\"><linearGradient></linearGradient><path d=\"x\"></path></svg><i>y</i>");
        assert_eq!(body("<body><!--[--><div></div><!--]-->"), "<!--[--><div></div><!--]-->");
    }
    #[test]
    fn entities() {
        assert_eq!(decode_entities("&lt;&copy;&notit;&#x41;&#8364;&bogus;&", false), "<©¬it;A€&bogus;&");
        assert_eq!(decode_entities("?a=1&copy=2", true), "?a=1&copy=2");
    }
    #[test]
    fn forms_around_rows() {
        let d = parse_document("<table><form id=f><tr><td><input></td></tr></form></table><input><div><form id=g></div><input><input form=f></form><input>".into());
        let of: Vec<NodeId> = (1..d.nodes.len() as u32).filter(|&n| d.is_html(n, "input")).map(|n| d.form_of(n)).collect();
        let (f, g) = (d.by_id("f"), d.by_id("g"));
        assert_eq!(of, [f, 0, g, f, 0]);
        assert_eq!(d.n(f).first, 0);
    }
    #[test]
    fn templates_and_fragments() {
        let mut d = Dom::new();
        let f = Parser::parse_fragment(&mut d, "div", Ns::Html, "<tr><td>x</td></tr><template><tr><td>y</td></tr></template>", false);
        let mut o = String::new();
        d.serialize(f, false, &mut o);
        assert_eq!(o, "x<template><tr><td>y</td></tr></template>");
    }
    #[test]
    fn shadow_trees() {
        let tree = |html: &str, shades: bool| {
            let mut d = Dom::new();
            let f = Parser::parse_fragment(&mut d, "div", Ns::Html, html, shades);
            let p = d.n(f).first;
            let (s, mut o) = (d.el(p).map_or(0, |e| e.shadow), String::new());
            d.serialize(p, false, &mut o);
            o.push('|');
            d.serialize(s, false, &mut o);
            (o, d.shades.get(&s).copied(), d.new_shades.len())
        };
        let (open, all) = (Some(shade::DECLARED), Some(shade::DECLARED | shade::CLOSED | shade::FOCUS | shade::CLONABLE | shade::SERIAL));
        assert_eq!(tree("<p><template shadowrootmode=open><b>1</template>2", true), ("2|<b>1</b>".into(), open, 1));
        // It does not have to have an end.
        assert_eq!(tree("<h1>2<template shadowrootmode=Closed shadowrootdelegatesfocus shadowrootclonable shadowrootserializable>1", true), ("2|1".into(), all, 1));
        for (html, shades) in [("<p><template shadowrootmode=open>1</template>", false), ("<p><template shadowrootmode=no>1</template>", true), ("<ul><template shadowrootmode=open>1</template>", true)] {
            let r = tree(html, shades);
            assert!(r.0.contains("1</template>") && r.0.ends_with('|') && r.2 == 0, "{html}: {r:?}");
        }
        // The one that is there stays, and a template in one that is not used is a template.
        assert_eq!(tree("<p><template shadowrootmode=open>1</template><template shadowrootmode=open>2</template>", true).0, "<template shadowrootmode=\"open\">2</template>|1");
        // Copies have it if it lets itself be copied, also without anything else.
        let mut d = Dom::new();
        let f = Parser::parse_fragment(&mut d, "div", Ns::Html, "<p>x<template shadowrootmode=open shadowrootclonable><i>y", true);
        let c = d.clone_node(d.n(f).first, false);
        let (s, mut o) = (d.el(c).unwrap().shadow, String::new());
        d.serialize(s, false, &mut o);
        assert!(d.n(c).first == 0 && o == "<i>y</i>");
        d.free(c);
        assert!(!d.shades.contains_key(&s));
    }
    #[test]
    fn scanning() {
        let html = "<!doctype html><!-- <link id=0> --><!--><link id=1><title><link id=2></title><a href='>'title=\"<link id=3>\"><script id=4 src=x>a<b</scriptx></script ><noscript><link id=5></noscript><template><link id=6><template></template><script id=7></script></template><Base id=8 / ><br/><p a=b/><LINK id=9 rel='a b'><1<link id=10><!x <link id=11></ ><link id=12><style></style><script id=13>";
        for step in [1, 2, 3, 7, 50, 1000] {
            let (mut s, mut l) = (Scan::default(), vec![]);
            for end in (step..html.len()).step_by(step).chain([html.len()]) {
                s.run(&html[..end], |at, name, a, text| {
                    assert_eq!(html.as_bytes()[at - 1], b'>');
                    l.push(format!("{name}{}{text}", a[0].1));
                });
            }
            assert_eq!(l, ["link1", "script4a<b</scriptx>", "base8", "link9", "link10", "link12"], "{step}");
        }
    }
    /// What the parser takes for text, a comment or a part of a drawing is no script or link here either.
    #[test]
    fn scanning_what_is_no_html() {
        let html = "<svg><style><!--</style><script id=1>a</script>--></style><![CDATA[ > <script id=2>b</script> ]]><title>t</title><path d='x'/></svg><link id=3><svg/><link id=4><svg><p><link id=5><math><mi>x</mi></math><link id=6><a ='><!--'><link id=7>--><plaintext><link id=8>";
        for step in [1, 2, 3, 7, 50, 1000] {
            let (mut s, mut l) = (Scan::default(), vec![]);
            for end in (step..html.len()).step_by(step).chain([html.len()]) {
                s.run(&html[..end], |_, name, a, _| l.push(format!("{name}{}", a[0].1)));
            }
            assert_eq!(l, ["link3", "link4", "link5", "link6"], "{step}");
        }
        let d = parse_document(html.into());
        let ids: Vec<&str> = (1..d.nodes.len() as u32).filter(|&n| d.is_html(n, "link") || d.tag(n) == "script").filter_map(|n| d.attr(n, "id")).collect();
        assert_eq!(ids, ["3", "4", "5", "6"]);
    }
    #[test]
    fn plaintext_has_no_end() {
        let text = "b</plaintext><script>x</script>&amp;<!--";
        let html = format!("<p>a<plaintext>{text}");
        let of = |d: &Dom| d.text_content((1..d.nodes.len() as u32).find(|&n| d.is_html(n, "plaintext")).unwrap());
        assert_eq!(of(&parse_document(html.clone())), text);
        // It is the same when the text comes in pieces.
        for step in [1, 3, 8] {
            let (mut d, mut p, mut from) = (Dom::new(), Parser::new(String::new()).open(), 0);
            for end in (step..html.len()).step_by(step).chain([html.len()]) {
                p.push(&html[from..end], end == html.len());
                from = end;
                assert!(matches!(p.run(&mut d), Step::More) == (end < html.len()), "{step} {end}");
            }
            assert_eq!(of(&d), text, "{step}");
        }
        // And when a script writes it and goes on writing.
        let (mut d, mut p) = (Dom::new(), Parser::new("<script>1</script><b>z".into()));
        assert!(matches!(p.run(&mut d), Step::Script(_)));
        let left = p.script_starts();
        p.write("<plaintext>a");
        assert!(matches!(p.run_written(&mut d), Step::More));
        p.write("<i>");
        assert!(matches!(p.run_written(&mut d), Step::More));
        p.script_ends(left);
        assert!(matches!(p.run(&mut d), Step::Done));
        assert_eq!(of(&d), "a<i><b>z");
    }
    #[test]
    fn in_pieces() {
        let html = "<!doctype html><html lang=a><head><title>x &amp; </b> y</title><!-- c -- > --><script>if (a</b) '<\\/scrip';</script ><style>a>b{}</style></head><body class='p>\r\nq'>\r\n\r\n\r<p>one &am; t&eacute;xt<b>2</p>3</b><pre>\nx</pre><svg><![CDATA[a>b]]><path d=x /></svg><textarea>\n<p></textarea><table>oops<tr><td>1</table><1</ x><?y>é<noscript><p></noscript><ul><li>a<li>b</ul>1 <\r\r\n2 &amp; 3 <4 << 5 &lt;<b>6</b> <<i>7</i>< é &eacute; <!---->end &lt";
        let run = |step: usize| {
            let mut dom = Dom::new();
            let mut p = Parser::new(String::new()).open();
            let ends: Vec<usize> = (0..html.len()).step_by(step).skip(1).filter(|i| html.is_char_boundary(*i)).chain([html.len()]).collect();
            let (mut from, mut scripts) = (0, 0);
            for end in ends {
                p.push(&html[from..end], end == html.len());
                from = end;
                loop {
                    match p.run(&mut dom) {
                        Step::Root => unreachable!(),
                        Step::Script(_) => scripts += 1,
                        Step::More => break assert!(end < html.len()),
                        Step::Done => break assert!(end == html.len()),
                    }
                }
            }
            let mut o = String::new();
            dom.serialize(dom.root, false, &mut o);
            (o, scripts)
        };
        let mut whole = String::new();
        let d = parse_document(html.into());
        d.serialize(d.root, false, &mut whole);
        for step in [1, 2, 3, 5, 11, 64, 10_000] {
            assert_eq!(run(step), (whole.clone(), 1), "{step}");
        }
    }
    #[test]
    fn choices() {
        assert_eq!(body("<select><option>a<option>b<optgroup><option>c<optgroup>d<hr></select>e"), "<select><option>a</option><option>b</option><optgroup><option>c</option></optgroup><optgroup>d</optgroup><hr></select>e");
    }
    #[test]
    fn scripts_within_scripts() {
        for (html, want) in [
            ("<!--<script>a</script>b--></script>c", "<!--<script>a</script>b-->"),
            ("<!--<script>a</script >b</script>c", "<!--<script>a</script >b"),
            ("<!--a</script>b-->", "<!--a"),
            ("<!--><script>a</script>b", "<!--><script>a"),
            ("<!-- <scripts>a</script>b", "<!-- <scripts>a"),
            ("a--><!--x--><script></script>", "a--><!--x--><script>"),
        ] {
            let html = format!("<script>{html}");
            for step in [1, 4, 100] {
                let mut l = vec![];
                let mut s = Scan::default();
                (step..html.len()).step_by(step).chain([html.len()]).for_each(|e| s.run(&html[..e], |_, _, _, t| l.push(t.to_string())));
                assert_eq!(l, [want], "{html}");
            }
            let mut d = Dom::new();
            let Step::Script(s) = Parser::new(html).run(&mut d) else { panic!() };
            assert_eq!(d.text_content(s), want);
        }
    }
    #[test]
    fn script_pauses() {
        let mut d = Dom::new();
        let mut p = Parser::new("<script>a<b</script><p>z".into());
        let Step::Script(s) = p.run(&mut d) else { panic!() };
        assert_eq!(d.text_content(s), "a<b");
        p.script_starts();
        p.write("<i>w</i><b id=");
        assert!(matches!(p.run_written(&mut d), Step::More));
        let body = |d: &Dom| {
            let mut o = String::new();
            d.serialize(d.body(), false, &mut o);
            o
        };
        assert_eq!(body(&d), "<i>w</i>");
        p.write("x><script>1</script>&am");
        assert!(matches!(p.run_written(&mut d), Step::Script(_)));
        let left = p.script_starts();
        p.write("<u>n</u>");
        assert!(matches!(p.run_written(&mut d), Step::More));
        p.script_ends(left);
        p.write("p;");
        assert!(matches!(p.run_written(&mut d), Step::More));
        assert!(matches!(p.run(&mut d), Step::Done));
        assert_eq!(body(&d), "<i>w</i><b id=\"x\"><script>1</script><u>n</u>&amp;<p>z</p></b>");
    }
}
