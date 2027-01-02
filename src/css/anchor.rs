//! Boxes that are placed by where another one is: how `anchor()`, `anchor-size()` and the properties that belong to
//! them are read and written, and what turning them around makes of a place.
use super::kept;
use super::parse::{name_css, split_comma, trim, Tok};
use super::props as P;
use super::style::{Align, Position, Style};
use super::values::{length, num, val, Calc, Cx, Kind, Len};
use crate::dom::{Atom, NodeId};
use std::cell::Cell;
use std::rc::Rc;

/// More places than these are not tried, so that a page with a long list does not take forever.
pub const MOST: usize = 8;

thread_local! {
    /// Which functions the property takes that is read: none, `anchor-size()`, or `anchor()` as well.
    static TAKES: Cell<u8> = const { Cell::new(0) };
    /// The tree that the style sheet of a declaration belongs to, 0 for the document.
    pub static FROM: Cell<NodeId> = const { Cell::new(0) };
    /// Whether a style had something to do with anchors.
    pub static USED: Cell<bool> = const { Cell::new(false) };
}
/// Reads values for a property that takes the functions of `level`.
pub fn with<T>(level: u8, f: impl FnOnce() -> T) -> T {
    let old = TAKES.replace(level);
    let v = f();
    TAKES.set(old);
    v
}
/// See `with`.
pub fn level(p: &str) -> u8 {
    match p {
        "top" | "right" | "bottom" | "left" => 2,
        "width" | "height" | "block-size" | "inline-size" => 1,
        p if p.starts_with("inset-") => 2,
        p if p.starts_with("margin-") || p.starts_with("min-") || p.starts_with("max-") => 1,
        _ => 0,
    }
}

