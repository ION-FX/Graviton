//! Rule indexing, matching, the cascade, incremental restyling and animations.
use super::anchor;
use super::inval::{Inval, DEEP};
use super::media;
use super::parse::*;
use super::props as P;
use super::select::*;
use super::style::*;
use super::syntax::Syntax;
use super::values::*;
use crate::dom::*;
use crate::gfx::font::{Fit, Src};
use crate::svg::smil::{Ask, Smil};
use crate::util::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct Env {
    pub vw: f32,
    pub vh: f32,
    pub dpr: f32,
    pub dark: bool,
    pub reduced_motion: bool,
}

pub struct Sheet {
    /// Shadow root the sheet lives in, or 0 for the document.
    pub scope: NodeId,
    pub rules: Rc<Vec<Rule>>,
    pub media: Vec<Tok>,
    /// The element around the sheet if an `@scope` in it is about that, or 0.
    pub at: NodeId,
}

/// Families, weight, and whether it is italic.
pub type Digit = (Rc<[Rc<str>]>, u16, bool);

/// What a rule asks of the surroundings of an element, from the inside out.
type Cond = Option<Rc<Around>>;
struct Around {
    up: Cond,
    what: Where,
    /// Whether it or one around it is an `@scope`.
    scoped: bool,
}
enum Where {
    /// `@container`: the name and the condition.
    Container(Option<Atom>, Rc<[Tok]>),
    /// `@scope`: where it begins and ends.
    Scope(Option<Sels>, Sels),
}
fn each(c: &Cond) -> impl Iterator<Item = &Rc<Around>> {
    std::iter::successors(c.as_ref(), |c| c.up.as_ref())
}
fn is_scoped(c: &Cond) -> bool {
    c.as_ref().is_some_and(|c| c.scoped)
}

/// A rule for one of its selectors.
struct Flat {
    sels: Sels,
    decls: Rc<Block>,
    cont: Cond,
    idx: u32,
    /// Number in `Layers`, or `u32::MAX`.
    layer: u32,
    /// Index into `Stylist::loaded`; `GONE` in free slots.
    sheet: u32,
    /// Position in the sheet.
    nth: u32,
}
const GONE: u32 = u32::MAX;

/// What rules are filed under names for: enough to turn most of them down.
#[derive(Clone, Copy)]
struct Entry {
    rule: u32,
    /// Names that must occur among the ancestors, as slots of `Bloom`.
    need: [u16; 2],
}

/// A style sheet whose rules are in the index.
struct Loaded {
    src: Rc<Vec<Rule>>,
    /// See `Sheet`.
    at: NodeId,
    scope: NodeId,
    /// Position among the sheets.
    pos: u32,
    /// From the browser rather than the page.
    ua: bool,
    rules: Vec<u32>,
    keyframes: Vec<(Atom, Rc<Vec<Keyframe>>)>,
    registered: Vec<(Atom, Registered)>,
    faces: Vec<FontFace>,
    places: Vec<(Atom, Rc<Vec<Decl>>, u32)>,
}
/// `@position-try` rules by their names and the trees that they are in.
type Places = HashMap<(Atom, NodeId), Rc<Vec<Decl>>>;
/// The rule of that name from the tree where it was written, or else from the closest one around that, and where it is from.
fn placed<'a>(d: &Dom, l: &'a Places, n: &anchor::Name) -> Option<(NodeId, &'a Rc<Vec<Decl>>)> {
    let mut tree = n.1;
    loop {
        if let Some(r) = l.get(&(n.0, tree)) {
            return Some((tree, r));
        }
        let Some(Data::Shadow { host }) = d.nodes.get(tree as usize).filter(|_| tree != 0).map(|n| &n.data) else { return None };
        let up = d.root_of(*host, false);
        tree = if matches!(d.n(up).data, Data::Shadow { .. }) { up } else { 0 };
    }
}

/// Counting Bloom filter over the names (tag, id, classes) of the ancestors being visited.
struct Bloom(Vec<u8>);
impl Bloom {
    const SIZE: usize = 4096;
    /// This slot is always set.
    const NONE: u16 = Self::SIZE as u16;
    fn new() -> Bloom {
        let mut v = vec![0; Self::SIZE + 1];
        v[Self::SIZE] = 1;
        Bloom(v)
    }
    fn slot(kind: u32, a: Atom) -> u16 {
        (a.raw().wrapping_mul(4).wrapping_add(kind).wrapping_mul(0x9e37_79b1) >> 20) as u16
    }
    fn names(d: &Dom, id: NodeId, f: &mut dyn FnMut(u16)) {
        let Some(e) = d.el(id) else { return };
        f(Self::slot(0, lower_tag(e)));
        e.id.iter().for_each(|a| f(Self::slot(1, *a)));
        e.classes.iter().for_each(|a| f(Self::slot(2, *a)));
    }
    fn add(&mut self, d: &Dom, id: NodeId) {
        Self::names(d, id, &mut |s| self.0[s as usize] = self.0[s as usize].saturating_add(1));
    }
    fn remove(&mut self, d: &Dom, id: NodeId) {
        // Saturated slots stay set: the filter may only err towards "maybe".
        Self::names(d, id, &mut |s| if self.0[s as usize] < 255 { self.0[s as usize] -= 1 });
    }
}

/// Collects names that some ancestor must have for `s` to match, tags last.
fn needs(s: &Selector, anc: bool, out: &mut Vec<(bool, u16)>) {
    let mut anc = anc;
    for (comp, comb) in s.parts() {
        for x in comp {
            match x {
                Simple::Class(a) if anc => out.push((false, Bloom::slot(2, *a))),
                Simple::Id(a) if anc => out.push((false, Bloom::slot(1, *a))),
                Simple::Tag(a) if anc => out.push((true, Bloom::slot(0, Atom::new(&a.as_str().to_ascii_lowercase())))),
                Simple::Is(l) | Simple::Where(l) if l.len() == 1 => needs(&l[0], anc, out),
                _ => {}
            }
        }
        anc = matches!(comb, Comb::Desc | Comb::Child);
    }
}

/// The rules of one tree.
#[derive(Default)]
struct Index {
    main: Buckets<Entry>,
    host: Vec<u32>,
    slotted: Vec<u32>,
    part: Vec<u32>,
}

type VarMap = HashMap<Atom, Rc<[Tok]>>;

/// Inherited custom properties. An element that sets a few of them only stores those and points
/// at its parent's, since design systems define hundreds on the root.
#[derive(Default)]
pub struct Scope {
    up: Option<Rc<Scope>>,
    depth: u8,
    /// `None` hides the inherited value.
    set: HashMap<Atom, Option<Rc<[Tok]>>>,
}

impl Scope {
    /// The names of all that have a value.
    fn names(&self) -> Vec<String> {
        let (mut seen, mut l, mut at) = (HashSet::default(), vec![], Some(self));
        while let Some(s) = at {
            l.extend(s.set.iter().filter(|(n, v)| seen.insert(**n) && v.is_some()).map(|(n, _)| n.as_str().to_string()));
            at = s.up.as_deref();
        }
        l
    }
    fn get(&self, n: &Atom) -> Option<&Rc<[Tok]>> {
        let mut s = self;
        loop {
            if let Some(v) = s.set.get(n) {
                return v.as_ref();
            }
            s = s.up.as_deref()?;
        }
    }
    fn below(up: &Rc<Scope>, set: HashMap<Atom, Option<Rc<[Tok]>>>) -> Rc<Scope> {
        if up.depth < 6 && !(up.up.is_none() && up.set.len() < set.len() * 2) {
            return Rc::new(Scope { up: Some(up.clone()), depth: up.depth + 1, set });
        }
        let mut all = set;
        let mut s = Some(up);
        while let Some(u) = s {
            for (k, v) in &u.set {
                all.entry(*k).or_insert_with(|| v.clone());
            }
            s = u.up.as_ref();
        }
        all.retain(|_, v| v.is_some());
        all.shrink_to_fit();
        Rc::new(Scope { up: None, depth: 0, set: all })
    }
    fn chain(s: &Rc<Scope>) -> impl Iterator<Item = &Rc<Scope>> {
        std::iter::successors(Some(s), |s| s.up.as_ref())
    }
    /// Names that do not mean the same in both.
    fn changed(a: &Rc<Scope>, b: &Rc<Scope>, above: Option<Moved>) -> HashSet<Atom> {
        fn own<'a>(s: &'a Rc<Scope>, end: Option<&'a Rc<Scope>>) -> impl Iterator<Item = &'a Atom> {
            Scope::chain(s).take_while(move |s| !end.is_some_and(|e| Rc::ptr_eq(s, e))).flat_map(|s| s.set.keys())
        }
        let has = |s: &Rc<Scope>, up: &Rc<Scope>| Scope::chain(s).any(|s| Rc::ptr_eq(s, up));
        let differs = |n: &&Atom| a.get(n) != b.get(n);
        if let Some(m) = above.filter(|m| has(a, m.was) && has(b, m.now)) {
            return own(a, Some(m.was)).chain(own(b, Some(m.now))).chain(m.names).filter(differs).copied().collect();
        }
        let common = Scope::chain(a).find(|s| has(b, s));
        own(a, common).chain(own(b, common)).filter(differs).copied().collect()
    }
    fn same(a: &Rc<Scope>, b: &Rc<Scope>, above: Option<Moved>) -> bool {
        Rc::ptr_eq(a, b)
            || !above.is_some_and(|m| Rc::ptr_eq(a, m.was) && Rc::ptr_eq(b, m.now))
                && a.set == b.set
                && match (&a.up, &b.up) {
                    (None, None) => true,
                    (Some(a), Some(b)) => Scope::same(a, b, above),
                    _ => false,
                }
    }
}

/// Custom properties that changed for the children of an element.
#[derive(Clone, Copy)]
struct Moved<'a> {
    was: &'a Rc<Scope>,
    now: &'a Rc<Scope>,
    names: &'a HashSet<Atom>,
}

#[derive(Clone, Default)]
pub struct Vars {
    pub inh: Rc<Scope>,
    /// Values of non-inheriting registered properties set on this element.
    pub own: Option<Rc<VarMap>>,
}

#[derive(Clone, PartialEq)]
struct Registered {
    inherits: bool,
    syntax: Option<Syntax>,
    initial: Option<Rc<[Tok]>>,
}

struct Run {
    /// By which scripts know it, as with `KfRun`.
    no: u32,
    prop: Atom,
    from: Rc<Style>,
    /// Where it turns back to if the change is undone, and how much of the time that takes.
    back: Rc<Style>,
    part: f32,
    /// The delay is over.
    on: bool,
    start: f64,
    dur: f32,
    delay: f32,
    ease: Easing,
}
struct Frame {
    at: f32,
    style: Rc<Style>,
    props: Vec<Atom>,
    ease: Option<Easing>,
}
struct KfRun {
    no: u32,
    /// What a script has made of it: it is over for good, or it stands still or goes on whatever the style says.
    off: bool,
    still: Option<bool>,
    /// Non-zero for animations created by `element.animate()`.
    id: u32,
    anim: Animation,
    start: f64,
    /// When it was paused.
    held: Option<f64>,
    src: Rc<Vec<Keyframe>>,
    frames: Vec<Frame>,
    done: bool,
    /// Which round it is in, or -1 before the first.
    round: i64,
}
impl KfRun {
    fn cancelled(&self, key: Key, now: f64, ev: &mut Vec<AnimEvent>) {
        if self.id == 0 && self.round >= 0 && !self.done {
            ev.push(AnimEvent { no: self.no, ..event(key, "animationcancel", self.anim.name, (self.held.unwrap_or(now) - self.start) as f32 - self.anim.delay, 0) });
        }
    }
    /// How long until there is something new to see.
    fn next(&self, now: f64) -> f64 {
        let a = &self.anim;
        let (t, dur) = (now - self.start - a.delay as f64, a.dur as f64);
        if t < 0. {
            return 0.001 - t;
        }
        let ease = self.frames.iter().find(|f| f.at == 0.).and_then(|f| f.ease.as_ref()).unwrap_or(&a.ease);
        match ease {
            Easing::Steps(n, _) if !a.reverse && !a.alternate && self.frames.iter().all(|f| f.at == 0. || f.at == 1.) => {
                let step = dur / (*n).max(1) as f64;
                (step - t % step).min(dur * a.count as f64 - t) + 0.001
            }
            _ if dur < 15. => 0.,
            _ => 0.25,
        }
    }
}
struct NodeAnim {
    base: Rc<Style>,
    runs: Vec<Run>,
    kfs: Vec<KfRun>,
}

#[derive(Debug)]
pub struct AnimEvent {
    pub node: NodeId,
    pub pseudo: Option<Pseudo>,
    pub kind: &'static str,
    pub name: String,
    pub elapsed: f32,
    pub id: u32,
    /// The same as in `StyleAnim`, or 0.
    pub no: u32,
}
/// An animation or a transition that the style of an element has started.
pub struct StyleAnim {
    pub no: u32,
    pub node: NodeId,
    pub pseudo: Option<Pseudo>,
    pub transition: bool,
    pub name: String,
    pub start: f64,
    pub held: Option<f64>,
    pub done: bool,
    pub how: Animation,
    /// Where in it which properties have which values.
    pub frames: Vec<(f32, &'static str, String)>,
}

/// Nodes whose styles changed, with bits for `Dom::lay`.
type Changes = Vec<(NodeId, u8)>;

#[derive(Clone, PartialEq)]
pub struct FontFace {
    pub family: String,
    pub weight: (u16, u16),
    pub italic: bool,
    /// The least and the most of `font-stretch`, as in `Forms::wide`.
    pub wide: (i16, i16),
    pub srcs: Vec<Src>,
    pub fit: Fit,
    /// How its weight is written.
    pub said: String,
    pub ranges: Vec<(u32, u32)>,
}

type Key = (NodeId, Option<Pseudo>);
type Starts = Rc<[(NodeId, u32)]>;

/// A rule that applies to an element, in the order of the cascade.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Matched {
    pseudo: u8,
    origin: u8,
    /// Rules of its shadow tree, of the trees that it is in a slot of, of its `OWN` and for `::part`.
    tree: u8,
    layer: u32,
    spec: u32,
    /// The closer the start of its `@scope` is, the more; 0 if it is not in one.
    near: u32,
    sheet: u32,
    nth: u32,
    /// Index into `Stylist::rules`, or one of the two below.
    rule: u32,
}
/// Declarations from presentational attributes and from the `style` attribute.
const HINTS: u32 = u32::MAX - 1;
const INLINE: u32 = u32::MAX;
const OWN: u8 = 8;

fn code(p: Option<Pseudo>) -> u8 {
    p.map_or(0, |p| p as u8 + 1)
}

#[derive(Clone)]
struct Computed {
    style: Rc<Style>,
    vars: Vars,
    uses: Uses,
}
/// Custom properties that would change a style. `None` if that is not known.
type Uses = Option<Rc<Vec<Atom>>>;

fn var_names(t: &[Tok], out: &mut Vec<Atom>) {
    for t in t {
        if let Tok::Func(n, a) = t {
            if let ("var", Some(Tok::Ident(v))) = (&**n, trim(a).first()) {
                out.push(Atom::new(v));
            }
        }
        if let Tok::Func(_, a) | Tok::Paren(a) | Tok::Square(a) | Tok::Curly(a) = t {
            var_names(a, out);
        }
    }
}

/// A computed style by what went into it.
struct Shared {
    parent: Option<Rc<Style>>,
    pvars: Vars,
    cqw: f32,
    ns: u8,
    pseudo: u8,
    rules: Box<[u32]>,
    hints: Option<Rc<[Decl]>>,
    inline: Option<Rc<[Decl]>>,
    out: Computed,
}

/// The shadow root an element is in and its host, or zeros in the document.
type Tree = (NodeId, NodeId);

/// Pseudo-elements that get styles of their own.
const STYLED: [Pseudo; 7] = [Pseudo::Before, Pseudo::After, Pseudo::Placeholder, Pseudo::Marker, Pseudo::Scrollbar, Pseudo::ScrollbarThumb, Pseudo::FileButton];

/// Levels of `Stylist::visit`.
const INHERIT: u8 = 1;
const ALL: u8 = 2;
/// Only for elements that take over values which are not inherited by themselves.
const TAKE: u8 = 3;

pub struct Stylist {
    pub env: Env,
    pub sheets: Vec<Sheet>,
    pub layers: Layers,
    ua: Rc<Vec<Rule>>,
    /// Element-hiding rules of the content blocker.
    /// Sheets of the content blocker.
    user: Vec<Rc<Vec<Rule>>>,
    /// Sheets of extensions, by a name that they are taken away with. They come before those of the page.
    more: Vec<(String, Rc<Vec<Rule>>)>,
    names: Option<Names>,
    looked: usize,
    /// The environment that `loaded` was made for.
    env_used: Option<Env>,
    loaded: Vec<Option<Loaded>>,
    /// Empty places in `loaded`.
    spare: Vec<u32>,
    rules: Vec<Flat>,
    free: Vec<u32>,
    /// Rules of the browser, which apply in every tree.
    base: Index,
    index: HashMap<NodeId, Index>,
    /// Positions of `layers.names` in the cascade.
    ranks: Vec<u32>,
    /// How many of the rules in `inval` are gone.
    old_rules: usize,
    registered: HashMap<Atom, Registered>,
    /// Those of `CSS.registerProperty`, which count more than the rules.
    scripted: HashMap<Atom, Registered>,
    keyframes: HashMap<Atom, Rc<Vec<Keyframe>>>,
    places: Places,
    /// Where the declarations are that are being read, and the trees of their rules, where there is more than one.
    from: std::cell::RefCell<Vec<(std::ops::Range<*const Decl>, NodeId)>>,
    inval: Rc<Inval>,
    bloom: Option<Bloom>,
    /// Some rule depends on container sizes.
    pub has_cont: bool,
    /// An element that was there before opens more or fewer quotations, which those inside have to know.
    quoting: bool,
    pub styles: Vec<Option<Rc<Style>>>,
    vars: Vec<Option<Vars>>,
    /// For elements and their pseudo-elements together.
    uses: Vec<Uses>,
    pub pseudos: HashMap<(NodeId, Pseudo), Rc<Style>>,
    /// Styles by a hash of what they are made from.
    share: HashMap<u64, Shared>,
    /// Whether the document is in quirks mode.
    quirks: bool,
    /// Styles and scopes that may come out the same for other elements, by `key`.
    pool: HashMap<u64, Rc<Style>>,
    scopes: HashMap<u64, Vec<Rc<Scope>>>,
    used: HashMap<u64, Rc<Vec<Atom>>>,
    pool_max: usize,
    /// How large `share` may get before it is searched for entries nobody uses.
    share_max: usize,
    /// Some element took over a value that is not inherited by itself.
    own_used: std::cell::Cell<bool>,
    /// The same for ordinary properties; `Style::takes` tells which elements.
    takes_used: std::cell::Cell<bool>,
    inline: std::collections::HashMap<Rc<str>, Rc<[Decl]>>,
    hints: std::collections::HashMap<Hints, Rc<[Decl]>>,
    anims: HashMap<Key, NodeAnim>,
    /// `element.animate()` requests: node → (id, animation, keyframes).
    pub web_anims: HashMap<NodeId, Vec<(u32, Animation, Rc<Vec<Keyframe>>)>>,
    pub events: Vec<AnimEvent>,
    pub now: f64,
    /// Whether a meta element says that the page can be light, and dark.
    pub scheme: (bool, bool),
    /// Border-box width of query containers after the last layout.
    pub cont_w: HashMap<NodeId, (f32, f32)>,
    /// Attributes that generated content has shown so far.
    shown_attrs: Vec<Atom>,
    root_fs: std::cell::Cell<f32>,
    /// `cont_width` of the element whose style is computed.
    cqw: std::cell::Cell<f32>,
    /// Width of `0` in the fonts for which the unit `ch` came up; `None` if still to be measured.
    /// Animations in drawings.
    smil: Smil,
    units: std::cell::RefCell<HashMap<Digit, Option<Units>>>,
    /// Those of the root element, and how high its lines are.
    root_units: std::cell::Cell<(Units, f32)>,
    root_face: std::cell::RefCell<Option<Digit>>,
}

