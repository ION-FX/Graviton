//! CSS tokenizer and rule parser. Declarations keep their tokens and are
//! interpreted during the cascade, which gives `var()` and shorthands one path.
use super::select::{parse_selector_list, scope_list, scoped, supported, Around, Sels, Spaces};
use crate::dom::Atom;
use crate::net::url::Url;
use crate::util::{HashMap, HashSet};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(Rc<str>),
    /// `name(`…`)` with its arguments nested.
    Func(Rc<str>, Rc<[Tok]>),
    At(Rc<str>),
    Hash(Rc<str>),
    /// The same for what could not be a name, like `#123`: a colour, but no element.
    HashNo(Rc<str>),
    Str(Rc<str>),
    Url(Rc<str>),
    /// Exact, as a `z-index` has more digits than an `f32` holds.
    Num(f64),
    Pct(f32),
    Dim(f32, Rc<str>),
    Delim(char),
    Comma,
    Colon,
    Semi,
    Ws,
    Paren(Rc<[Tok]>),
    Square(Rc<[Tok]>),
    Curly(Rc<[Tok]>),
    /// A `{}` block without blocks inside, as the range of its text. Only while parsing sheets.
    Raw(u32, u32),
}

impl Tok {
    pub fn is_ident(&self, s: &str) -> bool {
        matches!(self, Tok::Ident(i) if i.eq_ignore_ascii_case(s))
    }
}

struct Lexer<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    /// Names seen so far: style sheets repeat a few of them thousands of times.
    seen: HashSet<Rc<str>>,
    /// Make `Raw` tokens where possible.
    raw: bool,
}

fn name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c >= 0x80
}
fn name_char(c: u8) -> bool {
    name_start(c) || c.is_ascii_digit() || c == b'-'
}

fn lower(n: Cow<str>) -> Cow<str> {
    if n.bytes().any(|c| c.is_ascii_uppercase()) { Cow::Owned(n.to_ascii_lowercase()) } else { n }
}

pub fn tokenize(s: &str) -> Vec<Tok> {
    lex(s, false)
}
fn lex(s: &str, raw: bool) -> Vec<Tok> {
    Lexer { s, b: s.as_bytes(), i: 0, seen: HashSet::default(), raw }.block(0, 0)
}

/// The end of an address without quotes: the next `)` that has no backslash.
fn url_end(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i] != b')' {
        i += 1 + (b[i] == b'\\') as usize;
    }
    i.min(b.len())
}