/// The name of an anchor, and the tree that it is known in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Name(pub Atom, pub NodeId);
impl Name {
    fn parse(t: &Tok) -> Option<Name> {
        match t {
            Tok::Ident(i) if i.starts_with("--") => Some(Name(Atom::new(i), FROM.get())),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------- anchor() and anchor-size()

/// What an `anchor()` or an `anchor-size()` is about.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Inside,
    Outside,
    Left,
    Right,
    Top,
    Bottom,
    Start,
    End,
    SelfStart,
    SelfEnd,
    Center,
    /// How far it is from the start to the end.
    Part(f32),
    /// The size in the direction of the property.
    Same,
    Width,
    Height,
    Block,
    Inline,
    SelfBlock,
    SelfInline,
}
use What::*;
const SIDES: [(&str, What); 11] = [
    ("inside", Inside),
    ("outside", Outside),
    ("left", Left),
    ("right", Right),
    ("top", Top),
    ("bottom", Bottom),
    ("start", Start),
    ("end", End),
    ("self-start", SelfStart),
    ("self-end", SelfEnd),
    ("center", Center),
];
const SIZES: [(&str, What); 6] = [("width", Width), ("height", Height), ("block", Block), ("inline", Inline), ("self-block", SelfBlock), ("self-inline", SelfInline)];

/// A length that is known only when the anchor has its place.
#[derive(Clone, PartialEq, Debug)]
pub struct Ask {
    /// `None` is the one that the box goes by anyway.
    pub name: Option<Name>,
    pub what: What,
    /// What it is without an anchor.
    pub or: Option<Calc>,
}
impl Ask {
    /// Whether it is an `anchor-size()`.
    pub fn is_size(&self) -> bool {
        self.what == Same || SIZES.iter().any(|s| s.1 == self.what)
    }
    pub fn to_css(&self) -> String {
        let what = match self.what {
            Part(p) => format!("{}%", num(p * 100.)),
            w => SIDES.iter().chain(&SIZES).find(|s| s.1 == w).map_or("", |s| s.0).to_string(),
        };
        written(self.is_size(), self.name.map(|n| name_css(n.0.as_str())), what, self.or.as_ref().map(|c| Len::from_calc(c.clone()).to_css()))
    }
}
fn written(size: bool, name: Option<String>, what: String, or: Option<String>) -> String {
    let first = name.into_iter().chain(Some(what).filter(|w| !w.is_empty())).collect::<Vec<_>>().join(" ");
    let all = Some(first).filter(|f| !f.is_empty()).into_iter().chain(or).collect::<Vec<_>>().join(", ");
    format!("{}({all})", if size { "anchor-size" } else { "anchor" })
}

/// The parts of one of the functions: its name, what it is about, and the value that is there instead.
#[allow(clippy::type_complexity)]
fn parts<'a>(size: bool, a: &'a [Tok]) -> Option<(Option<&'a Tok>, Option<(&'a Tok, What)>, Option<&'a Tok>)> {
    let l = split_comma(a);
    let mut w: Vec<&Tok> = l[0].iter().filter(|t| **t != Tok::Ws).collect();
    let mut or = match &l[1..] {
        [] => None,
        [[t]] if !w.is_empty() => Some(t),
        _ => return None,
    };
    if size && or.is_none() && w.len() == 1 && !matches!(w[0], Tok::Ident(_)) {
        or = w.pop();
    }
    let (mut name, mut what) = (None, None);
    for t in w {
        if name.is_none() && matches!(t, Tok::Ident(i) if i.starts_with("--")) {
            name = Some(t);
        } else if what.is_none() {
            what = Some((t, of(t, size)?));
        } else {
            return None;
        }
    }
    (size || what.is_some()).then_some((name, what, or))
}
fn of(t: &Tok, size: bool) -> Option<What> {
    fn pure(t: &Tok) -> bool {
        match t {
            Tok::Func(_, a) | Tok::Paren(a) => a.iter().all(pure),
            t => !matches!(t, Tok::Dim(..) | Tok::Ident(_)),
        }
    }
    match t {
        Tok::Ident(_) if size => SIZES.iter().find(|s| t.is_ident(s.0)).map(|s| s.1),
        Tok::Ident(_) => SIDES.iter().find(|s| t.is_ident(s.0)).map(|s| s.1),
        Tok::Pct(p) if !size => Some(Part(p / 100.)),
        Tok::Func(..) if !size && pure(t) => val(t, &Cx::plain(0., 0.)).filter(|v| v.kind == Kind::Len).map(|v| Part(v.c.eval(1.))),
        _ => None,
    }
}
/// Reads what is in the brackets of one of the functions, where the property takes it.
pub fn ask(f: &str, a: &[Tok], cx: &Cx) -> Option<Ask> {
    let size = f == "anchor-size";
    if TAKES.get() < if size { 1 } else { 2 } {
        return None;
    }
    let (name, what, or) = parts(size, a)?;
    USED.set(true);
    let or = match or {
        // Without a unit, only a plain zero is a length.
        Some(Tok::Func(..) | Tok::Paren(_)) if or.and_then(|t| val(t, cx)).is_some_and(|v| v.kind == Kind::Num) => return None,
        Some(t) => Some(length(t, cx)?.to_calc()?),
        None => None,
    };
    Some(Ask { name: name.and_then(Name::parse), what: what.map_or(Same, |w| w.1), or })
}

