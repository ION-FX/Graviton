//! Selector parsing and matching.
use super::parse::{split_comma, trim, Tok};
use crate::dom::{Atom, Data, Dom, Element, Name, NodeId, Ns};
use crate::page::forms;
use crate::util::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Comb {
    Desc,
    Child,
    Next,
    Later,
    /// Shadow host boundary for `::part` / `::slotted` (treated as descendant of host).
    Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pseudo {
    Before,
    After,
    Placeholder,
    Marker,
    Selection,
    Scrollbar,
    ScrollbarThumb,
    ScrollbarTrack,
    Backdrop,
    FileButton,
    /// Its name is a `Simple::Marked`.
    Highlight,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AttrOp {
    Has,
    Eq,
    Word,
    Dash,
    Prefix,
    Suffix,
    Sub,
}

/// A selector list. Style sheets have tens of thousands of them, so they are kept small: one
/// pointer here, and no spare room inside.
pub type Sels = Rc<Box<[Selector]>>;

#[derive(Debug)]
pub struct AttrTest {
    op: AttrOp,
    v: Rc<str>,
    ci: Case,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Case {
    Strict,
    Loose,
    /// Capitals make no difference, but only for what the attribute is in HTML.
    Html,
}
#[derive(Debug)]
pub struct Nth {
    a: i32,
    b: i32,
    last: bool,
    of_type: bool,
    pub of: Option<Sels>,
}
impl Nth {
    /// `:first-child` or `:last-child`.
    pub fn is_edge(&self) -> bool {
        (self.a, self.b, self.of_type) == (0, 1, false) && self.of.is_none()
    }
}

#[derive(Clone, Debug)]
pub enum Simple {
    Tag(Atom),
    /// The namespace of the element, empty for none.
    Space(Atom),
    /// The name in `::highlight()`, which says nothing about the element.
    Marked(Atom),
    Id(Atom),
    Class(Atom),
    Attr(Atom, Rc<AttrTest>),
    Is(Sels),
    Where(Sels),
    Not(Sels),
    Has(Rc<Vec<(Comb, Selector)>>),
    Nth(Rc<Nth>),
    Host(Option<Sels>),
    Slotted(Sels),
    Lang(Rc<String>),
    Dir(bool),
    State(State),
    Never,
    /// Not a test: ends a compound and leads to the one on its left.
    Left(Comb),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Root,
    /// Internal: the document has no standards-mode doctype.
    Quirks,
    /// A `<select>` that shows several of its options.
    List,
    Empty,
    Link,
    Visited,
    Checked,
    Disabled,
    Enabled,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Defined,
    Target,
    Scope,
    Indeterminate,
    Valid,
    Invalid,
    Open,
    Modal,
    Fullscreen,
    Popover,
    UserValid,
    UserInvalid,
    InRange,
    OutOfRange,
}

#[derive(Clone, Debug)]
pub struct Selector {
    /// Compounds from right to left with `Simple::Left` between them, in one piece because
    /// there are so many.
    list: Box<[Simple]>,
    pub pseudo: Option<Pseudo>,
    pub spec: u32,
}

fn max_spec(l: &[Selector]) -> u32 {
    l.iter().map(|s| s.spec).max().unwrap_or(0)
}

/// What `@namespace` has declared: names with what they stand for, and what counts without a name.
#[derive(Default)]
pub struct Spaces {
    pub named: Vec<(Atom, Atom)>,
    pub own: Option<Atom>,
    /// Takes names that nobody has declared, for text from the middle of a sheet.
    pub any: bool,
}
impl Spaces {
    fn of(&self, name: &str) -> Option<Simple> {
        match self.named.iter().rev().find(|n| n.0.as_str() == name) {
            Some(n) => Some(Simple::Space(n.1)),
            None => self.any.then_some(Simple::Never),
        }
    }
}
/// Where a selector is written.
#[derive(Clone, Copy)]
pub struct Around<'a> {
    pub parent: Option<&'a Sels>,
    pub spaces: &'a Spaces,
    /// In the brackets of another one.
    inner: bool,
    /// In those of `:has()`.
    has: bool,
    /// Everything in it has to be known, even what is otherwise passed over.
    strict: bool,
}
impl<'a> Around<'a> {
    pub fn new(parent: Option<&'a Sels>, spaces: &'a Spaces) -> Around<'a> {
        Around { parent, spaces, inner: false, has: false, strict: false }
    }
}

/// A selector list on its own, like one from a script.
pub fn parse_selectors(t: &[Tok]) -> Option<Vec<Selector>> {
    parse_selector_list(t, Around::new(None, &Spaces::default()))
}
/// Whether a selector is one that has an effect here, for `@supports`.
pub fn supported(t: &[Tok]) -> bool {
    parse_selector_list(t, Around { strict: true, ..Around::new(None, &Spaces::default()) }).is_some()
}
pub fn parse_selector_list(t: &[Tok], at: Around) -> Option<Vec<Selector>> {
    split_comma(t).into_iter().map(|s| parse_selector(s, at)).collect()
}

/// `:is()`/`:where()` drop invalid branches instead of failing. In nested rules, only what is
/// around them gets a `&` in front.
fn forgiving(t: &[Tok], at: Around) -> Option<Sels> {
    let l: Vec<Selector> = split_comma(t).into_iter().filter_map(|s| parse_complex(s, at)).collect();
    (!at.strict || !l.is_empty() && l.len() == split_comma(t).len()).then(|| Rc::new(l.into()))
}

fn has_amp(t: &[Tok]) -> bool {
    t.iter().any(|t| match t {
        Tok::Delim('&') => true,
        Tok::Func(_, a) => has_amp(a),
        _ => false,
    })
}

fn parse_selector(t: &[Tok], at: Around) -> Option<Selector> {
    let t = trim(t);
    if t.is_empty() {
        return None;
    }
    if let Some(p) = at.parent {
        // In `@scope` a selector is about whatever is in there, with or without the element that it begins at.
        if !has_amp(t) && (!is_scoped(p) || matches!(t[0], Tok::Delim('>' | '+' | '~'))) {
            // Implicit `& ` prefix for nested rules.
            let mut v = vec![Tok::Delim('&')];
            if !matches!(t[0], Tok::Delim('>' | '+' | '~')) {
                v.push(Tok::Ws);
            }
            v.extend_from_slice(t);
            return parse_complex(&v, at);
        }
    }
    parse_complex(t, at)
}

/// What is in the brackets of `:host()` and `::slotted()`: about one element only.
fn single(t: &[Tok], at: Around) -> Option<Sels> {
    let l = parse_selector_list(t, Around { parent: None, ..at })?;
    l.iter().all(|s| !s.list.iter().any(|x| matches!(x, Simple::Left(_)))).then(|| Rc::new(l.into()))
}
/// What `&` stands for right within `@scope`: `:where(:scope)`. Written twice to tell it from a `&` that is not in anything.
pub(super) fn scoped() -> Sels {
    let s = || Simple::State(State::Scope);
    Rc::new([Selector { list: [s(), s()].into(), pseudo: None, spec: 0 }].into())
}
fn is_scoped(p: &Sels) -> bool {
    matches!(&***p, [Selector { list, .. }] if matches!(**list, [Simple::State(State::Scope), Simple::State(State::Scope)]))
}
/// The selectors that say where an `@scope` begins or ends.
pub(super) fn scope_list(t: &[Tok], at: Around) -> Option<Sels> {
    let one = |t| if at.parent.is_some_and(is_scoped) { parse_selector(t, at) } else { parse_complex(trim(t), at) };
    split_comma(t).into_iter().map(one).collect::<Option<Vec<_>>>().map(|l| Rc::new(l.into()))
}

/// What there is at the end of a selector so far, which decides what may still come.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    Element,
    /// A pseudo-element with nothing more to say about it.
    Alone,
    /// `::selection`.
    Chosen,
    /// `::before` and `::after`, which can have a marker.
    Made,
    /// What the mouse can be over.
    Live,
    /// Something of a scrollbar.
    Bar,
    Slotted,
    /// `::part()` and what else is like an element.
    Whole,
}
impl Tail {
    /// Whether the pseudo-class `n` may follow.
    fn takes(self, n: &str) -> bool {
        let live = matches!(n, "hover" | "active" | "focus" | "focus-visible" | "focus-within");
        match self {
            Tail::Element => true,
            Tail::Chosen => n == "window-inactive",
            Tail::Alone | Tail::Made | Tail::Slotted => false,
            Tail::Live => live,
            Tail::Bar => live || matches!(n, "enabled" | "disabled") || BAR.contains(&n),
            Tail::Whole => !matches!(n, "root" | "empty" | "scope") && (n == "window-inactive" || !BAR.contains(&n)) && !n.ends_with("-child") && !n.ends_with("-of-type"),
        }
    }
    /// The same for the pseudo-element `n`.
    fn has(self, n: &str) -> bool {
        match self {
            Tail::Element => true,
            Tail::Made => n == "marker",
            Tail::Slotted => matches!(n, "before" | "after" | "marker" | "placeholder" | "file-selector-button"),
            Tail::Whole => !matches!(n, "part" | "slotted"),
            _ => false,
        }
    }
}
/// What `:vertical` and others say about parts of a scrollbar.
const BAR: &[&str] = &["horizontal", "vertical", "decrement", "increment", "start", "end", "double-button", "single-button", "no-button", "corner-present", "window-inactive"];