/// Finds the end of the block that starts at `i`, just like `Lexer::block` would, or gives up
/// if there is another block inside.
fn block_end(b: &[u8], mut i: usize) -> Option<usize> {
    let mut open: Vec<u8> = vec![];
    while let Some(&c) = b.get(i) {
        i += 1;
        match c {
            b'{' => return None,
            b'}' if open.is_empty() => return Some(i - 1),
            b')' | b']' if open.last() == Some(&c) => _ = open.pop(),
            b'[' => open.push(b']'),
            b'(' => {
                let mut k = i;
                while b.get(k).is_some_and(|c| c.is_ascii_whitespace()) {
                    k += 1;
                }
                let url = i >= 4 && b[i - 4..i - 1].eq_ignore_ascii_case(b"url") && !(i >= 5 && (name_char(b[i - 5]) || b[i - 5] == b'\\'));
                if url && !matches!(b.get(k), Some(b'"' | b'\'')) {
                    i = url_end(b, k) + 1;
                } else {
                    open.push(b')');
                }
            }
            b'\\' => i += 1,
            b'/' if b.get(i) == Some(&b'*') => i = b[i + 1..].windows(2).position(|w| w == b"*/").map_or(b.len(), |e| i + e + 3),
            b'"' | b'\'' => {
                while b.get(i).is_some_and(|&x| x != c && x != b'\n') {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            _ => {}
        }
    }
    Some(b.len())
}

impl<'a> Lexer<'a> {
    fn at(&self, o: usize) -> u8 {
        self.b.get(self.i + o).copied().unwrap_or(0)
    }

    fn name(&mut self) -> Cow<'a, str> {
        let from = self.i;
        self.i += self.b[from..].iter().take_while(|&&c| name_char(c)).count();
        if self.at(0) != b'\\' {
            return Cow::Borrowed(&self.s[from..self.i]);
        }
        let mut out = self.s[from..self.i].to_string();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if name_char(c) {
                let st = self.i;
                while self.i < self.b.len() && name_char(self.b[self.i]) {
                    self.i += 1;
                }
                out.push_str(&self.s[st..self.i]);
            } else if c == b'\\' && self.at(1) != b'\n' && self.i + 1 < self.b.len() {
                out.push(self.escape());
            } else {
                break;
            }
        }
        Cow::Owned(out)
    }

    fn share(&mut self, n: Cow<str>) -> Rc<str> {
        if self.b.len() < 4096 {
            return n.into();
        }
        if let Some(r) = self.seen.get(&*n) {
            return r.clone();
        }
        let r: Rc<str> = n.into();
        self.seen.insert(r.clone());
        r
    }

    fn escape(&mut self) -> char {
        self.i += 1;
        let st = self.i;
        while self.i < self.b.len() && self.i - st < 6 && self.b[self.i].is_ascii_hexdigit() {
            self.i += 1;
        }
        if self.i > st {
            let n = u32::from_str_radix(&self.s[st..self.i], 16).unwrap_or(0xfffd);
            if self.at(0).is_ascii_whitespace() {
                self.i += 1;
            }
            return char::from_u32(n).filter(|&c| c != '\0').unwrap_or('\u{fffd}');
        }
        let c = self.s[self.i..].chars().next().unwrap_or('\u{fffd}');
        self.i += c.len_utf8();
        c
    }

    /// `U+0-FF` is one token in the value of `unicode-range` only; elsewhere `u+a` is a selector.
    fn in_range(&self, out: &[Tok]) -> bool {
        out.iter().rev().take_while(|t| **t != Tok::Semi).any(|t| t.is_ident("unicode-range"))
    }

    fn starts_name(&self, o: usize) -> bool {
        let c = self.at(o);
        name_start(c) || c == b'\\' && self.at(o + 1) != b'\n' && self.i + o + 1 < self.b.len() || c == b'-' && (name_start(self.at(o + 1)) || self.at(o + 1) == b'-' || self.at(o + 1) == b'\\')
    }

    fn block(&mut self, close: u8, depth: u32) -> Vec<Tok> {
        // Whatever is in brackets is wanted as a whole.
        let was = self.raw;
        self.raw &= !matches!(close, b')' | b']');
        let out = self.list(close, depth);
        self.raw = was;
        out
    }
    fn list(&mut self, close: u8, depth: u32) -> Vec<Tok> {
        let mut out: Vec<Tok> = Vec::new();
        while self.i < self.b.len() {
            let c = self.b[self.i];
            if c == close && close != 0 {
                self.i += 1;
                break;
            }
            if c | 0x20 == b'u' && self.at(1) == b'+' && self.in_range(&out) {
                let n = self.b[self.i..].iter().take_while(|&&c| c.is_ascii_hexdigit() || matches!(c, b'u' | b'U' | b'+' | b'-' | b'?')).count();
                out.push(Tok::Ident(self.s[self.i..self.i + n].into()));
                self.i += n;
                continue;
            }
            match c {
                b' ' | b'\t' | b'\n' | b'\r' | 0x0c => {
                    while self.at(0).is_ascii_whitespace() {
                        self.i += 1;
                    }
                    if out.last() != Some(&Tok::Ws) {
                        out.push(Tok::Ws);
                    }
                }
                b'/' if self.at(1) == b'*' => {
                    self.i = self.s[self.i + 2..].find("*/").map_or(self.b.len(), |e| self.i + e + 4);
                }
                b'"' | b'\'' => {
                    self.i += 1;
                    let mut s = String::new();
                    while self.i < self.b.len() && self.b[self.i] != c && self.b[self.i] != b'\n' {
                        if self.b[self.i] == b'\\' {
                            if self.at(1) == b'\n' {
                                self.i += 2;
                            } else if self.i + 1 >= self.b.len() {
                                self.i += 1;
                            } else {
                                s.push(self.escape());
                            }
                        } else {
                            let ch = self.s[self.i..].chars().next().unwrap();
                            s.push(ch);
                            self.i += ch.len_utf8();
                        }
                    }
                    self.i = (self.i + 1).min(self.b.len());
                    out.push(Tok::Str(s.into()));
                }
                b'(' | b'[' | b'{' => {
                    self.i += 1;
                    if let Some(e) = if self.raw && c == b'{' { block_end(self.b, self.i) } else { None } {
                        out.push(Tok::Raw(self.i as u32, e as u32));
                        self.i = (e + 1).min(self.b.len());
                        continue;
                    }
                    let inner: Rc<[Tok]> = if depth > 200 { Rc::new([]) } else { self.block(if c == b'(' { b')' } else { c + 2 }, depth + 1).into() };
                    out.push(match c {
                        b'(' => Tok::Paren(inner),
                        b'[' => Tok::Square(inner),
                        _ => Tok::Curly(inner),
                    });
                }
                b')' | b']' | b'}' => {
                    self.i += 1;
                    out.push(Tok::Delim(c as char));
                }
                b',' => {
                    self.i += 1;
                    out.push(Tok::Comma)
                }
                b':' => {
                    self.i += 1;
                    out.push(Tok::Colon)
                }
                b';' => {
                    self.i += 1;
                    out.push(Tok::Semi)
                }
                b'<' if self.s[self.i..].starts_with("<!--") => self.i += 4,
                b'-' if self.s[self.i..].starts_with("-->") => self.i += 3,
                b'#' if name_char(self.at(1)) || self.at(1) == b'\\' => {
                    self.i += 1;
                    let id = self.starts_name(0);
                    let n = self.name();
                    let n = self.share(n);
                    out.push(if id { Tok::Hash(n) } else { Tok::HashNo(n) });
                }
                b'@' if self.starts_name(1) => {
                    self.i += 1;
                    out.push(Tok::At(self.name().to_ascii_lowercase().into()));
                }
                _ if c.is_ascii_digit()
                    || c == b'.' && self.at(1).is_ascii_digit()
                    || matches!(c, b'+' | b'-') && (self.at(1).is_ascii_digit() || self.at(1) == b'.' && self.at(2).is_ascii_digit()) =>
                {
                    let st = self.i;
                    self.i += 1;
                    let mut dot = c == b'.';
                    while self.at(0).is_ascii_digit() || (self.at(0) == b'.' && !dot && self.at(1).is_ascii_digit()) {
                        dot |= self.at(0) == b'.';
                        self.i += 1;
                    }
                    if matches!(self.at(0), b'e' | b'E') && (self.at(1).is_ascii_digit() || matches!(self.at(1), b'+' | b'-') && self.at(2).is_ascii_digit()) {
                        self.i += 2;
                        while self.at(0).is_ascii_digit() {
                            self.i += 1;
                        }
                    }
                    let x: f64 = self.s[st..self.i].parse().unwrap_or(0.);
                    let n = x as f32;
                    if self.at(0) == b'%' {
                        self.i += 1;
                        out.push(Tok::Pct(n));
                    } else if self.starts_name(0) {
                        let u = lower(self.name());
                        out.push(Tok::Dim(n, self.share(u)));
                    } else {
                        out.push(Tok::Num(x));
                    }
                }
                _ if self.starts_name(0) => {
                    let n = self.name();
                    if self.at(0) == b'(' {
                        self.i += 1;
                        if n.eq_ignore_ascii_case("url") {
                            while self.at(0).is_ascii_whitespace() {
                                self.i += 1;
                            }
                            if !matches!(self.at(0), b'"' | b'\'') {
                                let e = url_end(self.b, self.i);
                                let u = self.s[self.i..e].trim_end();
                                if u.contains('\\') {
                                    let mut l = Lexer { s: u, b: u.as_bytes(), i: 0, seen: HashSet::default(), raw: false };
                                    let mut o = String::new();
                                    while let Some(c) = l.s.get(l.i..).and_then(|s| s.chars().next()) {
                                        if c == '\\' {
                                            o.push(l.escape());
                                        } else {
                                            o.push(c);
                                            l.i += c.len_utf8();
                                        }
                                    }
                                    out.push(Tok::Url(o.into()));
                                } else {
                                    out.push(Tok::Url(u.into()));
                                }
                                self.i = (e + 1).min(self.b.len());
                                continue;
                            }
                            let inner = self.block(b')', depth + 1);
                            let u = inner.iter().find_map(|t| if let Tok::Str(s) = t { Some(s.clone()) } else { None });
                            out.push(Tok::Url(u.unwrap_or_else(|| "".into())));
                            continue;
                        }
                        let inner: Rc<[Tok]> = if depth > 200 { Rc::new([]) } else { self.block(b')', depth + 1).into() };
                        let n = if n.starts_with("--") { n } else { lower(n) };
                        out.push(Tok::Func(self.share(n), inner));
                    } else {
                        out.push(Tok::Ident(self.share(n)));
                    }
                }
                _ => {
                    let ch = self.s[self.i..].chars().next().unwrap();
                    self.i += ch.len_utf8();
                    out.push(Tok::Delim(ch));
                }
            }
        }
        out
    }
}