/// Whether one of the functions is in it.
pub fn inside(t: &Tok) -> bool {
    match t {
        Tok::Func(n, a) => matches!(&**n, "anchor" | "anchor-size") || a.iter().any(inside),
        Tok::Paren(a) => a.iter().any(inside),
        _ => false,
    }
}
/// A sum with such functions, to write it as others do.
enum E {
    Num(f64, String),
    Text(String),
    Fun(String, Vec<E>),
    Sum(Vec<E>),
    By(f64, Box<E>),
}
impl E {
    fn sum(t: &[Tok]) -> Option<E> {
        let mut all: Vec<E> = vec![];
        let mut add = |e: E| match e {
            E::Num(n, u) => match all.iter_mut().find_map(|a| if let E::Num(m, v) = a { (*v == u).then_some(m) } else { None }) {
                Some(m) => *m += n,
                None => all.push(E::Num(n, u)),
            },
            e => all.push(e),
        };
        let (mut term, mut op, mut sign) = (None, ' ', 1.);
        for t in t {
            match t {
                Tok::Ws => {}
                Tok::Delim(c @ ('+' | '-')) if term.is_some() && op == ' ' => {
                    add(E::by(sign, term.take()?));
                    sign = if *c == '+' { 1. } else { -1. };
                }
                Tok::Delim(c @ ('*' | '/')) if term.is_some() && op == ' ' => op = *c,
                t => {
                    let e = E::one(t)?;
                    let plain = |e: &E| if let E::Num(n, u) = e { u.is_empty().then_some(*n) } else { None };
                    term = Some(match (term.take(), op) {
                        (None, ' ') => e,
                        (Some(a), '*') => match (plain(&a), plain(&e)) {
                            (Some(k), _) => E::by(k, e),
                            (_, Some(k)) => E::by(k, a),
                            _ => return None,
                        },
                        (Some(a), '/') => E::by(1. / plain(&e).filter(|k| *k != 0.)?, a),
                        _ => return None,
                    });
                    op = ' ';
                }
            }
        }
        add(E::by(sign, term.filter(|_| op == ' ')?));
        if all.len() == 1 {
            return all.pop();
        }
        let key = |e: &E| match e {
            E::Num(_, u) => (false, !u.is_empty(), u != "%", u.clone()),
            _ => (true, false, false, String::new()),
        };
        all.sort_by_key(key);
        Some(E::Sum(all))
    }
    fn by(k: f64, e: E) -> E {
        match e {
            E::Num(n, u) => E::Num(n * k, u),
            E::By(j, e) => E::by(k * j, *e),
            e if k == 1. => e,
            e => E::By(k, Box::new(e)),
        }
    }
    fn one(t: &Tok) -> Option<E> {
        Some(match t {
            Tok::Num(n) => E::Num(*n, String::new()),
            Tok::Pct(n) => E::Num(*n as f64, "%".into()),
            Tok::Dim(n, u) => E::Num(*n as f64, u.to_ascii_lowercase()),
            Tok::Ident(i) => E::Text(i.to_ascii_lowercase()),
            Tok::Paren(a) => E::sum(a)?,
            Tok::Func(n, a) if &**n == "calc" => E::sum(a)?,
            Tok::Func(n, a) if matches!(&**n, "anchor" | "anchor-size") => {
                let size = &**n == "anchor-size";
                let (name, what, or) = parts(size, a)?;
                let what = match what {
                    Some((Tok::Ident(i), _)) => i.to_ascii_lowercase(),
                    Some((t, _)) => kept::calc(t),
                    None => String::new(),
                };
                let or = or.map(|t| match t {
                    Tok::Num(_) => "0px".to_string(),
                    Tok::Dim(n, u) => format!("{}{}", num(*n), u.to_ascii_lowercase()),
                    t => kept::calc(t),
                });
                E::Text(written(size, name.and_then(|t| if let Tok::Ident(i) = t { Some(name_css(i)) } else { None }), what, or))
            }
            Tok::Func(n, a) => E::Fun(n.to_string(), split_comma(a).into_iter().map(E::sum).collect::<Option<_>>()?),
            _ => return None,
        })
    }
    fn write(&self) -> String {
        match self {
            E::Num(n, u) => format!("{}{u}", num(*n as f32)),
            E::Text(s) => s.clone(),
            E::Fun(n, l) => format!("{n}({})", l.iter().map(E::write).collect::<Vec<_>>().join(", ")),
            E::By(k, e) => match &**e {
                E::Sum(_) => format!("{} * ({})", num(*k as f32), e.write()),
                e => format!("{} * {}", num(*k as f32), e.write()),
            },
            E::Sum(l) => {
                let mut s = String::new();
                for (i, e) in l.iter().enumerate() {
                    let (minus, text) = match e {
                        E::Num(n, u) if i > 0 && *n < 0. => (true, E::Num(-n, u.clone()).write()),
                        E::By(k, e) if i > 0 && *k == -1. => (true, if matches!(**e, E::Sum(_)) { format!("({})", e.write()) } else { e.write() }),
                        E::By(..) => (false, format!("({})", e.write())),
                        e => (false, e.write()),
                    };
                    s += if i == 0 { "" } else if minus { " - " } else { " + " };
                    s += &text;
                }
                s
            }
        }
    }
}
/// A value with such a function in it as it stands in a style sheet.
pub fn said(t: &Tok) -> Option<String> {
    let e = E::one(t)?;
    Some(if matches!(e, E::Text(_) | E::Fun(..)) { e.write() } else { format!("calc({})", e.write()) })
}