fn parse_complex(t: &[Tok], at: Around) -> Option<Selector> {
    let inside = Around { inner: true, ..at };
    let named = |i: usize| matches!(t.get(i), Some(Tok::Ident(_) | Tok::Delim('*')));
    let mut cur: Vec<Simple> = vec![];
    let mut spec = 0u32;
    let mut pseudo = None;
    let mut i = 0;
    let mut has_any = false;
    let mut tail = Tail::Element;
    while i < t.len() {
        let mut comb = None;
        while let Some(c) = t.get(i) {
            comb = match c {
                Tok::Ws => comb.or(Some(Comb::Desc)),
                _ if matches!(comb, Some(Comb::Child | Comb::Next | Comb::Later)) && matches!(c, Tok::Delim('>' | '+' | '~')) => return None,
                Tok::Delim('>') => Some(Comb::Child),
                Tok::Delim('+') => Some(Comb::Next),
                Tok::Delim('~') => Some(Comb::Later),
                _ => break,
            };
            i += 1;
        }
        if let Some(c) = comb {
            if !has_any || i >= t.len() {
                return None;
            }
            cur.push(Simple::Left(c));
        }
        if tail != Tail::Element && (comb.is_some() || t[i] != Tok::Colon) {
            return None;
        }
        // The name of an element comes first.
        let first = comb.is_some() || !has_any;
        if first && t[i] == Tok::Delim('|') && named(i + 1) {
            cur.push(Simple::Space(Atom::new("")));
            i += 1;
        } else if first && named(i) && t.get(i + 1) == Some(&Tok::Delim('|')) && named(i + 2) {
            if let Tok::Ident(n) = &t[i] {
                cur.push(at.spaces.of(n)?);
            }
            i += 2;
        } else if let (true, Some(own)) = (first && (named(i) || !at.inner), at.spaces.own) {
            // Whatever is not said to be in another one. Hosts are in none.
            if t[i] != Tok::Delim('&') && !matches!((&t[i], t.get(i + 1)), (Tok::Colon, Some(Tok::Ident(n) | Tok::Func(n, _))) if n.starts_with("host")) {
                cur.push(Simple::Space(own));
            }
        }
        match &t[i] {
            Tok::Delim('*') | Tok::Ident(_) if !first => return None,
            Tok::Delim('*') => {}
            Tok::Delim('|') => return None,
            Tok::Delim('&') => match at.parent {
                Some(p) => {
                    spec += max_spec(p);
                    cur.push(Simple::Is(p.clone()));
                }
                None => cur.push(Simple::State(State::Scope)),
            },
            Tok::Ident(n) => {
                cur.push(Simple::Tag(Atom::new(n)));
                spec += 1;
            }
            Tok::Hash(h) => {
                cur.push(Simple::Id(Atom::new(h)));
                spec += 1 << 20;
            }
            Tok::Delim('.') => {
                i += 1;
                let Some(Tok::Ident(n)) = t.get(i) else { return None };
                cur.push(Simple::Class(Atom::new(n)));
                spec += 1 << 10;
            }
            Tok::Square(a) => {
                cur.push(parse_attr(a, at.spaces)?);
                spec += 1 << 10;
            }
            Tok::Colon => {
                i += 1;
                let dbl = t.get(i) == Some(&Tok::Colon);
                if dbl {
                    i += 1;
                }
                match t.get(i)? {
                    Tok::Ident(n) => {
                        let n = n.to_ascii_lowercase();
                        if dbl || matches!(n.as_str(), "before" | "after" | "first-line" | "first-letter") {
                            if at.inner || !tail.has(&n) {
                                return None;
                            }
                            let of = tail;
                            tail = match n.as_str() {
                                "before" | "after" => Tail::Made,
                                "selection" => Tail::Chosen,
                                "cue" | "file-selector-button" => Tail::Live,
                                "details-content" => Tail::Whole,
                                _ if n.starts_with("-webkit-scrollbar") || n == "-webkit-resizer" => Tail::Bar,
                                _ if n.starts_with("-webkit-") => Tail::Live,
                                _ => Tail::Alone,
                            };
                            pseudo = Some(match n.as_str() {
                                // The marker of what is made up itself.
                                _ if pseudo.is_some() && of != Tail::Element => Pseudo::Other,
                                "before" => Pseudo::Before,
                                "after" => Pseudo::After,
                                "placeholder" | "-webkit-input-placeholder" => Pseudo::Placeholder,
                                "marker" => Pseudo::Marker,
                                "selection" => Pseudo::Selection,
                                "-webkit-scrollbar" => Pseudo::Scrollbar,
                                "-webkit-scrollbar-thumb" => Pseudo::ScrollbarThumb,
                                "-webkit-scrollbar-track" => Pseudo::ScrollbarTrack,
                                "backdrop" => Pseudo::Backdrop,
                                "file-selector-button" | "-webkit-file-upload-button" => Pseudo::FileButton,
                                _ if at.strict && n.starts_with("-webkit-") && !n.starts_with("-webkit-scrollbar") => return None,
                                _ if n.starts_with("-webkit-") || matches!(n.as_str(), "first-line" | "first-letter" | "details-content" | "cue") => Pseudo::Other,
                                _ => return None,
                            });
                            spec += 1;
                        } else {
                            if !tail.takes(&n) {
                                return None;
                            }
                            match n.as_str() {
                                // The one at the side is the only one with a look of its own.
                                "vertical" if tail == Tail::Bar => {}
                                n if tail != Tail::Element && BAR.contains(&n) => cur.push(Simple::Never),
                                n => cur.push(simple_pseudo(n)?),
                            }
                            spec += 1 << 10;
                        }
                    }
                    Tok::Func(n, a) => {
                        let known = matches!(&**n, "is" | "where" | "-webkit-any") || tail == Tail::Whole && matches!(&**n, "dir" | "lang" | "state");
                        if dbl && (at.inner || !tail.has(n)) || !dbl && !known && tail != Tail::Element {
                            return None;
                        }
                        let s = match &**n {
                            // None of these can say anything about it but what the mouse does.
                            _ if !dbl && matches!(tail, Tail::Alone | Tail::Chosen | Tail::Made | Tail::Slotted) => {
                                if at.strict {
                                    return None;
                                }
                                Simple::Never
                            },
                            "is" | "-webkit-any" => {
                                let l = forgiving(a, inside)?;
                                spec += max_spec(&l);
                                Simple::Is(l)
                            }
                            "where" => Simple::Where(forgiving(a, inside)?),
                            "not" => {
                                let l: Sels = Rc::new(split_comma(a).into_iter().map(|s| parse_complex(s, inside)).collect::<Option<_>>()?);
                                spec += max_spec(&l);
                                Simple::Not(l)
                            }
                            "has" if at.has => return None,
                            "has" => {
                                let inside = Around { has: true, ..inside };
                                let mut v = vec![];
                                for s in split_comma(a) {
                                    let (c, r) = match s.first()? {
                                        Tok::Delim('>') => (Comb::Child, trim(&s[1..])),
                                        Tok::Delim('+') => (Comb::Next, trim(&s[1..])),
                                        Tok::Delim('~') => (Comb::Later, trim(&s[1..])),
                                        _ => (Comb::Desc, s),
                                    };
                                    v.push((c, parse_complex(r, inside)?));
                                }
                                spec += v.iter().map(|(_, s)| s.spec).max().unwrap_or(0);
                                Simple::Has(Rc::new(v))
                            }
                            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                                spec += 1 << 10;
                                let of = a.iter().position(|t| t.is_ident("of"));
                                let (x, y) = parse_nth(&a[..of.unwrap_or(a.len())])?;
                                let of = match of {
                                    Some(i) => {
                                        let l = Rc::new(parse_selector_list(&a[i + 1..], Around { parent: None, ..inside })?.into_boxed_slice());
                                        spec += max_spec(&l);
                                        Some(l)
                                    }
                                    None => None,
                                };
                                Simple::Nth(Rc::new(Nth { a: x, b: y, last: n.contains("last"), of_type: n.contains("type"), of }))
                            }
                            "host" => {
                                spec += 1 << 10;
                                Simple::Host(Some(single(a, inside)?))
                            }
                            "host-context" => Simple::Never,
                            "highlight" if dbl => {
                                let Some(Tok::Ident(p)) = trim(a).first() else { return None };
                                spec += 1;
                                pseudo = Some(Pseudo::Highlight);
                                tail = Tail::Alone;
                                Simple::Marked(Atom::new(p))
                            }
                            "slotted" if dbl => {
                                spec += 1;
                                tail = Tail::Slotted;
                                Simple::Slotted(single(a, inside)?)
                            }
                            "part" if dbl => {
                                let Some(Tok::Ident(p)) = trim(a).first() else { return None };
                                spec += 1;
                                tail = Tail::Whole;
                                cur.push(Simple::Left(Comb::Part));
                                Simple::Attr(Atom::new("part"), Rc::new(AttrTest { op: AttrOp::Word, v: p.clone(), ci: Case::Strict }))
                            }
                            "lang" => {
                                spec += 1 << 10;
                                match trim(a).first() {
                                    Some(Tok::Ident(l) | Tok::Str(l)) => Simple::Lang(Rc::new(l.to_ascii_lowercase())),
                                    _ => return None,
                                }
                            }
                            "dir" => {
                                spec += 1 << 10;
                                Simple::Dir(trim(a).first()?.is_ident("rtl"))
                            }
                            "state" | "active-view-transition-type" => Simple::Never,
                            _ if dbl && !at.strict => {
                                tail = Tail::Live;
                                pseudo = Some(Pseudo::Other);
                                Simple::Never
                            }
                            _ => return None,
                        };
                        cur.push(s);
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
        has_any = true;
        i += 1;
    }
    if !has_any {
        return None;
    }
    // The compounds change places, but not what is in them.
    cur.reverse();
    cur.split_mut(|s| matches!(s, Simple::Left(_))).for_each(|l| l.reverse());
    Some(Selector { list: cur.into(), pseudo, spec })
}

fn simple_pseudo(n: &str) -> Option<Simple> {
    let nth = |a, b, last, of_type| Simple::Nth(Rc::new(Nth { a, b, last, of_type, of: None }));
    let both = |of_type| Simple::Is(Rc::new([Selector { list: [nth(0, 1, false, of_type), nth(0, 1, true, of_type)].into(), pseudo: None, spec: 0 }].into()));
    Some(match n {
        "first-child" => nth(0, 1, false, false),
        "last-child" => nth(0, 1, true, false),
        "first-of-type" => nth(0, 1, false, true),
        "last-of-type" => nth(0, 1, true, true),
        // :only-* is first and last at once.
        "only-child" => both(false),
        "only-of-type" => both(true),
        "host" => Simple::Host(None),
        "any-link" | "link" | "-webkit-any-link" => Simple::State(State::Link),
        "visited" => Simple::State(State::Visited),
        "hover" => Simple::State(State::Hover),
        "active" => Simple::State(State::Active),
        "focus" => Simple::State(State::Focus),
        "focus-visible" => Simple::State(State::FocusVisible),
        "focus-within" => Simple::State(State::FocusWithin),
        "root" => Simple::State(State::Root),
        "-quirks" => Simple::State(State::Quirks),
        "-list" => Simple::State(State::List),
        "empty" => Simple::State(State::Empty),
        "checked" => Simple::State(State::Checked),
        "disabled" => Simple::State(State::Disabled),
        "enabled" => Simple::State(State::Enabled),
        "required" => Simple::State(State::Required),
        "optional" => Simple::State(State::Optional),
        "read-only" => Simple::State(State::ReadOnly),
        "read-write" => Simple::State(State::ReadWrite),
        "placeholder-shown" => Simple::State(State::PlaceholderShown),
        "defined" => Simple::State(State::Defined),
        "target" => Simple::State(State::Target),
        "scope" => Simple::State(State::Scope),
        "indeterminate" => Simple::State(State::Indeterminate),
        "valid" => Simple::State(State::Valid),
        "invalid" => Simple::State(State::Invalid),
        "user-valid" => Simple::State(State::UserValid),
        "user-invalid" => Simple::State(State::UserInvalid),
        "in-range" => Simple::State(State::InRange),
        "out-of-range" => Simple::State(State::OutOfRange),
        "popover-open" => Simple::State(State::Popover),
        "open" => Simple::State(State::Open),
        "modal" => Simple::State(State::Modal),
        "fullscreen" | "-webkit-full-screen" => Simple::State(State::Fullscreen),
        "autofill" | "-webkit-autofill" | "target-within" | "current" | "past" | "future" | "playing" | "paused" | "default" | "picture-in-picture" | "active-view-transition" => Simple::Never,
        _ => return None,
    })
}

fn parse_attr(t: &[Tok], spaces: &Spaces) -> Option<Simple> {
    let mut t: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    // Attributes in namespaces are known by their usual names, like `xlink:href`.
    let mut space = "";
    let mut any = false;
    match t[..] {
        [Tok::Delim('|'), Tok::Ident(_), ..] => drop(t.remove(0)),
        [Tok::Delim('*'), Tok::Delim('|'), Tok::Ident(_), ..] => {
            any = true;
            t.drain(..2);
        }
        [Tok::Ident(p), Tok::Delim('|'), Tok::Ident(_), ..] => {
            space = match spaces.of(p)? {
                Simple::Space(s) if s.as_str() == crate::dom::XLINK => "xlink:",
                Simple::Space(s) if s.as_str() == crate::dom::XML => "xml:",
                Simple::Space(s) if s.as_str().is_empty() => "",
                _ => return Some(Simple::Never),
            };
            t.drain(..2);
        }
        _ => {}
    }
    let Some(Tok::Ident(name)) = t.first() else { return None };
    let name = name.to_ascii_lowercase();
    if any {
        let one = |p: &str| Some(Selector { list: [attr_test(Atom::new(&format!("{p}{name}")), &t)?].into(), pseudo: None, spec: 0 });
        return Some(Simple::Is(Rc::new(vec![one("")?, one("xlink:")?, one("xml:")?].into())));
    }
    attr_test(Atom::new(&format!("{space}{name}")), &t)
}
fn attr_test(name: Atom, t: &[&Tok]) -> Option<Simple> {
    let (op, i) = match t.get(1) {
        None => return Some(Simple::Attr(name, Rc::new(AttrTest { op: AttrOp::Has, v: "".into(), ci: Case::Strict }))),
        Some(Tok::Delim('=')) => (AttrOp::Eq, 2),
        Some(Tok::Delim('~')) => (AttrOp::Word, 3),
        Some(Tok::Delim('|')) => (AttrOp::Dash, 3),
        Some(Tok::Delim('^')) => (AttrOp::Prefix, 3),
        Some(Tok::Delim('$')) => (AttrOp::Suffix, 3),
        Some(Tok::Delim('*')) => (AttrOp::Sub, 3),
        _ => return None,
    };
    attr_value(name, op, t.get(i..)?)
}

/// Attributes of HTML whose values are the same in capitals.
const LOOSE: &[&str] = &[
    "accept", "accept-charset", "align", "alink", "axis", "bgcolor", "charset", "checked", "clear", "codetype", "color", "compact", "declare", "defer", "dir", "direction", "disabled", "enctype", "face",
    "frame", "hreflang", "http-equiv", "lang", "language", "link", "media", "method", "multiple", "nohref", "noresize", "noshade", "nowrap", "readonly", "rel", "rev", "rules", "scope", "scrolling",
    "selected", "shape", "target", "text", "type", "valign", "valuetype", "vlink",
];

fn attr_value(name: Atom, op: AttrOp, t: &[&Tok]) -> Option<Simple> {
    let v: Rc<str> = match t.first()? {
        Tok::Str(s) | Tok::Ident(s) => s.clone(),
        _ => return None,
    };
    let ci = match t.get(1..)? {
        [] if LOOSE.contains(&name.as_str()) => Case::Html,
        [] => Case::Strict,
        [t] if t.is_ident("i") => Case::Loose,
        [t] if t.is_ident("s") => Case::Strict,
        _ => return None,
    };
    Some(Simple::Attr(name, Rc::new(AttrTest { op, v, ci })))
}

pub fn parse_nth(t: &[Tok]) -> Option<(i32, i32)> {
    let s = super::parse::to_css(t).to_ascii_lowercase();
    let s = s.trim();
    // Numbers too large to count to are as good as the largest.
    let num = |s: &str| s.parse::<i64>().ok().map(|n| n.clamp(i32::MIN.into(), i32::MAX.into()) as i32).filter(|_| !s[1..].starts_with(['+', '-']));
    match s {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    match s.split_once('n') {
        Some((a, b)) => {
            let a = match a {
                "" | "+" => 1,
                "-" => -1,
                a => num(a)?,
            };
            // There may be blanks around the second sign, and only there.
            let b = b.trim_start();
            let (minus, b) = match b.strip_prefix(['+', '-']) {
                Some(n) => (b.starts_with('-'), n.trim_start()),
                None => (false, b),
            };
            if b.is_empty() {
                return s.ends_with('n').then_some((a, 0));
            }
            let b = Some(b).filter(|b| b.bytes().all(|c| c.is_ascii_digit())).and_then(num)?;
            Some((a, if minus { -b } else { b }))
        }
        None => Some((0, num(s)?)),
    }
}

/// Evaluation context: `scope` for `:scope`/`&`, `host` when matching a shadow tree's own sheet.
#[derive(Clone, Copy, Default)]
pub struct Ctx {
    pub scope: NodeId,
    pub host: NodeId,
    /// For `::part()`: how many trees the rule is further out than the one around that of the element.
    pub out: u8,
}
/// The names of a part as they are known `out` trees further out than in the one around its own, where the hosts between
/// them pass them on with `exportparts`, and the host that it is a part of there.
pub fn part_names(d: &Dom, id: NodeId, out: u8) -> Option<(NodeId, Vec<&str>)> {
    let host = |n: NodeId| if let Data::Shadow { host } = d.n(d.root_of(n, false)).data { Some(host) } else { None };
    let mut h = host(id)?;
    let mut names: Vec<&str> = d.attr(id, "part")?.split_ascii_whitespace().collect();
    for _ in 0..out {
        let l = d.attr(h, "exportparts")?.split(',').map(|p| p.split_once(':').unwrap_or((p, p)));
        names = l.map(|(a, b)| (a.trim_ascii(), b.trim_ascii())).filter(|p| names.contains(&p.0)).map(|p| p.1).collect();
        h = host(h)?;
    }
    Some((h, names))
}

fn prev_el(d: &Dom, mut n: NodeId) -> NodeId {
    loop {
        n = d.n(n).prev;
        if n == 0 || d.el(n).is_some() {
            return n;
        }
    }
}
fn next_el(d: &Dom, mut n: NodeId) -> NodeId {
    loop {
        n = d.n(n).next;
        if n == 0 || d.el(n).is_some() {
            return n;
        }
    }
}

impl Selector {
    pub fn matches(&self, d: &Dom, id: NodeId, cx: Ctx) -> bool {
        Self::match_from(&self.list, d, id, cx, None)
    }
    /// For what is in `:has()`: the leftmost compound has to stand in relation `c` to `at`.
    fn matches_from(&self, d: &Dom, id: NodeId, cx: Ctx, at: NodeId, c: Comb) -> bool {
        Self::match_from(&self.list, d, id, cx, Some((at, c)))
    }
    /// Compounds from right to left, each with what links it to the one on its left.
    pub fn parts(&self) -> impl Iterator<Item = (&[Simple], Comb)> {
        let mut rest = Some(&*self.list);
        std::iter::from_fn(move || {
            let l = rest.take()?;
            for (i, s) in l.iter().enumerate() {
                if let Simple::Left(c) = s {
                    rest = Some(&l[i + 1..]);
                    return Some((&l[..i], *c));
                }
            }
            Some((l, Comb::Desc))
        })
    }
    /// Whether there is just one compound.
    pub fn single(&self) -> bool {
        self.last().len() == self.list.len()
    }
    /// The compound for the element itself.
    pub fn last(&self) -> &[Simple] {
        self.parts().next().unwrap().0
    }

    fn match_from(l: &[Simple], d: &Dom, id: NodeId, cx: Ctx, end: Option<(NodeId, Comb)>) -> bool {
        let mut i = 0;
        let comb = loop {
            match l.get(i) {
                None => {
                    return match end {
                        None => true,
                        Some((at, Comb::Child)) => d.n(id).parent == at,
                        Some((at, Comb::Next)) => prev_el(d, id) == at,
                        Some((at, Comb::Later)) => d.n(id).parent == d.n(at).parent && std::iter::successors(Some(at), |&n| Some(next_el(d, n)).filter(|&n| n != 0)).skip(1).any(|n| n == id),
                        Some((at, _)) => id != at && d.contains(at, id),
                    }
                }
                Some(Simple::Left(c)) => break *c,
                Some(s) if !s.matches(d, id, cx) => return false,
                _ => i += 1,
            }
        };
        let l = &l[i + 1..];
        let up = |n: NodeId| {
            if n == cx.host {
                // What is around it is not seen from the shadow tree.
                return 0;
            }
            let p = d.n(n).parent;
            if d.el(p).is_some() {
                return p;
            }
            // A shadow tree's rules may reach its host through :host.
            match d.n(p).data {
                Data::Shadow { host } if cx.host == host => host,
                _ => 0,
            }
        };
        match comb {
            Comb::Child => {
                let p = up(id);
                p != 0 && Self::match_from(l, d, p, cx, end)
            }
            Comb::Desc => {
                let mut p = up(id);
                while p != 0 {
                    if Self::match_from(l, d, p, cx, end) {
                        return true;
                    }
                    p = up(p);
                }
                false
            }
            Comb::Next => {
                let p = prev_el(d, id);
                p != 0 && Self::match_from(l, d, p, cx, end)
            }
            Comb::Later => {
                let mut p = prev_el(d, id);
                while p != 0 {
                    if Self::match_from(l, d, p, cx, end) {
                        return true;
                    }
                    p = prev_el(d, p);
                }
                false
            }
            Comb::Part => match d.n(d.root_of(id, false)).data {
                _ if cx.out > 0 => part_names(d, id, cx.out).is_some_and(|p| Self::match_from(l, d, p.0, Ctx { out: 0, ..cx }, end)),
                Data::Shadow { host } => Self::match_from(l, d, host, cx, end),
                _ => false,
            },
        }
    }
}

pub fn matches_any(l: &[Selector], d: &Dom, id: NodeId, cx: Ctx) -> bool {
    l.iter().any(|s| s.pseudo.is_none() && s.matches(d, id, cx))
}

pub fn is_disabled(d: &Dom, id: NodeId) -> bool {
    if !matches!(d.tag(id), "button" | "input" | "select" | "textarea" | "option" | "optgroup" | "fieldset") {
        return false;
    }
    if d.attr(id, "disabled").is_some() {
        return true;
    }
    let (mut c, mut p) = (id, d.n(id).parent);
    if d.is_html(id, "option") {
        return d.is_html(p, "optgroup") && d.attr(p, "disabled").is_some();
    }
    while p != 0 {
        // What is in its first legend stays in use.
        if d.is_html(p, "fieldset") && d.attr(p, "disabled").is_some() && d.children(p).find(|&c| d.is_html(c, "legend")) != Some(c) {
            return true;
        }
        (c, p) = (p, d.n(p).parent);
    }
    false
}

pub fn is_checked(d: &Dom, id: NodeId) -> bool {
    let Some(e) = d.el(id) else { return false };
    match e.tag.as_str() {
        "input" => matches!(d.attr(id, "type"), Some("checkbox" | "radio")) && e.checked.unwrap_or_else(|| d.attr(id, "checked").is_some()),
        "option" => {
            let mut s = d.n(id).parent;
            while s != 0 && !d.is_html(s, "select") {
                s = d.n(s).parent;
            }
            if s != 0 && d.attr(s, "multiple").is_none() {
                // One of them is, even if none says so.
                return crate::page::forms::selected_option(d, s) == id;
            }
            e.checked.unwrap_or_else(|| d.attr(id, "selected").is_some())
        }
        _ => false,
    }
}

/// Whether a script has put a checkbox between on and off. Its value has no other use.
pub fn is_mixed(d: &Dom, id: NodeId) -> bool {
    d.el(id).is_some_and(|e| e.value.as_deref() == Some(MIXED)) && d.attr(id, "type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
}
pub const MIXED: &str = "\u{0}mixed";

pub fn is_text_input(d: &Dom, id: NodeId) -> bool {
    match d.tag(id) {
        "textarea" => true,
        "input" => !matches!(
            d.attr(id, "type").unwrap_or("text").to_ascii_lowercase().as_str(),
            "checkbox" | "radio" | "button" | "submit" | "reset" | "file" | "image" | "range" | "color" | "hidden"
        ),
        _ => false,
    }
}

pub fn is_file(d: &Dom, id: NodeId) -> bool {
    d.is_html(id, "input") && d.attr(id, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("file"))
}

/// Current value of a form control.
pub fn control_value(d: &Dom, id: NodeId) -> String {
    let Some(e) = d.el(id) else { return String::new() };
    if let Some(v) = &e.value {
        return v.clone();
    }
    match e.tag.as_str() {
        "textarea" => d.text_content(id),
        "input" if is_file(d, id) => String::new(),
        _ => d.attr(id, "value").unwrap_or("").to_string(),
    }
}

/// Whether the direction of `id` follows from its text: `dir=auto`, and `<bdi>` on its own.
fn dir_is_auto(d: &Dom, id: NodeId) -> bool {
    match d.attr(id, "dir") {
        Some(v) if v.eq_ignore_ascii_case("auto") => d.el(id).is_some_and(|e| e.ns == Ns::Html),
        Some(v) if v.eq_ignore_ascii_case("ltr") || v.eq_ignore_ascii_case("rtl") => false,
        _ => d.is_html(id, "bdi"),
    }
}
/// The direction of the text in `id`: that of the first letter which has one.
fn text_dir(d: &Dom, id: NodeId) -> bool {
    use crate::gfx::shape::first_strong;
    if matches!(d.tag(id), "input" | "textarea") {
        return first_strong(&control_value(d, id)).unwrap_or(false);
    }
    let mut n = d.next_in(id, id);
    while n != 0 {
        if let Data::Text(t) = &d.n(n).data {
            if let Some(rtl) = first_strong(t) {
                return rtl;
            }
        }
        // What has a direction of its own says nothing about the text around it.
        let apart = matches!(d.tag(n), "bdi" | "script" | "style" | "textarea" | "input") || d.attr(n, "dir").is_some_and(|v| ["ltr", "rtl", "auto"].iter().any(|k| v.eq_ignore_ascii_case(k)));
        n = if apart { d.next_skip(n, id) } else { d.next_in(n, id) };
    }
    false
}
/// The direction that `id` sets itself: whether it is from right to left.
pub fn own_dir(d: &Dom, id: NodeId) -> Option<bool> {
    if dir_is_auto(d, id) {
        let rtl = text_dir(d, id);
        d.autos.borrow_mut().insert(id, rtl);
        return Some(rtl);
    }
    match d.attr(id, "dir") {
        Some(v) if v.eq_ignore_ascii_case("rtl") => Some(true),
        Some(v) if v.eq_ignore_ascii_case("ltr") => Some(false),
        // Phone numbers are the same everywhere.
        _ => (d.is_html(id, "input") && d.attr(id, "type").is_some_and(|t| t.eq_ignore_ascii_case("tel"))).then_some(false),
    }
}
fn is_rtl(d: &Dom, id: NodeId) -> bool {
    let mut n = id;
    while n != 0 {
        if let Some(rtl) = own_dir(d, n) {
            return rtl;
        }
        n = match (d.n(n).parent, &d.n(n).data) {
            (0, Data::Shadow { host }) => *host,
            (p, _) => p,
        };
    }
    false
}
impl Dom {
    /// The text in `id` is another. What takes its direction from it may have to turn around.
    pub(crate) fn text_turned(&mut self, id: NodeId) {
        if self.quirks && !self.full_restyle && self.connected(id) {
            self.ends_turned(id);
        }
        if self.autos.borrow().is_empty() || self.full_restyle {
            return;
        }
        let mut n = id;
        while n != 0 {
            let was = self.autos.borrow().get(&n).copied();
            if let Some(was) = was {
                if !dir_is_auto(self, n) {
                    self.autos.borrow_mut().remove(&n);
                } else if text_dir(self, n) != was {
                    self.restyle_below(n);
                }
            }
            n = self.n(n).parent;
        }
    }
}

impl Simple {
    pub(super) fn matches(&self, d: &Dom, id: NodeId, cx: Ctx) -> bool {
        let Some(e) = d.el(id) else { return false };
        // The host is only visible to its shadow sheet through :host.
        if cx.host == id && id != 0 && !matches!(self, Simple::Host(_) | Simple::Is(_) | Simple::Where(_) | Simple::Not(_)) {
            return false;
        }
        match self {
            Simple::Tag(t) => e.tag == *t || (e.ns == Ns::Html && t.as_str().len() == e.tag.as_str().len() && t.as_str().eq_ignore_ascii_case(e.tag.as_str())),
            Simple::Space(s) => d.space(id) == s.as_str(),
            Simple::Id(i) => e.id == Some(*i),
            Simple::Class(c) => e.classes.contains(c),
            Simple::Attr(n, t) if cx.out > 0 && n.as_str() == "part" => part_names(d, id, cx.out).is_some_and(|p| p.1.contains(&&*t.v)),
            Simple::Attr(n, t) => {
                let AttrTest { op, v, ci } = &**t;
                let Some((_, a)) = e.attrs.iter().find(|(k, _)| k == n || (e.ns != Ns::Html && k.as_str().eq_ignore_ascii_case(n.as_str()))) else { return false };
                if *op == AttrOp::Has {
                    return true;
                }
                let (la, lv);
                let ci = match ci {
                    Case::Strict => false,
                    Case::Loose => true,
                    // Not those that only have the same name in another namespace.
                    Case::Html => e.ns == Ns::Html && d.attr_space(id, n.as_str()).is_empty(),
                };
                let (a, v): (&str, &str) = if ci {
                    la = a.to_ascii_lowercase();
                    lv = v.to_ascii_lowercase();
                    (&la, &lv)
                } else {
                    (a, v)
                };
                match op {
                    AttrOp::Eq => a == v,
                    AttrOp::Word => !v.is_empty() && a.split_ascii_whitespace().any(|w| w == v),
                    AttrOp::Dash => a == v || a.strip_prefix(v).is_some_and(|r| r.starts_with('-')),
                    AttrOp::Prefix => !v.is_empty() && a.starts_with(v),
                    AttrOp::Suffix => !v.is_empty() && a.ends_with(v),
                    AttrOp::Sub => !v.is_empty() && a.contains(v),
                    AttrOp::Has => true,
                }
            }
            Simple::Is(l) | Simple::Where(l) => matches_any(l, d, id, cx),
            Simple::Not(l) => !matches_any(l, d, id, cx),
            // A list of compounds starts at the element, too: `:has(> a > b)`.
            Simple::Has(l) => l.iter().any(|(c, s)| match c {
                _ if !s.single() => {
                    let side = matches!(c, Comb::Next | Comb::Later);
                    let mut top = if side { next_el(d, id) } else { id };
                    while top != 0 {
                        let mut n = if side { top } else { d.next_in(id, id) };
                        while n != 0 {
                            if s.matches_from(d, n, cx, id, *c) {
                                return true;
                            }
                            n = d.next_in(n, top);
                        }
                        top = if side { next_el(d, top) } else { 0 };
                    }
                    false
                }
                Comb::Child => d.children(id).any(|k| s.matches(d, k, cx)),
                Comb::Next => {
                    let n = next_el(d, id);
                    n != 0 && s.matches(d, n, cx)
                }
                Comb::Later => {
                    let mut n = next_el(d, id);
                    while n != 0 {
                        if s.matches(d, n, cx) {
                            return true;
                        }
                        n = next_el(d, n);
                    }
                    false
                }
                _ => {
                    let mut n = d.next_in(id, id);
                    while n != 0 {
                        if s.matches(d, n, cx) {
                            return true;
                        }
                        n = d.next_in(n, id);
                    }
                    false
                }
            }),
            Simple::Nth(t) => {
                let Nth { a, b, last, of_type, of } = &**t;
                if of.as_ref().is_some_and(|l| !matches_any(l, d, id, cx)) {
                    return false;
                }
                let mut i = 1;
                let mut n = id;
                loop {
                    n = if *last { next_el(d, n) } else { prev_el(d, n) };
                    if n == 0 {
                        break;
                    }
                    if (!of_type || d.el(n).unwrap().tag == e.tag) && of.as_ref().map_or(true, |l| matches_any(l, d, n, cx)) {
                        i += 1;
                    }
                }
                if *a == 0 {
                    i == *b
                } else {
                    // Any of the three can be as large as a number gets.
                    let (i, a, b) = (i64::from(i), i64::from(*a), i64::from(*b));
                    (i - b) % a == 0 && (i - b) / a >= 0
                }
            }
            Simple::Host(l) => cx.host == id && l.as_ref().map_or(true, |l| l.iter().any(|s| s.matches(d, id, Ctx { host: 0, ..cx }))),
            // Here it is about the slot; the cascade has looked at the child in it.
            Simple::Slotted(_) => cx.host != 0,
            Simple::Lang(l) => {
                let mut n = id;
                while n != 0 {
                    if let Some(v) = d.attr(n, "lang") {
                        let v = v.to_ascii_lowercase();
                        return v == **l || v.strip_prefix(&***l).is_some_and(|r| r.starts_with('-'));
                    }
                    n = d.n(n).parent;
                }
                false
            }
            Simple::Dir(rtl) => is_rtl(d, id) == *rtl,
            Simple::Marked(_) => true,
            Simple::Never | Simple::Left(_) => false,
            Simple::State(s) => match s {
                State::Hover => d.hover.contains(&id),
                State::Active => d.active.contains(&id),
                State::Focus => (d.focus == id || e.shadow != 0 && d.focus_below(id)) && !d.aside,
                State::FocusVisible => d.focus == id && !d.aside && d.key_focus,
                State::FocusWithin => d.focus != 0 && !d.aside && (d.contains(id, d.focus) || d.focus_below(id)),
                State::Root => d.n(id).parent == d.root,
                State::Quirks => d.quirks,
                State::List => crate::page::forms::list_rows(d, id).is_some(),
                State::Empty => d.children(id).all(|c| match &d.n(c).data {
                    Data::Text(t) => t.is_empty(),
                    n => matches!(n, Data::Comment(_)),
                }),
                State::Link => matches!(e.tag.as_str(), "a" | "area") && d.attr(id, "href").is_some(),
                State::Visited => false,
                State::Checked => is_checked(d, id),
                State::Disabled => is_disabled(d, id),
                State::Enabled => matches!(e.tag.as_str(), "button" | "input" | "select" | "textarea" | "option" | "fieldset") && !is_disabled(d, id),
                State::Required => d.attr(id, "required").is_some(),
                State::Optional => matches!(e.tag.as_str(), "input" | "select" | "textarea") && d.attr(id, "required").is_none(),
                State::ReadWrite => is_text_input(d, id) && d.attr(id, "readonly").is_none() && !is_disabled(d, id) || d.attr(id, "contenteditable").is_some_and(|v| v != "false"),
                State::ReadOnly => !(is_text_input(d, id) && d.attr(id, "readonly").is_none() && !is_disabled(d, id)),
                State::PlaceholderShown => is_text_input(d, id) && d.attr(id, "placeholder").is_some() && control_value(d, id).is_empty(),
                State::Defined => e.ns != Ns::Html || !e.tag.as_str().contains('-') || d.defined.contains(&e.tag),
                State::Target => d.target == id,
                State::Scope => {
                    if cx.scope != 0 {
                        cx.scope == id
                    } else {
                        d.n(id).parent == d.root
                    }
                }
                State::Indeterminate => is_mixed(d, id) || e.tag.as_str() == "progress" && d.attr(id, "value").is_none(),
                State::Valid => matches!(e.tag.as_str(), "input" | "select" | "textarea" | "form" | "fieldset") && !forms::wrong(d, id),
                State::Invalid => forms::wrong(d, id),
                State::UserValid => d.tried.contains(&id) && !forms::wrong(d, id),
                State::UserInvalid => d.tried.contains(&id) && forms::wrong(d, id),
                State::InRange => forms::outside(d, id) == Some(false),
                State::OutOfRange => forms::outside(d, id) == Some(true),
                State::Popover => d.pop.contains(&id),
                State::Open => d.attr(id, "open").is_some(),
                State::Modal => d.attr(id, "open").is_some() && d.modal.contains(&id),
                State::Fullscreen => d.full.contains(&id),
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Id(Atom),
    Class(Atom),
    Attr(Atom),
    Tag(Atom),
}
/// Names that together cover every element the compound can match, best kind first.
fn slots(comp: &[Simple]) -> Option<Vec<Slot>> {
    let pick = |f: &dyn Fn(&Simple) -> Option<Slot>| comp.iter().find_map(f).map(|s| vec![s]);
    pick(&|s| if let Simple::Id(a) = s { Some(Slot::Id(*a)) } else { None })
        .or_else(|| pick(&|s| if let Simple::Class(a) = s { Some(Slot::Class(*a)) } else { None }))
        .or_else(|| {
            comp.iter().find_map(|s| match s {
                Simple::Is(l) | Simple::Where(l) if !l.is_empty() => {
                    let mut v = vec![];
                    for s in l.iter() {
                        for k in slots(s.last())? {
                            if !v.contains(&k) {
                                v.push(k);
                            }
                        }
                    }
                    Some(v)
                }
                _ => None,
            })
        })
        .or_else(|| pick(&|s| if let Simple::Attr(a, ..) = s { Some(Slot::Attr(*a)) } else { None }))
        .or_else(|| pick(&|s| if let Simple::Tag(a) = s { Some(Slot::Tag(Atom::new(&a.as_str().to_ascii_lowercase()))) } else { None }))
}

pub fn lower_tag(e: &Element) -> Atom {
    if e.ns == Ns::Html { e.tag } else { Atom::new(&e.tag.as_str().to_ascii_lowercase()) }
}

/// Things filed under what a compound selector asks for, to find those that may match an element.
pub struct Buckets<T> {
    id: HashMap<Atom, Vec<T>>,
    class: HashMap<Atom, Vec<T>>,
    tag: HashMap<Atom, Vec<T>>,
    attr: HashMap<Atom, Vec<T>>,
    any: Vec<T>,
}
impl<T> Default for Buckets<T> {
    fn default() -> Self {
        Buckets { id: HashMap::default(), class: HashMap::default(), tag: HashMap::default(), attr: HashMap::default(), any: vec![] }
    }
}
impl<T: Copy> Buckets<T> {
    pub fn add(&mut self, comp: &[Simple], v: T) {
        let l = slots(comp).unwrap_or_default();
        if l.is_empty() {
            self.any.push(v);
        }
        for k in l {
            match k {
                Slot::Id(a) => self.id.entry(a),
                Slot::Class(a) => self.class.entry(a),
                Slot::Attr(a) => self.attr.entry(a),
                Slot::Tag(a) => self.tag.entry(a),
            }
            .or_insert_with(|| Vec::with_capacity(1))
            .push(v);
        }
    }
    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        for m in [&mut self.id, &mut self.class, &mut self.tag, &mut self.attr] {
            m.retain(|_, l| {
                l.retain(&keep);
                !l.is_empty()
            });
        }
        self.any.retain(&keep);
    }
    /// Whether `f` holds for something that may match `e`. What was filed under several names
    /// can come up twice.
    #[inline]
    pub fn any(&self, e: &Element, mut f: impl FnMut(T) -> bool) -> bool {
        let mut run = |l: Option<&Vec<T>>| l.is_some_and(|l| l.iter().any(|&v| f(v)));
        e.id.is_some_and(|i| run(self.id.get(&i)))
            || e.classes.iter().any(|c| run(self.class.get(c)))
            || run(self.tag.get(&lower_tag(e)))
            || !self.attr.is_empty() && e.attrs.iter().any(|(k, _)| run(self.attr.get(k)))
            || run(Some(&self.any))
    }
}
/// Whether elements can be looked up by a name for this compound.
pub fn has_name(comp: &[Simple]) -> bool {
    slots(comp).is_some_and(|l| !l.is_empty())
}

/// The shortest list of elements that contains whatever in the document matches the compound.
/// `None` if there are many, or if it does not say.
fn few<'a>(d: &'a Dom, comp: &[Simple]) -> Option<&'a [NodeId]> {
    let list = |s: &Simple| match s {
        Simple::Id(a) => Some(d.ids.get(a).map_or(&[][..], |l| l)),
        Simple::Class(a) => d.named(Name::Class(*a)),
        Simple::Attr(a, ..) => d.named(Name::Attr(*a)),
        Simple::Tag(a) => d.named(Name::Tag(Atom::new(&a.as_str().to_ascii_lowercase()))),
        _ => None,
    };
    comp.iter().filter_map(list).min_by_key(|l| l.len())
}

/// Elements below `root` that match, in tree order.
pub fn query(d: &Dom, root: NodeId, sels: &[Selector], first: bool) -> Vec<NodeId> {
    let cx = Ctx { scope: if d.el(root).is_some() { root } else { 0 }, ..Ctx::default() };
    let mut out = vec![];
    let mut top = root;
    if d.root_of(root, false) == d.root {
        // Most of what scripts look for is rare or not there at all.
        let live: Vec<&Selector> = sels.iter().filter(|s| s.pseudo.is_none() && !s.parts().any(|p| few(d, p.0).is_some_and(|l| l.is_empty()))).collect();
        if live.is_empty() {
            return out;
        }
        if let Some(l) = live.iter().map(|s| few(d, s.last())).collect::<Option<Vec<_>>>() {
            for (s, l) in live.iter().zip(l) {
                out.extend(l.iter().copied().filter(|&n| n != root && d.contains(root, n) && s.matches(d, n, cx)));
            }
            if out.len() > 1 {
                out.sort_unstable_by(|&a, &b| d.order(a, b));
                out.dedup();
                out.truncate(if first { 1 } else { usize::MAX });
            }
            return out;
        }
        if let [s] = live[..] {
            // Below the only element that an outer part can mean.
            let mut parts = s.parts();
            let mut link = parts.next().unwrap().1;
            for (p, left) in parts {
                if !matches!(std::mem::replace(&mut link, left), Comb::Desc | Comb::Child) {
                    break;
                }
                if let Some(&[one]) = few(d, p) {
                    if d.contains(top, one) {
                        top = one;
                    } else if !d.contains(one, top) {
                        return out;
                    }
                }
            }
        }
    }
    let mut n = d.next_in(top, top);
    while n != 0 {
        if d.el(n).is_some() && matches_any(sels, d, n, cx) {
            out.push(n);
            if first {
                break;
            }
        }
        n = d.next_in(n, top);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::parse::tokenize;
    use super::*;
    fn q(html: &str, sel: &str) -> usize {
        let d = crate::html::parse_document(html.into());
        let s = parse_selectors(&tokenize(sel)).unwrap_or_else(|| panic!("bad selector {sel}"));
        query(&d, d.root, &s, false).len()
    }
    #[test]
    fn matching() {
        let h = "<div id=a class='x y'><p>1</p><p class=x>2</p><span>3</span></div><div data-k='foo bar' lang=en-US><i></i></div>";
        for (s, n) in [
            ("p", 2), ("#a > p", 2), ("div .x", 1), (".x.y", 1), ("p + p", 1), ("p ~ span", 1), ("p:first-child", 1), ("p:last-child", 0), ("p:last-of-type", 1),
            ("p:not(.x)", 1), (":is(p, span)", 3), ("div:has(> span)", 1), ("body:has(> div > span)", 1), ("body:has(> span)", 0), ("div:has(body span)", 0), ("p:has(+ p + span)", 1), ("p:has(~ div > p)", 0), ("[data-k~=bar]", 1), ("[data-k^=foo]", 1), ("[data-k*='o b']", 1), ("[data-k$=bar]", 1),
            (":nth-child(2n+1)", 6), ("i:empty", 1), (":lang(en)", 2), ("[lang|=en]", 1), ("div > *", 4), ("*|p", 2), (":root", 1), ("body p.x", 1),
        ] {
            assert_eq!(q(h, s), n, "{s}");
        }
    }
    #[test]
    fn wrong_ones() {
        for s in [".a*", "[a]p", "a ~~ b", "a > > b", "> a", "a >", "[a=1]", "[a='b' j]", "[a=b|]", ":nth-child(+ n)", ":nth-child(n+ -1)", ":nth-child(3 n)", ":nth-child()", "a,", ""] {
            assert!(parse_selectors(&tokenize(s)).is_none(), "{s}");
        }
        // The values of some attributes of HTML are the same in small and in capital letters.
        let h = "<p align=Left data-k=Left lang=x></p>";
        for (s, n) in [("[align=left]", 1), ("[align=left s]", 0), ("[data-k=left]", 0), ("[data-k=left i]", 1), ("p:nth-child(+n + 1)", 1), ("p:nth-child(2n- 1)", 1), ("p:nth-child(99999999999)", 0), ("p:nth-child(-99999999999n + 1)", 1), ("p:nth-child(-n - 99999999999)", 0)] {
            assert_eq!(q(h, s), n, "{s}");
        }
    }
    /// The shortcuts of `query` against looking at every element, while the document changes.
    #[test]
    fn queries_find_the_same_without_the_index() {
        let mut d = crate::html::parse_document("<body><div id=a class='x y'><svg viewBox='0 0 1 1'><g/></svg></div>".into());
        let mut seed = 3u32;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        let sels = ["i", ".x", ".y, i", "#a .x", "#b i, b", ".z > i", "[data-k]", "[viewbox]", "svg g", ".x.z", ".y i", "i:not(.x)", "DIV", "p", ".x + .y", "#a, #b", "b .w", "* > .z", "[data-k] ~ b", ".w b"];
        let sels = sels.map(|s| parse_selectors(&tokenize(s)).unwrap());
        let mut els = vec![d.body(), d.by_id("a")];
        for step in 0..3000 {
            let n = els[rnd(els.len())];
            match rnd(8) {
                0..=2 => {
                    let e = d.element(["i", "b", "div", "b"][rnd(4)], Ns::Html);
                    d.set_attr(e, "class", ["x", "y z", "w", ""][rnd(4)]);
                    let at = d.n(n).first;
                    d.insert(n, e, if rnd(2) == 0 { at } else { 0 });
                    els.push(e);
                }
                3 => d.set_attr(n, "class", ["x", "y", "z x", "w y x x"][rnd(4)]),
                4 => d.set_attr(n, ["id", "data-k"][rnd(2)], ["a", "b"][rnd(2)]),
                5 => d.remove_attr(n, ["id", "class", "data-k"][rnd(3)]),
                _ if n != els[0] && rnd(6) == 0 => d.detach(n),
                _ => {}
            }
            let s = &sels[rnd(sels.len())];
            let root = if rnd(2) == 0 { d.root } else { els[rnd(els.len())] };
            let cx = Ctx { scope: if root == d.root { 0 } else { root }, ..Ctx::default() };
            let mut all = vec![];
            let mut k = d.next_in(root, root);
            while k != 0 {
                if d.el(k).is_some() && matches_any(s, &d, k, cx) {
                    all.push(k);
                }
                k = d.next_in(k, root);
            }
            assert_eq!(query(&d, root, s, false), all, "step {step}: {s:?}");
            assert_eq!(query(&d, root, s, true), all.into_iter().take(1).collect::<Vec<_>>(), "step {step}: {s:?}");
        }
    }
    #[test]
    fn specificity() {
        let sp = |s: &str| parse_selectors(&tokenize(s)).unwrap()[0].spec;
        assert_eq!(sp("#a .b c"), (1 << 20) + (1 << 10) + 1);
        assert_eq!(sp(":where(#a) b"), 1);
        assert_eq!(sp(":is(#a, b)"), 1 << 20);
        assert_eq!(sp("a::before"), 2);
    }
    #[test]
    fn invalid() {
        for s in ["", "a >", "> a", "a:bogus", ".", "a,,b", "::nope"] {
            assert!(parse_selectors(&tokenize(s)).is_none(), "{s}");
        }
    }
}