pub fn trim(mut t: &[Tok]) -> &[Tok] {
    while let [Tok::Ws, r @ ..] = t {
        t = r;
    }
    while let [r @ .., Tok::Ws] = t {
        t = r;
    }
    t
}

pub fn split_comma(t: &[Tok]) -> Vec<&[Tok]> {
    t.split(|t| *t == Tok::Comma).map(trim).collect()
}

/// A name so that it reads as the same name again.
pub fn name_css(n: &str) -> String {
    let mut s = String::new();
    for (i, c) in n.chars().enumerate() {
        match c {
            '\0' => s.push('\u{fffd}'),
            '\x01'..='\x1f' | '\x7f' => s += &format!("\\{:x} ", c as u32),
            '0'..='9' if i == 0 || i == 1 && n.starts_with('-') => s += &format!("\\{:x} ", c as u32),
            '-' if n.len() == 1 => s += "\\-",
            '-' | '_' | '\u{80}'.. => s.push(c),
            c if c.is_ascii_alphanumeric() => s.push(c),
            c => s.extend(['\\', c]),
        }
    }
    s
}

/// Serialises tokens back to text (custom properties, CSSOM getters).
pub fn to_css(t: &[Tok]) -> String {
    let mut s = String::new();
    for t in t {
        match t {
            Tok::Ident(i) => s += i,
            Tok::Func(n, a) => s += &format!("{n}({})", to_css(a)),
            Tok::At(n) => s += &format!("@{n}"),
            Tok::Hash(h) | Tok::HashNo(h) => s += &format!("#{h}"),
            // Scripts read `--sizes: '{"small": 1}'` as JSON.
            Tok::Str(v) if v.starts_with(['{', '[']) && v.contains('"') && !v.contains(['\'', '\\', '\n']) => s += &format!("'{v}'"),
            Tok::Str(v) => s += &format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")),
            Tok::Url(u) => s += &format!("url(\"{u}\")"),
            Tok::Num(n) => s += &n.to_string(),
            Tok::Pct(n) => s += &format!("{n}%"),
            Tok::Dim(n, u) => s += &format!("{n}{u}"),
            Tok::Delim(c) => s.push(*c),
            Tok::Comma => s.push(','),
            Tok::Colon => s.push(':'),
            Tok::Semi => s.push(';'),
            Tok::Ws => s.push(' '),
            Tok::Paren(a) => s += &format!("({})", to_css(a)),
            Tok::Square(a) => s += &format!("[{}]", to_css(a)),
            Tok::Curly(a) => s += &format!("{{{}}}", to_css(a)),
            Tok::Raw(..) => {}
        }
    }
    s
}

pub fn has_var(t: &[Tok]) -> bool {
    t.iter().any(|t| match t {
        Tok::Func(n, a) => &**n == "var" || &**n == "env" || has_var(a),
        Tok::Paren(a) | Tok::Square(a) | Tok::Curly(a) => has_var(a),
        _ => false,
    })
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub prop: Atom,
    pub value: Rc<[Tok]>,
    pub important: bool,
    pub var: bool,
}

/// The text of a style sheet and the address that `url()` is relative to.
#[derive(Debug)]
pub struct Text {
    css: Arc<Mutex<Css>>,
    base: Option<Url>,
}
/// Once a page has settled, little of its style sheets is still needed: `pack_texts`.
#[derive(Debug)]
enum Css {
    Plain(Arc<str>),
    Packed {
        /// `CHUNK` bytes each, compressed one by one.
        chunks: Vec<Box<[u8]>>,
        /// Those that were needed again, until the next `pack_texts`.
        open: HashMap<usize, Vec<u8>>,
    },
}
const CHUNK: usize = 32 << 10;

thread_local! {
    /// The longer texts of the sheets of this thread.
    static TEXTS: RefCell<Vec<Weak<Text>>> = const { RefCell::new(vec![]) };
}

/// How much memory the texts of style sheets take.
pub fn text_bytes() -> usize {
    let size = |t: &Weak<Text>| match &*t.upgrade()?.css.lock().unwrap() {
        Css::Plain(s) => Some(s.len()),
        Css::Packed { chunks, open } => Some(chunks.iter().map(|c| c.len()).sum::<usize>() + open.values().map(|c| c.len()).sum::<usize>()),
    };
    TEXTS.with_borrow(|l| l.iter().filter_map(size).sum())
}

/// Compresses the texts of style sheets, on another thread.
pub fn pack_texts() {
    let mut plain = vec![];
    TEXTS.with_borrow_mut(|l| {
        l.retain(|t| {
            let Some(t) = t.upgrade() else { return false };
            match &mut *t.css.lock().unwrap() {
                Css::Plain(s) => plain.push((t.css.clone(), s.clone())),
                Css::Packed { open, .. } => *open = HashMap::default(),
            }
            true
        })
    });
    if plain.is_empty() {
        return;
    }
    let pack = move || {
        for (css, s) in plain {
            let chunks = s.as_bytes().chunks(CHUNK).map(|c| miniz_oxide::deflate::compress_to_vec(c, 4).into()).collect();
            // The page may be looking at the text right now.
            *css.lock().unwrap() = Css::Packed { chunks, open: HashMap::default() };
        }
    };
    let _ = std::thread::Builder::new().name("pack".into()).spawn(pack);
}

/// The declarations of a rule. Most rules of a sheet never match anything, so they stay text
/// until they are asked for.
#[derive(Clone, Debug)]
pub struct Block {
    list: OnceCell<Rc<Box<[Decl]>>>,
    text: Option<(Rc<Text>, u32, u32)>,
}
impl Block {
    fn new(l: Vec<Decl>) -> Rc<Block> {
        Rc::new(Block { list: OnceCell::from(Rc::new(l.into())), text: None })
    }
    pub fn empty() -> Rc<Block> {
        Self::new(vec![])
    }
}
impl std::ops::Deref for Block {
    type Target = [Decl];
    fn deref(&self) -> &[Decl] {
        self.list.get_or_init(|| Rc::new(self.text.as_ref().map_or(vec![], |(t, a, b)| parse_decls(&t.toks(*a, *b))).into()))
    }
}
impl Text {
    fn new(css: &str, base: Option<&Url>) -> Rc<Text> {
        let t = Rc::new(Text { css: Arc::new(Mutex::new(Css::Plain(css.into()))), base: base.cloned() });
        if css.len() > CHUNK / 4 {
            TEXTS.with_borrow_mut(|l| l.push(Rc::downgrade(&t)));
        }
        t
    }
    fn read<T>(&self, a: u32, b: u32, f: impl FnOnce(&str) -> T) -> T {
        let (a, b) = (a as usize, b as usize);
        match &mut *self.css.lock().unwrap() {
            Css::Plain(s) => f(&s[a..b]),
            Css::Packed { chunks, open } => {
                let mut v = Vec::with_capacity(b - a);
                for i in a / CHUNK..b.div_ceil(CHUNK) {
                    let c = open.entry(i).or_insert_with(|| miniz_oxide::inflate::decompress_to_vec(&chunks[i]).unwrap_or_default());
                    let at = i * CHUNK;
                    v.extend_from_slice(c.get(a.max(at) - at..b.min(at + CHUNK) - at).unwrap_or_default());
                }
                f(&String::from_utf8_lossy(&v))
            }
        }
    }
    fn toks(&self, a: u32, b: u32) -> Vec<Tok> {
        let mut t = self.read(a, b, tokenize);
        if let Some(b) = &self.base {
            rebase(&mut t, b);
        }
        t
    }
}