// ---------------------------------------------------------------- position-area

/// The axis that a word is about, and what it goes by.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    X,
    Y,
    LogX,
    LogY,
    SelfX,
    SelfY,
    Block,
    Inline,
    SelfBlock,
    SelfInline,
    /// `start` and `end`, which take the axis that is left.
    Any,
    SelfAny,
    /// `center` and `span-all`.
    Both,
}
const WAYS: [(Way, &str, &str); 12] = [
    (Way::X, "left", "right"),
    (Way::Y, "top", "bottom"),
    (Way::LogX, "x-start", "x-end"),
    (Way::LogY, "y-start", "y-end"),
    (Way::SelfX, "self-x-start", "self-x-end"),
    (Way::SelfY, "self-y-start", "self-y-end"),
    (Way::Block, "block-start", "block-end"),
    (Way::Inline, "inline-start", "inline-end"),
    (Way::SelfBlock, "self-block-start", "self-block-end"),
    (Way::SelfInline, "self-inline-start", "self-inline-end"),
    (Way::Any, "start", "end"),
    (Way::SelfAny, "self-start", "self-end"),
];
impl Way {
    /// 0 for words with a place on the screen, 1 for those that go by the lines of the box around, 2 by its own.
    fn kind(self) -> u8 {
        match self {
            Way::X | Way::Y | Way::LogX | Way::LogY | Way::SelfX | Way::SelfY => 0,
            Way::Block | Way::Inline => 1,
            Way::SelfBlock | Way::SelfInline => 2,
            Way::Any => 3,
            Way::SelfAny => 4,
            Way::Both => 5,
        }
    }
    /// Whether it is about the axis that comes second where both are written.
    fn second(self) -> bool {
        matches!(self, Way::Y | Way::LogY | Way::SelfY | Way::Inline | Way::SelfInline)
    }
    /// The same of the other axis.
    fn other(self) -> Way {
        match self {
            Way::X => Way::Y,
            Way::Y => Way::X,
            Way::LogX => Way::LogY,
            Way::LogY => Way::LogX,
            Way::SelfX => Way::SelfY,
            Way::SelfY => Way::SelfX,
            Way::Block => Way::Inline,
            Way::Inline => Way::Block,
            Way::SelfBlock => Way::SelfInline,
            Way::SelfInline => Way::SelfBlock,
            w => w,
        }
    }
    /// Whether it is about left and right. Lines always run across here.
    fn across(self) -> bool {
        matches!(self, Way::X | Way::LogX | Way::SelfX | Way::Inline | Way::SelfInline)
    }
}
const START: u8 = 1;
const MIDDLE: u8 = 2;
const END: u8 = 4;
const ALL: u8 = 7;
/// Which of the three tracks are taken, counted from the other end.
fn turned(p: u8) -> u8 {
    p & MIDDLE | (p & START) << 2 | (p & END) >> 2
}
#[derive(Clone, Copy, PartialEq, Debug)]
struct Word(Way, u8);
impl Word {
    fn parse(t: &Tok) -> Option<Word> {
        let Tok::Ident(i) = t else { return None };
        let i = i.to_ascii_lowercase();
        match &*i {
            "center" => return Some(Word(Way::Both, MIDDLE)),
            "span-all" => return Some(Word(Way::Both, ALL)),
            _ => {}
        }
        let (n, more) = i.strip_prefix("span-").map_or((&*i, 0), |n| (n, MIDDLE));
        let one = |w: &(Way, &str, &str)| if w.1 == n { Some(Word(w.0, START | more)) } else if w.2 == n { Some(Word(w.0, END | more)) } else { None };
        WAYS.iter().find_map(one)
    }
    fn write(self) -> String {
        let w = WAYS.iter().find(|w| w.0 == self.0);
        match self.1 {
            MIDDLE => "center".into(),
            ALL => "span-all".into(),
            p => format!("{}{}", if p & MIDDLE != 0 { "span-" } else { "" }, w.map_or("", |w| if p & START != 0 { w.1 } else { w.2 })),
        }
    }
    /// The word without its axis, where that goes by the lines.
    fn short(self) -> String {
        Word(if self.0.kind() == 2 { Way::SelfAny } else { Way::Any }, self.1).write()
    }
}
/// The words of a `position-area` in the order that they are written in.
fn words(t: &[&Tok]) -> Option<Vec<Word>> {
    let l: Vec<Word> = t.iter().map(|t| Word::parse(t)).collect::<Option<_>>()?;
    let [a, b] = l[..] else { return (l.len() == 1).then_some(l) };
    let (ka, kb) = (a.0.kind(), b.0.kind());
    let pair = |a: Word, b: Word| Some(if a == b { vec![a] } else { vec![a, b] });
    match (ka, kb) {
        (3.., 3..) if ka == kb || ka == 5 || kb == 5 => pair(a, b),
        (0..=2, 5) | (5, 0..=2) => {
            let (o, w) = if kb == 5 { (a, b) } else { (b, a) };
            if w.1 == ALL { Some(vec![o]) } else if o.0.second() { pair(w, o) } else { pair(o, w) }
        }
        (0..=2, _) if ka == kb && a.0.second() != b.0.second() => if a.0.second() { pair(b, a) } else { pair(a, b) },
        _ => None,
    }
}
/// The tracks of a grid around the anchor that a box is put in: left and right and then up and down, or else across
/// the lines first.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Area(Word, Word);
impl Area {
    fn of(l: &[Word]) -> Area {
        let (a, b) = (l[0], *l.get(1).unwrap_or(&l[0]));
        // The axis that a word without one is about, beside `o`.
        let beside = |w: Word, o: Word| Word(if w.0.kind() < 3 { w.0 } else { o.0.other() }, w.1);
        let plain = |w: Way| match w {
            Way::LogX | Way::SelfX => Way::X,
            Way::LogY | Way::SelfY => Way::Y,
            w => w,
        };
        if l.len() == 1 && a.0.kind() < 3 {
            let all = Word(plain(a.0.other()), ALL);
            return if a.0.second() { Area(all, a) } else { Area(a, all) };
        }
        match (a.0.kind(), b.0.kind()) {
            (0..=2, _) => Area(a, Word(if b.0.kind() == 5 { plain(beside(b, a).0) } else { b.0 }, b.1)),
            (_, 0..=2) => Area(Word(plain(beside(a, b).0), a.1), b),
            (4, _) | (_, 4) => Area(Word(Way::SelfBlock, a.1), Word(Way::SelfInline, b.1)),
            _ => Area(Word(Way::Block, a.1), Word(Way::Inline, b.1)),
        }
    }
    fn parse(t: &[&Tok]) -> Option<Area> {
        words(t).map(|l| Area::of(&l))
    }
    pub fn to_css(self) -> String {
        let (Word(_, p), Word(_, q)) = (self.0, self.1);
        let alone = |p: u8| p == MIDDLE || p == ALL;
        if q == ALL && !alone(p) {
            return self.0.write();
        }
        if p == ALL && !alone(q) {
            return self.1.write();
        }
        let (a, b) = if self.0 .0.kind() == 0 { (self.0.write(), self.1.write()) } else { (self.0.short(), self.1.short()) };
        if a == b { a } else { format!("{a} {b}") }
    }
    /// The tracks from left to right and from the top: 1 and 4 are before and after the anchor, 2 is beside it. It is
    /// told which way the lines run around the box, and in it.
    pub fn tracks(self, around: bool, own: bool) -> (u8, u8) {
        let (x, y) = if self.0 .0.across() { (self.0, self.1) } else { (self.1, self.0) };
        let back = match x.0 {
            Way::X => false,
            Way::SelfX | Way::SelfInline => own,
            _ => around,
        };
        (if back { turned(x.1) } else { x.1 }, y.1)
    }
    fn mirror(self, across: bool) -> Area {
        let one = |w: Word| if w.0.across() == across { Word(w.0, turned(w.1)) } else { w };
        Area(one(self.0), one(self.1))
    }
    /// Left and up change places, or right and up where lines start on the right.
    fn swap(self, rtl: bool) -> Area {
        let one = |w: Word| Word(w.0.other(), if rtl && matches!(w.0, Way::X | Way::Y) { turned(w.1) } else { w.1 });
        Area(one(self.1), one(self.0))
    }
}