/// Boolean combination of parenthesised conditions of an @container.
/// `None` if it depends on something that is not known.
fn condition(w: &[&Tok], f: &dyn Fn(&[Tok]) -> Option<bool>) -> Option<bool> {
    let one = |t: &Tok| match t {
        Tok::Paren(p) => {
            let inner: Vec<&Tok> = p.iter().filter(|t| **t != Tok::Ws).collect();
            if matches!(inner.first(), Some(Tok::Paren(_))) || inner.first().is_some_and(|t| t.is_ident("not")) {
                condition(&inner, f)
            } else {
                f(p)
            }
        }
        _ => None,
    };
    if w.first().is_some_and(|t| t.is_ident("not")) {
        return one(w.get(1)?).map(|b| !b);
    }
    let mut acc = one(w.first()?);
    let mut i = 1;
    while i + 1 < w.len() {
        let v = if w[i + 1].is_ident("not") { w.get(i + 2).and_then(|t| one(t)).map(|b| !b) } else { one(w[i + 1]) };
        let and = w[i].is_ident("and");
        // One that decides is enough.
        acc = if acc == Some(!and) || v == Some(!and) { Some(!and) } else { acc.and(v) };
        i += if w[i + 1].is_ident("not") { 3 } else { 2 };
    }
    acc
}

/// What a container query asks about the size of the container.
fn size_feature(t: &[Tok], vw: f32, vh: f32, cx: &Cx) -> Option<bool> {
    let w: Vec<&Tok> = t.iter().filter(|t| **t != Tok::Ws).collect();
    let dim = |n: &str| match n {
        "width" | "inline-size" => Some(vw),
        "height" | "block-size" => Some(vh),
        "aspect-ratio" => Some(vw / vh.max(1.)),
        _ => None,
    };
    // Lengths are not plain numbers.
    let ratio = w.iter().any(|t| matches!(t, Tok::Ident(n) if n.ends_with("-ratio")));
    let v = |t: &Tok| if ratio { number(t, cx) } else { length_px(t, cx) };
    // `(min-width: 600px)`
    if let [Tok::Ident(n), Tok::Colon, rest @ ..] = &w[..] {
        let n = n.to_ascii_lowercase();
        let mut x = v(rest.first()?)?;
        if let [_, Tok::Delim('/'), d] = rest {
            x /= v(d)?;
        }
        return Some(if let Some(d) = n.strip_prefix("min-") {
            dim(d)? >= x - 0.01
        } else if let Some(d) = n.strip_prefix("max-") {
            dim(d)? <= x + 0.01
        } else {
            (dim(&n)? - x).abs() < 0.01
        });
    }
    // Range syntax: `(400px <= width < 700px)`
    let mut vals: Vec<f32> = vec![];
    let mut ops: Vec<(char, bool)> = vec![];
    let mut div = false;
    for t in &w {
        match t {
            Tok::Delim('/') if ratio => div = true,
            t if std::mem::take(&mut div) => *vals.last_mut()? /= v(t)?,
            Tok::Delim(c @ ('<' | '>')) => ops.push((*c, false)),
            // `=` either completes `<=`/`>=` or stands alone.
            Tok::Delim('=') if ops.len() == vals.len() && !ops.is_empty() => ops.last_mut().unwrap().1 = true,
            Tok::Delim('=') => ops.push(('=', true)),
            Tok::Ident(n) => vals.push(dim(&n.to_ascii_lowercase())?),
            t => vals.push(v(t)?),
        }
    }
    if ops.is_empty() {
        return Some(vals.first().is_some_and(|v| *v > 0.));
    }
    Some(ops.iter().enumerate().all(|(i, (c, eq))| match (vals.get(i), vals.get(i + 1)) {
        (Some(a), Some(b)) => match c {
            '<' => a < b || *eq && a == b,
            '>' => a > b || *eq && a == b,
            _ => a == b,
        },
        _ => false,
    }))
}

/// Substitutes `var()`/`env()`. `None` means the declaration is invalid at computed-value time.
fn subst(t: &[Tok], look: &mut dyn FnMut(Atom) -> Option<Rc<[Tok]>>, depth: u32) -> Option<Vec<Tok>> {
    if depth > 40 {
        return None;
    }
    let mut out = Vec::with_capacity(t.len() + 4);
    for t in t {
        match t {
            Tok::Func(n, a) if &**n == "var" || &**n == "env" => {
                let i = a.iter().position(|t| *t == Tok::Comma);
                let name = trim(&a[..i.unwrap_or(a.len())]);
                let Some(Tok::Ident(id)) = name.first() else { return None };
                if &**n == "env" && (id.starts_with("safe-area-") || id.starts_with("keyboard-inset-")) {
                    // Known to be nothing, so that it does not come to the other value.
                    out.push(Tok::Dim(0., "px".into()));
                    continue;
                }
                let v = if &**n == "env" { None } else { look(Atom::new(id)) };
                match v {
                    Some(v) => out.extend(v.iter().cloned()),
                    None => match i {
                        Some(i) => out.extend(subst(trim(&a[i + 1..]), look, depth + 1)?),
                        None if &**n == "env" => out.push(Tok::Dim(0., "px".into())),
                        None => return None,
                    },
                }
                if out.len() > 20000 {
                    return None;
                }
            }
            Tok::Func(n, a) if has_var(a) => out.push(Tok::Func(n.clone(), subst(a, look, depth + 1)?.into())),
            Tok::Paren(a) if has_var(a) => out.push(Tok::Paren(subst(a, look, depth + 1)?.into())),
            Tok::Square(a) if has_var(a) => out.push(Tok::Square(subst(a, look, depth + 1)?.into())),
            Tok::Curly(a) if has_var(a) => out.push(Tok::Curly(subst(a, look, depth + 1)?.into())),
            t => out.push(t.clone()),
        }
    }
    Some(out)
}

/// Adds the rules for a class or id name to a style sheet.
pub type Names = Box<dyn Fn(&str, &mut String)>;

impl Stylist {
    pub fn new(env: Env) -> Stylist {
        let mut layers = Layers::default();
        let ua = Rc::new(parse_sheet(include_str!("ua.css"), &mut layers, None));
        Stylist {
            env,
            sheets: vec![],
            layers,
            ua,
            user: vec![],
            more: vec![],
            names: None,
            looked: 0,
            env_used: None,
            loaded: vec![],
            spare: vec![],
            rules: vec![],
            free: vec![],
            base: Index::default(),
            index: HashMap::default(),
            ranks: vec![],
            old_rules: 0,
            registered: HashMap::default(),
            scripted: HashMap::default(),
            keyframes: HashMap::default(),
            places: HashMap::default(),
            from: Default::default(),
            inval: Default::default(),
            bloom: None,
            has_cont: false,
            quoting: false,
            styles: vec![],
            vars: vec![],
            uses: vec![],
            pseudos: HashMap::default(),
            share: HashMap::default(),
            quirks: false,
            pool: HashMap::default(),
            scopes: HashMap::default(),
            used: HashMap::default(),
            pool_max: 1024,
            share_max: 1024,
            own_used: Default::default(),
            takes_used: Default::default(),
            inline: Default::default(),
            hints: Default::default(),
            anims: HashMap::default(),
            web_anims: HashMap::default(),
            events: vec![],
            now: 0.,
            scheme: (true, false),
            cont_w: HashMap::default(),
            shown_attrs: vec![],
            root_fs: std::cell::Cell::new(16.),
            cqw: std::cell::Cell::new(0.),
            smil: Smil::default(),
            units: Default::default(),
            root_units: std::cell::Cell::new((Units::ABOUT, 19.)),
            root_face: Default::default(),
        }
    }

    /// Measures what units like `ch` need, with `again` also what it knows. Returns whether something is
    /// different now; then all has to be styled again.
    pub fn measure(&mut self, again: bool, mut f: impl FnMut(&Digit) -> Units) -> bool {
        let mut new = false;
        if let Some(k) = self.root_face.get_mut().clone().filter(|_| ROOT_USED.get()) {
            self.units.get_mut().entry(k).or_default();
        }
        for (k, v) in self.units.get_mut().iter_mut().filter(|(_, v)| again || v.is_none()) {
            let w = Some(f(k));
            new |= *v != w;
            *v = w;
        }
        if new {
            self.unshare();
        }
        new
    }
    fn units(&self, s: &Style) -> Option<Units> {
        *self.units.borrow_mut().entry((s.font_family.clone(), s.font_weight, s.italic)).or_default()
    }

    /// Sets the rules that hide ad slots: a sheet, and a way to ask about each class and id.
    pub fn hide(&mut self, css: &str, names: Option<Names>) {
        self.user = vec![Rc::new(parse_sheet(css, &mut self.layers, None))];
        self.names = names;
    }

    /// Adds a sheet that does not belong to the page.
    pub fn add(&mut self, name: &str, css: &str) {
        let r = Rc::new(parse_sheet(css, &mut self.layers, None));
        self.more.push((name.into(), r));
    }
    /// Takes the last one with this name away.
    pub fn take_away(&mut self, name: &str) -> bool {
        self.more.iter().rposition(|m| m.0 == name).map(|i| self.more.remove(i)).is_some()
    }

    /// Asks about the names that turned up since the last time; `true` if there are new rules.
    pub fn look(&mut self) -> bool {
        let Some(f) = &self.names else { return false };
        let mut css = String::new();
        // These are the names of every document that this thread has had, and the answer is read as a sheet of the
        // browser's own. So only what can be nothing but a name in there is asked about.
        let plain = |n: &str| !n.is_empty() && n.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'));
        self.looked = Atom::since(self.looked, |n| {
            if plain(n) {
                f(n, &mut css)
            }
        });
        if css.is_empty() {
            return false;
        }
        self.user.push(Rc::new(parse_sheet(&css, &mut self.layers, None)));
        true
    }

    /// Brings the rules up to date with `sheets` and marks the elements that this concerns.
    /// Returns the declared `@font-face` rules if they are not the same as before.
    pub fn rebuild(&mut self, d: &mut Dom) -> Option<Vec<FontFace>> {
        // What was collected so far refers to the old rules.
        d.settle();
        d.inval = Default::default();
        if self.env_used.as_ref() != Some(&self.env) {
            self.env_used = Some(self.env.clone());
            self.loaded.clear();
            self.spare.clear();
            self.rules.clear();
            self.free.clear();
            self.index.clear();
            self.base = Index::default();
            self.old_rules = 0;
            self.inval = Default::default();
            let ua = self.ua.clone();
            self.load(ua, 0, 0, true, 0);
            d.full_restyle = true;
        }
        let mut want: Vec<(NodeId, NodeId, Rc<Vec<Rule>>)> = self.user.iter().chain(self.more.iter().map(|m| &m.1)).map(|u| (0, 0, u.clone())).collect();
        want.extend(self.sheets.iter().filter(|s| media::matches(&s.media, &self.env)).map(|s| (s.scope, s.at, s.rules.clone())));
        // Sheets that stay in the same order keep their rules.
        let mut have: HashMap<(NodeId, NodeId, *const Vec<Rule>), Vec<u32>> = HashMap::default();
        let mut old: Vec<(u32, u32)> = self.loaded.iter().enumerate().skip(1).filter_map(|(i, l)| Some((l.as_ref()?.pos, i as u32))).collect();
        old.sort_unstable();
        for &(_, i) in old.iter().rev() {
            let l = self.loaded[i as usize].as_ref().unwrap();
            have.entry((l.scope, l.at, Rc::as_ptr(&l.src))).or_default().push(i);
        }
        let had_faces: Vec<FontFace> = self.faces();
        let old_layers = std::mem::replace(&mut self.ranks, self.layers.rank());
        let (mut added, mut kept, mut last) = (vec![], HashSet::default(), 0);
        for (i, (scope, around, src)) in want.into_iter().enumerate() {
            let at = i as u32 + 1;
            let same = have.get_mut(&(scope, around, Rc::as_ptr(&src))).and_then(|l| l.pop()).filter(|&i| self.loaded[i as usize].as_ref().is_some_and(|l| l.pos > last));
            match same {
                Some(i) => {
                    let l = self.loaded[i as usize].as_mut().unwrap();
                    last = std::mem::replace(&mut l.pos, at);
                    kept.insert(i);
                }
                None => added.push((src, scope, around, at)),
            }
        }
        let gone: HashSet<u32> = old.into_iter().map(|o| o.1).filter(|i| !kept.contains(i)).collect();
        let lost: Vec<u32> = gone.iter().flat_map(|&i| self.loaded[i as usize].as_ref().unwrap().rules.iter().copied()).collect();
        self.old_rules += lost.len();
        if self.old_rules > self.rules.len() / 2 {
            // Too much of it is about rules that are gone.
            self.inval = Default::default();
            self.old_rules = 0;
            d.has_seen.clear();
            let (inv, mut known) = (Rc::get_mut(&mut self.inval).unwrap(), HashSet::default());
            self.rules.iter().filter(|f| f.sheet != GONE && !gone.contains(&f.sheet)).for_each(|f| {
                inv.add(&f.sels, f.idx);
                for c in each(&f.cont).filter(|_| is_scoped(&f.cont)) {
                    if let (Where::Scope(a, b), true) = (&c.what, known.insert(Rc::as_ptr(c))) {
                        a.iter().for_each(|a| inv.around(a));
                        inv.around(b);
                    }
                }
            });
        }
        let mut new: Vec<u32> = vec![];
        for (src, scope, around, at) in added {
            let i = self.load(src, scope, around, false, at);
            new.extend(&self.loaded[i].as_ref().unwrap().rules);
        }
        // Layers may only come in between.
        let moved = (1..old_layers.len()).any(|i| (0..i).any(|k| (old_layers[i] < old_layers[k]) != (self.ranks[i] < self.ranks[k])));
        let (kf, reg, places) = self.names(&gone);
        if moved || reg != self.registered {
            d.full_restyle = true;
        }
        if !d.full_restyle {
            self.mark_rules(d, lost.iter().chain(&new));
            let changed = |n: &Atom| match (kf.get(n), self.keyframes.get(n)) {
                (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
                (a, b) => a.is_some() != b.is_some(),
            };
            let placed = |n: &anchor::Name| match (placed(d, &places, n), placed(d, &self.places, n)) {
                (Some(a), Some(b)) => !Rc::ptr_eq(a.1, b.1),
                (a, b) => a.is_some() != b.is_some(),
            };
            let tries = |s: &Style| s.tries.iter().any(|l| l.iter().any(|t| matches!(t, anchor::Try::Rule(Some(n), _) if placed(n))));
            let uses = |s: &Rc<Style>| s.animation.iter().any(|a| changed(&a.name)) || tries(s);
            let mut l: Vec<NodeId> = self.pseudos.iter().filter(|(_, s)| uses(s)).map(|(k, _)| k.0).collect();
            l.extend(self.styles.iter().enumerate().filter(|(_, s)| s.as_ref().is_some_and(uses)).map(|(i, _)| i as NodeId));
            l.into_iter().for_each(|n| d.restyle(n));
        }
        (self.keyframes, self.registered, self.places) = (kf, reg, places);
        for i in lost {
            // Selectors and declarations go now, the slot is used again.
            let f = &mut self.rules[i as usize];
            (f.sels, f.decls, f.cont, f.sheet) = (Rc::new([].into()), Block::empty(), None, GONE);
            self.free.push(i);
        }
        let mut scopes: Vec<NodeId> = vec![];
        for i in gone {
            scopes.push(self.loaded[i as usize].take().unwrap().scope);
            self.spare.push(i);
        }
        scopes.sort_unstable();
        scopes.dedup();
        for s in scopes {
            let (rules, ix) = (&self.rules, self.index.get_mut(&s).unwrap());
            let live = |r: &u32| rules[*r as usize].sheet != GONE;
            ix.main.retain(|e| live(&e.rule));
            [&mut ix.host, &mut ix.slotted, &mut ix.part].into_iter().for_each(|l| l.retain(live));
            if s != 0 && !self.loaded.iter().flatten().any(|l| l.scope == s) {
                self.index.remove(&s);
            }
        }
        self.has_cont = self.rules.iter().any(|f| each(&f.cont).any(|c| matches!(c.what, Where::Container(..))));
        // Numbers of rules in the keys may mean others from now on.
        self.unshare();
        d.inval = self.inval.clone();
        let faces = self.faces();
        (faces != had_faces).then_some(faces)
    }

    fn in_order(&self) -> Vec<&Loaded> {
        let mut l: Vec<&Loaded> = self.loaded.iter().flatten().collect();
        l.sort_by_key(|l| l.pos);
        l
    }
    fn faces(&self) -> Vec<FontFace> {
        self.in_order().iter().flat_map(|l| l.faces.iter().cloned()).collect()
    }
    /// `@keyframes`, `@property` and `@position-try` rules in force without those of `gone`: the last ones count.
    #[allow(clippy::type_complexity)]
    fn names(&self, gone: &HashSet<u32>) -> (HashMap<Atom, Rc<Vec<Keyframe>>>, HashMap<Atom, Registered>, Places) {
        let mut l: Vec<&Loaded> = self.loaded.iter().enumerate().filter(|(i, _)| !gone.contains(&(*i as u32))).filter_map(|(_, l)| l.as_ref()).collect();
        l.sort_by_key(|l| l.pos);
        let mut places: Vec<_> = l.iter().flat_map(|l| l.places.iter().map(|p| ((p.0, l.scope), p.1.clone(), self.ranks.get(p.2 as usize).copied().unwrap_or(u32::MAX)))).collect();
        places.sort_by_key(|p| p.2);
        let places = places.into_iter().map(|p| (p.0, p.1)).collect();
        (l.iter().flat_map(|l| l.keyframes.iter().cloned()).collect(), l.iter().flat_map(|l| l.registered.iter().cloned()).chain(self.scripted.clone()).collect(), places)
    }
    /// `CSS.registerProperty`. The code is 1 for a wrong value and 2 for a name that is taken.
    pub fn register(&mut self, d: &mut Dom, name: &str, syntax: &str, inherits: bool, value: Option<&str>) -> u8 {
        let n = Atom::new(name);
        if self.scripted.contains_key(&n) {
            return 2;
        }
        let Some(syntax) = Syntax::parse(syntax) else { return 1 };
        let Some(initial) = super::syntax::initial(&syntax, value.map(|v| trim(&tokenize(v)).into())) else { return 1 };
        let r = Registered { inherits, syntax, initial };
        self.scripted.insert(n, r.clone());
        if self.registered.get(&n) != Some(&r) {
            self.registered.insert(n, r);
            self.unshare();
            d.full_restyle = true;
        }
        0
    }

    /// Marks the elements that some of those rules may match.
    fn mark_rules<'a>(&self, d: &mut Dom, rules: impl Iterator<Item = &'a u32>) {
        let mut find: Buckets<u32> = Buckets::default();
        let (mut hosts, mut parts) = (HashSet::default(), false);
        for &r in rules {
            let f = &self.rules[r as usize];
            let scope = self.loaded[f.sheet as usize].as_ref().unwrap().scope;
            let sel = &f.sels[f.idx as usize];
            if scope != 0 {
                // Shadow trees are small.
                hosts.insert(scope);
            } else if sel.parts().any(|p| p.1 == Comb::Part) {
                parts = true;
            } else {
                find.add(sel.last(), r);
            }
        }
        let mut l = vec![];
        let mut n = d.html();
        while n != 0 {
            // Elements without a style get theirs when they show up.
            if self.styles.get(n as usize).is_some_and(|s| s.is_some()) && d.nodes[n as usize].dirty == 0 {
                let hit = |r: u32| {
                    let f = &self.rules[r as usize];
                    self.fits(d, n, f, Ctx::default(), &mut vec![]).is_some()
                };
                if find.any(d.el(n).unwrap(), hit) {
                    l.push(n);
                }
            }
            n = d.next_in(n, d.root);
        }
        if parts {
            l.extend((1..d.nodes.len() as NodeId).filter(|&n| d.attr(n, "part").is_some()));
        }
        l.into_iter().for_each(|n| d.restyle(n));
        for s in hosts {
            if let Data::Shadow { host } = d.n(s).data {
                d.restyle_below(host);
            }
        }
    }