#[derive(Clone, Debug)]
pub struct Keyframe {
    pub at: f32,
    pub decls: Rc<[Decl]>,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub url: String,
    pub media: Rc<[Tok]>,
    pub layer: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Property {
    pub name: Atom,
    pub inherits: bool,
    pub syntax: Option<super::syntax::Syntax>,
    pub initial: Option<Rc<[Tok]>>,
}

/// Nearly all are of the first kind, so the others may not make it larger.
#[derive(Clone, Debug)]
pub enum Rule {
    Style { sels: Sels, decls: Rc<Block>, layer: u32 },
    Media(Box<(Rc<[Tok]>, Vec<Rule>)>),
    /// `@container` query (name, condition).
    Container(Box<(Option<Atom>, Rc<[Tok]>, Vec<Rule>)>),
    /// `@scope` (where it begins, where it ends). Without the first it is about the element around the sheet.
    Scope(Box<(Option<Sels>, Sels, Vec<Rule>)>),
    Import(Box<Import>),
    /// A layer is named here.
    Layer(u32),
    Keyframes(Atom, Rc<Vec<Keyframe>>),
    FontFace(Rc<Vec<Decl>>),
    Property(Box<Property>),
    /// `@position-try`: another place for a box that does not fit.
    Place(Atom, Rc<Vec<Decl>>, u32),
}
impl Rule {
    /// Whether there is an `@scope` in it that is about the element around the sheet.
    pub fn is_about_place(&self) -> bool {
        match self {
            Rule::Media(b) => b.1.iter().any(Rule::is_about_place),
            Rule::Container(b) => b.2.iter().any(Rule::is_about_place),
            Rule::Scope(b) => b.0.is_none() || b.2.iter().any(Rule::is_about_place),
            _ => false,
        }
    }
}
const _: () = assert!(size_of::<Rule>() == 24 && size_of::<super::select::Simple>() == 16);

/// Cascade layer order, shared by every sheet of a document.
#[derive(Default, Debug)]
pub struct Layers {
    pub names: Vec<String>,
    /// How many times one was asked for.
    asked: usize,
    /// As the sheets of the page name them; what is missing comes after that.
    pub order: Vec<u32>,
}
impl Layers {
    /// Layers get increasing numbers; unlayered rules use `u32::MAX`.
    pub fn get(&mut self, name: &str) -> u32 {
        self.asked += 1;
        if let Some(i) = self.names.iter().position(|n| n == name) {
            return i as u32;
        }
        self.names.push(name.into());
        self.names.len() as u32 - 1
    }
    /// Sort key: a nested layer `a.b` ranks just below its parent `a`.
    pub fn rank(&self) -> Vec<u32> {
        let mut order: Vec<usize> = (0..self.names.len()).collect();
        let mut at: Vec<usize> = order.iter().map(|i| self.order.len() + i).collect();
        self.order.iter().enumerate().for_each(|(p, &i)| at[i as usize] = p);
        let key = |i: usize| -> Vec<usize> {
            let n = &self.names[i];
            let mut k = vec![];
            let mut p = String::new();
            for part in n.split('.') {
                if !p.is_empty() {
                    p.push('.');
                }
                p += part;
                k.push(at[self.names.iter().position(|x| *x == p).unwrap_or(i)]);
            }
            k.push(usize::MAX);
            k
        };
        order.sort_by_key(|&i| key(i));
        let mut r = vec![0; order.len()];
        for (rank, i) in order.into_iter().enumerate() {
            r[i] = rank as u32;
        }
        r
    }
}

pub struct SheetParser<'a> {
    pub layers: &'a mut Layers,
    anon: u32,
    text: Rc<Text>,
    spaces: Spaces,
    stage: u8,
}

pub fn parse_sheet(css: &str, layers: &mut Layers, layer: Option<u32>) -> Vec<Rule> {
    parse_sheet_at(css, None, layers, layer)
}

/// Makes `url()` tokens absolute against the sheet they were written in, and the strings that are addresses.
fn rebase(t: &mut [Tok], base: &Url) {
    let mut import = false;
    for t in t {
        let after = import;
        import = matches!(t, Tok::At(n) if n.eq_ignore_ascii_case("import")) || after && *t == Tok::Ws;
        match t {
            Tok::Str(u) if after => {
                if let Some(a) = base.join(u) {
                    *t = Tok::Url(a.to_string().into());
                }
            }
            Tok::Func(n, a) if n.trim_start_matches("-webkit-") == "image-set" => {
                let mut v = a.to_vec();
                for t in &mut v {
                    if let Tok::Str(u) = t {
                        *t = Tok::Url(u.clone());
                    }
                }
                rebase(&mut v, base);
                *a = v.into();
            }
            Tok::Url(u) if !u.is_empty() && !u.starts_with('#') && !u.starts_with("data:") => {
                if let Some(a) = base.join(u) {
                    *t = Tok::Url(a.to_string().into());
                }
            }
            Tok::Func(_, a) | Tok::Paren(a) | Tok::Square(a) | Tok::Curly(a) => {
                fn has(t: &[Tok]) -> bool {
                    t.iter().any(|t| match t {
                        Tok::Url(_) => true,
                        Tok::Func(_, a) | Tok::Paren(a) | Tok::Square(a) | Tok::Curly(a) => has(a),
                        _ => false,
                    })
                }
                if has(a) {
                    let mut v = a.to_vec();
                    rebase(&mut v, base);
                    *a = v.into();
                }
            }
            _ => {}
        }
    }
}

pub fn parse_sheet_at(css: &str, base: Option<&Url>, layers: &mut Layers, layer: Option<u32>) -> Vec<Rule> {
    parse_rules(css, true, base, layers, layer)
}