// ---------------------------------------------------------------- other places

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Flip {
    Block,
    Inline,
    Start,
    X,
    Y,
}
const FLIPS: [(&str, Flip); 5] = [("flip-block", Flip::Block), ("flip-inline", Flip::Inline), ("flip-start", Flip::Start), ("flip-x", Flip::X), ("flip-y", Flip::Y)];

/// A place to try when the box does not fit.
#[derive(Clone, PartialEq, Debug)]
pub enum Try {
    Area(Area),
    /// What a `@position-try` says, if there is a name, and how it is turned around.
    Rule(Option<Name>, Rc<[Flip]>),
}
fn flip(t: &Tok) -> Option<Flip> {
    FLIPS.iter().find(|f| t.is_ident(f.0)).map(|f| f.1)
}
fn tries(t: &[Tok]) -> Option<Option<Rc<[Try]>>> {
    if matches!(t, [t] if t.is_ident("none")) {
        return Some(None);
    }
    let one = |t: &[Tok]| {
        let mut w: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
        if let Some(a) = Area::parse(&w) {
            return Some(Try::Area(a));
        }
        let name = [0, w.len().checked_sub(1)?].into_iter().find(|i| Name::parse(w[*i]).is_some()).map(|i| w.remove(i));
        Some(Try::Rule(name.and_then(Name::parse), w.into_iter().map(flip).collect::<Option<_>>()?))
    };
    split_comma(t).into_iter().map(one).collect::<Option<Rc<[Try]>>>().map(Some)
}
/// Takes the words of a flip from the front, each only once.
pub fn flips(t: &[&Tok], out: &mut Vec<String>) -> Option<usize> {
    let mut l = vec![];
    for t in t {
        let Some(f) = flip(t).filter(|f| !l.contains(f)) else { break };
        out.push(FLIPS.iter().find(|x| x.1 == f)?.0.into());
        l.push(f);
    }
    (!l.is_empty()).then_some(l.len())
}
/// Takes the words of an area from the front, and writes them as they stand in a style sheet or on an element.
pub fn area(t: &[&Tok], computed: bool, out: &mut Vec<String>) -> Option<usize> {
    let n = t.iter().take(2).take_while(|t| Word::parse(t).is_some()).count();
    let l = words(&t[..n])?;
    out.push(if computed { Area::of(&l).to_css() } else { l.iter().map(|w| w.write()).collect::<Vec<_>>().join(" ") });
    Some(n)
}