    /// Adds a sheet to the index.
    fn load(&mut self, src: Rc<Vec<Rule>>, scope: NodeId, at: NodeId, ua: bool, pos: u32) -> usize {
        let i = self.spare.pop().map_or(self.loaded.len(), |i| i as usize);
        if i == self.loaded.len() {
            self.loaded.push(None);
        }
        let sheet = i as u32;
        let mut l = Loaded { src: src.clone(), at, scope, pos, ua: ua || pos as usize <= self.user.len(), rules: vec![], keyframes: vec![], registered: vec![], faces: vec![], places: vec![] };
        let mut ix = if ua { std::mem::take(&mut self.base) } else { self.index.remove(&scope).unwrap_or_default() };
        self.flatten(&src, &None, sheet, &mut l, &mut ix);
        if ua {
            self.base = ix;
        } else {
            self.index.insert(scope, ix);
        }
        l.rules.shrink_to_fit();
        self.loaded[i] = Some(l);
        i
    }

    /// Layers rank by where the page first names them, whichever sheet came first over the net.
    pub fn name_layers(&mut self, r: &Rule) {
        let some = |l: &[Rule]| l.iter().any(|r| matches!(r, Rule::Layer(_) | Rule::Media(_) | Rule::Container(_) | Rule::Scope(_)));
        match r {
            Rule::Layer(n) if !self.layers.order.contains(n) => self.layers.order.push(*n),
            Rule::Media(m) if some(&m.1) && media::matches(&m.0, &self.env) => m.1.iter().for_each(|r| self.name_layers(r)),
            Rule::Container(c) if some(&c.2) => c.2.iter().for_each(|r| self.name_layers(r)),
            Rule::Scope(c) if some(&c.2) => c.2.iter().for_each(|r| self.name_layers(r)),
            _ => {}
        }
    }

    fn flatten(&mut self, rules: &[Rule], cont: &Cond, sheet: u32, to: &mut Loaded, ix: &mut Index) {
        for r in rules {
            match r {
                Rule::Style { sels, decls, layer } => {
                    for (i, sel) in sels.iter().enumerate() {
                        Rc::get_mut(&mut self.inval).unwrap().add(sels, i as u32);
                        let f = Flat { sels: sels.clone(), decls: decls.clone(), cont: cont.clone(), idx: i as u32, layer: *layer, sheet, nth: to.rules.len() as u32 };
                        let n = match self.free.pop() {
                            Some(n) => {
                                self.rules[n as usize] = f;
                                n
                            }
                            None => {
                                self.rules.push(f);
                                self.rules.len() as u32 - 1
                            }
                        };
                        to.rules.push(n);
                        let comp = sel.last();
                        if sel.parts().any(|p| p.1 == Comb::Part) {
                            ix.part.push(n);
                            continue;
                        }
                        if comp.iter().any(|s| matches!(s, Simple::Slotted(_))) {
                            ix.slotted.push(n);
                            continue;
                        }
                        if comp.iter().any(|s| matches!(s, Simple::Host(_)) || matches!(s, Simple::Is(l) | Simple::Where(l) if l.iter().any(|x| x.last().iter().any(|s| matches!(s, Simple::Host(_)))))) {
                            ix.host.push(n);
                            if comp.len() == 1 && matches!(comp[0], Simple::Host(_)) {
                                continue;
                            }
                        }
                        let mut l = vec![];
                        needs(sel, false, &mut l);
                        l.sort_unstable();
                        l.dedup();
                        let mut need = [Bloom::NONE; 2];
                        need.iter_mut().zip(l).for_each(|(a, b)| *a = b.1);
                        ix.main.add(comp, Entry { rule: n, need });
                    }
                }
                Rule::Media(m) => {
                    if media::matches(&m.0, &self.env) {
                        self.flatten(&m.1, cont, sheet, to, ix);
                    }
                }
                Rule::Container(c) => {
                    let what = Where::Container(c.0, c.1.clone());
                    self.flatten(&c.2, &Some(Rc::new(Around { up: cont.clone(), what, scoped: is_scoped(cont) })), sheet, to, ix)
                }
                Rule::Scope(c) => {
                    let inv = Rc::get_mut(&mut self.inval).unwrap();
                    c.0.iter().for_each(|l| inv.around(l));
                    inv.around(&c.1);
                    self.flatten(&c.2, &Some(Rc::new(Around { up: cont.clone(), what: Where::Scope(c.0.clone(), c.1.clone()), scoped: true })), sheet, to, ix)
                }
                Rule::Keyframes(n, k) => to.keyframes.push((*n, k.clone())),
                Rule::Property(p) => to.registered.push((p.name, Registered { inherits: p.inherits, syntax: p.syntax.clone(), initial: p.initial.clone() })),
                Rule::FontFace(d) => to.faces.extend(font_face(d)),
                Rule::Place(n, d, layer) => to.places.push((*n, d.clone(), *layer)),
                Rule::Import(_) | Rule::Layer(_) => {}
            }
        }
    }

    fn container_ok(&self, d: &Dom, id: NodeId, c: &Cond) -> bool {
        each(c).all(|c| match &c.what {
            Where::Container(name, cond) => self.contained(d, id, name, cond),
            Where::Scope(..) => true,
        })
    }
    fn contained(&self, d: &Dom, id: NodeId, name: &Option<Atom>, cond: &[Tok]) -> bool {
        let mut p = d.flat_parent(id);
        while p != 0 {
            if let Some(Some(s)) = self.styles.get(p as usize) {
                if s.container && (name.is_none() || *name == s.container_name) {
                    let (w, h) = self.cont_w.get(&p).copied().unwrap_or((self.env.vw, self.env.vh));
                    let cx = cx_for(s, 16., self.env.vw, self.env.vh, self.env.dark);
                    let toks: Vec<&Tok> = cond.iter().filter(|t| **t != Tok::Ws).collect();
                    return condition(&toks, &|t| size_feature(t, w, h, &cx)) == Some(true);
                }
            }
            p = d.flat_parent(p);
        }
        false
    }

    /// What `:scope` can be for `id` in the rules within `c`, each with how far up that is, the closest first.
    /// `at` is the element around the sheet.
    fn starts(d: &Dom, id: NodeId, c: &Cond, at: NodeId, cx: Ctx) -> Starts {
        let Some((c, start, end)) = each(c).find_map(|c| match &c.what {
            Where::Scope(a, b) => Some((c, a, b)),
            _ => None,
        }) else {
            return [(cx.scope, u32::MAX)].into();
        };
        let up = |&n: &NodeId| {
            let p = d.n(n).parent;
            match d.n(p).data {
                _ if n == cx.host => None,
                Data::Shadow { host } if host == cx.host => Some(host),
                _ => d.el(p).map(|_| p),
            }
        };
        let way: Vec<NodeId> = std::iter::successors(Some(id), up).collect();
        let around = if d.el(at).is_some() { at } else if cx.host != 0 { cx.host } else { d.html() };
        let mut out: Vec<(NodeId, u32)> = vec![];
        for &(o, _) in Self::starts(d, id, &c.up, at, cx).iter() {
            for (i, &a) in way.iter().enumerate() {
                let begins = start.as_ref().map_or(a == around, |l| matches_any(l, d, a, Ctx { scope: o, ..cx }));
                let ends = |&n: &NodeId| matches_any(end, d, n, Ctx { scope: a, ..cx });
                if begins && !out.contains(&(a, i as u32)) && !way[..=i].iter().any(ends) {
                    out.push((a, i as u32));
                }
                if a == o {
                    break;
                }
            }
        }
        out.sort_unstable_by_key(|o| o.1);
        out.into()
    }

    /// Whether the selector of a rule is about `id`, and what that makes of `Matched::near`. `seen` keeps the `starts`.
    fn fits(&self, d: &Dom, id: NodeId, f: &Flat, cx: Ctx, seen: &mut Vec<(*const Around, NodeId, Starts)>) -> Option<u32> {
        let s = &f.sels[f.idx as usize];
        let Some(c) = f.cont.as_ref().filter(|c| c.scoped) else { return s.matches(d, id, cx).then_some(0) };
        let k = Rc::as_ptr(c);
        let i = seen.iter().position(|x| (x.0, x.1) == (k, id)).unwrap_or_else(|| {
            let at = self.loaded[f.sheet as usize].as_ref().map_or(0, |l| l.at);
            seen.push((k, id, Self::starts(d, id, &f.cont, at, cx)));
            seen.len() - 1
        });
        seen[i].2.iter().find(|o| s.matches(d, id, Ctx { scope: o.0, ..cx })).map(|o| u32::MAX - o.1)
    }

    /// What `cqw` counts from: the closest container, `id` among them for its pseudo-elements.
    fn cont_width(&self, d: &Dom, id: NodeId, itself: bool) -> f32 {
        let mut p = if self.cont_w.is_empty() { 0 } else if itself { id } else { d.flat_parent(id) };
        while p != 0 {
            if let Some(w) = self.cont_w.get(&p) {
                return w.0;
            }
            p = d.flat_parent(p);
        }
        self.env.vw
    }

    /// The tree whose sheets apply to `id`.
    fn tree_of(d: &Dom, id: NodeId) -> Tree {
        let root = d.root_of(id, false);
        match d.n(root).data {
            Data::Shadow { host } => (root, host),
            _ => (0, 0),
        }
    }

    /// Finds the rules for an element and its pseudo-elements, in cascade order.
    fn collect(&self, d: &Dom, id: NodeId, (scope, host): Tree) -> Vec<Matched> {
        let e = d.el(id).unwrap();
        let (mut out, mut seen) = (vec![], vec![]);
        let mut push = |rule: u32, tree: u8, on: NodeId, cx: Ctx| {
            let f = &self.rules[rule as usize];
            let s = &f.sels[f.idx as usize];
            if let Some(near) = self.fits(d, on, f, cx, &mut seen).filter(|_| self.container_ok(d, id, &f.cont)) {
                let l = self.loaded[f.sheet as usize].as_ref().unwrap();
                let layer = if f.layer == u32::MAX { u32::MAX } else { self.ranks[f.layer as usize] + 1 };
                out.push(Matched { pseudo: code(s.pseudo), origin: !l.ua as u8, tree, layer, spec: s.spec, near, sheet: l.pos, nth: f.nth, rule });
            }
        };
        let cx = Ctx { host, ..Ctx::default() };
        for ix in [Some(&self.base), self.index.get(&scope)].into_iter().flatten() {
            ix.main.any(e, |r| {
                if self.bloom.as_ref().is_none_or(|b| b.0[r.need[0] as usize] != 0 && b.0[r.need[1] as usize] != 0) {
                    push(r.rule, OWN, id, cx);
                }
                false
            });
        }
        if e.shadow != 0 {
            if let Some(ix) = self.index.get(&e.shadow) {
                ix.host.iter().for_each(|&n| push(n, 0, id, Ctx { host: id, ..Ctx::default() }));
            }
        }
        // A slot can be in a slot itself. The further in a tree is, the less its rules count.
        let (mut p, mut n, mut tree) = (d.n(id).parent, id, OWN);
        while let Some(sh) = d.el(p).map(|e| e.shadow).filter(|&s| s != 0) {
            tree = (tree - 1).max(1);
            // What is written before `::slotted()` is about the slot.
            let slot = d.flat_parent(n);
            if slot == p || d.el(slot).is_none() {
                break;
            }
            if let Some(ix) = self.index.get(&sh) {
                let fits = |f: &Flat| f.sels[f.idx as usize].last().iter().all(|s| !matches!(s, Simple::Slotted(l) if !matches_any(l, d, id, Ctx::default())));
                ix.slotted.iter().filter(|&&n| fits(&self.rules[n as usize])).for_each(|&n| push(n, tree, slot, Ctx { host: p, ..Ctx::default() }));
            }
            (n, p) = (slot, d.n(slot).parent);
        }
        // Parts are styled from the trees around theirs, and the further out that is, the more it counts.
        let (mut h, mut out_by) = (host, 0);
        while h != 0 && out_by < 32 && d.attr(id, "part").is_some() {
            let (tree, up) = Self::tree_of(d, h);
            if let Some(ix) = self.index.get(&tree) {
                ix.part.iter().for_each(|&n| push(n, OWN + 1 + out_by, id, Ctx { out: out_by, ..Ctx::default() }));
            }
            if d.attr(h, "exportparts").is_none() {
                break;
            }
            (h, out_by) = (up, out_by + 1);
        }
        // A rule filed under several names may have been found twice.
        out.sort_unstable();
        out.dedup();
        out
    }

    fn inline_decls(&mut self, d: &Dom, id: NodeId) -> Option<Rc<[Decl]>> {
        let s = d.style(id)?;
        if let Some(v) = self.inline.get(s) {
            return Some(v.clone());
        }
        if self.inline.len() >= 1024 {
            self.inline.clear();
        }
        let v: Rc<[Decl]> = parse_decls(&tokenize(s)).into();
        self.inline.insert(s.into(), v.clone());
        Some(v)
    }
    fn hint_decls(&mut self, d: &Dom, id: NodeId) -> Option<Rc<[Decl]>> {
        let h = presentational(d, id);
        if h.is_empty() {
            return None;
        }
        if let Some(v) = self.hints.get(&h) {
            return Some(v.clone());
        }
        if self.hints.len() >= 1024 {
            self.hints.clear();
        }
        let v: Rc<[Decl]> = h
            .iter()
            .filter_map(|(p, v)| hint(p, v))
            .collect();
        self.hints.insert(h, v.clone());
        Some(v)
    }