/// A linked sheet that this thread has read.
struct Kept {
    rules: Rc<Vec<Rule>>,
    base: Url,
    layer: Option<u32>,
    /// The names of layers before and after, if it has any: rules refer to them by number.
    layers: Option<[Vec<String>; 2]>,
}
thread_local! {
    /// By the text. The pages of a site share their sheets, and so also what was found out about
    /// their declarations.
    static KEPT: RefCell<HashMap<u64, Kept>> = RefCell::default();
}
/// Like `parse_sheet_at`, for sheets that the next page may bring along again.
pub fn linked_sheet(css: &str, base: &Url, layers: &mut Layers, layer: Option<u32>) -> Rc<Vec<Rule>> {
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        css.hash(&mut h);
        h.finish()
    };
    let had = KEPT.with_borrow(|l| {
        let k = l.get(&key).filter(|k| k.base == *base && k.layer == layer)?;
        if let Some([was, now]) = &k.layers {
            if *was != layers.names {
                return None;
            }
            layers.names.clone_from(now);
        }
        Some(k.rules.clone())
    });
    if let Some(r) = had {
        return r;
    }
    let (was, asked) = (layers.names.clone(), layers.asked);
    let rules = Rc::new(parse_sheet_at(css, Some(base), layers, layer));
    let layers = (layers.asked != asked || layer.is_some()).then(|| [was, layers.names.clone()]);
    KEPT.with_borrow_mut(|l| {
        if l.len() >= 64 {
            l.retain(|_, k| Rc::strong_count(&k.rules) > 1);
        }
        l.insert(key, Kept { rules: rules.clone(), base: base.clone(), layer, layers });
    });
    rules
}
/// Drops kept sheets that no page uses.
pub fn forget_sheets() {
    KEPT.with_borrow_mut(|l| l.retain(|_, k| Rc::strong_count(&k.rules) > 1));
}

/// With `lazy`, declarations are looked at when a rule first matches.
fn parse_rules(css: &str, lazy: bool, base: Option<&Url>, layers: &mut Layers, layer: Option<u32>) -> Vec<Rule> {
    let mut toks = lex(css, lazy);
    if let Some(b) = base {
        rebase(&mut toks, b);
    }
    let mut p = SheetParser { anon: layers.names.len() as u32, layers, text: Text::new(css, base), spaces: Spaces::default(), stage: 0 };
    let name = layer.map(|l| p.layers.names[l as usize].clone());
    p.rules(&toks, layer.unwrap_or(u32::MAX), name.as_deref(), None)
}

pub fn parse_decls(t: &[Tok]) -> Vec<Decl> {
    t.split(|t| *t == Tok::Semi).filter_map(parse_decl).collect()
}

/// `transform` for `-webkit-transform`: other browsers take them for the same property, too.
pub fn plain_name(p: &str) -> &str {
    let Some(n) = p.strip_prefix("-webkit-") else { return p };
    match n {
        "margin-start" => return "margin-inline-start",
        "margin-end" => return "margin-inline-end",
        "margin-before" => return "margin-block-start",
        "margin-after" => return "margin-block-end",
        "padding-before" => return "padding-block-start",
        "padding-after" => return "padding-block-end",
        "padding-start" => return "padding-inline-start",
        "padding-end" => return "padding-inline-end",
        _ => {}
    }
    let known = matches!(n.split('-').next(), Some("transform" | "transition" | "animation" | "filter" | "flex" | "align" | "justify" | "order" | "mask" | "perspective" | "backface" | "clip" | "opacity" | "user" | "appearance" | "columns" | "column" | "shape"))
        || matches!(n, "border-image" | "box-shadow" | "box-sizing" | "background-size" | "background-clip" | "background-origin" | "text-size-adjust" | "print-color-adjust")
        || n.starts_with("border-") && n.ends_with("radius");
    if known && !n.starts_with("mask-box") && !n.starts_with("column-break") { n } else { p }
}

pub fn parse_decl(d: &[Tok]) -> Option<Decl> {
    let d = trim(d);
    let Some(Tok::Ident(name)) = d.first() else { return None };
    let rest = trim(&d[1..]);
    let Some(Tok::Colon) = rest.first() else { return None };
    let mut v = trim(&rest[1..]);
    let mut important = false;
    if let Some(i) = v.iter().rposition(|t| *t == Tok::Delim('!')) {
        if matches!(trim(&v[i + 1..]), [t] if t.is_ident("important")) {
            important = true;
            v = trim(&v[..i]);
        }
        // `red !ie` was meant for others.
        if v.contains(&Tok::Delim('!')) {
            return None;
        }
    }
    let custom = name.starts_with("--");
    if v.is_empty() && !custom {
        return None;
    }
    let prop = if custom { Atom::new(name) } else { Atom::new(match plain_name(&name.to_ascii_lowercase()) { "grid-gap" => "gap", "grid-row-gap" => "row-gap", "grid-column-gap" => "column-gap", p => p }) };
    Some(Decl { prop, value: v.into(), important, var: has_var(v) })
}

impl Spaces {
    /// Takes what comes after `@namespace`.
    fn declare(&mut self, t: &[Tok]) {
        let (n, t) = match t {
            [Tok::Ident(n), r @ ..] => (Some(n), trim(r)),
            t => (None, t),
        };
        let [Tok::Str(s) | Tok::Url(s)] = t else { return };
        match n {
            Some(n) => self.named.push((Atom::new(n), Atom::new(s))),
            None => self.own = Some(Atom::new(s)),
        }
    }
}

const RULES: &[&str] = &[
    "media", "supports", "container", "layer", "scope", "keyframes", "-webkit-keyframes", "font-face", "page", "property", "counter-style", "starting-style", "font-feature-values", "font-palette-values", "view-transition",
    "position-try",
];
/// How far a sheet has come: at first there can be `@import`, then `@namespace`, and after other rules none
/// of them. What it is after an at-rule, or `None` if that comes too late to count.
fn stage(now: u8, name: &str, block: bool) -> Option<u8> {
    match name {
        "import" => (now < 2).then_some(1),
        "namespace" => (now < 3).then_some(2),
        "layer" if !block => Some(if now == 1 { 2 } else { now }),
        _ if RULES.contains(&name) => Some(3),
        _ => Some(now),
    }
}
/// The rules in the text of a sheet as scripts see them, without those that do not count: selectors that are
/// none, at-rules that nobody knows, and `@import` or `@namespace` after other rules. `nested` is text from within `@media` and the like.
pub fn valid_rules(mut l: Vec<String>, nested: bool) -> Vec<String> {
    let (mut spaces, mut at) = (Spaces { any: nested, ..Spaces::default() }, if nested { 3 } else { 0 });
    let around = scoped();
    l.retain(|t| {
        if let Some(r) = t.strip_prefix('@') {
            let n = r.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(r.len());
            let name = r[..n].to_ascii_lowercase();
            let Some(s) = stage(at, &name, r.contains('{')) else { return false };
            at = s;
            if name == "namespace" {
                spaces.declare(trim(&tokenize(r[n..].trim_end_matches(';'))));
            }
            if name == "position-try" && before_block(&r[n..]).and_then(|t| place_name(&tokenize(t))).is_none() {
                return false;
            }
            // Those in the margins of a page are only within others.
            let margin = nested && ["top-", "bottom-", "left-", "right-"].iter().any(|p| name.starts_with(p));
            return RULES.contains(&name.as_str()) || margin || matches!(name.as_str(), "import" | "namespace");
        }
        let ok = before_block(t).is_some_and(|s| parse_selector_list(&tokenize(s), Around::new(nested.then_some(&around), &spaces)).is_some());
        if ok {
            at = 3;
        }
        ok
    });
    l
}
/// The name of a `@position-try`.
fn place_name(t: &[Tok]) -> Option<Atom> {
    match trim(t) {
        [Tok::Ident(n)] if n.starts_with("--") => Some(Atom::new(n)),
        _ => None,
    }
}
/// What stands before the first `{` that is in neither quotes nor brackets.
pub fn before_block(t: &str) -> Option<&str> {
    let (b, mut i, mut depth) = (t.as_bytes(), 0, 0);
    while i < b.len() {
        match b[i] {
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    i += 1 + (b[i] == b'\\') as usize;
                }
            }
            b'\\' => i += 1,
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' if depth <= 0 => return t.get(..i),
            _ => {}
        }
        i += 1;
    }
    None
}