/// `position-anchor`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum To {
    #[default]
    Normal,
    None,
    Auto,
    Name(Name),
}
/// `anchor-scope`.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Scope {
    #[default]
    None,
    /// All names that the tree with this number knows.
    All(NodeId),
    Names(Rc<[Name]>),
}
/// `position-try-order`.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Order {
    #[default]
    Normal,
    Width,
    Height,
}
/// `position-visibility` as bits.
pub const VALID: u8 = 1;
pub const VISIBLE: u8 = 2;
pub const FITS: u8 = 4;

/// Sets one of the properties that belong to anchors.
pub fn set(s: &mut Style, p: u32, t: &[Tok]) -> Option<()> {
    USED.set(true);
    let t = trim(t);
    let none = matches!(t, [t] if t.is_ident("none"));
    let names = || split_comma(t).into_iter().map(|t| if let [t] = t { Name::parse(t) } else { None }).collect::<Option<Rc<[Name]>>>();
    match p {
        P::anchor_name => s.anchors = if none { None } else { Some(names()?) },
        P::anchor_scope => {
            s.anchor_scope = match t {
                _ if none => Scope::None,
                [t] if t.is_ident("all") => Scope::All(FROM.get()),
                _ => Scope::Names(names()?),
            }
        }
        P::position_anchor => {
            s.anchor_to = match t {
                _ if none => To::None,
                [t] if t.is_ident("normal") => To::Normal,
                [t] if t.is_ident("auto") => To::Auto,
                [t] => To::Name(Name::parse(t)?),
                _ => return None,
            }
        }
        P::position_area => s.area = if none { None } else { Some(Area::parse(&t.iter().filter(|t| **t != Tok::Ws).collect::<Vec<_>>())?) },
        P::position_try_fallbacks => s.tries = tries(t)?,
        P::position_try_order => {
            let [t] = t else { return None };
            s.try_order = [("normal", Order::Normal), ("most-width", Order::Width), ("most-height", Order::Height), ("most-block-size", Order::Height), ("most-inline-size", Order::Width)].iter().find(|o| t.is_ident(o.0))?.1;
        }
        P::position_visibility => {
            s.sight = 0;
            for t in t.iter().filter(|t| **t != Tok::Ws && !t.is_ident("always")) {
                let Tok::Ident(i) = t else { return None };
                s.sight |= match &*i.to_ascii_lowercase() {
                    "anchor-valid" | "anchors-valid" => VALID,
                    "anchor-visible" | "anchors-visible" => VISIBLE,
                    "no-overflow" => FITS,
                    _ => return None,
                };
            }
        }
        _ => return None,
    }
    Some(())
}
/// Whether a `@position-try` may have the property.
pub fn takes(p: &str) -> bool {
    level(p) > 0 || matches!(p, "inset" | "margin" | "align-self" | "justify-self" | "place-self" | "position-anchor" | "position-area")
}