    /// Computes a style from the rules found for it.
    fn compute(&mut self, d: &Dom, id: NodeId, pseudo: Option<Pseudo>, found: &[Matched], parent: Option<&Rc<Style>>, pvars: &Vars) -> Computed {
        let (mut hints, mut inline) = (None, None);
        let mut m = found.to_vec();
        let swayed = if d.swayed.is_empty() || pseudo.is_some() { None } else { d.swayed.get(&id) };
        if pseudo.is_none() {
            hints = self.hint_decls(d, id);
            let extra = Matched { pseudo: 0, origin: 1, tree: 0, layer: 0, spec: 0, near: 0, sheet: 0, nth: 0, rule: HINTS };
            if hints.is_some() {
                m.insert(m.partition_point(|x| *x < extra), extra);
            }
            inline = self.inline_decls(d, id);
            if let Some(l) = swayed {
                // What animations of a drawing make of it counts more than what it says itself.
                let now = l.iter().filter_map(|(k, v)| svg_hint(d.tag(id), k.as_str(), v)).filter_map(|(p, v)| hint(p, &v));
                inline = Some(inline.iter().flat_map(|i| i.iter().cloned()).chain(now).collect());
            }
            if inline.is_some() {
                m.push(Matched { origin: 2, rule: INLINE, ..extra });
            }
        }
        let is_root = parent.is_none();
        let ns = d.el(id).map_or(0, |e| e.ns as u8);
        let ptr = |s: Option<&Rc<Style>>| s.map_or(0, |s| Rc::as_ptr(s) as usize);
        let addr = |i: &Option<Rc<[Decl]>>| i.as_ref().map_or(0, |i| Rc::as_ptr(i) as *const u8 as usize);
        let own = |v: &Vars| if self.own_used.get() { v.own.as_ref().map_or(0, |o| Rc::as_ptr(o) as usize) } else { 0 };
        let mut h = crate::util::Fast::default();
        use std::hash::Hasher;
        h.write_usize(ptr(parent));
        h.write_usize(Rc::as_ptr(&pvars.inh) as usize);
        h.write_usize(own(pvars));
        h.write_usize(addr(&hints));
        h.write_usize(addr(&inline));
        h.write_u32((ns as u32) << 8 | code(pseudo) as u32);
        let cqw = self.cont_width(d, id, pseudo.is_some());
        self.cqw.set(cqw);
        h.write_u32(cqw.to_bits());
        m.iter().for_each(|m| h.write_u32(m.rule));
        let key = h.finish();
        let top = pseudo.is_none() && !is_root && (d.full.contains(&id) || d.modal.contains(&id) && d.attr(id, "open").is_some() || d.pop.contains(&id));
        // The same names in the same words mean others in another tree.
        let own_names = inline.is_some() && anchor::USED.get() && Self::tree_of(d, id).0 != 0;
        let sharable = !top && swayed.is_none() && !own_names;
        if let Some(s) = self.share.get(&key).filter(|_| sharable) {
            if ptr(s.parent.as_ref()) == ptr(parent)
                && Rc::ptr_eq(&s.pvars.inh, &pvars.inh)
                && own(&s.pvars) == own(pvars)
                && (s.ns, s.pseudo, s.cqw) == (ns, code(pseudo), cqw)
                && addr(&s.hints) == addr(&hints)
                && addr(&s.inline) == addr(&inline)
                && s.rules.iter().eq(m.iter().map(|m| &m.rule))
            {
                return s.out.clone();
            }
        }
        let block = |m: &Matched| -> &[Decl] {
            match m.rule {
                HINTS => hints.as_ref().unwrap(),
                INLINE => inline.as_ref().unwrap(),
                r => &self.rules[r as usize].decls,
            }
        };
        let mut imp: Vec<&Matched> = m.iter().filter(|m| block(m).iter().any(|d| d.important)).collect();
        // Importance inverts the order of origins, trees and layers.
        imp.sort_by_key(|m| (3 - m.origin.min(1), if m.rule == INLINE { 1 } else { OWN as i8 + 1 - m.tree as i8 }, u32::MAX - m.layer, m.origin, m.spec, m.near, m.sheet, m.nth));
        let mut seq: Vec<&Decl> = m.iter().flat_map(|m| block(m).iter().filter(|d| !d.important)).chain(imp.iter().flat_map(|m| block(m).iter().filter(|d| d.important))).collect();
        let def;
        let par = match parent {
            Some(p) => &**p,
            None => {
                def = Style::default();
                &def
            }
        };
        // What stays of the others for `revert`, and for `revert-layer`.
        let below = |d: &Decl, layer: bool| -> Vec<&Decl> {
            let at = |m: &Matched| (m.origin, m.tree, m.layer);
            let own = m.iter().find(|m| block(m).as_ptr_range().contains(&(d as *const Decl))).map(at);
            m.iter().filter(|x| x.origin == 0 || layer && own.is_none_or(|o| at(x) < o)).flat_map(|m| block(m).iter().filter(|d| !d.important)).collect()
        };
        let mut base = None;
        if let Some(i) = seq.iter().rposition(|d| d.prop.raw() == P::all) {
            // Nothing before it counts any more, but for the few properties that it is not about.
            let (all, rest) = (seq[i], seq.split_off(i + 1));
            let is = |k: &str| matches!(&all.value[..], [t] if t.is_ident(k));
            let back = is("revert") || is("revert-layer");
            let apart = |d: &&Decl| d.prop.is_custom() || d.prop.raw() == P::direction;
            let kept = if back { below(all, is("revert-layer")).into_iter().filter(|d| !apart(d)).collect() } else { vec![] };
            seq.retain(apart);
            seq.extend(kept);
            seq.extend(rest);
            if is("initial") {
                base = Some(Style { dark: par.dark, rtl: par.rtl, ..Style::default() });
            } else if is("inherit") {
                base = Some(Style { takes: true, ..par.clone() });
            }
        }
        let mut from = self.from.borrow_mut();
        from.clear();
        if self.index.keys().any(|s| *s != 0) {
            let of = |m: &Matched| match m.rule {
                HINTS => 0,
                INLINE => Self::tree_of(d, id).0,
                r => self.loaded.get(self.rules[r as usize].sheet as usize).and_then(|l| l.as_ref()).map_or(0, |l| l.scope),
            };
            from.extend(m.iter().map(|m| (block(m).as_ptr_range(), of(m))));
        }
        drop(from);
        let mut vars = self.compute_vars(&seq, pvars, None);
        if !self.registered.is_empty() && seq.iter().any(|d| d.prop.is_custom() && self.registered.get(&d.prop).is_some_and(|r| r.syntax.is_some())) {
            // `1em` in those is about the font of this element.
            let size: Vec<&Decl> = seq.iter().copied().filter(|d| matches!(d.prop.raw(), P::zoom | P::font_size | P::font | P::font_family | P::line_height | P::color_scheme | P::color)).collect();
            let s = self.build(&size, par, &vars, is_root, base.as_ref(), &below);
            let cx = cx_for(&s, self.root_font(), self.env.vw, self.env.vh, s.dark);
            let z = if cx.zoom > 0. { cx.zoom } else { 1. };
            let font = self.units(&s).unwrap_or(cx.font);
            let lh = if matches!(s.line_height, LineHeight::Normal) { font.line(cx.em) } else { cx.lh };
            vars = self.compute_vars(&seq, pvars, Some(&Cx { em: cx.em / z, rem: cx.rem / z, lh: lh / z, vw: cx.vw / z, vh: cx.vh / z, cqw: self.cqw.get() / z, zoom: 1., font, root: self.root_units.get(), ..cx }));
        }
        let mut style = self.build(&seq, par, &vars, is_root, base.as_ref(), &below);
        // These have rules of their own in `ua.css`, so none of them shares its style with another element.
        let tag = d.tag(id);
        if pseudo.is_none() && matches!(tag, "input" | "select" | "textarea" | "button" | "meter" | "progress") && d.is_html(id, tag) {
            let look = style.appearance;
            style.as_control(tag, look);
        }
        style.finish(is_root, parent.map_or(Display::Block, |p| p.outer), parent.is_some_and(|p| p.rtl));
        style.top = top && matches!(style.position, Position::Fixed | Position::Absolute);
        if style.tries.is_some() && matches!(style.position, Position::Fixed | Position::Absolute) {
            style.spots = self.spots(&style, &|n| {
                let (tree, d) = placed(d, &self.places, &n)?;
                if tree != 0 {
                    self.from.borrow_mut().push((d.as_ptr_range(), tree));
                }
                // What is important stays as it is.
                let all: Vec<&Decl> = seq.iter().copied().filter(|d| !d.important).chain(d.iter()).chain(seq.iter().copied().filter(|d| d.important)).collect();
                let mut s = self.build(&all, par, &vars, is_root, base.as_ref(), &below);
                s.finish(is_root, style.outer, false);
                Some(anchor::Place::of(&s))
            });
        }
        style.settle();
        if style.takes {
            self.takes_used.set(true);
        }
        let mut uses = vec![];
        seq.iter().filter(|d| d.var).for_each(|d| var_names(&d.value, &mut uses));
        if Rc::ptr_eq(&vars.inh, &pvars.inh) {
            // Set to what they are above, as far as that stays so.
            uses.extend(seq.iter().map(|d| d.prop).filter(|p| p.is_custom()));
        }
        uses.sort_unstable();
        uses.dedup();
        // Keyframes have declarations too.
        let uses = style.animation.is_empty().then(|| self.pooled_uses(uses));
        if !Rc::ptr_eq(&vars.inh, &pvars.inh) {
            vars.inh = self.pooled_scope(vars.inh);
        }
        let out = Computed { style: self.pooled(style), vars, uses };
        if sharable && !(inline.is_some() && anchor::USED.get() && Self::tree_of(d, id).0 != 0) {
            if self.share.len() >= self.share_max {
                self.share.retain(|_, s| Rc::strong_count(&s.out.style) > 2);
                self.share_max = (self.share.len() * 2).max(1024);
            }
            let rules = m.iter().map(|m| m.rule).collect();
            self.share.insert(key, Shared { parent: parent.cloned(), pvars: pvars.clone(), cqw, ns, pseudo: code(pseudo), rules, hints, inline, out: out.clone() });
        }
        out
    }

    fn lookup(&self, v: &Vars, n: Atom) -> Option<Rc<[Tok]>> {
        v.own.as_ref().and_then(|o| o.get(&n)).or_else(|| v.inh.get(&n)).cloned().or_else(|| self.registered.get(&n)?.initial.clone())
    }

    /// With `cx`, registered properties get values of their kind.
    fn compute_vars(&self, seq: &[&Decl], pv: &Vars, cx: Option<&Cx>) -> Vars {
        let custom = || seq.iter().filter(|d| d.prop.is_custom());
        let n = custom().count();
        if n == 0 {
            return Vars { inh: pv.inh.clone(), own: None };
        }
        let mut set: HashMap<Atom, &Decl> = HashMap::with_capacity_and_hasher(n, Default::default());
        set.extend(custom().map(|d| (d.prop, *d)));
        // Resolve references among this element's own properties, detecting cycles.
        fn go(st: &Stylist, n: Atom, set: &HashMap<Atom, &Decl>, pv: &Vars, cx: Option<&Cx>, done: &mut HashMap<Atom, Option<Rc<[Tok]>>>, busy: &mut Vec<(Atom, bool)>) -> Option<Rc<[Tok]>> {
            if let Some(v) = done.get(&n) {
                return v.clone();
            }
            let fallback = || {
                let reg = st.registered.get(&n);
                if reg.map_or(true, |r| r.inherits) {
                    if let Some(v) = pv.inh.get(&n) {
                        return Some(v.clone());
                    }
                }
                reg.and_then(|r| r.initial.clone())
            };
            let Some(d) = set.get(&n) else { return fallback() };
            if let Some(i) = busy.iter().position(|b| b.0 == n) {
                // All that are part of the circle have no value, whatever they say to take instead.
                busy[i..].iter_mut().for_each(|b| b.1 = true);
                return None;
            }
            busy.push((n, false));
            let v: Option<Rc<[Tok]>> = match &d.value[..] {
                [t] if t.is_ident("initial") => st.registered.get(&n).and_then(|r| r.initial.clone()),
                [t] if t.is_ident("inherit") => {
                    if st.registered.get(&n).is_some_and(|r| !r.inherits) {
                        st.own_used.set(true);
                    }
                    st.lookup(pv, n)
                }
                [t] if t.is_ident("unset") || t.is_ident("revert") || t.is_ident("revert-layer") => fallback(),
                _ if d.var => subst(&d.value, &mut |a| go(st, a, set, pv, cx, done, busy), 0).map(Into::into),
                _ => Some(d.value.clone()),
            };
            let v = v.filter(|_| !busy.last().unwrap().1);
            busy.pop();
            let reg = st.registered.get(&n);
            let kind = reg.and_then(|r| r.syntax.as_ref());
            // One that is inherited or the first one is of the kind already.
            let v = match (kind, cx, v) {
                (Some(k), Some(cx), Some(v)) => k.compute(&v, cx).or_else(fallback),
                (_, _, v) => v,
            };
            let v = if v.is_none() && d.var && reg.is_some() { fallback() } else { v };
            done.insert(n, v.clone());
            v
        }
        let mut done = HashMap::with_capacity_and_hasher(n, Default::default());
        let mut busy = vec![];
        for n in set.keys() {
            go(self, *n, &set, pv, cx, &mut done, &mut busy);
        }
        let mut inh: Option<HashMap<Atom, Option<Rc<[Tok]>>>> = None;
        let mut own: Option<VarMap> = None;
        for (n, v) in done {
            if self.registered.get(&n).map_or(true, |r| r.inherits) {
                if pv.inh.get(&n) == v.as_ref() {
                    continue;
                }
                inh.get_or_insert_with(HashMap::default).insert(n, v);
            } else if let Some(v) = v {
                own.get_or_insert_with(HashMap::default).insert(n, v);
            }
        }
        Vars { inh: inh.map_or_else(|| pv.inh.clone(), |m| Scope::below(&pv.inh, m)), own: own.map(Rc::new) }
    }

    fn root_font(&self) -> f32 {
        self.root_fs.get()
    }