impl SheetParser<'_> {
    /// The tokens in a block.
    fn body(&self, t: &Tok) -> Option<Rc<[Tok]>> {
        match t {
            Tok::Curly(b) => Some(b.clone()),
            Tok::Raw(a, b) => Some(self.text.toks(*a, *b).into()),
            _ => None,
        }
    }
    /// A declaration whose value may contain blocks.
    fn custom(&self, t: &[Tok]) -> Option<Decl> {
        fn open(p: &SheetParser, t: &Tok) -> Tok {
            match p.body(t) {
                Some(b) => Tok::Curly(b.iter().map(|t| open(p, t)).collect()),
                None => t.clone(),
            }
        }
        parse_decl(&t.iter().map(|t| open(self, t)).collect::<Vec<_>>())
    }

    fn layer_name(&mut self, parent: Option<&str>, name: Option<String>) -> String {
        let n = name.unwrap_or_else(|| {
            self.anon += 1;
            format!("<anon{}>", self.anon)
        });
        match parent {
            Some(p) => format!("{p}.{n}"),
            None => n,
        }
    }

    /// Parses a rule list. `parent` carries the selectors of an enclosing style rule (nesting).
    fn rules(&mut self, t: &[Tok], layer: u32, lname: Option<&str>, parent: Option<&Sels>) -> Vec<Rule> {
        let mut out = vec![];
        let mut i = 0;
        let mut pending: Vec<Decl> = vec![];
        macro_rules! flush {
            () => {
                if !pending.is_empty() {
                    if let Some(p) = parent {
                        out.push(Rule::Style { sels: p.clone(), decls: Block::new(std::mem::take(&mut pending)), layer });
                    }
                }
            };
        }
        while i < t.len() {
            match &t[i] {
                Tok::Ws => i += 1,
                // Between rules a semicolon spoils the next one, as in other browsers.
                Tok::Semi if parent.is_some() => i += 1,
                Tok::At(name) => {
                    let st = i + 1;
                    let mut e = st;
                    while e < t.len() && !matches!(t[e], Tok::Semi | Tok::Curly(_) | Tok::Raw(..)) {
                        e += 1;
                    }
                    let prelude = trim(&t[st..e]);
                    let body = t.get(e).and_then(|t| self.body(t));
                    i = e + 1;
                    flush!();
                    self.at_rule(name, prelude, body, layer, lname, parent, &mut out);
                }
                _ => {
                    let st = i;
                    // Inside a style rule, `a:b;` is a declaration and `a:b {` is a nested rule.
                    while i < t.len() && !matches!(t[i], Tok::Curly(_) | Tok::Raw(..)) && !(parent.is_some() && t[i] == Tok::Semi) {
                        i += 1;
                    }
                    let prelude = trim(&t[st..i]);
                    let custom = matches!(prelude, [Tok::Ident(n), Tok::Colon, ..] if n.starts_with("--"));
                    if parent.is_some() && custom {
                        while i < t.len() && t[i] != Tok::Semi {
                            i += 1;
                        }
                        pending.extend(self.custom(&t[st..i]));
                        i += 1;
                        continue;
                    }
                    match t.get(i) {
                        Some(&Tok::Raw(a, b)) => {
                            i += 1;
                            if self.text.read(a, b, |s| s.trim().is_empty()) {
                                if self.stage < 3 && parse_selector_list(prelude, Around::new(parent, &self.spaces)).is_some() {
                                    self.stage = 3;
                                }
                                continue;
                            }
                            if let Some(s) = parse_selector_list(prelude, Around::new(parent, &self.spaces)) {
                                self.stage = 3;
                                flush!();
                                let decls = Rc::new(Block { list: OnceCell::new(), text: Some((self.text.clone(), a, b)) });
                                out.push(Rule::Style { sels: Rc::new(s.into()), decls, layer });
                            }
                        }
                        Some(Tok::Curly(b)) => {
                            i += 1;
                            if let Some(s) = parse_selector_list(prelude, Around::new(parent, &self.spaces)) {
                                self.stage = 3;
                                flush!();
                                let sels = Rc::new(s.into());
                                out.extend(self.rules(b, layer, lname, Some(&sels)));
                            }
                        }
                        _ => {
                            if parent.is_some() {
                                pending.extend(parse_decl(prelude));
                            }
                            i += 1;
                        }
                    }
                }
            }
        }
        flush!();
        out.shrink_to_fit();
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn at_rule(&mut self, name: &str, prelude: &[Tok], body: Option<Rc<[Tok]>>, layer: u32, lname: Option<&str>, parent: Option<&Sels>, out: &mut Vec<Rule>) {
        match stage(self.stage, name, body.is_some()) {
            Some(s) => self.stage = s,
            None => return,
        }
        match (name, body) {
            ("namespace", None) => self.spaces.declare(prelude),
            ("media", Some(b)) => {
                let r = self.rules(&b, layer, lname, parent);
                out.push(Rule::Media(Box::new((prelude.into(), r))));
            }
            ("supports", Some(b)) => {
                if supports(prelude) {
                    out.extend(self.rules(&b, layer, lname, parent));
                }
            }
            ("container", Some(b)) => {
                let (n, cond) = match prelude {
                    [Tok::Ident(n), r @ ..] if !n.eq_ignore_ascii_case("not") => (Some(Atom::new(n)), trim(r)),
                    p => (None, p),
                };
                let r = self.rules(&b, layer, lname, parent);
                out.push(Rule::Container(Box::new((n, cond.into(), r))));
            }
            ("scope", Some(b)) => {
                let (start, to) = match prelude {
                    [Tok::Paren(a), r @ ..] => (Some(a), trim(r)),
                    p => (None, p),
                };
                let end = match to {
                    [] => None,
                    [t, r @ ..] if t.is_ident("to") => match trim(r) {
                        [Tok::Paren(a)] => Some(a),
                        _ => return,
                    },
                    _ => return,
                };
                let inner = scoped();
                let start = start.map(|a| scope_list(a, Around::new(parent, &self.spaces)));
                let end = end.map_or(Some(Rc::new([].into())), |a| scope_list(a, Around::new(Some(&inner), &self.spaces)));
                if let (None | Some(Some(_)), Some(end)) = (&start, end) {
                    let r = self.rules(&b, layer, lname, Some(&inner));
                    out.push(Rule::Scope(Box::new((start.flatten(), end, r))));
                }
            }
            ("layer", b) => {
                let names: Vec<String> = split_comma(prelude).iter().filter(|n| !n.is_empty()).map(|n| to_css(n)).collect();
                match b {
                    None => {
                        // Nothing to say within a style rule.
                        for n in names.into_iter().filter(|_| parent.is_none()) {
                            let n = self.layer_name(lname, Some(n));
                            out.push(Rule::Layer(self.layers.get(&n)));
                        }
                    }
                    Some(b) => {
                        let n = self.layer_name(lname, names.into_iter().next());
                        // Register parents first so ranks nest correctly.
                        let mut p = String::new();
                        for part in n.split('.') {
                            if !p.is_empty() {
                                p.push('.');
                            }
                            p += part;
                            out.push(Rule::Layer(self.layers.get(&p)));
                        }
                        let id = self.layers.get(&n);
                        out.extend(self.rules(&b, id, Some(&n), parent));
                    }
                }
            }
            ("import", None) => {
                let url = match prelude.first() {
                    Some(Tok::Str(s) | Tok::Url(s)) => s.to_string(),
                    _ => return,
                };
                let mut rest = trim(&prelude[1..]);
                let mut l = (layer != u32::MAX).then_some(layer);
                match rest.first() {
                    Some(t) if t.is_ident("layer") => {
                        let n = self.layer_name(lname, None);
                        l = Some(self.layers.get(&n));
                        rest = trim(&rest[1..]);
                    }
                    Some(Tok::Func(n, a)) if &**n == "layer" => {
                        let n = self.layer_name(lname, Some(to_css(trim(a))));
                        l = Some(self.layers.get(&n));
                        rest = trim(&rest[1..]);
                    }
                    _ => {}
                }
                if let Some(Tok::Func(n, a)) = rest.first() {
                    if &**n == "supports" {
                        if !supports(a) && !supports(&[Tok::Paren(a.clone())]) {
                            return;
                        }
                        rest = trim(&rest[1..]);
                    }
                }
                out.extend(l.map(Rule::Layer));
                out.push(Rule::Import(Box::new(Import { url, media: rest.into(), layer: l })));
            }
            ("keyframes" | "-webkit-keyframes", Some(b)) => {
                let name = match prelude.first() {
                    Some(Tok::Ident(n) | Tok::Str(n)) => Atom::new(n),
                    _ => return,
                };
                let mut frames = vec![];
                let mut st = 0;
                for (i, t) in b.iter().enumerate() {
                    if let Some(d) = self.body(t) {
                        let decls: Rc<[Decl]> = parse_decls(&d).into();
                        for k in split_comma(&b[st..i]) {
                            let at = match k {
                                [Tok::Pct(p)] => p / 100.,
                                [t] if t.is_ident("from") => 0.,
                                [t] if t.is_ident("to") => 1.,
                                _ => continue,
                            };
                            frames.push(Keyframe { at, decls: decls.clone() });
                        }
                        st = i + 1;
                    }
                }
                frames.sort_by(|a, b| a.at.total_cmp(&b.at));
                out.push(Rule::Keyframes(name, Rc::new(frames)));
            }
            ("font-face", Some(b)) => out.push(Rule::FontFace(Rc::new(parse_decls(&b)))),
            ("position-try", Some(b)) => {
                let Some(n) = place_name(prelude) else { return };
                let decls = parse_decls(&b).into_iter().filter(|d| !d.important && super::anchor::takes(d.prop.as_str())).collect();
                out.push(Rule::Place(n, Rc::new(decls), layer));
            }
            ("property", Some(b)) => {
                let Some(Tok::Ident(n)) = prelude.first() else { return };
                let d = parse_decls(&b);
                let get = |k: &str| d.iter().rev().find(|d| d.prop.as_str() == k).map(|d| d.value.clone());
                // Without one of these two, or with a value that is not of the kind, there is no such rule.
                let syntax = get("syntax");
                let Some([Tok::Str(s)]) = syntax.as_deref().map(trim) else { return };
                let (Some(syntax), true) = (super::syntax::Syntax::parse(s), n.starts_with("--")) else { return };
                let inherits = match get("inherits").as_deref().map(trim) {
                    Some([t]) if t.is_ident("true") => true,
                    Some([t]) if t.is_ident("false") => false,
                    _ => return,
                };
                let Some(initial) = super::syntax::initial(&syntax, get("initial-value")) else { return };
                out.push(Rule::Property(Box::new(Property { name: Atom::new(n), inherits, syntax, initial })));
            }
            _ => {}
        }
    }
}