/// All that a `@position-try` changes of a style.
#[derive(Clone, PartialEq, Debug)]
pub struct Place {
    pub inset: [Len; 4],
    pub margin: [Len; 4],
    /// Width, height, and the least and the most of both.
    pub size: [Len; 6],
    /// Down, and across.
    pub align: [Align; 2],
    pub to: To,
    pub area: Option<Area>,
}
/// A place of the list of an element. Where lines start is only known later, so it is not turned around yet.
#[derive(Clone, PartialEq, Debug)]
pub struct Spot {
    /// `None` is that of the style itself.
    pub place: Option<Rc<Place>>,
    pub area: Option<Area>,
    pub flips: Rc<[Flip]>,
}
impl Spot {
    /// The same place with those properties as they are in `s`.
    pub fn with(&self, s: &Style, l: &[Atom]) -> Spot {
        let Some(p) = &self.place else { return self.clone() };
        let (mut p, now) = ((**p).clone(), Place::of(s));
        for k in l {
            let k = k.as_str();
            let side = |k: &str| ["top", "right", "bottom", "left"].iter().position(|s| *s == k);
            if let Some(i) = side(k) {
                p.inset[i] = now.inset[i].clone();
            } else if let Some(i) = k.strip_prefix("margin-").and_then(side) {
                p.margin[i] = now.margin[i].clone();
            } else if let Some(i) = ["width", "height", "min-width", "min-height", "max-width", "max-height"].iter().position(|s| *s == k) {
                p.size[i] = now.size[i].clone();
            }
        }
        Spot { place: Some(Rc::new(p)), ..self.clone() }
    }
}
impl Place {
    pub fn of(s: &Style) -> Place {
        Place {
            inset: s.inset.clone(),
            margin: s.margin.clone(),
            size: [&s.width, &s.height, &s.min_w, &s.min_h, &s.max_w, &s.max_h].map(|l| l.clone()),
            align: [s.align_self, s.justify_self],
            to: s.anchor_to,
            area: s.area,
        }
    }
    pub fn put(self, s: &mut Style) {
        let [w, h, min_w, min_h, max_w, max_h] = self.size;
        (s.width, s.height, s.min_w, s.min_h, s.max_w, s.max_h) = (w, h, min_w, min_h, max_w, max_h);
        (s.inset, s.margin) = (self.inset, self.margin);
        [s.align_self, s.justify_self] = self.align;
        if s.area != self.area || s.anchor_to != self.to {
            (s.area, s.anchor_to) = (self.area, self.to);
            s.say_place();
        }
    }
    /// Turns it around in a box where lines start on the right, or else on the left.
    pub fn flip(&mut self, f: Flip, rtl: bool) {
        match f {
            Flip::Inline | Flip::X => self.mirror(true),
            Flip::Block | Flip::Y => self.mirror(false),
            Flip::Start => self.swap(rtl),
        }
    }
    fn mirror(&mut self, across: bool) {
        let (a, b) = if across { (1, 3) } else { (0, 2) };
        self.inset.swap(a, b);
        self.margin.swap(a, b);
        let side = |w: What| match w {
            Left => Right,
            Right => Left,
            Top => Bottom,
            Bottom => Top,
            Start => End,
            End => Start,
            SelfStart => SelfEnd,
            SelfEnd => SelfStart,
            Part(p) => Part(1. - p),
            w => w,
        };
        [a, b].into_iter().for_each(|i| self.inset[i].turn(&side));
        let al = &mut self.align[across as usize];
        *al = match *al {
            Align::Start => Align::End,
            Align::End | Align::SafeEnd => Align::Start,
            Align::FlexStart => Align::FlexEnd,
            Align::FlexEnd => Align::FlexStart,
            Align::SelfStart => Align::SelfEnd,
            Align::SelfEnd => Align::SelfStart,
            Align::Left => Align::Right,
            Align::Right => Align::Left,
            a => a,
        };
        self.area = self.area.map(|a| a.mirror(across));
    }
    fn swap(&mut self, rtl: bool) {
        for l in [&mut self.inset, &mut self.margin] {
            // The start of a line changes with the top, and its end with the bottom.
            let (s, e) = if rtl { (1, 3) } else { (3, 1) };
            l.swap(0, s);
            l.swap(2, e);
        }
        [(0, 1), (2, 3), (4, 5)].into_iter().for_each(|(a, b)| self.size.swap(a, b));
        let what = |w: What| match w {
            Left => if rtl { Bottom } else { Top },
            Right => if rtl { Top } else { Bottom },
            Top => if rtl { Right } else { Left },
            Bottom => if rtl { Left } else { Right },
            Width => Height,
            Height => Width,
            Block => Inline,
            Inline => Block,
            SelfBlock => SelfInline,
            SelfInline => SelfBlock,
            w => w,
        };
        self.inset.iter_mut().chain(&mut self.margin).chain(&mut self.size).for_each(|l| l.turn(&what));
        self.align.swap(0, 1);
        self.align[0] = match self.align[0] {
            Align::Left => if rtl { Align::SelfEnd } else { Align::SelfStart },
            Align::Right => if rtl { Align::SelfStart } else { Align::SelfEnd },
            a => a,
        };
        self.area = self.area.map(|a| a.swap(rtl));
    }
    /// Puts what `f` finds where anchors are asked for: it gets the number of the inset, or -1, and whether it is
    /// about the width.
    pub fn fill(&mut self, f: &mut dyn FnMut(i32, bool, &Ask) -> Option<f32>) {
        for (i, l) in self.inset.iter_mut().enumerate() {
            l.fill(&mut |a| f(i as i32, i % 2 == 1, a));
        }
        for (i, l) in self.margin.iter_mut().enumerate() {
            if !l.fill(&mut |a| f(-1, i % 2 == 1, a)) {
                *l = Len::ZERO;
            }
        }
        for (i, l) in self.size.iter_mut().enumerate() {
            l.fill(&mut |a| f(-1, i % 2 == 0, a));
        }
    }
    /// Whether some of it is only known with an anchor.
    pub fn asks(s: &Style) -> bool {
        s.inset.iter().chain(&s.margin).chain([&s.width, &s.height, &s.min_w, &s.min_h, &s.max_w, &s.max_h]).any(|l| l.asks())
    }
}
/// The style without anything about where the box goes.
#[cfg(test)]
pub fn nowhere(s: &Rc<Style>) -> Rc<Style> {
    let mut s = (**s).clone();
    Place::of(&Style::default()).put(&mut s);
    Rc::new(s)
}
/// Takes what is there instead of anchors for a box that does not look for one.
pub fn without(s: &mut Style) {
    if !matches!(s.position, Position::Absolute | Position::Fixed) && Place::asks(s) {
        unheld(s);
    }
}
/// The same for any box.
pub fn unheld(s: &mut Style) {
    let mut p = Place::of(s);
    p.fill(&mut |_, _, _| None);
    p.put(s);
}