    /// Applies declarations in cascade order. With `base`, starts from it (keyframes).
    /// `below` tells what a declaration with `revert` or `revert-layer` gives way to.
    fn build<'a>(&self, seq: &[&Decl], par: &Style, vars: &Vars, is_root: bool, base: Option<&Style>, below: &dyn Fn(&Decl, bool) -> Vec<&'a Decl>) -> Style {
        let mut s = base.cloned().unwrap_or_else(|| Style::inherit(par));
        let dark = self.env.dark;
        let cx_for = |s: &Style, rem: f32, dark: bool| Cx { cqw: self.cqw.get(), root: self.root_units.get(), ..cx_for(s, rem, self.env.vw, self.env.vh, dark) };
        // Only when it has been asked for, it is known that a measure of the font matters.
        let asked = |s: &Style, cx: &mut Cx| {
            let Some(u) = FONT_USED.take().then(|| self.units(s)).flatten() else { return false };
            cx.font = u;
            if matches!(s.line_height, LineHeight::Normal) {
                cx.lh = u.line(s.font_size);
            }
            true
        };
        let apply = |s: &mut Style, d: &Decl, cx: &Cx| {
            let from = self.from.borrow();
            anchor::FROM.set(from.iter().rev().find(|f| f.0.contains(&(d as *const Decl))).map_or(0, |f| f.1));
            drop(from);
            let (buf, one): (Vec<Tok>, Rc<[Tok]>);
            let mut v: &[Tok] = &d.value;
            if d.var {
                let mut look = |n| self.lookup(vars, n).filter(|v| !matches!(&v[..], [t] if t.is_ident("initial")));
                // Most are nothing but a variable that is set.
                let name = match v {
                    [Tok::Func(n, a)] if &**n == "var" => a.iter().find(|t| **t != Tok::Ws),
                    _ => None,
                };
                let whole = if let Some(Tok::Ident(n)) = name { look(Atom::new(n)) } else { None };
                if let Some(w) = whole {
                    one = w;
                    v = trim(&one);
                } else if let Some(b) = subst(&d.value, &mut look, 0) {
                    buf = b;
                    v = trim(&buf);
                } else {
                    s.set(d.prop, &[Tok::Ident("unset".into())], par, cx);
                    return;
                }
            }
            if let [Tok::Ident(k)] = v {
                if k.len() >= 6 && (k.eq_ignore_ascii_case("revert") || k.eq_ignore_ascii_case("revert-layer")) {
                    let size = |p: u32| matches!(p, P::font_size | P::font);
                    let l = below(d, k.len() > 6);
                    let first = Style { font_size: if size(d.prop.raw()) { par.font_size } else { s.font_size }, zoom: s.zoom, dark: s.dark, ..Style::inherit(par) };
                    let l: Vec<&Decl> = l.into_iter().filter(|x| (size(d.prop.raw()) || !size(x.prop.raw())) && !x.prop.is_custom() && !matches!(x.prop.raw(), P::zoom | P::color_scheme)).collect();
                    s.take(d.prop, &self.build(&l, par, vars, false, Some(&first), &|_, _| vec![]));
                    return;
                }
            }
            let fits = s.set(d.prop, v, par, cx) || self.quirks && !d.var && super::style::loose(d).is_some_and(|d| s.set(d.prop, &d.value, par, cx));
            if !fits && d.var {
                s.set(d.prop, &[Tok::Ident("unset".into())], par, cx);
            }
        };
        // System colours and `light-dark()` go by the scheme of the element.
        let mut named = false;
        for d in seq.iter().filter(|d| matches!(d.prop.raw(), P::color_scheme | P::direction)) {
            named |= d.prop.raw() == P::color_scheme;
            apply(&mut s, d, &cx_for(par, 16., dark));
        }
        if is_root && !named {
            s.dark = self.scheme.1 && (dark || !self.scheme.0);
        }
        let dark = s.dark;
        // Font size first: every em in the remaining declarations depends on it.
        for d in seq.iter().filter(|d| d.prop.raw() == P::zoom) {
            let cx = cx_for(&s, self.root_font(), dark);
            s.font_size = par.font_size;
            apply(&mut s, d, &cx);
        }
        for d in seq.iter().filter(|d| matches!(d.prop.raw(), P::font_size | P::font | P::font_family)) {
            let mut cx = cx_for(par, if is_root { 16. } else { self.root_font() }, dark);
            FONT_USED.set(false);
            apply(&mut s, d, &cx);
            if asked(par, &mut cx) {
                apply(&mut s, d, &cx);
            }
        }
        // Text in `monospace` is smaller, unless its size was given in pixels or a font by name.
        let mono = |s: &Style| matches!(&s.font_family[..], [f] if &**f == "monospace");
        if base.is_none() && !s.fs_abs && mono(&s) != mono(par) {
            s.font_size *= if mono(&s) { 0.8125 } else { 1. / 0.8125 };
        }
        if is_root {
            self.root_fs.set(s.font_size);
        }
        for d in seq.iter().filter(|d| d.prop.raw() == P::color) {
            // `currentcolor` in `color` itself means the parent's color.
            let cx = Cx { color: par.color, ..cx_for(&s, self.root_font(), dark) };
            apply(&mut s, d, &cx);
        }
        let mut cx = cx_for(&s, self.root_font(), dark);
        FONT_USED.set(false);
        self.others(seq, &mut s, &mut cx, &apply);
        // Only now it is known which font that is about.
        if asked(&s, &mut cx) {
            self.others(seq, &mut s, &mut cx, &apply);
        }
        if is_root {
            *self.root_face.borrow_mut() = Some((s.font_family.clone(), s.font_weight, s.italic));
            let u = ROOT_USED.get().then(|| self.units(&s)).flatten().unwrap_or(Units::ABOUT);
            let lh = if matches!(s.line_height, LineHeight::Normal) { u.line(s.font_size) } else { cx_for(&s, 16., dark).lh };
            self.root_units.set((u, lh / if s.zoom > 0. { s.zoom } else { 1. }));
        }
        s
    }
    /// The places that a box may have instead of its own, with what `rule` makes of a name.
    fn spots(&self, s: &Style, rule: &dyn Fn(anchor::Name) -> Option<anchor::Place>) -> Option<Rc<[anchor::Spot]>> {
        let none: Rc<[anchor::Flip]> = Rc::new([]);
        let one = |t: &anchor::Try| {
            Some(match t {
                anchor::Try::Area(a) => anchor::Spot { place: None, area: Some(*a), flips: none.clone() },
                anchor::Try::Rule(None, f) => anchor::Spot { place: None, area: None, flips: f.clone() },
                anchor::Try::Rule(Some(n), f) => anchor::Spot { place: Some(Rc::new(rule(*n)?)), area: None, flips: f.clone() },
            })
        };
        let l: Rc<[anchor::Spot]> = s.tries.iter().flat_map(|l| l.iter()).filter_map(one).take(anchor::MOST).collect();
        (!l.is_empty()).then_some(l)
    }
    /// The part of `build` for all that comes after sizes and colours.
    fn others(&self, seq: &[&Decl], s: &mut Style, cx: &mut Cx, apply: &dyn Fn(&mut Style, &Decl, &Cx)) {
        for d in seq {
            if matches!(d.prop.raw(), P::zoom | P::font_size | P::color | P::color_scheme) || d.prop.is_custom() {
                continue;
            }
            let fs = s.font_size;
            apply(s, d, cx);
            s.font_size = if d.prop.raw() == P::font { fs } else { s.font_size };
            if matches!(d.prop.raw(), P::font | P::line_height) {
                cx.lh = if matches!(s.line_height, LineHeight::Normal) { cx.font.line(s.font_size) } else { cx_for(s, 16., cx.vw, cx.vh, cx.dark).lh };
            }
        }
    }

    fn grow(&mut self, d: &Dom) {
        self.quirks = d.quirks;
        let n = d.nodes.len();
        if self.styles.len() < n {
            if self.styles.capacity() < n {
                let more = n + n / 4 - self.styles.len();
                self.styles.reserve_exact(more);
                self.vars.reserve_exact(more);
                self.uses.reserve_exact(more);
            }
            self.styles.resize(n, None);
            self.vars.resize(n, None);
            self.uses.resize(n, None);
        }
    }

    /// Forgets styles kept for elements to come.
    pub fn rest(&mut self) {
        (self.share, self.pool, self.scopes, self.used) = Default::default();
    }
    /// For when what styles and the frames of animations are made of changed in some other way.
    fn unshare(&mut self) {
        self.share.clear();
        self.pool.clear();
    }
    /// The same style for elements that look the same: what is below them is then shared, too.
    fn pooled(&mut self, s: Style) -> Rc<Style> {
        if !s.animation.is_empty() {
            // `animate` takes another style as a sign that its frames have to be made again.
            return Rc::new(s);
        }
        if self.pool.len() + self.scopes.len() >= self.pool_max {
            self.pool.retain(|_, s| Rc::strong_count(s) > 1);
            self.used.retain(|_, s| Rc::strong_count(s) > 1);
            self.scopes.retain(|_, l| {
                l.retain(|s| Rc::strong_count(s) > 1);
                !l.is_empty()
            });
            self.pool_max = ((self.pool.len() + self.scopes.len()) * 2).max(1024);
        }
        let k = s.key();
        if let Some(o) = self.pool.get(&k).filter(|o| ***o == s) {
            return o.clone();
        }
        let s = Rc::new(s);
        self.pool.insert(k, s.clone());
        s
    }
    fn pooled_uses(&mut self, mut l: Vec<Atom>) -> Rc<Vec<Atom>> {
        use std::hash::{Hash, Hasher};
        let mut h = crate::util::Fast::default();
        l.hash(&mut h);
        let o = self.used.entry(h.finish()).or_default();
        if **o != l {
            l.shrink_to_fit();
            *o = Rc::new(l);
        }
        o.clone()
    }
    fn pooled_scope(&mut self, s: Rc<Scope>) -> Rc<Scope> {
        let names = s.set.keys().fold(0, |k, a| k ^ (a.raw() as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let up = |s: &Rc<Scope>| s.up.as_ref().map_or(0, |u| Rc::as_ptr(u) as usize);
        let l = self.scopes.entry(names ^ up(&s) as u64).or_default();
        if let Some(o) = l.iter().find(|o| up(o) == up(&s) && o.set == s.set) {
            return o.clone();
        }
        l.truncate(7);
        l.insert(0, s.clone());
        s
    }

    pub fn forget(&mut self, id: NodeId) {
        if let Some(s) = self.styles.get_mut(id as usize) {
            *s = None;
            self.vars[id as usize] = None;
            self.uses[id as usize] = None;
        }
        self.forget_pseudos(id);
        self.anims.remove(&(id, None));
        self.web_anims.remove(&id);
    }

    /// Brings computed styles up to date with the DOM, and tells it which boxes that concerns.
    pub fn restyle(&mut self, d: &mut Dom) {
        self.grow(d);
        let html = d.html();
        d.settle();
        let dirty = std::mem::take(&mut d.dirty);
        if html == 0 || (dirty.is_empty() && !d.full_restyle) {
            return;
        }
        let mut ch = Changes::new();
        let full = std::mem::take(&mut d.full_restyle);
        let mut anc = HashSet::default();
        if full {
            self.unshare();
        } else {
            for &n in &dirty {
                let mut p = n;
                while p != 0 && anc.insert(p) {
                    p = d.flat_parent(p);
                }
            }
        }
        self.bloom = Some(Bloom::new());
        self.visit(d, html, (0, 0), None, &Vars::default(), if full { ALL } else { 0 }, None, &anc, &mut ch);
        self.bloom = None;
        for n in dirty {
            // Moved to where it does not show: what it looked like elsewhere no longer counts.
            let p = d.flat_parent(n);
            if d.nodes[n as usize].dirty & DEEP != 0 {
                if d.el(p).is_some() && (!d.in_flat(n) || self.styles[p as usize].as_ref().is_none_or(|s| s.display == Display::None)) {
                    self.forget_style(n);
                    self.drop_below(d, n);
                }
            }
            d.nodes[n as usize].dirty = 0;
        }
        ch.into_iter().for_each(|(n, bits)| d.lay(n, bits));
        self.smil.look(d, self.now);
        d.relayout |= std::mem::take(&mut self.quoting);
        if d.shown_attrs.len() != self.shown_attrs.len() {
            d.shown_attrs = self.shown_attrs.clone();
        }
    }

    /// `force` is `ALL` when anything may have changed for this subtree, and `INHERIT` when
    /// only inherited values did, which stops at the first element that comes out the same.
    #[allow(clippy::too_many_arguments)]
    fn visit(&mut self, d: &Dom, id: NodeId, tree: Tree, parent: Option<&Rc<Style>>, pvars: &Vars, mut force: u8, moved: Option<Moved>, anc: &HashSet<NodeId>, ch: &mut Changes) {
        let i = id as usize;
        let dirty = d.nodes[i].dirty;
        if dirty & DEEP != 0 {
            force = ALL;
        }
        let old = self.styles[i].clone();
        if force == TAKE {
            force = if old.as_ref().is_none_or(|o| o.takes) { INHERIT } else { 0 };
        }
        let scope = self.vars[i].as_ref().map(|v| v.inh.clone());
        let mut below = None;
        // Changes of properties that it does not look at only pass through.
        let pass = moved.filter(|m| force == 0 && dirty == 0 && scope.as_ref().is_some_and(|s| Rc::ptr_eq(s, m.was)) && self.uses[i].as_ref().is_some_and(|u| !u.iter().any(|a| m.names.contains(a))));
        if pass.is_some() {
            if let Some(v) = &mut self.vars[i] {
                v.inh = pvars.inh.clone();
            }
        } else if force != 0 || dirty != 0 || moved.is_some() || old.is_none() {
            let found = self.collect(d, id, tree);
            let own = found.partition_point(|m| m.pseudo == 0);
            let Computed { style: st, vars, uses } = self.compute(d, id, None, &found[..own], parent, pvars);
            self.uses[i] = uses;
            let eff = self.animate(d, (id, None), &found[..own], old.as_ref(), st, &vars, parent);
            let bits = match &old {
                Some(o) if Rc::ptr_eq(o, &eff) => 0,
                Some(o) => {
                    if self.has_cont && (o.container, o.container_name) != (eff.container, eff.container_name) {
                        // Whom container queries below ask has changed.
                        force = ALL;
                    }
                    if parent.is_none() && o.font_size != eff.font_size {
                        // The size of `rem` is not part of what styles are shared by.
                        force = ALL;
                        self.unshare();
                    }
                    o.change(&eff)
                }
                None => {
                    force = ALL;
                    BUILD
                }
            };
            let inherit = bits & BELOW != 0 || old.as_ref().is_some_and(|o| o.display != eff.display);
            if bits != 0 {
                ch.push((id, bits & !BELOW));
                self.styles[i] = Some(eff.clone());
            }
            let had = self.vars[i].as_ref();
            let vsame = had.is_some_and(|v| Scope::same(&v.inh, &vars.inh, moved));
            let inherit = inherit || self.own_used.get() && had.is_none_or(|v| v.own != vars.own);
            if force != ALL {
                force = if inherit {
                    INHERIT
                } else if bits != 0 && self.takes_used.get() {
                    TAKE
                } else {
                    0
                };
                if let Some(s) = scope.as_ref().filter(|_| !vsame) {
                    below = Some(Scope::changed(s, &vars.inh, moved));
                }
            }
            if !vsame || vars.own.is_some() || had.is_some_and(|v| v.own.is_some()) {
                self.vars[i] = Some(vars.clone());
            }
            if eff.display != Display::None {
                let open = |s: &Self| s.pseudos.get(&(id, Pseudo::Before)).map_or(0, |s| s.opens());
                let was = open(self);
                self.pseudo_styles(d, id, &found[own..], &eff, &vars, ch);
                self.quoting |= old.as_ref().is_some_and(|o| o.display != Display::None) && open(self) != was;
            }
        }
        let st = self.styles[i].clone().unwrap();
        if st.display == Display::None {
            if old.as_ref().is_none_or(|o| o.display != Display::None) {
                self.forget_pseudos(id);
                self.drop_below(d, id);
            }
            return;
        }
        let below = scope.as_ref().zip(pass.map(|p| p.names).or(below.as_ref()));
        if force == 0 && below.is_none() && !anc.contains(&id) {
            return;
        }
        if force == ALL && (d.el(id).is_some_and(|e| e.shadow != 0) || tree.0 != 0 && d.is_html(id, "slot")) {
            // Children that no slot shows any more, and what a slot shows without them.
            for c in d.children(id).filter(|&c| !d.in_flat(c)) {
                self.forget_style(c);
                self.drop_below(d, c);
            }
        }
        let vars = self.vars[i].clone().unwrap_or_default();
        let below = below.map(|(was, names)| Moved { was, now: &vars.inh, names });
        if let Some(b) = &mut self.bloom {
            b.add(d, id);
        }
        for c in d.flat_children(id) {
            if d.el(c).is_some() {
                let tree = if d.n(c).parent == id { tree } else { Self::tree_of(d, c) };
                self.visit(d, c, tree, Some(&st), &vars, force, below, anc, ch);
            }
        }
        if let Some(b) = &mut self.bloom {
            b.remove(d, id);
        }
    }

    fn forget_style(&mut self, c: NodeId) {
        if self.styles.get(c as usize).is_some_and(|s| s.is_some()) {
            self.styles[c as usize] = None;
            self.vars[c as usize] = None;
            self.uses[c as usize] = None;
            self.stop((c, None));
            self.forget_pseudos(c);
        }
    }
    fn forget_pseudos(&mut self, id: NodeId) {
        for p in STYLED {
            if self.pseudos.remove(&(id, p)).is_some() {
                self.stop((id, Some(p)));
            }
        }
    }
    /// Hidden subtrees keep no styles; that is most of the memory on menu-heavy pages.
    fn drop_below(&mut self, d: &Dom, id: NodeId) {
        for c in d.flat_children(id) {
            self.forget_style(c);
            self.drop_below(d, c);
        }
    }

    fn pseudo_styles(&mut self, d: &Dom, id: NodeId, found: &[Matched], st: &Rc<Style>, vars: &Vars, ch: &mut Changes) {
        for p in STYLED {
            let from = found.partition_point(|m| m.pseudo < code(Some(p)));
            let m = &found[from..found.partition_point(|m| m.pseudo <= code(Some(p)))];
            let on = match p {
                Pseudo::Before | Pseudo::After => true,
                Pseudo::Placeholder => matches!(d.tag(id), "input" | "textarea"),
                Pseudo::Marker => st.display == Display::ListItem,
                Pseudo::FileButton => is_file(d, id),
                _ => st.scrolls(),
            };
            let old = self.pseudos.get(&(id, p)).cloned();
            let mut new = None;
            let gen = matches!(p, Pseudo::Before | Pseudo::After);
            // Rules for all pseudo-elements at once are common, contents are not.
            if on && !m.is_empty() && (!gen || m.iter().any(|m| self.rules[m.rule as usize].decls.iter().any(|d| matches!(d.prop.raw(), P::content | P::all)))) {
                let Computed { style: s, vars: v, uses } = self.compute(d, id, Some(p), m, Some(st), vars);
                self.uses[id as usize] = match (self.uses[id as usize].take(), uses) {
                    (Some(a), Some(b)) if b.iter().all(|n| a.contains(n)) => Some(a),
                    (Some(a), Some(b)) => Some(Rc::new(a.iter().chain(&*b).copied().collect())),
                    _ => None,
                };
                if !gen || (s.content.as_ref().is_some_and(|c| !c.is_empty()) && s.display != Display::None) {
                    new = Some(self.animate(d, (id, Some(p)), m, old.as_ref(), s, &v, Some(st)));
                }
            }
            let bits = match (&old, &new) {
                (None, None) => 0,
                (Some(a), Some(b)) if Rc::ptr_eq(a, b) => 0,
                (Some(a), Some(b)) => pseudo_change(p, a.change(b)),
                _ => pseudo_change(p, BUILD),
            };
            if bits != 0 {
                ch.push((id, bits));
                match new {
                    Some(b) => {
                        for c in b.content.iter().flat_map(|c| c.iter()) {
                            if let Content::Attr(a) = c {
                                if !self.shown_attrs.contains(a) {
                                    self.shown_attrs.push(*a);
                                }
                            }
                        }
                        self.pseudos.insert((id, p), b);
                    }
                    None => {
                        self.pseudos.remove(&(id, p));
                        self.stop((id, Some(p)));
                    }
                }
            }
        }
    }

    /// How a part of the text in an element looks that script has given this name, if a rule says anything about it.
    pub fn marked(&mut self, d: &Dom, id: NodeId, name: Atom) -> Option<Rc<Style>> {
        let (st, vars) = self.style_vars(d, id);
        let of = |m: &Matched| {
            let f = &self.rules[m.rule as usize];
            m.pseudo == code(Some(Pseudo::Highlight)) && f.sels[f.idx as usize].last().iter().any(|s| matches!(s, Simple::Marked(n) if *n == name))
        };
        let found: Vec<Matched> = self.collect(d, id, Self::tree_of(d, id)).into_iter().filter(of).collect();
        (!found.is_empty()).then(|| self.compute(d, id, Some(Pseudo::Highlight), &found, Some(&st), &vars).style)
    }

    /// Style of any connected element, computing hidden ones on demand without storing them.
    pub fn style_of(&mut self, d: &Dom, id: NodeId) -> Rc<Style> {
        self.grow(d);
        self.style_vars(d, id).0
    }
    pub fn style_vars(&mut self, d: &Dom, id: NodeId) -> (Rc<Style>, Vars) {
        if d.el(id).is_none() {
            return (Rc::new(Style::default()), Vars::default());
        }
        if let Some(s) = &self.styles[id as usize] {
            return (s.clone(), self.vars[id as usize].clone().unwrap_or_default());
        }
        let p = d.flat_parent(id);
        if d.el(p).is_none() {
            return self.compute_alone(d, id, None, &Vars::default());
        }
        let (ps, pv) = self.style_vars(d, p);
        self.compute_alone(d, id, Some(&ps), &pv)
    }
    fn compute_alone(&mut self, d: &Dom, id: NodeId, parent: Option<&Rc<Style>>, pvars: &Vars) -> (Rc<Style>, Vars) {
        let found = self.collect(d, id, Self::tree_of(d, id));
        let c = self.compute(d, id, None, &found[..found.partition_point(|m| m.pseudo == 0)], parent, pvars);
        (c.style, c.vars)
    }

    /// Style an element would have as a child of `parent` (for SVG `<use>` content).
    pub fn style_under(&mut self, d: &Dom, id: NodeId, parent: &Rc<Style>, vars: &Vars) -> (Rc<Style>, Vars) {
        self.grow(d);
        if d.el(id).is_none() {
            return (Rc::new(Style::inherit(parent)), vars.clone());
        }
        self.compute_alone(d, id, Some(parent), vars)
    }

    pub fn var_of(&mut self, d: &Dom, id: NodeId, name: &str) -> String {
        self.grow(d);
        let v = self.style_vars(d, id).1;
        self.lookup(&v, Atom::new(name)).map_or(String::new(), |t| to_css(&t))
    }

    /// The names of the variables that an element has, its own or from what is around it.
    pub fn vars_of(&mut self, d: &Dom, id: NodeId) -> Vec<String> {
        self.grow(d);
        let v = self.style_vars(d, id).1;
        let mut l: Vec<String> = v.inh.names();
        l.extend(v.own.iter().flat_map(|o| o.keys()).map(|n| n.as_str().to_string()));
        l.sort_unstable();
        l.dedup();
        l
    }

    // ---------------------------------------------------------------- animations

    /// Ends whatever moves there before its time.
    fn stop(&mut self, key: Key) {
        if let Some(na) = self.anims.remove(&key) {
            na.runs.iter().for_each(|r| self.events.push(AnimEvent { no: r.no, ..event(key, "transitioncancel", r.prop, (self.now - r.start) as f32 - r.delay, 0) }));
            na.kfs.iter().for_each(|k| k.cancelled(key, self.now, &mut self.events));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn animate(&mut self, d: &Dom, key: Key, found: &[Matched], old: Option<&Rc<Style>>, new: Rc<Style>, vars: &Vars, parent: Option<&Rc<Style>>) -> Rc<Style> {
        let web = if key.1.is_none() { self.web_anims.get(&key.0).cloned() } else { None };
        let had = self.anims.contains_key(&key);
        if !had && web.is_none() && new.animation.is_empty() && (new.transition.iter().all(|t| t.dur + t.delay <= 0.) || old.is_none()) {
            return new;
        }
        if new.display == Display::None {
            // It starts anew when the element shows up again.
            self.stop(key);
            return new;
        }
        let now = self.now;
        let mut ev = vec![];
        let mut na = self.anims.remove(&key).unwrap_or_else(|| NodeAnim { base: old.cloned().unwrap_or_else(|| new.clone()), runs: vec![], kfs: vec![] });
        if !Rc::ptr_eq(&na.base, &new) {
            // Those that go on: their property is still one that moves, and to the same place.
            let covers = |t: &Transition, p: Atom| t.prop == p || t.prop.as_str() == "all" || longhands(t.prop.as_str()).contains(&p.as_str());
            let stays = |r: &Run| !na.base.differs(&new, r.prop.as_str()) && (new.transition.is_empty() || new.transition.iter().any(|t| covers(t, r.prop)));
            let (runs, gone): (Vec<Run>, Vec<Run>) = std::mem::take(&mut na.runs).into_iter().partition(stays);
            na.runs = runs;
            gone.iter().for_each(|r| ev.push(AnimEvent { no: r.no, ..event(key, "transitioncancel", r.prop, (now - r.start) as f32 - r.delay, 0) }));
            if let Some(cur) = old.filter(|o| o.display != Display::None && !self.env.reduced_motion) {
                for tr in new.transition.iter() {
                    let one = [tr.prop.as_str()];
                    let groups: &[&'static str] = if one[0] == "all" { ANIMATABLE } else { &one };
                    for g in groups {
                        if *g != one[0] && !na.base.differs(&new, g) {
                            continue;
                        }
                        let all = longhands(g);
                        for p in if all.is_empty() { std::slice::from_ref(g) } else { all } {
                            if !na.base.differs(&new, p) {
                                continue;
                            }
                            let a = Atom::new(p);
                            na.runs.retain(|r| r.prop != a);
                            if tr.dur + tr.delay <= 0. || !cur.differs(&new, p) || !cur.mixes(&new, p) {
                                continue;
                            }
                            let mut run = Run { no: run_no(), prop: a, from: cur.clone(), back: cur.clone(), part: 1., on: false, start: now, dur: tr.dur, delay: tr.delay, ease: tr.ease.clone() };
                            if let Some(o) = gone.iter().find(|r| r.prop == a && !r.back.differs(&new, p)) {
                                // Halfway there and back again: the way back is not longer.
                                let t = ((now - o.start) as f32 - o.delay) / o.dur.max(1e-6);
                                let done = if t <= 0. { 0. } else { o.ease.at(t.min(1.)) };
                                run.part = (done * o.part + 1. - o.part).abs().min(1.);
                                run.back = na.base.clone();
                                run.dur *= run.part;
                                run.delay *= if run.delay < 0. { run.part } else { 1. };
                            }
                            ev.push(AnimEvent { no: run.no, ..event(key, "transitionrun", a, (-run.delay).clamp(0., run.dur), 0) });
                            na.runs.push(run);
                        }
                    }
                }
            }
        }
        // Keyframe animations restart only when their name appears anew.
        let mut want: Vec<(u32, Animation, Rc<Vec<Keyframe>>)> = vec![];
        for a in new.animation.iter() {
            if let Some(k) = self.keyframes.get(&a.name) {
                if !(self.env.reduced_motion && a.count.is_infinite()) {
                    want.push((0, a.clone(), k.clone()));
                }
            }
        }
        let rebuild = !Rc::ptr_eq(&na.base, &new) || web.is_some();
        want.extend(web.into_iter().flatten());
        let mut kfs = vec![];
        let mut fixed = None;
        for (id, a, k) in want {
            let prev = na.kfs.iter().position(|r| r.id == id && r.anim.name == a.name).map(|i| na.kfs.remove(i));
            let (start, done, round) = prev.as_ref().map_or((now, false, -1), |p| (p.start + p.held.filter(|_| !p.still.unwrap_or(a.paused)).map_or(0., |h| now - h), p.done, p.round));
            let (no, off, still) = prev.as_ref().map_or_else(|| (run_no(), false, None), |p| (p.no, p.off, p.still));
            let held = still.unwrap_or(a.paused).then(|| prev.as_ref().and_then(|p| p.held).unwrap_or(now));
            let frames = match prev {
                Some(p) if !rebuild && Rc::ptr_eq(&p.src, &k) => p.frames,
                _ => {
                    let mut l = self.frames(&k, &new, vars, parent);
                    let fixed: &Vec<Atom> = fixed.get_or_insert_with(|| self.fixed(d, key, found));
                    l.iter_mut().for_each(|f| f.props.retain(|p| !fixed.contains(p)));
                    l
                }
            };
            kfs.push(KfRun { no, off, still, id, anim: a, start, held, src: k, frames, done, round });
        }
        na.kfs.iter().for_each(|k| k.cancelled(key, now, &mut ev));
        na.kfs = kfs;
        na.base = new.clone();
        let mut eff = new;
        if !na.runs.is_empty() || !na.kfs.is_empty() {
            eff = sample(&mut na, now, key, &mut ev);
            self.anims.insert(key, na);
        }
        self.events.extend(ev);
        eff
    }

    /// Properties with `!important`, which keyframes do not change.
    fn fixed(&mut self, d: &Dom, key: Key, found: &[Matched]) -> Vec<Atom> {
        let inline = if key.1.is_none() { self.inline_decls(d, key.0) } else { None };
        let l = found.iter().filter_map(|m| self.rules.get(m.rule as usize)).flat_map(|r| r.decls.iter()).chain(inline.iter().flat_map(|l| l.iter()));
        l.filter(|d| d.important).flat_map(|d| expand(d.prop)).collect()
    }

    fn frames(&self, k: &[Keyframe], base: &Rc<Style>, vars: &Vars, parent: Option<&Rc<Style>>) -> Vec<Frame> {
        let def = Rc::new(Style::default());
        let par = parent.unwrap_or(&def);
        let mut out: Vec<Frame> = vec![];
        for f in k {
            let seq: Vec<&Decl> = f.decls.iter().filter(|d| !d.important).collect();
            let same = out.last().is_some_and(|l| l.at == f.at);
            let start = if same { out.last().unwrap().style.clone() } else { base.clone() };
            let mut s = self.build(&seq, par, vars, false, Some(&start), &|_, _| vec![]);
            s.finish(false, par.outer, par.rtl);
            let ease = f.decls.iter().find(|d| d.prop.as_str() == "animation-timing-function").and_then(|_| s.animation.first().map(|a| a.ease.clone()));
            let props: Vec<Atom> = seq.iter().flat_map(|d| expand(d.prop)).collect();
            if same {
                let l = out.last_mut().unwrap();
                l.style = Rc::new(s);
                l.props.extend(props);
            } else {
                out.push(Frame { at: f.at, style: Rc::new(s), props, ease });
            }
        }
        out
    }

    pub fn animating(&self) -> bool {
        self.smil.next(|n| self.seen(n)).is_some() || self.anims.values().any(|a| !a.runs.is_empty() || a.kfs.iter().any(|k| !k.done && k.held.is_none()))
    }

    /// Whether an element is not inside of something that is not shown.
    fn seen(&self, n: NodeId) -> bool {
        self.styles.get(n as usize).is_some_and(|s| s.as_ref().is_some_and(|s| s.display != Display::None))
    }
    /// Moves the animations in drawings on.
    fn sway(&mut self, d: &mut Dom, now: f64) {
        let mut smil = std::mem::take(&mut self.smil);
        let of = |n: NodeId, p: &str| self.styles.get(n as usize)?.as_ref().filter(|_| SVG_PRES.contains(&p)).map(|s| super::computed::value(s, p, None));
        smil.run(d, now, of);
        self.smil = smil;
    }
    /// A script asks something of one of them, or of a drawing.
    pub fn ask(&mut self, d: &mut Dom, now: f64, n: NodeId, what: Ask) -> f64 {
        self.smil.look(d, now);
        let v = self.smil.ask(n, what);
        self.sway(d, now);
        v
    }

    /// How long the caller may wait before the next animation frame is worth drawing.
    pub fn frame_interval(&self) -> f64 {
        let next = |a: &NodeAnim| if a.runs.is_empty() { a.kfs.iter().filter(|k| !k.done && k.held.is_none()).map(|k| k.next(self.now)).fold(0.25, f64::min) } else { 0. };
        let drawn = self.smil.next(|n| self.seen(n)).unwrap_or(0.25);
        self.anims.values().map(next).fold(drawn.min(0.25), f64::min).max(1. / 60.)
    }

    /// What the styles of elements have started and what is not over, as far as `ok` says. The ends of animations that
    /// stay as they are at the end count, too.
    pub fn style_anims(&self, ok: impl Fn(NodeId) -> bool) -> Vec<StyleAnim> {
        let shown = |s: &Style, p: Atom| super::computed::value(s, p.as_str(), None);
        let mut keys: Vec<&Key> = self.anims.keys().filter(|k| ok(k.0)).collect();
        keys.sort_by_key(|k| (k.0, k.1.map_or(0, |p| p as u8 + 1)));
        let mut out = vec![];
        for key in keys {
            let na = &self.anims[key];
            for r in &na.runs {
                let how = Animation { name: r.prop, dur: r.dur, delay: r.delay, ease: r.ease.clone(), count: 1., reverse: false, alternate: false, fill_fwd: false, fill_back: true, paused: false };
                let frames = vec![(0., r.prop.as_str(), shown(&r.from, r.prop)), (1., r.prop.as_str(), shown(&na.base, r.prop))];
                out.push(StyleAnim { no: r.no, node: key.0, pseudo: key.1, transition: true, name: r.prop.as_str().into(), start: r.start, held: None, done: false, how, frames });
            }
            for k in na.kfs.iter().filter(|k| k.id == 0 && !k.off && (!k.done || k.anim.fill_fwd)) {
                let frames = k.frames.iter().flat_map(|f| f.props.iter().map(|&p| (f.at, p.as_str(), shown(&f.style, p)))).collect();
                out.push(StyleAnim { no: k.no, node: key.0, pseudo: key.1, transition: false, name: k.anim.name.as_str().into(), start: k.start, held: k.held, done: k.done, how: k.anim.clone(), frames });
            }
        }
        out
    }
    /// A script stops, holds (1) or starts (2) one of them, and puts it where it is `at` seconds from its beginning.
    /// Returns where its time begins now.
    pub fn steer(&mut self, d: &mut Dom, no: u32, what: u32, at: f64) -> f64 {
        let now = self.now;
        for (key, na) in &mut self.anims {
            if let Some(i) = na.runs.iter().position(|r| r.no == no) {
                let r = &mut na.runs[i];
                if what == 0 {
                    self.events.push(AnimEvent { no, ..event(*key, "transitioncancel", r.prop, (now - r.start) as f32 - r.delay, 0) });
                    na.runs.remove(i);
                } else {
                    r.start = now - at;
                }
                d.touch(key.0);
                return now - at;
            }
            if let Some(k) = na.kfs.iter_mut().find(|k| k.no == no && k.id == 0) {
                if what == 0 {
                    k.cancelled(*key, now, &mut self.events);
                    (k.off, k.done) = (true, true);
                } else {
                    (k.start, k.held, k.still) = (now - at, (what == 1).then_some(now), Some(what == 1));
                    k.done &= at as f32 - k.anim.delay >= k.anim.dur * k.anim.count;
                }
                d.touch(key.0);
                return now - at;
            }
        }
        now
    }

    /// Advances running animations to `now`.
    pub fn tick(&mut self, d: &mut Dom, now: f64) {
        self.now = now;
        self.sway(d, now);
        self.grow(d);
        let keys: Vec<Key> = self.anims.keys().copied().collect();
        let mut ev = vec![];
        for key in keys {
            if !d.connected(key.0) {
                self.anims.remove(&key);
                continue;
            }
            let na = self.anims.get_mut(&key).unwrap();
            let new = sample(na, now, key, &mut ev);
            let idle = na.runs.is_empty() && na.kfs.is_empty();
            let slot = match key.1 {
                None => self.styles.get_mut(key.0 as usize).and_then(|s| s.as_mut()),
                Some(p) => self.pseudos.get_mut(&(key.0, p)),
            };
            if let Some(cur) = slot {
                let bits = cur.change(&new);
                if bits != 0 {
                    *cur = new;
                    d.lay(key.0, key.1.map_or(bits & !BELOW, |p| pseudo_change(p, bits)));
                    if key.1.is_none() && (bits & BELOW != 0 || self.takes_used.get()) {
                        // Descendants inherit animated values such as color.
                        let concerned = |c: NodeId| bits & BELOW != 0 || self.styles.get(c as usize).is_some_and(|s| s.as_ref().is_some_and(|s| s.takes));
                        let kids: Vec<_> = d.flat_children(key.0).into_iter().filter(|&c| d.el(c).is_some() && concerned(c)).collect();
                        kids.into_iter().for_each(|c| d.flag(c, 0));
                        if STYLED.iter().any(|p| self.pseudos.get(&(key.0, *p)).is_some_and(|s| bits & BELOW != 0 || s.takes)) {
                            // So do the pseudo-elements, which are looked at together with their element.
                            d.flag(key.0, 0);
                        }
                    }
                }
            }
            if idle {
                self.anims.remove(&key);
            }
        }
        self.events.extend(ev);
    }
}

/// What a change of a pseudo-element's style means for the element that has it.
fn pseudo_change(p: Pseudo, bits: u8) -> u8 {
    match p {
        Pseudo::Before | Pseudo::After | Pseudo::Placeholder | Pseudo::FileButton | Pseudo::Marker if bits & (BUILD | SIZE | MOVE) != 0 => KIDS,
        _ if bits != 0 => PAINT,
        _ => 0,
    }
}

/// What a declaration in `@keyframes` changes, by the names that `lerp_prop` knows.
fn expand(p: Atom) -> Vec<Atom> {
    let l = longhands(p.as_str());
    if l.is_empty() && !p.as_str().starts_with("animation") { vec![p] } else { l.iter().map(|s| Atom::new(s)).collect() }
}

fn run_no() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
fn event(key: Key, kind: &'static str, name: Atom, elapsed: f32, id: u32) -> AnimEvent {
    AnimEvent { node: key.0, pseudo: key.1, kind, name: name.as_str().into(), elapsed: elapsed.max(0.), id, no: 0 }
}

fn sample(na: &mut NodeAnim, now: f64, key: Key, ev: &mut Vec<AnimEvent>) -> Rc<Style> {
    let base = na.base.clone();
    let mut s = (*base).clone();
    let mut touched = false;
    // What moves counts more than what a `@position-try` says.
    let mut moved: Vec<Atom> = vec![];
    for k in na.kfs.iter_mut().filter(|k| !k.off) {
        let a = &k.anim;
        let t = (k.held.unwrap_or(now) - k.start) as f32 - a.delay;
        if t < 0. && !a.fill_back {
            continue;
        }
        let total = if a.dur > 0. { a.dur * a.count } else { 0. };
        let mut tell = |kind: &'static str, elapsed: f32| {
            // Those of scripts have events of their own.
            if k.id == 0 || kind == "animationend" {
                ev.push(AnimEvent { no: k.no, ..event(key, kind, a.name, elapsed, k.id) });
            }
        };
        if t >= 0. && !k.done {
            if k.round < 0 {
                tell("animationstart", (-a.delay).clamp(0., total));
                k.round = 0;
            }
            let round = if a.dur > 0. { (t / a.dur) as i64 } else { 0 };
            if round > k.round && t < total {
                tell("animationiteration", round as f32 * a.dur);
                k.round = round;
            }
            if t >= total {
                k.done = true;
                tell("animationend", total);
            }
        }
        if t >= total && !a.fill_fwd || k.frames.is_empty() {
            continue;
        }
        let tt = match t >= total {
            true if a.count.is_infinite() => 1.,
            true => a.count,
            false => t.max(0.) / a.dur.max(1e-6),
        };
        let mut it = tt.floor();
        let mut p = tt - it;
        if t >= total && p == 0. && it > 0. {
            (it, p) = (it - 1., 1.);
        }
        if a.reverse != (a.alternate && it as i64 % 2 == 1) {
            p = 1. - p;
        }
        let mut props: Vec<Atom> = k.frames.iter().flat_map(|f| f.props.iter().copied()).collect();
        props.sort();
        props.dedup();
        for prop in props {
            let lo = k.frames.iter().rfind(|f| f.at <= p && f.props.contains(&prop));
            let hi = k.frames.iter().find(|f| f.at > p && f.props.contains(&prop));
            let (x, xs) = lo.map_or((0., &base), |f| (f.at, &f.style));
            let (y, ys) = hi.map_or((1., if lo.is_some_and(|f| f.at >= 1.) { xs } else { &base }), |f| (f.at, &f.style));
            let raw = if y > x { (p - x) / (y - x) } else { 1. };
            let e = lo.and_then(|f| f.ease.as_ref()).unwrap_or(&a.ease).at(raw);
            s.lerp_prop(xs, ys, e, prop.as_str());
            touched = true;
            moved.extend(base.spots.is_some().then_some(prop));
        }
    }
    na.runs.retain_mut(|r| {
        let t = (now - r.start) as f32 - r.delay;
        if t >= 0. && !std::mem::replace(&mut r.on, true) {
            ev.push(AnimEvent { no: r.no, ..event(key, "transitionstart", r.prop, (-r.delay).clamp(0., r.dur), 0) });
        }
        if t >= r.dur {
            ev.push(AnimEvent { no: r.no, ..event(key, "transitionend", r.prop, r.dur, 0) });
            return false;
        }
        let e = if t < 0. { 0. } else { r.ease.at(t / r.dur) };
        s.lerp_prop(&r.from, &base, e, r.prop.as_str());
        touched = true;
        moved.extend(base.spots.is_some().then_some(r.prop));
        true
    });
    if !moved.is_empty() {
        s.spots = s.spots.as_ref().map(|l| l.iter().map(|l| l.with(&s, &moved)).collect());
    }
    if touched {
        Rc::new(s)
    } else {
        base
    }
}

fn font_face(d: &[Decl]) -> Option<FontFace> {
    let get = |k: &str| d.iter().rfind(|d| d.prop.as_str() == k).map(|d| &d.value);
    let family = match get("font-family")?.first()? {
        Tok::Str(s) => s.to_string(),
        _ => to_css(get("font-family")?),
    };
    let w: Vec<u16> = get("font-weight").map_or(vec![], |v| {
        v.iter()
            .filter_map(|t| match t {
                Tok::Num(n) => Some(*n as u16),
                t if t.is_ident("bold") => Some(700),
                t if t.is_ident("normal") => Some(400),
                _ => None,
            })
            .collect()
    });
    let wide: Vec<i16> = get("font-stretch").map_or(vec![], |v| v.iter().filter_map(stretch).collect());
    let mut srcs = vec![];
    for s in split_comma(get("src")?) {
        let url = s.iter().find_map(|t| if let Tok::Url(u) = t { Some(u.to_string()) } else { None });
        let fmt = s.iter().find_map(|t| match t {
            Tok::Func(n, a) if &**n == "format" => a.iter().find_map(|t| if let Tok::Str(s) | Tok::Ident(s) = t { Some(s.to_string()) } else { None }),
            _ => None,
        });
        let here = s.iter().find_map(|t| match t {
            Tok::Func(n, a) if &**n == "local" => Some(a.iter().find_map(|t| if let Tok::Str(s) = t { Some(s.to_string()) } else { None }).unwrap_or_else(|| to_css(a).trim().to_string())),
            _ => None,
        });
        srcs.extend(url.map(|u| Src::Url(u, fmt)).or(here.map(Src::Local)));
    }
    let ranges = get("unicode-range").map_or(vec![], |v| {
        to_css(v)
            .to_ascii_lowercase()
            .replace(' ', "")
            .split(',')
            .filter_map(|r| {
                let r = r.strip_prefix("u+")?;
                let (a, b) = r.split_once('-').unwrap_or((r, r));
                Some((u32::from_str_radix(&a.replace('?', "0"), 16).ok()?, u32::from_str_radix(&b.replace('?', "f"), 16).ok()?))
            })
            .collect()
    });
    let part = |k: &str| get(k).and_then(|v| v.iter().find_map(|t| if let Tok::Pct(p) = t { Some(*p / 100.) } else { None })).filter(|p| (0. ..=100.).contains(p));
    Some(FontFace {
        family,
        // What takes no room at all cannot be drawn either.
        fit: Fit { size: part("size-adjust").map_or(1., |p| p.max(0.001)), asc: part("ascent-override"), desc: part("descent-override"), gap: part("line-gap-override") },
        said: get("font-weight").map_or("normal".into(), |v| to_css(v).trim().to_string()),
        weight: (w.first().copied().unwrap_or(400), w.last().copied().unwrap_or(400)),
        wide: (wide.first().copied().unwrap_or(0), wide.last().copied().unwrap_or(0)),
        italic: get("font-style").and_then(|v| v.first()).is_some_and(|t| t.is_ident("italic") || t.is_ident("oblique")),
        srcs,
        ranges,
    })
}

const SVG_PRES: &[&str] = &[
    "fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "stroke-miterlimit", "stroke-dasharray", "stroke-dashoffset", "fill-opacity", "stroke-opacity", "fill-rule", "opacity", "color", "display", "visibility", "stop-color",
    "stop-opacity", "text-anchor", "font-size", "font-family", "font-weight", "clip-path", "filter", "letter-spacing",
    "font-style", "clip-rule", "paint-order", "dominant-baseline", "alignment-baseline", "vector-effect", "overflow", "transform-origin", "pointer-events", "cursor", "direction", "unicode-bidi",
];

/// Between which parts of a table its `rules` want lines.
fn rules_of(v: &str) -> Option<&'static str> {
    ["none", "groups", "rows", "cols", "all"].into_iter().find(|k| v.eq_ignore_ascii_case(k))
}

fn hint(p: &str, v: &str) -> Option<Decl> {
    let t = tokenize(v);
    (!t.is_empty()).then(|| Decl { prop: Atom::new(p), value: trim(&t).into(), important: false, var: has_var(&t) })
}
/// A length without a unit in pixels.
fn dim(v: &str) -> Option<String> {
    let v = v.trim();
    if v.ends_with('%') { Some(v.to_string()) } else { v.trim_end_matches("px").parse::<f32>().ok().map(|n| format!("{n}px")) }
}
/// What an attribute of a drawing says about its style.
fn svg_hint(tag: &str, k: &'static str, v: &str) -> Option<(&'static str, String)> {
    let v = match k {
        // Numbers without a unit are pixels here.
        "transform-origin" => v.split([' ', ',']).filter(|v| !v.is_empty()).map(|v| dim(v).unwrap_or(v.into())).collect::<Vec<_>>().join(" "),
        "font-size" | "letter-spacing" => dim(v).unwrap_or(v.into()),
        "width" | "height" if tag == "svg" => dim(v).unwrap_or(v.into()),
        _ if SVG_PRES.contains(&k) => v.into(),
        _ => return None,
    };
    Some((k, v))
}

type Hints = Vec<(&'static str, String)>;
/// Presentational attributes mapped to declarations of zero specificity.
fn presentational(d: &Dom, id: NodeId) -> Hints {
    let mut out: Hints = vec![];
    let Some(e) = d.el(id) else { return out };
    let mut add = |p: &'static str, v: &str| out.push((p, v.into()));
    if e.ns == Ns::Svg {
        out.extend(e.attrs.iter().filter_map(|(k, v)| svg_hint(e.tag.as_str(), k.as_str(), v)));
    } else {
        let tag = e.tag.as_str();
        // The lines that an old table has around it and between its parts.
        let (mut edge, mut frame): (Rc<str>, &str) = ("".into(), "");
        for (k, v) in &e.attrs {
            match (k.as_str(), tag) {
                ("width" | "height", "img" | "video" | "canvas" | "iframe" | "embed" | "object" | "table" | "td" | "th" | "col" | "tr" | "source" | "hr" | "input" | "marquee") => {
                    if tag == "canvas" || tag == "input" && !d.attr(id, "type").is_some_and(|t| t.eq_ignore_ascii_case("image")) {
                        continue;
                    }
                    if let Some(v) = dim(v) {
                        add(k.as_str(), &v);
                    }
                }
                ("bgcolor", _) => {
                    let v = if v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit()) { format!("#{v}") } else { v.to_string() };
                    add("background-color", &v)
                }
                ("color", "font") => add("color", v),
                ("face", "font") => add("font-family", v),
                ("size", "font") => {
                    let n = v.trim_start_matches('+').parse::<i32>().unwrap_or(3);
                    let n = if v.starts_with(['+', '-']) { 3 + n } else { n };
                    add("font-size", ["10px", "13px", "16px", "18px", "24px", "32px", "48px"][(n.clamp(1, 7) - 1) as usize])
                }
                ("text", "body") => add("color", v),
                ("align", "table") if v.eq_ignore_ascii_case("center") => add("margin-inline", "auto"),
                ("align", "img" | "table" | "iframe" | "embed" | "object" | "input") if v.eq_ignore_ascii_case("left") || v.eq_ignore_ascii_case("right") => add("float", v),
                ("align", "img" | "iframe" | "embed" | "object" | "input") => match v.to_ascii_lowercase().as_str() {
                    "middle" | "center" => add("vertical-align", "-webkit-baseline-middle"),
                    "absmiddle" | "abscenter" => add("vertical-align", "middle"),
                    "top" => add("vertical-align", "top"),
                    "texttop" => add("vertical-align", "text-top"),
                    "absbottom" => add("vertical-align", "bottom"),
                    _ => {}
                },
                ("hspace", "img" | "iframe" | "embed" | "object" | "input" | "marquee") => add("margin-inline", &dim(v).unwrap_or_default()),
                ("vspace", "img" | "iframe" | "embed" | "object" | "input" | "marquee") => add("margin-block", &dim(v).unwrap_or_default()),
                ("align", "caption") if v.eq_ignore_ascii_case("bottom") => add("caption-side", "bottom"),
                ("align", "legend") => match v.to_ascii_lowercase().as_str() {
                    "center" => add("margin-inline", "auto"),
                    "right" => add("margin-inline-start", "auto"),
                    _ => {}
                },
                ("align", "hr") => add("margin-inline", if v.eq_ignore_ascii_case("left") { "0 auto" } else if v.eq_ignore_ascii_case("right") { "auto 0" } else { "auto" }),
                ("size", "hr") => match v.parse::<u32>() {
                    Ok(0 | 1) => add("border-bottom-width", "0"),
                    Ok(n) => add("height", &format!("{}px", n - 2)),
                    _ => {}
                },
                ("noshade", "hr") => add("border-style", "solid"),
                ("color", "hr") => ["border-color", "background-color"].into_iter().for_each(|p| add(p, v)),
                ("align", "table") => {}
                // It moves the blocks inside as well.
                ("align", _) => match v.to_ascii_lowercase().as_str() {
                    "center" | "middle" => add("text-align", "-webkit-center"),
                    "left" => add("text-align", "-webkit-left"),
                    "right" => add("text-align", "-webkit-right"),
                    "justify" => add("text-align", "justify"),
                    _ => {}
                },
                ("type", "ol" | "ul" | "li") => match &**v {
                    "1" => add("list-style-type", "decimal"),
                    "a" => add("list-style-type", "lower-alpha"),
                    "A" => add("list-style-type", "upper-alpha"),
                    "i" => add("list-style-type", "lower-roman"),
                    "I" => add("list-style-type", "upper-roman"),
                    v if ["disc", "circle", "square", "none"].iter().any(|k| v.eq_ignore_ascii_case(k)) => add("list-style-type", v),
                    _ => {}
                },
                ("background", "body" | "table" | "tbody" | "tr" | "td" | "th") if !v.is_empty() => add("background-image", &format!("url(\"{}\")", v.trim().replace(['"', '\\', '\n'], ""))),
                ("leftmargin" | "marginwidth", "body") => add("margin-inline", &dim(v).unwrap_or_default()),
                ("topmargin" | "marginheight", "body") => add("margin-block", &dim(v).unwrap_or_default()),
                ("valign", _) => add("vertical-align", v),
                ("clear", "br") => add("clear", if v.eq_ignore_ascii_case("all") { "both" } else { v }),
                ("nowrap", "td" | "th") => add("white-space", "nowrap"),
                ("border", "table") if &**v != "0" => add("border", &format!("{}px outset black", v.parse::<u32>().unwrap_or(1))),
                ("bordercolor", "table") => edge = v.clone(),
                ("rules", "table") if rules_of(v).is_some() => add("border-collapse", "collapse"),
                ("frame", "table") => frame = match v.to_ascii_lowercase().as_str() {
                    "void" => "hidden",
                    "above" => "outset hidden hidden",
                    "below" => "hidden hidden outset",
                    "hsides" => "outset hidden",
                    "lhs" => "hidden hidden hidden outset",
                    "rhs" => "hidden outset hidden hidden",
                    "vsides" => "hidden outset",
                    "box" | "border" => "outset",
                    _ => "",
                },
                ("border", "img" | "input") => add("border", &format!("{}px solid", v.parse::<u32>().unwrap_or(0))),
                ("frameborder", "iframe") if &**v == "0" || v.eq_ignore_ascii_case("no") => add("border-width", "0"),
                ("cellspacing", "table") => add("border-spacing", &format!("{}px", v.parse::<u32>().unwrap_or(2))),
                _ => {}
            }
        }
        if tag == "table" {
            let rules = d.attr(id, "rules").and_then(rules_of);
            if !frame.is_empty() {
                add("border-style", frame);
            } else if rules.is_some() && d.attr(id, "border").is_none_or(|b| b == "0") {
                add("border-style", "hidden");
            }
            if !edge.is_empty() {
                add("border-color", &edge);
            }
        }
        if tag == "a" && d.attr(d.body(), "link").is_some() && d.attr(id, "href").is_some() {
            add("color", d.attr(d.body(), "link").unwrap_or_default());
        }
        if matches!(tag, "tr" | "thead" | "tbody" | "tfoot" | "colgroup") {
            let up = std::iter::successors(Some(d.n(id).parent), |&n| Some(d.n(n).parent)).take_while(|&n| n != 0).find(|&n| d.tag(n) == "table");
            match (tag, up.and_then(|t| d.attr(t, "rules")).and_then(rules_of)) {
                ("tr", Some("rows")) | ("thead" | "tbody" | "tfoot", Some("groups")) => ["border-block-width", "border-block-style"].into_iter().zip(["1px", "solid"]).for_each(|(p, v)| add(p, v)),
                ("colgroup", Some("groups")) => ["border-inline-width", "border-inline-style"].into_iter().zip(["1px", "solid"]).for_each(|(p, v)| add(p, v)),
                _ => {}
            }
        }
        if matches!(tag, "td" | "th") {
            let mut t = d.n(id).parent;
            while t != 0 && d.tag(t) != "table" {
                t = d.n(t).parent;
            }
            if let Some(p) = d.attr(t, "cellpadding") {
                add("padding", &format!("{}px", p.parse::<u32>().unwrap_or(1)));
            }
            match d.attr(t, "rules").and_then(rules_of) {
                Some("all") => add("border", "1px solid"),
                Some("cols") => ["border-width", "border-style"].into_iter().zip(["1px", "none solid"]).for_each(|(p, v)| add(p, v)),
                Some(_) => ["border-width", "border-style"].into_iter().zip(["1px", "none"]).for_each(|(p, v)| add(p, v)),
                _ if d.attr(t, "border").is_some_and(|b| b != "0") => add("border", "1px inset black"),
                _ => {}
            }
        }
        if d.quirks && matches!(tag, "blockquote" | "dir" | "dl" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "listing" | "menu" | "ol" | "p" | "plaintext" | "pre" | "ul" | "xmp") {
            let up = d.tag(d.n(id).parent);
            if matches!(up, "body" | "td" | "th") {
                let solid = |n: NodeId| match &d.n(n).data {
                    Data::Element(_) => true,
                    Data::Text(t) => t.chars().any(|c| !c.is_ascii_whitespace()),
                    _ => false,
                };
                let alone = |mut n: NodeId, next: bool| {
                    loop {
                        n = if next { d.n(n).next } else { d.n(n).prev };
                        if n == 0 || solid(n) {
                            return n == 0;
                        }
                    }
                };
                let (first, last, blank) = (alone(id, false), up != "body" && alone(id, true), !d.children(id).any(solid));
                if first || last && blank {
                    add("margin-block-start", "0");
                }
                if first && blank || last && tag == "p" {
                    add("margin-block-end", "0");
                }
            }
        }
        if let Some(rtl) = super::select::own_dir(d, id) {
            add("direction", if rtl { "rtl" } else { "ltr" });
        }
        if let Some(l) = d.attr(id, "lang") {
            let l = l.split('-').next().unwrap_or("");
            add("-webkit-locale", if !l.is_empty() && l.chars().all(|c| c.is_ascii_alphabetic()) { l } else { "auto" });
        }
        // width/height attributes double as an aspect-ratio hint until the image loads.
        if matches!(tag, "img" | "video") {
            if let (Some(w), Some(h)) = (d.attr(id, "width").and_then(|v| v.parse::<f32>().ok()), d.attr(id, "height").and_then(|v| v.parse::<f32>().ok())) {
                if w > 0. && h > 0. {
                    add("aspect-ratio", &format!("auto {w} / {h}"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn env() -> Env {
        Env { vw: 1000., vh: 600., dpr: 1., dark: true, reduced_motion: false }
    }
    fn page(html: &str) -> (Dom, Stylist) {
        let mut d = crate::html::parse_document(html.into());
        let mut st = Stylist::new(env());
        let mut n = d.next_in(d.root, d.root);
        while n != 0 {
            if d.tag(n) == "style" {
                let r = parse_sheet(&d.text_content(n), &mut st.layers, None);
                st.sheets.push(Sheet { scope: 0, rules: Rc::new(r), media: vec![], at: 0 });
            }
            n = d.next_in(n, d.root);
        }
        st.rebuild(&mut d);
        st.restyle(&mut d);
        (d, st)
    }
    fn get(html: &str, id: &str) -> Rc<Style> {
        let (d, st) = page(html);
        st.styles[d.by_id(id) as usize].clone().unwrap()
    }
    /// The content blocker is only asked about names that can be nothing else in a style sheet.
    #[test]
    fn looks_at_plain_names() {
        let asked = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let to = asked.clone();
        let mut st = Stylist::new(env());
        st.hide("", Some(Box::new(move |n, _| to.borrow_mut().push(n.into()))));
        _ = (Atom::new("look-plain_1"), Atom::new("look}*{color:red"), Atom::new("look plain"));
        assert!(!st.look());
        let asked = asked.take();
        assert!(asked.iter().any(|n| n == "look-plain_1") && asked.iter().all(|n| !n.contains(['}', ' '])));
    }
    /// Random edits followed by an incremental restyle must give the same result as a full one.
    #[test]
    fn invalidation() {
        const CSS: &str = "<style>:root{--v:1px}.a{color:red}.b .c{top:1px}.a>.b{left:2px}.a+.b{right:3px}.a~.c{bottom:4px}.b+.c .d{width:5px}\
            :is(.d .a) .b{height:6px}.a:is(.b *){margin:7px}[data-x] p{color:lime}[data-x=on].a~*{opacity:.5}:not(.c)>.d{padding:1px}p:first-child{z-index:1}\
            .b:last-child i{z-index:2}p:nth-child(2n){min-width:3px}.c:nth-last-child(2) *{min-height:4px}.d:empty{max-width:5px}.d:empty+*{max-height:9px}\
            .c:has(.d){flex-grow:2}.a:has(>.b) p{flex-grow:3}.b:has(+.a){flex-grow:4}i:only-child{order:1}.a:hover .b{order:2}.b:hover{order:3}\
            .c:where(.a.b){--v:2px}p{letter-spacing:var(--v)}i:first-of-type{order:7}.h{display:none}.c::before{content:'x';color:red}.a .c::before{color:blue}#q .a{order:8}#q+p{order:9}\
            .b{&:hover{border-spacing:1px}.a &{text-indent:3px}:where(&>:not(:last-child)){text-indent:4px}}.a:has(~.d:hover){outline-offset:3px}p:has(.a:first-child){outline-offset:4px}.c:has(+*){outline-offset:5px}.b:has(~.a .d){outline-offset:6px}.c:has(>.a>.b){outline-offset:8px}.d:has(+.b>.a){outline-offset:9px}div:has(>:nth-child(2):last-child){outline-offset:7px}\
            .a:has(:focus){outline-width:1px}.b:focus-within{outline-width:2px}p:focus~i{outline-width:3px}.d:has(+p:nth-child(2)){outline-width:4px}</style>";
        // With all of them, one rule often covers for another.
        let some = |rnd: &mut dyn FnMut(usize) -> usize| {
            let (mut out, mut depth, mut from) = (String::from("<style>"), 0, 7);
            for (i, c) in CSS.char_indices() {
                depth += (c == '{') as i32 - (c == '}') as i32;
                if c == '}' && depth == 0 {
                    if rnd(3) == 0 {
                        out += &CSS[from..=i];
                    }
                    from = i + 1;
                }
            }
            out + "</style>"
        };
        let mut seed = 7u32;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as usize % n
        };
        for round in 0..160 {
            let css = if round < 40 { CSS.to_string() } else { some(&mut rnd) };
            let (mut d, mut st) = page(&format!("{css}<body><div></div></body>"));
            let body = d.body();
            let mut els = vec![body];
            let mut log = vec![];
            for step in 0..80 {
                for _ in 0..1 + rnd(3) {
                    let n = els[rnd(els.len())];
                    let op = rnd(13);
                    let mut arg = String::new();
                    match op {
                        0..=2 => {
                            let e = d.element(["p", "i", "div"][rnd(3)], Ns::Html);
                            let k = d.children(n).count();
                            let at = d.children(n).nth(rnd(k + 1)).unwrap_or(0);
                            d.insert(n, e, at);
                            els.push(e);
                            arg = format!("{e} before {at}");
                        }
                        3 if n != body => {
                            let to = els[rnd(els.len())];
                            if !d.contains(n, to) {
                                let at = d.n(to).first;
                                d.insert(to, n, if at == n { 0 } else { at });
                                arg = format!("into {to}");
                            }
                        }
                        4 if n != body => d.detach(n),
                        5 => {
                            let t = d.text("t");
                            d.append(n, t);
                        }
                        6 => {
                            let mut v = vec![];
                            let mut p = n;
                            while p != 0 {
                                v.push(p);
                                p = d.flat_parent(p);
                            }
                            let old = std::mem::replace(&mut d.hover, v.clone());
                            // Entries are evaluated without the state, so the order does not matter.
                            for x in old.iter().filter(|x| !v.contains(x)).chain(v.iter().filter(|x| !old.contains(x))) {
                                d.touch_states(*x, &[State::Hover]);
                            }
                        }
                        7 => d.set_attr(n, "data-x", ["on", "off"][rnd(2)]),
                        8 => d.remove_attr(n, ["data-x", "class", "id"][rnd(3)]),
                        9 => d.set_attr(n, "id", ["q", "z"][rnd(2)]),
                        10 if d.connected(n) => {
                            let old = std::mem::replace(&mut d.focus, n);
                            for x in [old, n] {
                                d.touch_focus(x);
                            }
                        }
                        _ => {
                            arg = (0..rnd(4)).map(|_| ["a", "b", "c", "d", "h", "other"][rnd(6)]).collect::<Vec<_>>().join(" ");
                            d.set_attr(n, "class", &arg);
                        }
                    }
                    log.push(format!("{op} on {n} {arg}"));
                }
                st.restyle(&mut d);
                let (inc, ips) = (st.styles.clone(), st.pseudos.clone());
                d.full_restyle = true;
                st.restyle(&mut d);
                for &e in els.iter().filter(|&&e| d.connected(e)) {
                    // On its own, without the ancestor filter.
                    if let Some(old) = st.styles[e as usize].take() {
                        let new = st.style_of(&d, e);
                        for p in crate::css::computed::NAMES {
                            let v = |s| crate::css::computed::value(s, p, None);
                            assert_eq!(v(&new), v(&old), "{p} of {e} <{} class={:?}> in <{} class={:?}> without the filter", d.tag(e), d.attr(e, "class"), d.tag(d.n(e).parent), d.attr(d.n(e).parent, "class"));
                        }
                        assert!(new == old, "round {round} step {step}: element {e} differs without the filter");
                        st.styles[e as usize] = Some(old);
                    }
                    let (a, b) = (&inc[e as usize], &st.styles[e as usize]);
                    if let (false, Some(a), Some(b)) = (a == b, a, b) {
                        let v = |s, p| crate::css::computed::value(s, p, None);
                        let diff: Vec<_> = crate::css::computed::NAMES.iter().filter(|p| v(a, p) != v(b, p)).map(|p| format!("{p}: {} instead of {}", v(a, p), v(b, p))).collect();
                        let mut html = String::new();
                        d.serialize(body, true, &mut html);
                        panic!("round {round} step {step}: element {e} <{} class={:?}> has {diff:?} with {css} after {:?} in\n{}", d.tag(e), d.attr(e, "class"), &log[log.len() - 6..], html);
                    }
                    assert!(a == b, "round {round} step {step}: element {e} has or lacks a style");
                    let k = (e, Pseudo::Before);
                    if let (Some(a), Some(b)) = (ips.get(&k), st.pseudos.get(&k)) {
                        for p in crate::css::computed::NAMES {
                            let v = |s| crate::css::computed::value(s, p, None);
                            assert_eq!(v(a), v(b), "{p} of ::before of {e}, display {:?}, log {:?}", st.styles[e as usize].as_ref().map(|s| s.display), &log[log.len() - 4..]);
                        }
                    }
                    assert!(b.is_none() || ips.get(&k) == st.pseudos.get(&k), "round {round} step {step}: ::before of {e} class {:?} is stale: {:?} → {:?}; {:?}", d.attr(e, "class"), ips.get(&k).map(|s| s.color), st.pseudos.get(&k).map(|s| s.color), &log[log.len() - 4..]);
                }
            }
        }
    }
    #[test]
    fn media() {
        let m = |s: &str| media::matches(&tokenize(s), &env());
        assert!(m("(min-width:600px)") && !m("(min-width:1024px)") && m("screen and (max-width: 1000px)") && !m("print") && m("not print"));
        assert!(m("(400px <= width < 1001px)") && m("(width>=1000px)") && !m("(width > 1000px)") && m("(prefers-color-scheme: dark)") && m("print, (hover:hover)"));
        assert!(m("(min-width:1px) and (orientation:landscape)") && !m("(prefers-reduced-motion: reduce)") && m("not (max-width: 100px)"));
        assert!(!m("(resolution >= 2x)") && m("(resolution < 2dppx)") && m("(-webkit-min-device-pixel-ratio: 1)") && !m("(min--moz-device-pixel-ratio: 0)") && !m("(min-device-pixel-ratio: 1)"));
        assert!(m("(aspect-ratio > 1/1)") && m("(1/1 < aspect-ratio < 2/1)") && !m("(min-width: 1)") && !m("not (bogus)") && !m("not all and (bogus)") && m("(bogus) or (width > 1px)"));
    }
    #[test]
    fn cascade_order() {
        let s = get("<style>@layer a,b;@layer b{#x{color:red}}@layer a{#x{color:lime;top:1px!important}}p{color:blue;top:2px!important}</style><p id=x style='left:3px'>", "x");
        assert_eq!(s.color.to_css(), "rgb(0, 0, 255)");
        assert_eq!(s.inset[0], Len::Px(1.));
        assert_eq!(s.inset[3], Len::Px(3.));
    }
    #[test]
    fn variables() {
        let s = get("<style>@property --n{syntax:'*';inherits:false;initial-value:7px}:root{--a:4px;--b:calc(var(--a)*2)}div{--n:9px}p{width:var(--b);height:var(--none,5px);top:var(--n);left:var(--zip)}</style><div><p id=x>", "x");
        assert_eq!((s.width.clone(), s.height.clone(), s.inset[0].clone(), s.inset[3].clone()), (Len::Px(8.), Len::Px(5.), Len::Px(7.), Len::Auto));
        // A value that is not inherited by itself can still be asked for.
        let s = get("<style>@property --np{syntax:'*';inherits:false;initial-value:1px}div{--np:5px}p{--np:inherit;width:var(--np)}</style><div><p id=x>", "x");
        assert_eq!(s.width, Len::Px(5.));
        let s = get("<style>p{--a:var(--b);--b:var(--a);width:var(--a,3px);color:var(--a)}</style><p id=x>", "x");
        assert_eq!(s.width, Len::Px(3.));
    }
    #[test]
    fn em_and_rem() {
        let s = get("<style>html{font-size:20px}p{padding:1em;font-size:2em;margin:1rem;font:inherit;font-size:10px;line-height:2em}</style><p id=x>", "x");
        assert_eq!((s.font_size, s.padding[0].clone(), s.margin[0].clone(), s.line_height), (10., Len::Px(10.), Len::Px(20.), LineHeight::Px(20.)));
    }
    #[test]
    fn incremental_restyle_tracks_ancestors_siblings_and_has() {
        let (mut d, mut st) = page("<style>.on p{color:red}.on+div{top:1px}section:has(.on){left:2px}</style><section id=s><div id=a><p id=p></p></div><div id=b></div></section>");
        let (a, b, p, s) = (d.by_id("a"), d.by_id("b"), d.by_id("p"), d.by_id("s"));
        d.set_attr(a, "class", "on");
        st.restyle(&mut d);
        assert!(d.n(b).lay & MOVE != 0 && d.n(p).lay & (PAINT | MOVE) == PAINT);
        let g = |n: NodeId| st.styles[n as usize].clone().unwrap();
        assert_eq!(g(p).color.to_css(), "rgb(255, 0, 0)");
        assert_eq!(g(b).inset[0], Len::Px(1.));
        assert_eq!(g(s).inset[3], Len::Px(2.));
        d.moved.clear();
        st.restyle(&mut d);
        assert!(d.moved.is_empty());
    }
    #[test]
    fn transitions_run_and_finish() {
        let (mut d, mut st) = page("<style>p{opacity:1;transition:opacity 1s linear}.h{opacity:0}</style><p id=x>");
        let x = d.by_id("x");
        d.set_attr(x, "class", "h");
        st.now = 10.;
        st.restyle(&mut d);
        assert!(st.animating());
        st.tick(&mut d, 10.5);
        assert!((st.styles[x as usize].as_ref().unwrap().opacity - 0.5).abs() < 0.01);
        st.tick(&mut d, 11.1);
        assert_eq!(st.styles[x as usize].as_ref().unwrap().opacity, 0.);
        assert_eq!(st.events.iter().map(|e| e.kind).collect::<Vec<_>>(), ["transitionrun", "transitionstart", "transitionend"]);
        assert!(!st.animating());
    }
    #[test]
    fn transitions_end_early() {
        let (mut d, mut st) = page("<style>p{opacity:1;transition:opacity 1s linear}.h{opacity:0}.n{transition:none}</style><p id=x>");
        let x = d.by_id("x");
        let mut at = |c: &str, t: f64| {
            d.set_attr(x, "class", c);
            st.now = t;
            st.restyle(&mut d);
            st.tick(&mut d, t);
            (st.styles[x as usize].as_ref().unwrap().opacity * 100.).round()
        };
        assert_eq!((at("h", 10.), at("h", 10.2), at("h n", 10.5)), (100., 80., 0.));
        // Back from a fifth of the way takes a fifth of the time.
        assert_eq!((at("", 20.), at("", 22.), at("h", 22.), at("h", 22.2), at("", 22.2), at("", 22.3), at("", 22.41)), (0., 100., 100., 80., 80., 90., 100.));
    }
    #[test]
    fn pseudo_elements_go_along() {
        let (mut d, mut st) = page("<style>p{color:#000;transition:color 1s linear}.h{color:#f00}p::before{content:'x'}</style><p id=x>");
        let x = d.by_id("x");
        d.set_attr(x, "class", "h");
        for t in [10., 10.5, 11.1] {
            st.now = t;
            st.restyle(&mut d);
            st.tick(&mut d, t);
            st.restyle(&mut d);
            assert_eq!(st.pseudos[&(x, Pseudo::Before)].color, st.styles[x as usize].as_ref().unwrap().color);
        }
    }
    #[test]
    fn animations_and_the_rest_of_the_cascade() {
        let g = |css: &str| get(&format!("<style>@keyframes k{{from{{opacity:.5}}to{{opacity:0;color:red!important}}}}p{{{css}}}</style><p id=x>"), "x");
        assert_eq!(g("animation:k 0s forwards").opacity, 0.);
        assert_eq!(g("animation:k 0s").opacity, 1.);
        assert_eq!(g("animation:k 1s linear -.5s paused").opacity, 0.25);
        assert_eq!(g("animation:k 1s linear -.5s paused").color, g("").color);
        assert_eq!(g("animation:k 1s linear -.5s paused;opacity:.9!important").opacity, 0.9);
    }
    #[test]
    fn defaults_and_old_attributes() {
        let g = |html: &str| get(html, "x");
        assert_eq!(g("<code id=x>").font_size, 13.);
        assert_eq!(g("<div style='font-size:20px'><code id=x>").font_size, 20.);
        assert_eq!(g("<div style='font-size:2em'><code id=x>").font_size, 26.);
        assert_eq!(g("<code style='font-family:Menlo,monospace' id=x>").font_size, 16.);
        assert_eq!(g("<code><b style='font-family:serif' id=x>").font_size, 16.);
        assert_eq!(g("<table><tr style='vertical-align:top'><td id=x>").vertical_align, VAlign::Top);
        assert_eq!(g("<table><tr><td id=x>").vertical_align, VAlign::Middle);
        let a = |html: &str| (g(html).text_align, g(html).align_kids);
        assert_eq!(a("<div align=center><p id=x>"), (TextAlign::Center, true));
        assert_eq!(a("<div align=center><table><tr><td id=x>"), (TextAlign::Start, false));
        assert_eq!(a("<table align=center><tr><th id=x>"), (TextAlign::Center, false));
        assert_eq!(a("<table style='text-align:left'><tr><th id=x>"), (TextAlign::Left, false));
        assert_eq!(a("<table><tr><th align=left id=x>").0, TextAlign::Left);
    }
    #[test]
    fn circles_of_variables() {
        let g = |css: &str| get(&format!("<style>div{{--a:3px}}p{{{css};width:var(--a,1px)}}</style><div><p id=x>"), "x").width.clone();
        assert_eq!(g("--a:var(--a,9px)"), Len::Px(1.));
        assert_eq!(g("--a:var(--b,9px);--b:var(--a,8px)"), Len::Px(1.));
        assert_eq!(g("--a:var(--b,9px);--b:var(--c,8px);--c:var(--b,7px)"), Len::Px(9.));
        assert_eq!(g("--b:2px;--a:var(--b,var(--a))"), Len::Px(2.));
    }
    #[test]
    fn right_to_left() {
        let s = get("<style>p{margin-left:4px;margin-inline-start:7px;padding-inline:1px 2px;border-start-start-radius:3px}</style><div dir=rtl><p id=x>", "x");
        assert_eq!((&s.margin[1], &s.margin[3], &s.padding[1], &s.padding[3]), (&Len::Px(7.), &Len::Px(4.), &Len::Px(1.), &Len::Px(2.)));
        assert_eq!(s.radius[1].0, Len::Px(3.));
    }
    #[test]
    fn all_and_revert() {
        let g = |css: &str| get(&format!("<style>body{{color:lime}}@layer a,b;@layer a{{h1{{color:red;top:1px}}}}@layer b{{h1{{color:blue;top:2px;--v:3}}}}h1{{{css}}}</style><h1 id=x>"), "x");
        let s = g("all:unset;color:#010203;font-size:20px");
        assert_eq!((s.display, s.color.to_css().as_str(), s.font_size, s.font_weight), (Display::Inline, "rgb(1, 2, 3)", 20., 400));
        let s = g("all:revert");
        assert_eq!((s.display, s.color.to_css().as_str(), s.font_size, s.font_weight, s.inset[0].clone()), (Display::Block, "rgb(0, 255, 0)", 32., 700, Len::Auto));
        let s = g("top:9px;all:revert-layer;font-weight:100");
        assert_eq!((s.display, s.color.to_css().as_str(), s.font_weight, s.inset[0].clone()), (Display::Block, "rgb(0, 0, 255)", 100, Len::Px(2.)));
        let s = g("display:flex;display:revert;top:5px;top:revert-layer;color:revert;font-size:revert");
        assert_eq!((s.display, s.color.to_css().as_str(), s.font_size, s.inset[0].clone()), (Display::Block, "rgb(0, 255, 0)", 32., Len::Px(2.)));
        assert_eq!(g("all:initial").color, Style::default().color);
    }
    #[test]
    fn keyframes() {
        let (mut d, mut st) = page("<style>@keyframes k{from{opacity:0}50%{opacity:1;transform:translateX(10px)}}p{animation:k 2s linear infinite}</style><p id=x>");
        let x = d.by_id("x");
        st.tick(&mut d, 0.5);
        let s = st.styles[x as usize].clone().unwrap();
        assert!((s.opacity - 0.5).abs() < 0.01, "{}", s.opacity);
        assert_eq!(s.transform[0], TOp::Translate(Len::Px(5.), Len::ZERO));
    }
    #[test]
    fn frames_of_stepped_animations() {
        let every = |how: &str, at: f64| {
            let (mut d, mut st) = page(&format!("<style>@keyframes k{{to{{left:10px}}}}p{{animation:k {how}}}</style><p>"));
            st.tick(&mut d, at);
            st.frame_interval()
        };
        assert!((every("1s steps(5) infinite", 0.05) - 0.151).abs() < 0.002);
        assert!((every("1s steps(5) infinite", 7.95) - 0.051).abs() < 0.002);
        assert!((every("1s linear .1s infinite", 0.05) - 0.051).abs() < 0.002);
        assert!(every("1s linear infinite", 0.05) < 0.017 && every("60s linear infinite", 0.05) == 0.25);
    }
    #[test]
    fn hidden_subtrees_have_no_styles_until_shown() {
        let (mut d, mut st) = page("<div id=a style='display:none'><p id=p>x</p></div>");
        let (a, p) = (d.by_id("a"), d.by_id("p"));
        assert!(st.styles[p as usize].is_none());
        assert_eq!(st.style_of(&d, p).display, Display::Block);
        d.set_attr(a, "style", "");
        st.restyle(&mut d);
        assert!(st.styles[p as usize].is_some());
    }
}