/// `@supports` / `CSS.supports` condition.
pub fn supports(t: &[Tok]) -> bool {
    let t = trim(t);
    match t.first() {
        Some(f) if f.is_ident("not") => return !supports(&t[1..]),
        None => return false,
        _ => {}
    }
    let one = |t: &Tok| match t {
        Tok::Paren(p) => {
            let p = trim(p);
            match parse_decl(p) {
                Some(d) if matches!(p.first(), Some(Tok::Ident(_))) => super::style::supports_decl(&d),
                _ => supports(p),
            }
        }
        Tok::Func(n, a) if &**n == "selector" => supported(a),
        Tok::Func(n, a) if n.starts_with("font-") => matches!(trim(a), [Tok::Ident(w)] if match &**n {
            "font-tech" => ["features-opentype", "variations"].iter().any(|k| w.eq_ignore_ascii_case(k)),
            "font-format" => ["opentype", "truetype", "woff", "woff2"].iter().any(|k| w.eq_ignore_ascii_case(k)),
            _ => false,
        }),
        _ => false,
    };
    let mut acc = one(&t[0]);
    let mut i = 1;
    while i < t.len() {
        match &t[i] {
            Tok::Ws => i += 1,
            op if op.is_ident("and") || op.is_ident("or") => {
                let and = op.is_ident("and");
                let rest = trim(&t[i + 1..]);
                let Some(f) = rest.first() else { return false };
                let (v, used) = if f.is_ident("not") { (!rest.get(2).is_some_and(one), 3) } else { (one(f), 1) };
                acc = if and { acc && v } else { acc || v };
                i = t.len() - rest.len() + used;
            }
            _ => return false,
        }
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sheet(s: &str) -> Vec<Rule> {
        parse_sheet(s, &mut Layers::default(), None)
    }
    #[test]
    fn unicode_ranges() {
        let t = tokenize("unicode-range: U+0000-00FF, u+1E??;u+a");
        let id: Vec<_> = t.iter().filter_map(|t| if let Tok::Ident(i) = t { Some(&**i) } else { None }).collect();
        assert_eq!(id, ["unicode-range", "U+0000-00FF", "u+1E??", "u", "a"]);
    }
    #[test]
    fn sheets_are_kept() {
        let base = Url::parse("https://a.test/x.css").unwrap();
        let read = |css: &str, base: &Url, l: &mut Layers| linked_sheet(css, base, l, None);
        let (plain, layered) = ("a{top:0}", "@layer b,c;@layer c{a{top:0}}");
        let a = read(plain, &base, &mut Layers::default());
        let mut l = Layers::default();
        l.get("z");
        assert!(Rc::ptr_eq(&a, &read(plain, &base, &mut l)));
        assert!(!Rc::ptr_eq(&a, &read(plain, &Url::parse("https://b.test/x.css").unwrap(), &mut l)));
        // Layers have to come out with the same numbers.
        let b = read(layered, &base, &mut Layers::default());
        let mut same = Layers::default();
        assert!(Rc::ptr_eq(&b, &read(layered, &base, &mut same)) && same.names == ["b", "c"]);
        assert!(!Rc::ptr_eq(&b, &read(layered, &base, &mut l)) && l.names == ["z", "b", "c"]);
        drop(b);
        forget_sheets();
        assert!(KEPT.with_borrow(|k| k.values().all(|k| Rc::strong_count(&k.rules) > 1)));
    }
    #[test]
    fn tokens_roundtrip() {
        for s in ["1px -2.5em 3% #fff url(\"a.png\")", "calc(100% - (2 * 1rem))", "var(--a,1px)", "rgba(1,2,3,.5)", r#"'{"a": 1}'"#, r#""a\"b""#] {
            assert_eq!(to_css(&tokenize(s)).replace("0.5", ".5"), s);
        }
        assert_eq!(tokenize(r"\31 a\:b"), vec![Tok::Ident("1a:b".into())]);
        // The end of the text cannot be escaped.
        assert_eq!(tokenize("\\"), vec![Tok::Delim('\\')]);
        assert_eq!(tokenize("1.5e3px"), vec![Tok::Dim(1500., "px".into())]);
    }
    #[test]
    fn rules_and_nesting() {
        let r = sheet("a{color:red;&:hover{color:blue}.b &{top:0}margin:0!important} @media print{p{top:0}} @bogus x; q{}");
        let n = r.iter().filter(|r| matches!(r, Rule::Style { .. })).count();
        assert_eq!(n, 4);
        assert!(r.iter().any(|r| matches!(r, Rule::Style { decls, .. } if decls[0].important)));
        assert!(r.iter().any(|r| matches!(r, Rule::Media(m) if m.1.len() == 1)));
    }
    #[test]
    fn lazy_blocks_say_the_same() {
        let show = |css: &str, lazy: bool| {
            fn list(r: &[Rule], out: &mut Vec<String>) {
                for r in r {
                    match r {
                        Rule::Style { decls, .. } if decls.is_empty() => {}
                        Rule::Style { sels, decls, layer } => out.push(format!("{sels:?} {:?} {layer}", &***decls)),
                        Rule::Media(m) => {
                            out.push(format!("{:?}", m.0));
                            list(&m.1, out);
                        }
                        r => out.push(format!("{r:?}")),
                    }
                }
            }
            let mut out = vec![];
            list(&parse_rules(css, lazy, None, &mut Layers::default(), None), &mut out);
            out
        };
        let mut seed = 5u32;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        const PIECES: &[&str] = &[
            "a", "a", ".b", "{", "{", "}", "}", "}", ":", ":", ";", ";", " ", "(", ")", "[", "]", "\"", "'", "\\", "/*", "*/", "url(", "URL( ", "x-url(", "\\url(", "\n", "1px", "-", "@media x", "@font-face", "@keyframes k", "from", "--v", "!important", ",", "é", "&", "var(--v)", "/", "#", "@layer l",
        ];
        for _ in 0..30000 {
            let css: String = (0..1 + rnd(24)).map(|_| PIECES[rnd(PIECES.len())]).collect();
            assert_eq!(show(&css, true), show(&css, false), "{css}");
        }
    }
    #[test]
    fn packed_texts_say_the_same() {
        let css: String = (0..9000).map(|i| format!(".é{i}{{width:{i}px;--ü:\"{}\"}}", "ß".repeat(i % 23))).collect();
        let r = sheet(&css);
        let show = |r: &Rule| if let Rule::Style { decls, .. } = r { format!("{:?}", &***decls) } else { String::new() };
        let first = show(&r[8000]);
        let plain = || TEXTS.with_borrow(|l| l.iter().filter_map(|t| t.upgrade()).any(|t| matches!(*t.css.lock().unwrap(), Css::Plain(_))));
        assert!(plain());
        pack_texts();
        while plain() {
            std::thread::yield_now();
        }
        assert_eq!(show(&r[8000]), first);
        let other = sheet(&css);
        for (i, (a, b)) in r.iter().zip(&other).enumerate() {
            assert_eq!(show(a), show(b), "{i}");
            if i % 2000 == 0 {
                TEXTS.with_borrow_mut(|l| l.truncate(1));
                pack_texts();
            }
        }
    }
    #[test]
    fn layers_rank() {
        let mut l = Layers::default();
        parse_sheet("@layer base, utils; @layer utils{a{top:0}} @layer base{@layer x{a{top:1px}}}", &mut l, None);
        assert_eq!(l.names, ["base", "utils", "base.x"]);
        assert_eq!(l.rank(), [1, 2, 0]);
    }
    #[test]
    fn supports_conditions() {
        let s = |x: &str| supports(&tokenize(x));
        assert!(s("(display:grid)"));
        assert!(!s("(display:bogus)"));
        assert!(!s("not (display:grid)"));
        assert!(s("(color:color-mix(in lab,red,red))"));
        assert!(s("((-webkit-hyphens:none) and (not (margin-trim:inline))) or (display:block)"));
        assert!(s("selector(:has(a))"));
    }
}
