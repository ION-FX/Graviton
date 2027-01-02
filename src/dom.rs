//! Arena-backed DOM. Nodes are addressed by `NodeId`; 0 means "none".
use std::cell::{Cell, RefCell};
use crate::css::props::NAMES;
use crate::util::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;

pub type NodeId = u32;

/// Interned string, valid on the thread that created it (every page owns one thread).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Atom(u32, PhantomData<*const ()>);
impl Atom {
    pub fn raw(self) -> u32 {
        self.0
    }
    /// The text of one that is only known by its number, as other threads may not have an `Atom`.
    pub fn text(n: u32) -> &'static str {
        let known = (n as usize) < NAMES.len() + INTERNER.with(|i| i.borrow().strs.len());
        if known { Atom(n, PhantomData).as_str() } else { "" }
    }
}

struct Interner {
    map: HashMap<&'static str, u32>,
    /// Names after those of `NAMES`.
    strs: Vec<Box<str>>,
}
impl Default for Interner {
    fn default() -> Self {
        Interner { map: NAMES.iter().enumerate().map(|(i, n)| (*n, i as u32)).collect(), strs: vec![] }
    }
}
impl Drop for Interner {
    fn drop(&mut self) {
        STRS.set(std::ptr::null());
    }
}
thread_local!(static INTERNER: RefCell<Interner> = RefCell::default());
// Where `Interner::strs` is, to read a name without the checks of the above.
thread_local!(static STRS: Cell<*const Box<str>> = const { Cell::new(std::ptr::null()) });

impl Atom {
    pub fn new(s: &str) -> Atom {
        INTERNER.with(|i| {
            let mut i = i.borrow_mut();
            if let Some(&n) = i.map.get(s) {
                return Atom(n, PhantomData);
            }
            let b: Box<str> = s.into();
            // SAFETY: boxes are never dropped or mutated while the thread lives, and Atom is !Send.
            let r: &'static str = unsafe { &*(&*b as *const str) };
            let n = (NAMES.len() + i.strs.len()) as u32;
            i.strs.push(b);
            STRS.set(i.strs.as_ptr());
            i.map.insert(r, n);
            Atom(n, PhantomData)
        })
    }
    pub fn as_str(self) -> &'static str {
        if let Some(n) = NAMES.get(self.0 as usize) {
            return n;
        }
        let l = STRS.get();
        assert!(!l.is_null());
        // SAFETY: only `new` makes such an atom, on this thread, and keeps the pointer up to date.
        // For the text see there.
        unsafe { &*(&**l.add(self.0 as usize - NAMES.len()) as *const str) }
    }
    /// Calls `f` with every name that is not among the first `n`, and returns how many there are.
    pub fn since(n: usize, mut f: impl FnMut(&'static str)) -> usize {
        INTERNER.with(|i| {
            let all = NAMES.len() + i.borrow().strs.len();
            (n..all).for_each(|k| f(Atom(k as u32, PhantomData).as_str()));
            all
        })
    }
    /// Whether this names a custom property.
    pub fn is_custom(self) -> bool {
        self.0 as usize >= NAMES.len() && self.as_str().starts_with("--")
    }
}
impl std::fmt::Debug for Atom {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ns {
    Html,
    Svg,
    MathMl,
    /// Something else in XML: `Dom::odd` has which one.
    Other,
}

/// Fields of `Extra` read and write like fields of this.
#[derive(Clone, Debug)]
pub struct Element {
    pub tag: Atom,
    pub ns: Ns,
    pub checked: Option<bool>,
    pub attrs: Vec<(Atom, Rc<str>)>,
    pub id: Option<Atom>,
    pub classes: Rc<[Atom]>,
    pub shadow: NodeId,
    /// `<template>` contents fragment.
    pub content: NodeId,
    extra: Option<Box<Extra>>,
}
/// What few elements have.
#[derive(Clone, Debug)]
pub struct Extra {
    /// Live value of form controls once it diverges from the markup.
    pub value: Option<String>,
    /// Selection inside a text control, in chars: anchor and caret.
    pub sel: (usize, usize),
    pub scroll: (f32, f32),
}
impl Element {
    /// Adds an attribute that it does not have, before it gets into a document.
    pub fn give(&mut self, name: &str, val: &str) {
        let v = value(val);
        match name {
            "id" => self.id = Some(Atom::new(val)),
            "class" => self.classes = classes(&v),
            _ => {}
        }
        self.attrs.push((Atom::new(name), v));
    }
}
static NO_EXTRA: Extra = Extra { value: None, sel: (0, 0), scroll: (0., 0.) };
impl std::ops::Deref for Element {
    type Target = Extra;
    fn deref(&self) -> &Extra {
        self.extra.as_deref().unwrap_or(&NO_EXTRA)
    }
}
impl std::ops::DerefMut for Element {
    fn deref_mut(&mut self) -> &mut Extra {
        self.extra.get_or_insert_with(|| Box::new(NO_EXTRA.clone()))
    }
}
const _: () = assert!(size_of::<Element>() == 72 && size_of::<Node>() == 48);

/// Short attribute values seen lately, and those taken apart as classes, each at a place given by
/// its hash. A page has the same ones over and over, so elements share them.
struct Seen {
    vals: Vec<Rc<str>>,
    classes: Vec<(Rc<str>, Rc<[Atom]>)>,
}
thread_local!(static SEEN: RefCell<Seen> = {
    let e: Rc<str> = "".into();
    RefCell::new(Seen { vals: vec![e.clone(); 512], classes: vec![(e, Rc::new([])); 256] })
});
fn place(s: &str) -> usize {
    use std::hash::Hasher;
    let mut h = crate::util::Fast::default();
    h.write(s.as_bytes());
    h.finish() as usize
}
fn value(s: &str) -> Rc<str> {
    if s.len() > 128 {
        return s.into();
    }
    SEEN.with_borrow_mut(|l| {
        let v = &mut l.vals[place(s) % 512];
        if **v != *s {
            *v = s.into();
        }
        v.clone()
    })
}
fn classes(s: &Rc<str>) -> Rc<[Atom]> {
    SEEN.with_borrow_mut(|l| {
        let c = &mut l.classes[place(s) % 256];
        if c.0 != *s {
            *c = (s.clone(), s.split_ascii_whitespace().map(Atom::new).collect());
        }
        c.1.clone()
    })
}

#[derive(Clone, Debug)]
pub enum Data {
    Free,
    Document,
    Fragment,
    Shadow { host: NodeId },
    /// The name, and the public and the system identifier after a zero each if it has one of them.
    Doctype(Box<str>),
    /// Also CDATA sections, see `Odd`.
    Text(Rc<str>),
    /// Also processing instructions.
    Comment(Rc<str>),
    Element(Box<Element>),
}
/// What few nodes have, so that it is not in all of them.
#[derive(Clone, Debug, PartialEq)]
pub enum Odd {
    /// This text is a CDATA section.
    Cdata,
    /// This comment is a processing instruction for somebody.
    Pi(Box<str>),
    /// An element with a prefix or a namespace that is none of `Ns`, or empty.
    Name { space: Box<str>, prefix: Box<str> },
}
/// Why an attribute such as `onclick` is no code.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mute {
    /// The policy of the page does not allow it, or there are no scripts in its window. That goes for copies too.
    Stopped,
    /// A script has put something else in its place, or nothing.
    Replaced,
}
/// Documents besides that of the page.
pub struct Doc {
    /// As in `Document.contentType`.
    pub kind: Box<str>,
    pub url: Box<str>,
}
/// The two ends of a `Range` of a script.
pub struct Spot {
    pub k: u32,
    pub ends: [(NodeId, u32); 2],
}

#[derive(Clone, Debug)]
pub struct Node {
    pub parent: NodeId,
    pub first: NodeId,
    pub last: NodeId,
    pub prev: NodeId,
    pub next: NodeId,
    pub data: Data,
    /// `css::inval` bits: which styles have to be recomputed.
    pub dirty: u8,
    /// What has to be done about its boxes, see [`Dom::lay`].
    pub lay: u8,
}

/// Bits of `Node::lay`. The first ones follow from a new style and leave the boxes in place.
/// Only the picture changed: colours, shadows, transforms.
pub const PAINT: u8 = 1;
/// The box moved without taking part in the flow: `top`, `left` and so on.
pub const MOVE: u8 = 2;
/// Anything else that layout looks at.
pub const SIZE: u8 = 4;
/// The boxes of its children have to be collected again.
pub const KIDS: u8 = 8;
/// The box itself has to be made again.
pub const BUILD: u8 = 16;
/// Children inherit something that changed. Only used between two styles.
pub const BELOW: u8 = 32;
/// Listed in `Dom::moved`.
const LISTED: u8 = 128;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Name {
    Tag(Atom),
    Class(Atom),
    Attr(Atom),
}
enum Named {
    Few(Vec<NodeId>),
    /// Just how many there are.
    Many(u32),
}
const FEW: usize = 32;

/// The parser has put a node among the children of another one, or taken it away from there. `prev` and `next` were beside
/// it at that moment, where something else can be by the time that anybody hears of it.
pub struct News {
    pub parent: NodeId,
    pub node: NodeId,
    pub came: bool,
    pub prev: NodeId,
    pub next: NodeId,
}

pub struct Dom {
    pub nodes: Vec<Node>,
    pub free: Vec<NodeId>,
    pub root: NodeId,
    pub quirks: bool,
    /// Whether only text makes lines high, as in the quirks mode and in the one that has nothing else of it.
    pub thin: bool,
    /// Elements whose attributes or state changed, and parents whose child list changed.
    pub dirty: Vec<NodeId>,
    pub dirty_kids: Vec<NodeId>,
    /// Nodes with bits in `Node::lay` for the next layout.
    pub moved: Vec<NodeId>,
    /// Something changed that `moved` does not say, so layout starts over.
    pub relayout: bool,
    /// Attributes shown by generated content, `attr()` in CSS.
    pub shown_attrs: Vec<Atom>,
    pub full_restyle: bool,
    /// Elements whose direction was found from their text, and whether it was from right to left.
    pub autos: std::cell::RefCell<HashMap<NodeId, bool>>,
    pub focus: NodeId,
    /// The document of a frame while the focus is outside of it: `:focus` is not for its elements.
    pub aside: bool,
    /// Where the selection starts and where it is moved: text nodes with UTF-16 offsets, or
    /// elements with child numbers.
    pub sel: ((NodeId, u32), (NodeId, u32)),
    pub walks: Vec<Walk>,
    /// By their numbers.
    pub spots: Vec<Spot>,
    pub odd: HashMap<NodeId, Odd>,
    /// How each shadow tree was made, and those that no script has made.
    pub shades: HashMap<NodeId, u8>,
    pub new_shades: Vec<NodeId>,
    /// Attributes with a namespace that does not follow from the name, by their elements.
    pub spaces: HashMap<NodeId, Vec<(Atom, Box<str>)>>,
    /// Those that scripts have made, and the topmost nodes that belong to one of them without being in it.
    pub docs: HashMap<NodeId, Doc>,
    pub homes: HashMap<NodeId, NodeId>,
    /// Nonces that are not in the attribute: scripts have given them, or the page has a policy, and what can only
    /// read attributes (like a style) must not get at them.
    pub nonces: HashMap<NodeId, Rc<str>>,
    /// Elements whose `style` attribute says nothing, because the policy of the page does not allow it.
    pub barred: HashMap<NodeId, ()>,
    /// Those that were written with an attribute twice. Something may have been slipped in there, so a nonce that they
    /// have is not theirs.
    pub twice: HashMap<NodeId, ()>,
    /// Attributes such as `onclick` that are not code, and why. In another window that must not come to life again.
    pub mute: HashMap<NodeId, Vec<(Atom, Mute)>>,
    pub hover: Vec<NodeId>,
    pub active: Vec<NodeId>,
    pub ids: HashMap<Atom, Vec<NodeId>>,
    /// Which elements of the document have a tag, class or attribute, for selector queries.
    names: HashMap<Name, Named>,
    /// Focus came from the keyboard, so `:focus-visible` applies.
    pub key_focus: bool,
    /// The mouse was used last, not the keyboard: what script focuses then gets no ring.
    pub by_mouse: bool,
    pub target: NodeId,
    pub modal: Vec<NodeId>,
    /// Open popovers.
    pub pop: Vec<NodeId>,
    /// What opened them.
    pub opener: HashMap<NodeId, NodeId>,
    /// Controls that somebody has changed or tried to send: from then on they may look wrong.
    pub tried: Vec<NodeId>,
    /// Elements that fill the screen, the visible one last.
    pub full: Vec<NodeId>,
    /// For frames that must not scroll by themselves.
    pub no_scroll: bool,
    /// Registered custom element names.
    pub defined: Vec<Atom>,
    /// Those of them that do not want shadow trees.
    pub no_shade: Vec<Atom>,
    /// Elements the parser made that need a look: resources, inline handlers, custom elements.
    pub fresh: Vec<NodeId>,
    /// Attributes for the same look that a second `<html>` or `<body>` has brought to the first one.
    pub late: Vec<(NodeId, Atom)>,
    /// All that the parser has done, while somebody observes the page.
    pub news: Option<Vec<News>>,
    pub inval: Rc<crate::css::inval::Inval>,
    /// `:has()` selectors to look at again, as element and number, and what they last gave.
    pub has_checks: crate::util::HashSet<(NodeId, usize)>,
    /// Parents whose children all have to be checked for those `:has()` with siblings in them.
    pub has_rows: crate::util::HashSet<(NodeId, usize)>,
    pub has_seen: HashMap<NodeId, Vec<(usize, bool)>>,
    /// Elements that changed for some of their descendants, given by `Inval::ends`.
    pub deep: crate::util::HashSet<(NodeId, u32)>,
    /// Ids seen since the last script ran; they become global names.
    pub new_ids: Vec<Atom>,
    /// Those that there have been before. They stay global variables.
    old_ids: crate::util::HashSet<Atom>,
    /// The forms of controls that are not inside of them, because the markup had the form end early or
    /// in the middle of a table.
    pub owners: HashMap<NodeId, NodeId>,
    /// Animations in drawings, whether they are on the page or not, and how often one has changed.
    pub smils: Vec<NodeId>,
    pub smil_news: u32,
    /// What those make of attributes at the moment, see `drawn`.
    pub swayed: HashMap<NodeId, Vec<(Atom, Rc<str>)>>,
}

/// Selectors ask for attributes of foreign elements in lower case.
fn attr_key(e: &Element, a: Atom) -> Atom {
    if e.ns == Ns::Html { a } else { Atom::new(&a.as_str().to_ascii_lowercase()) }
}
fn note(names: &mut HashMap<Name, Named>, n: Name, id: NodeId, add: bool) {
    let l = names.entry(n).or_insert_with(|| Named::Few(Vec::with_capacity(1)));
    match (&mut *l, add) {
        (Named::Few(v), true) if v.len() < FEW => v.push(id),
        (Named::Few(v), true) => *l = Named::Many(v.len() as u32 + 1),
        (Named::Few(v), false) => {
            if let Some(i) = v.iter().position(|x| *x == id) {
                v.swap_remove(i);
            }
            if v.is_empty() {
                names.remove(&n);
            }
        }
        (Named::Many(k), true) => *k += 1,
        (Named::Many(1), false) => _ = names.remove(&n),
        (Named::Many(k), false) => *k -= 1,
    }
}

/// Where a `NodeIterator` below `root` is.
pub struct Walk {
    pub k: u32,
    pub root: NodeId,
    pub at: NodeId,
    pub before: bool,
}

impl Default for Dom {
    fn default() -> Self {
        Self::new()
    }
}

impl Dom {
    pub fn new() -> Dom {
        let nil = Node { parent: 0, first: 0, last: 0, prev: 0, next: 0, data: Data::Free, dirty: 0, lay: 0 };
        let mut d = Dom { smils: vec![], smil_news: 0, swayed: HashMap::default(), nodes: vec![nil], free: vec![], root: 0, quirks: false, thin: false, dirty: vec![], dirty_kids: vec![], moved: vec![], relayout: true, shown_attrs: vec![], full_restyle: true, autos: Default::default(), focus: 0, aside: false, sel: Default::default(), walks: vec![], spots: vec![], odd: HashMap::default(), shades: HashMap::default(), new_shades: vec![], spaces: HashMap::default(), docs: HashMap::default(), homes: HashMap::default(), nonces: HashMap::default(), barred: HashMap::default(), twice: HashMap::default(), mute: HashMap::default(), hover: vec![], active: vec![], ids: HashMap::default(), names: HashMap::default(), key_focus: false, by_mouse: false, target: 0, modal: vec![], pop: vec![], opener: HashMap::default(), tried: vec![], full: vec![], no_scroll: false, defined: vec![], no_shade: vec![], fresh: vec![], late: vec![], news: None, inval: Default::default(), has_checks: Default::default(), has_rows: Default::default(), has_seen: HashMap::default(), deep: Default::default(), new_ids: vec![], old_ids: Default::default(), owners: HashMap::default() };
        d.root = d.alloc(Data::Document);
        d
    }

    pub fn alloc(&mut self, data: Data) -> NodeId {
        let moves = matches!(&data, Data::Element(e) if e.ns == Ns::Svg && crate::svg::smil::is_one(e.tag.as_str()));
        let id = self.place(data);
        if moves {
            self.smils.push(id);
        }
        id
    }
    fn place(&mut self, data: Data) -> NodeId {
        let n = Node { parent: 0, first: 0, last: 0, prev: 0, next: 0, data, dirty: 0, lay: BUILD };
        if let Some(i) = self.free.pop() {
            self.nodes[i as usize] = n;
            return i;
        }
        crate::util::room(&mut self.nodes);
        self.nodes.push(n);
        self.nodes.len() as u32 - 1
    }

    pub fn element(&mut self, tag: &str, ns: Ns) -> NodeId {
        let content = if tag == "template" && ns == Ns::Html { self.alloc(Data::Fragment) } else { 0 };
        self.alloc(Data::Element(Box::new(Element {
            tag: Atom::new(tag),
            ns,
            checked: None,
            attrs: vec![],
            id: None,
            classes: classes(&value("")),
            shadow: 0,
            content,
            extra: None,
        })))
    }
    pub fn text(&mut self, s: &str) -> NodeId {
        self.alloc(Data::Text(s.into()))
    }

    #[inline]
    pub fn n(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }
    #[inline]
    pub fn el(&self, id: NodeId) -> Option<&Element> {
        match &self.nodes[id as usize].data {
            Data::Element(e) => Some(e),
            _ => None,
        }
    }
    #[inline]
    pub fn el_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        match &mut self.nodes[id as usize].data {
            Data::Element(e) => Some(e),
            _ => None,
        }
    }
    /// Whether this is a text field of a single line.
    pub fn is_field(&self, id: NodeId) -> bool {
        self.tag(id) == "input" && crate::css::select::is_text_input(self, id)
    }
    pub fn tag(&self, id: NodeId) -> &'static str {
        self.el(id).map_or("", |e| e.tag.as_str())
    }
    pub fn is_html(&self, id: NodeId, tag: &str) -> bool {
        self.el(id).is_some_and(|e| e.ns == Ns::Html && e.tag.as_str() == tag)
    }
    pub fn attr(&self, id: NodeId, name: &str) -> Option<&str> {
        self.el(id)?.attrs.iter().find(|(k, _)| k.as_str() == name).map(|(_, v)| &**v)
    }
    /// The `style` attribute, if it counts.
    pub fn style(&self, id: NodeId) -> Option<&str> {
        self.attr(id, "style").filter(|_| self.barred.is_empty() || !self.barred.contains_key(&id))
    }
    pub fn nonce(&self, id: NodeId) -> &str {
        self.nonces.get(&id).map(|n| &**n).or_else(|| self.attr(id, "nonce")).unwrap_or("")
    }
    pub fn text_of(&self, id: NodeId) -> Option<&str> {
        match &self.n(id).data {
            Data::Text(s) | Data::Comment(s) => Some(s),
            _ => None,
        }
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children { dom: self, cur: self.n(id).first }
    }

    /// Next node in tree order, staying below `root`.
    pub fn next_in(&self, id: NodeId, root: NodeId) -> NodeId {
        if self.n(id).first != 0 {
            return self.n(id).first;
        }
        self.next_skip(id, root)
    }
    pub fn next_skip(&self, mut id: NodeId, root: NodeId) -> NodeId {
        while id != root && id != 0 {
            if self.n(id).next != 0 {
                return self.n(id).next;
            }
            id = self.n(id).parent;
        }
        0
    }

    /// Whether the focus is in `id` as it is shown, with shadow trees.
    pub fn focus_below(&self, id: NodeId) -> bool {
        let mut n = self.focus;
        while n != 0 && n != id {
            n = self.flat_parent(n);
        }
        n != 0
    }
    pub fn contains(&self, anc: NodeId, mut id: NodeId) -> bool {
        while id != 0 {
            if id == anc {
                return true;
            }
            id = self.n(id).parent;
        }
        false
    }

    /// Topmost ancestor, piercing shadow roots when `composed`.
    pub fn root_of(&self, mut id: NodeId, composed: bool) -> NodeId {
        loop {
            let n = self.n(id);
            if n.parent != 0 {
                id = n.parent;
            } else if let (Data::Shadow { host }, true) = (&n.data, composed) {
                id = *host;
            } else {
                return id;
            }
        }
    }
    /// Whether `to` is in the tree of `id` or in one around it, so that `id` may know of it.
    pub fn in_sight(&self, to: NodeId, id: NodeId) -> bool {
        let (there, mut r) = (self.root_of(to, false), self.root_of(id, false));
        while r != there {
            let Data::Shadow { host } = self.n(r).data else { return false };
            r = self.root_of(host, false);
        }
        true
    }
    pub fn connected(&self, id: NodeId) -> bool {
        self.root_of(id, true) == self.root
    }

    fn index_ids(&mut self, id: NodeId, add: bool) {
        let mut cur = id;
        while cur != 0 {
            self.index_names(cur, add);
            if add {
                self.name_given(cur);
            }
            if let Some(a) = self.el(cur).and_then(|e| e.id) {
                if add {
                    self.new_id(a);
                    self.ids.entry(a).or_default().push(cur);
                } else if let Some(v) = self.ids.get_mut(&a) {
                    v.retain(|&n| n != cur);
                    if v.is_empty() {
                        self.ids.remove(&a);
                    }
                }
            }
            cur = self.next_in(cur, id);
        }
    }

    fn new_id(&mut self, a: Atom) {
        if self.old_ids.insert(a) {
            self.new_ids.push(a);
        }
    }
    /// `document.login` is the form with that name.
    fn name_given(&mut self, id: NodeId) {
        if matches!(self.tag(id), "form" | "img" | "embed" | "object") {
            if let Some(a) = self.attr(id, "name").map(Atom::new) {
                self.new_ids.push(a);
            }
        }
    }
    fn index_names(&mut self, id: NodeId, add: bool) {
        let Data::Element(e) = &self.nodes[id as usize].data else { return };
        let names = &mut self.names;
        note(names, Name::Tag(crate::css::select::lower_tag(e)), id, add);
        e.classes.iter().for_each(|c| note(names, Name::Class(*c), id, add));
        e.attrs.iter().for_each(|(k, _)| note(names, Name::Attr(attr_key(e, *k)), id, add));
    }
    /// The elements of the document with that name, or `None` if there are many.
    pub fn named(&self, n: Name) -> Option<&[NodeId]> {
        match self.names.get(&n) {
            None => Some(&[]),
            Some(Named::Few(l)) => Some(l),
            Some(Named::Many(_)) => None,
        }
    }

    pub fn by_id(&self, id: &str) -> NodeId {
        let Some(v) = self.ids.get(&Atom::new(id)) else { return 0 };
        match v.len() {
            0 => 0,
            1 => v[0],
            _ => *v.iter().min_by(|&&a, &&b| self.order(a, b)).unwrap(),
        }
    }

    /// Tree order comparison of two nodes in one tree.
    pub fn order(&self, a: NodeId, b: NodeId) -> std::cmp::Ordering {
        let path = |mut n: NodeId| {
            let mut v = vec![n];
            while self.n(n).parent != 0 {
                n = self.n(n).parent;
                v.push(n);
            }
            v.reverse();
            v
        };
        let (pa, pb) = (path(a), path(b));
        for (x, y) in pa.iter().zip(&pb) {
            if x != y {
                let mut c = *x;
                while c != 0 {
                    if c == *y {
                        return std::cmp::Ordering::Less;
                    }
                    c = self.n(c).next;
                }
                return std::cmp::Ordering::Greater;
            }
        }
        pa.len().cmp(&pb.len())
    }

    pub fn detach(&mut self, id: NodeId) {
        let Node { parent, prev, next, .. } = *self.n(id);
        if parent == 0 {
            return;
        }
        if self.root_of(parent, false) == self.root {
            self.index_ids(id, false);
        }
        if self.focus != 0 && self.contains(id, self.focus) {
            self.touch_focus(self.focus);
            self.focus = 0;
        }
        if !self.owners.is_empty() {
            // What is moved away from its form belongs to the one around its new place.
            let mut l = std::mem::take(&mut self.owners);
            l.retain(|c, f| self.contains(id, *c) == self.contains(id, *f));
            self.owners = l;
        }
        self.sel_moves(parent, id, false);
        if !self.walks.is_empty() {
            self.walks_move(id);
        }
        if !self.docs.is_empty() {
            let doc = self.doc_of(parent);
            if doc != self.root {
                self.homes.insert(id, doc);
            }
        }
        if prev != 0 {
            self.nodes[prev as usize].next = next
        } else {
            self.nodes[parent as usize].first = next
        }
        if next != 0 {
            self.nodes[next as usize].prev = prev
        } else {
            self.nodes[parent as usize].last = prev
        }
        let n = &mut self.nodes[id as usize];
        (n.parent, n.prev, n.next) = (0, 0, 0);
        self.smils_moved();
        self.kids_changed(parent, id, prev, next);
    }

    /// Keeps the ends of the selection and of ranges where they are when a child of `parent` goes away, or
    /// one comes before it.
    fn sel_moves(&mut self, parent: NodeId, id: NodeId, comes: bool) {
        if self.sel.0 .0 == 0 && self.spots.is_empty() {
            return;
        }
        let (mut s, mut l, mut at) = (self.sel, std::mem::take(&mut self.spots), None);
        for p in [&mut s.0, &mut s.1].into_iter().chain(l.iter_mut().flat_map(|s| &mut s.ends)) {
            if p.0 == parent && p.1 > 0 {
                let i = *at.get_or_insert_with(|| crate::page::caret::index(self, id));
                if p.1 > i {
                    p.1 = if comes { p.1 + 1 } else { p.1 - 1 };
                }
            } else if !comes && p.0 != 0 && self.contains(id, p.0) {
                *p = (parent, *at.get_or_insert_with(|| crate::page::caret::index(self, id)));
            }
        }
        (self.sel, self.spots) = (s, l);
    }
    /// Ends of the selection and of ranges that are in `n` from `lo` to `hi` go to `to`, the first of them to `at`.
    pub fn shift(&mut self, n: NodeId, lo: u32, hi: u32, to: NodeId, at: u32) {
        for p in [&mut self.sel.0, &mut self.sel.1].into_iter().chain(self.spots.iter_mut().flat_map(|s| &mut s.ends)) {
            if p.0 == n && (lo..=hi).contains(&p.1) {
                *p = (to, p.1 - lo + at);
            }
        }
    }
    /// The new text `s` of a node has `come` units at `at` in the place of `gone`.
    pub fn splice_text(&mut self, id: NodeId, at: u32, gone: u32, come: u32, s: &str) {
        let was = self.sel;
        self.set_text(id, s);
        self.sel = was;
        for p in [&mut self.sel.0, &mut self.sel.1].into_iter().chain(self.spots.iter_mut().flat_map(|s| &mut s.ends)) {
            if p.0 == id && p.1 > at {
                p.1 = if p.1 - at <= gone { at } else { p.1 - gone + come };
            }
        }
    }
    /// The document that a node belongs to.
    pub fn doc_of(&self, id: NodeId) -> NodeId {
        let r = self.root_of(id, true);
        if matches!(self.n(r).data, Data::Document) { r } else { self.homes.get(&r).copied().unwrap_or(self.root) }
    }
    /// Whether a node is in a document that is not HTML, where small and capital letters differ.
    pub fn in_xml(&self, id: NodeId) -> bool {
        !self.docs.is_empty() && self.docs.get(&self.doc_of(id)).is_some_and(|d| &*d.kind != "text/html")
    }
    /// The prefix of an element.
    pub fn prefix(&self, id: NodeId) -> &str {
        match self.odd.get(&id) {
            Some(Odd::Name { prefix, .. }) => prefix,
            _ => "",
        }
    }
    /// The name of an element with its prefix.
    pub fn full_name(&self, id: NodeId) -> std::borrow::Cow<'static, str> {
        match self.prefix(id) {
            "" => self.tag(id).into(),
            p => format!("{p}:{}", self.tag(id)).into(),
        }
    }
    /// The namespace of an element, empty for none.
    pub fn space(&self, id: NodeId) -> &str {
        match (self.el(id).map(|e| e.ns), self.odd.get(&id)) {
            (Some(Ns::Html), _) => HTML,
            (Some(Ns::Svg), _) => SVG,
            (Some(Ns::MathMl), _) => MATHML,
            (_, Some(Odd::Name { space, .. })) => space,
            _ => "",
        }
    }
    /// Whether an element can have a shadow tree.
    pub fn can_host(&self, id: NodeId) -> bool {
        self.el(id).is_some_and(|e| {
            let t = e.tag.as_str();
            let own = t.contains('-') && t.starts_with(|c: char| c.is_ascii_lowercase()) && !matches!(t, "annotation-xml" | "color-profile" | "font-face" | "font-face-src" | "font-face-uri" | "font-face-format" | "font-face-name" | "missing-glyph");
            let known = matches!(t, "article" | "aside" | "blockquote" | "body" | "div" | "footer" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "main" | "nav" | "p" | "section" | "span");
            e.ns == Ns::Html && (own && !self.no_shade.contains(&e.tag) || known)
        })
    }
    /// Gives an element a shadow tree, with the bits from `shade`.
    pub fn attach(&mut self, host: NodeId, how: u8) -> NodeId {
        let s = self.alloc(Data::Shadow { host });
        if let Some(e) = self.el_mut(host) {
            e.shadow = s;
        }
        self.shades.insert(s, how);
        self.restyle_below(host);
        self.lay(host, BUILD);
        s
    }
    /// Whether scripts have defined what such an element is. Only those of HTML can be.
    pub fn is_custom(&self, e: &Element) -> bool {
        e.ns == Ns::Html && e.tag.as_str().contains('-') && self.defined.contains(&e.tag)
    }
    /// The namespace of the attribute `k` of an element, empty for none.
    pub fn attr_space(&self, id: NodeId, k: &str) -> &str {
        if let Some((_, s)) = self.spaces.get(&id).and_then(|l| l.iter().find(|x| x.0.as_str() == k)) {
            return s;
        }
        let html = self.el(id).is_none_or(|e| e.ns == Ns::Html);
        match k.split_once(':').map_or(k, |k| k.0) {
            _ if html => "",
            "xlink" if k.len() > 5 => XLINK,
            "xml" if k.len() > 3 => XML,
            "xmlns" => XMLNS,
            _ => "",
        }
    }
    /// Whether two trees say the same, as in `Node.isEqualNode`.
    pub fn same(&self, a: NodeId, b: NodeId) -> bool {
        let (mut x, mut y) = (a, b);
        // Step by step through both, as they can be deeper than the stack.
        while x != 0 && y != 0 && self.alike(x, y) {
            let (n, m) = (self.n(x), self.n(y));
            if (n.first == 0) != (m.first == 0) || x != a && (n.next == 0) != (m.next == 0) {
                return false;
            }
            (x, y) = (self.next_in(x, a), self.next_in(y, b));
        }
        x == 0 && y == 0
    }
    /// Whether two nodes say the same, without what is in them.
    fn alike(&self, a: NodeId, b: NodeId) -> bool {
        match (&self.n(a).data, &self.n(b).data) {
            (Data::Element(x), Data::Element(y)) => {
                let has = |k: &str, v: &str| y.attrs.iter().any(|(l, w)| **w == *v && bare(l.as_str()) == bare(k) && self.attr_space(a, k) == self.attr_space(b, l.as_str()));
                x.tag == y.tag && x.ns == y.ns && self.space(a) == self.space(b) && self.prefix(a) == self.prefix(b) && x.attrs.len() == y.attrs.len() && x.attrs.iter().all(|(k, v)| has(k.as_str(), v))
            }
            (Data::Text(x), Data::Text(y)) | (Data::Comment(x), Data::Comment(y)) => x == y && self.odd.get(&a) == self.odd.get(&b),
            (Data::Doctype(x), Data::Doctype(y)) => doctype(x) == doctype(y),
            (Data::Document, Data::Document) | (Data::Fragment | Data::Shadow { .. }, Data::Fragment | Data::Shadow { .. }) => true,
            _ => false,
        }
    }

    /// `id` goes away: iterators in it step aside.
    fn walks_move(&mut self, id: NodeId) {
        let mut l = std::mem::take(&mut self.walks);
        for w in &mut l {
            if id == w.root || !self.contains(id, w.at) || !self.contains(w.root, id) {
                continue;
            }
            let next = if w.before { self.next_skip(id, w.root) } else { 0 };
            if next != 0 {
                w.at = next;
                continue;
            }
            w.before = false;
            w.at = match self.n(id).prev {
                0 => self.n(id).parent,
                mut p => {
                    while self.n(p).last != 0 {
                        p = self.n(p).last;
                    }
                    p
                }
            };
        }
        self.walks = l;
    }

    /// Inserts `id` under `parent` before `before` (0 appends). Fragments are flattened.
    pub fn insert(&mut self, parent: NodeId, id: NodeId, before: NodeId) {
        if matches!(self.n(id).data, Data::Fragment) {
            let kids: Vec<_> = self.children(id).collect();
            for k in kids {
                self.insert(parent, k, before);
            }
            return;
        }
        if id == before {
            return;
        }
        self.detach(id);
        if !self.homes.is_empty() {
            self.homes.remove(&id);
        }
        let prev = if before != 0 { self.n(before).prev } else { self.n(parent).last };
        if before != 0 {
            self.sel_moves(parent, before, true);
        }
        {
            let n = &mut self.nodes[id as usize];
            (n.parent, n.prev, n.next) = (parent, prev, before);
        }
        if prev != 0 {
            self.nodes[prev as usize].next = id
        } else {
            self.nodes[parent as usize].first = id
        }
        if before != 0 {
            self.nodes[before as usize].prev = id
        } else {
            self.nodes[parent as usize].last = id
        }
        if self.root_of(parent, false) == self.root {
            self.index_ids(id, true);
        }
        if !self.has_seen.is_empty() {
            let mut n = id;
            while n != 0 {
                self.has_seen.remove(&n);
                n = self.next_in(n, id);
            }
        }
        if matches!(self.n(id).data, Data::Element(_)) && self.connected(parent) {
            self.restyle_below(id);
        }
        self.smils_moved();
        self.kids_changed(parent, id, prev, before);
    }
    /// Animations may be for something else now.
    fn smils_moved(&mut self) {
        self.smil_news = self.smil_news.wrapping_add(!self.smils.is_empty() as u32);
    }
    pub fn append(&mut self, parent: NodeId, id: NodeId) {
        self.insert(parent, id, 0)
    }

    /// Takes note for those who observe the page that a node has just come to where it is, or is about to go from there.
    pub fn note(&mut self, node: NodeId, came: bool) {
        let Node { parent, prev, next, .. } = *self.n(node);
        if let Some(l) = self.news.as_mut().filter(|_| parent != 0) {
            l.push(News { parent, node, came, prev, next });
        }
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, val: &str) {
        let in_doc = self.root_of(id, false) == self.root;
        let Some(e) = self.el_mut(id) else { return };
        let a = Atom::new(name);
        let mut new = false;
        match e.attrs.iter_mut().find(|(k, _)| *k == a) {
            Some((_, v)) if **v == *val => return,
            Some((_, v)) => *v = value(val),
            None => {
                e.attrs.reserve_exact(1);
                e.attrs.push((a, value(val)));
                new = true;
            }
        }
        let key = attr_key(e, a);
        let mut old = None;
        let was = e.classes.clone();
        match name {
            "class" => e.classes = classes(&value(val)),
            "id" => old = std::mem::replace(&mut e.id, Some(Atom::new(val))),
            _ => {}
        }
        if in_doc {
            if new {
                note(&mut self.names, Name::Attr(key), id, true);
            }
            match name {
                "id" => self.reindex(id, old, Some(Atom::new(val))),
                "class" => self.reclass(id, &was),
                "name" => self.name_given(id),
                _ => {}
            }
        }
        match name {
            "class" => self.class_changed(id, &was),
            "id" => self.id_changed(id, old),
            _ => self.attr_changed(id, a),
        }
        self.attr_shown(id, a);
    }

    fn reindex(&mut self, id: NodeId, old: Option<Atom>, new: Option<Atom>) {
        if let Some(v) = old.and_then(|o| self.ids.get_mut(&o)) {
            v.retain(|&n| n != id);
        }
        if let Some(n) = new {
            self.new_id(n);
            self.ids.entry(n).or_default().push(id);
        }
    }

    /// The classes of `id` were `old` before.
    fn reclass(&mut self, id: NodeId, old: &[Atom]) {
        let Data::Element(e) = &self.nodes[id as usize].data else { return };
        let names = &mut self.names;
        old.iter().for_each(|c| note(names, Name::Class(*c), id, false));
        e.classes.iter().for_each(|c| note(names, Name::Class(*c), id, true));
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        let in_doc = self.root_of(id, false) == self.root;
        let Some(e) = self.el_mut(id) else { return };
        let n = e.attrs.len();
        e.attrs.retain(|(k, _)| k.as_str() != name);
        if e.attrs.len() == n {
            return;
        }
        if let Some(l) = self.spaces.get_mut(&id) {
            l.retain(|(k, _)| k.as_str() != name);
        }
        let Some(e) = self.el_mut(id) else { return };
        let key = attr_key(e, Atom::new(name));
        let mut old = None;
        let was = e.classes.clone();
        match name {
            "class" => e.classes = classes(&value("")),
            "id" => old = e.id.take(),
            _ => {}
        }
        if in_doc {
            note(&mut self.names, Name::Attr(key), id, false);
            match name {
                "id" => self.reindex(id, old, None),
                "class" => self.reclass(id, &was),
                _ => {}
            }
        }
        match name {
            "class" => self.class_changed(id, &was),
            "id" => self.id_changed(id, old),
            _ => self.attr_changed(id, Atom::new(name)),
        }
        self.attr_shown(id, Atom::new(name));
    }

    /// An attribute as it is drawn: animations of the drawing can change it without anyone else taking note.
    pub fn drawn(&self, id: NodeId, name: &str) -> Option<&str> {
        let own = if self.swayed.is_empty() { None } else { self.swayed.get(&id) };
        own.and_then(|l| l.iter().find(|v| v.0.as_str() == name)).map(|v| &*v.1).or_else(|| self.attr(id, name))
    }
    /// An animation makes this of an attribute, or nothing any more.
    pub fn sway(&mut self, id: NodeId, name: Atom, val: Option<Rc<str>>) {
        let l = self.swayed.entry(id).or_default();
        let at = l.iter().position(|v| v.0 == name);
        match (at, val) {
            (Some(i), Some(v)) if l[i].1 == v => return,
            (Some(i), Some(v)) => l[i].1 = v,
            (Some(i), None) => drop(l.remove(i)),
            (None, Some(v)) => l.push((name, v)),
            (None, None) => {}
        }
        if l.is_empty() {
            self.swayed.remove(&id);
        }
        if self.connected(id) {
            self.restyle(id);
            self.attr_shown(id, name);
        }
    }

    /// Notes what the next layout has to do about the boxes of `id`.
    pub fn lay(&mut self, id: NodeId, bits: u8) {
        let n = &mut self.nodes[id as usize];
        if n.lay & LISTED == 0 {
            self.moved.push(id);
        }
        n.lay |= bits | LISTED;
    }
    /// Attributes that layout reads itself instead of through the style.
    fn attr_shown(&mut self, id: NodeId, a: Atom) {
        if self.shown_attrs.contains(&a) {
            self.lay(id, KIDS);
        }
        if a.as_str() == "id" {
            self.smils_moved();
        }
        match (self.tag(id), a.as_str()) {
            ("td" | "th", "colspan" | "rowspan") | ("col" | "colgroup", "span") | ("input", "type" | "size" | "value" | "placeholder") | ("textarea", "cols" | "placeholder") => self.lay(id, BUILD),
            ("img", "alt") | ("canvas", "width" | "height") | ("svg", "viewBox") | ("option", "selected" | "label") | ("select", "size" | "multiple") => self.lay(id, BUILD),
            ("foreignObject", "x" | "y" | "width" | "height" | "mask" | "transform") => self.lay(id, BUILD),
            ("ol", "start" | "reversed") | ("details", "open") => self.lay(id, KIDS),
            ("li", "value") => self.lay(self.n(id).parent, KIDS),
            // Which children a slot shows.
            ("slot", "name") => {
                if let Data::Shadow { host } = self.n(self.root_of(id, false)).data {
                    self.restyle_below(host);
                    self.lay(host, KIDS);
                }
            }
            ("animate" | "animateTransform" | "animateMotion" | "set" | "mpath", _) | ("path", "d") => self.smils_moved(),
            (_, "slot") => {
                self.nodes[id as usize].lay |= BUILD;
                self.lay(self.n(id).parent, KIDS);
            }
            _ => {}
        }
    }

    pub fn set_text(&mut self, id: NodeId, s: &str) {
        if let Data::Text(t) | Data::Comment(t) = &mut self.nodes[id as usize].data {
            if **t != *s {
                let was_empty = t.is_empty() != s.is_empty();
                *t = s.into();
                self.lay(id, BUILD);
                self.text_turned(id);
                for p in [&mut self.sel.0, &mut self.sel.1] {
                    if p.0 == id {
                        p.1 = p.1.min(s.encode_utf16().count() as u32);
                    }
                }
                let p = self.n(id).parent;
                if was_empty && p != 0 {
                    let (a, b) = (self.n(id).prev, self.n(id).next);
                    self.kids_changed(p, id, a, b);
                }
            }
        }
    }

    /// Adds to a text node; the parser gets long text in pieces.
    pub fn push_text(&mut self, id: NodeId, s: &str) {
        if let Data::Text(t) = &mut self.nodes[id as usize].data {
            *t = [&**t, s].concat().into();
            self.lay(id, BUILD);
            self.text_turned(id);
        }
    }

    pub fn text_content(&self, id: NodeId) -> String {
        if let Data::Text(s) | Data::Comment(s) = &self.n(id).data {
            return s.to_string();
        }
        let mut out = String::new();
        let mut c = self.next_in(id, id);
        while c != 0 {
            if let Data::Text(s) = &self.n(c).data {
                out.push_str(s);
            }
            c = self.next_in(c, id);
        }
        out
    }

    pub fn clone_node(&mut self, id: NodeId, deep: bool) -> NodeId {
        self.clone_with(id, deep, &mut vec![])
    }
    /// The same, and adds what `handlers` finds in the copy to `on`.
    pub fn clone_with(&mut self, id: NodeId, deep: bool, on: &mut Vec<(NodeId, &'static str)>) -> NodeId {
        let mut data = self.n(id).data.clone();
        let (mut content, mut shadow) = (0, 0);
        if let Data::Element(e) = &mut data {
            shadow = std::mem::take(&mut e.shadow);
            content = std::mem::take(&mut e.content);
        }
        let copy = self.alloc(data);
        if let Some(o) = self.odd.get(&id).cloned() {
            self.odd.insert(copy, o);
        }
        if let Some(l) = self.spaces.get(&id).cloned() {
            self.spaces.insert(copy, l);
        }
        if let Some(n) = self.nonces.get(&id).cloned() {
            self.nonces.insert(copy, n);
        }
        for l in [&mut self.barred, &mut self.twice] {
            if l.contains_key(&id) {
                l.insert(copy, ());
            }
        }
        // What a script has done to the handlers of the old one is not in the attributes, and those are what is copied.
        let stopped: Vec<_> = self.mute.get(&id).map_or(vec![], |l| l.iter().filter(|m| m.1 == Mute::Stopped).copied().collect());
        if !stopped.is_empty() {
            self.mute.insert(copy, stopped);
        }
        self.handlers_of(copy, on);
        if content != 0 {
            let c = if deep { self.clone_with(content, true, on) } else { self.alloc(Data::Fragment) };
            self.el_mut(copy).unwrap().content = c;
        }
        if deep {
            let mut k = self.n(id).first;
            while k != 0 {
                let c = self.clone_with(k, true, on);
                self.append(copy, c);
                k = self.n(k).next;
            }
        }
        // All of it, also if nothing else is copied.
        if let Some(&how) = self.shades.get(&shadow).filter(|h| **h & shade::CLONABLE != 0) {
            let to = self.attach(copy, how);
            self.new_shades.push(to);
            let mut k = self.n(shadow).first;
            while k != 0 {
                let c = self.clone_with(k, true, on);
                self.append(to, c);
                k = self.n(k).next;
            }
        }
        copy
    }

    /// The attributes such as `onclick` of `n` and of all that is in it that can be code, also in shadow trees and templates.
    pub fn handlers(&self, n: NodeId) -> Vec<(NodeId, &'static str)> {
        let (mut out, mut trees) = (vec![], vec![n]);
        while let Some(root) = trees.pop() {
            let mut n = root;
            while n != 0 {
                self.handlers_of(n, &mut out);
                trees.extend(self.el(n).into_iter().flat_map(|e| [e.shadow, e.content]).filter(|t| *t != 0));
                n = self.next_in(n, root);
            }
        }
        out
    }
    /// Those of `n` itself.
    fn handlers_of(&self, n: NodeId, out: &mut Vec<(NodeId, &'static str)>) {
        // In XML, `only` and `one` are as good as any other name.
        let Some(e) = self.el(n).filter(|e| e.ns != Ns::Other) else { return };
        for k in e.attrs.iter().map(|a| a.0).filter(|k| k.as_str().starts_with("on")) {
            if !self.mute.get(&n).is_some_and(|l| l.iter().any(|m| m.0 == k)) {
                out.push((n, k.as_str()));
            }
        }
    }

    /// Releases a detached subtree back to the arena.
    pub fn free(&mut self, id: NodeId) {
        if matches!(self.n(id).data, Data::Free) || id == self.root {
            return;
        }
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            stack.extend(self.children(i));
            if !self.owners.is_empty() {
                self.owners.remove(&i);
                if self.is_html(i, "form") {
                    self.owners.retain(|_, f| *f != i);
                }
            }
            if let Data::Element(e) = &self.n(i).data {
                stack.extend([e.shadow, e.content].iter().filter(|&&x| x != 0));
            }
            self.odd.remove(&i);
            self.shades.remove(&i);
            self.spaces.remove(&i);
            // The next one with this number must not be trusted for it.
            self.nonces.remove(&i);
            self.barred.remove(&i);
            self.twice.remove(&i);
            self.mute.remove(&i);
            self.docs.remove(&i);
            self.homes.remove(&i);
            self.swayed.remove(&i);
            let n = &mut self.nodes[i as usize];
            *n = Node { parent: 0, first: 0, last: 0, prev: 0, next: 0, data: Data::Free, dirty: 0, lay: 0 };
            self.free.push(i);
        }
    }

    /// The form that a control belongs to.
    pub fn form_of(&self, n: NodeId) -> NodeId {
        if let Some(id) = self.attr(n, "form") {
            return Some(self.by_id(id)).filter(|&f| self.is_html(f, "form")).unwrap_or(0);
        }
        if let Some(&f) = self.owners.get(&n).filter(|&&f| self.root_of(f, false) == self.root_of(n, false)) {
            return f;
        }
        let mut p = n;
        while p != 0 && !self.is_html(p, "form") {
            p = self.n(p).parent;
        }
        p
    }

    pub fn body(&self) -> NodeId {
        let html = self.html();
        self.children(html).find(|&c| self.is_html(c, "body") || self.is_html(c, "frameset")).unwrap_or(0)
    }
    pub fn html(&self) -> NodeId {
        self.children(self.root).find(|&c| self.el(c).is_some()).unwrap_or(0)
    }

    /// Parent in the flat tree used by layout, events and inheritance.
    pub fn flat_parent(&self, id: NodeId) -> NodeId {
        let p = self.n(id).parent;
        if p == 0 {
            return if let Data::Shadow { host } = self.n(id).data { host } else { 0 };
        }
        if let Data::Shadow { host } = self.n(p).data {
            return host;
        }
        if let Some(e) = self.el(p) {
            if e.shadow != 0 {
                let s = self.slot_for(e.shadow, id);
                return if s != 0 { s } else { p };
            }
        }
        p
    }

    /// Whether `id` is among the children that its flat parent shows.
    pub fn in_flat(&self, id: NodeId) -> bool {
        let p = self.flat_parent(id);
        if self.n(id).parent != p {
            return true;
        }
        self.el(p).is_none_or(|e| e.shadow == 0) && (!self.is_html(p, "slot") || self.assigned(p).is_empty())
    }

    fn slot_for(&self, shadow: NodeId, child: NodeId) -> NodeId {
        let want = self.attr(child, "slot").unwrap_or("");
        let mut c = self.next_in(shadow, shadow);
        while c != 0 {
            if self.is_html(c, "slot") && self.attr(c, "name").unwrap_or("") == want {
                return c;
            }
            c = self.next_in(c, shadow);
        }
        0
    }

    pub fn assigned(&self, slot: NodeId) -> Vec<NodeId> {
        let r = self.root_of(slot, false);
        let Data::Shadow { host } = self.n(r).data else { return vec![] };
        let name = self.attr(slot, "name").unwrap_or("");
        self.children(host)
            .filter(|&c| match &self.n(c).data {
                Data::Element(_) => self.attr(c, "slot").unwrap_or("") == name,
                Data::Text(_) => name.is_empty(),
                _ => false,
            })
            .collect()
    }

    /// Children as rendered: shadow content instead of light children, slots filled.
    pub fn flat_children(&self, id: NodeId) -> Vec<NodeId> {
        if let Some(e) = self.el(id) {
            if e.shadow != 0 {
                return self.children(e.shadow).collect();
            }
            if e.tag.as_str() == "slot" {
                let a = self.assigned(id);
                if !a.is_empty() {
                    return a;
                }
            }
        }
        self.children(id).collect()
    }
}

pub struct Children<'a> {
    dom: &'a Dom,
    cur: NodeId,
}
impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        if self.cur == 0 {
            return None;
        }
        let id = self.cur;
        self.cur = self.dom.n(id).next;
        Some(id)
    }
}

/// How a shadow tree is.
pub mod shade {
    pub const CLOSED: u8 = 1;
    pub const FOCUS: u8 = 2;
    pub const CLONABLE: u8 = 4;
    pub const SERIAL: u8 = 8;
    /// It is from the text of the page, and no script has asked for it yet.
    pub const DECLARED: u8 = 16;
}
pub const HTML: &str = "http://www.w3.org/1999/xhtml";
pub const SVG: &str = "http://www.w3.org/2000/svg";
pub const MATHML: &str = "http://www.w3.org/1998/Math/MathML";
pub const XLINK: &str = "http://www.w3.org/1999/xlink";
pub const XML: &str = "http://www.w3.org/XML/1998/namespace";
pub const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
/// Name, public and system identifier of a doctype.
pub fn doctype(s: &str) -> [&str; 3] {
    let mut l = s.split('\0');
    [(); 3].map(|_| l.next().unwrap_or(""))
}
/// A name without its prefix.
fn bare(k: &str) -> &str {
    k.split_once(':').map_or(k, |k| k.1)
}

pub const VOID: &[&str] = &["area", "base", "basefont", "bgsound", "br", "col", "embed", "frame", "hr", "img", "input", "keygen", "link", "meta", "param", "source", "track", "wbr"];

pub fn escape(s: &str, attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '"' if attr => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

impl Dom {
    /// As XML, with the namespaces said where they change. `around` is the one outside.
    pub fn xml(&self, id: NodeId, around: Option<&str>, out: &mut String) {
        let text = |s: &str, attr: bool, out: &mut String| {
            for c in s.chars() {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '"' if attr => out.push_str("&quot;"),
                    '\n' if attr => out.push_str("&#xA;"),
                    '\t' if attr => out.push_str("&#x9;"),
                    '\r' => out.push_str("&#xD;"),
                    c => out.push(c),
                }
            }
        };
        let n = self.n(id);
        let Data::Element(e) = &n.data else {
            return match (&n.data, self.odd.get(&id)) {
                (Data::Text(s), Some(Odd::Cdata)) => *out += &format!("<![CDATA[{s}]]>"),
                (Data::Comment(s), Some(Odd::Pi(t))) => *out += &format!("<?{t} {s}?>"),
                (Data::Text(s), _) => text(s, false, out),
                (Data::Comment(s), _) => *out += &format!("<!--{s}-->"),
                (Data::Doctype(s), _) => {
                    let [name, public, system] = doctype(s);
                    *out += &format!("<!DOCTYPE {name}");
                    match (public, system) {
                        ("", "") => {}
                        ("", s) => *out += &format!(" SYSTEM \"{s}\""),
                        (p, "") => *out += &format!(" PUBLIC \"{p}\""),
                        (p, s) => *out += &format!(" PUBLIC \"{p}\" \"{s}\""),
                    }
                    *out += ">";
                }
                _ => self.children(id).for_each(|c| self.xml(c, None, out)),
            };
        };
        let (tag, space, prefix) = (&*self.full_name(id), self.space(id), self.prefix(id));
        *out += "<";
        *out += tag;
        let has = |k: &str| e.attrs.iter().any(|a| a.0.as_str() == k);
        let mut inside = around;
        if prefix.is_empty() {
            if around != Some(space) && !has("xmlns") && (around.is_some() || !space.is_empty()) {
                *out += " xmlns=\"";
                text(space, true, out);
                *out += "\"";
            }
            inside = Some(space);
        } else {
            // Said by this element or one around it.
            let (k, mut c) = (format!("xmlns:{prefix}"), id);
            while c != 0 && self.attr(c, &k) != Some(space) {
                c = self.n(c).parent;
            }
            if c == 0 {
                *out += &format!(" {k}=\"");
                text(space, true, out);
                *out += "\"";
            }
            if has("xmlns") {
                inside = self.attr(id, "xmlns");
            }
        }
        let mut c = id;
        let mut link = e.attrs.iter().any(|a| a.0.as_str().starts_with("xlink:"));
        while link && c != 0 {
            link = self.attr(c, "xmlns:xlink").is_none();
            c = self.n(c).parent;
        }
        if link {
            *out += " xmlns:xlink=\"http://www.w3.org/1999/xlink\"";
        }
        for (k, v) in &e.attrs {
            *out += &format!(" {}=\"", k.as_str());
            text(v, true, out);
            *out += "\"";
        }
        let from = if e.content != 0 { e.content } else { id };
        if self.n(from).first == 0 && (e.ns != Ns::Html || VOID.contains(&tag)) {
            return *out += if e.ns == Ns::Html { " />" } else { "/>" };
        }
        *out += ">";
        self.children(from).for_each(|c| self.xml(c, inside, out));
        *out += &format!("</{tag}>");
    }
    pub fn serialize(&self, id: NodeId, outer: bool, out: &mut String) {
        let n = self.n(id);
        if outer {
            match &n.data {
                Data::Text(s) => {
                    let raw = self.el(n.parent).is_some_and(|e| e.ns == Ns::Html && matches!(e.tag.as_str(), "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" | "noscript"));
                    if raw {
                        out.push_str(s)
                    } else {
                        escape(s, false, out)
                    }
                }
                Data::Comment(s) => match self.odd.get(&id) {
                    Some(Odd::Pi(t)) => *out += &format!("<?{t} {s}>"),
                    _ => *out += &format!("<!--{s}-->"),
                },
                Data::Doctype(s) => *out += &format!("<!DOCTYPE {}>", doctype(s)[0]),
                Data::Element(e) => {
                    out.push('<');
                    let tag = if e.ns == Ns::Other { self.full_name(id) } else { e.tag.as_str().into() };
                    out.push_str(&tag);
                    for (k, v) in &e.attrs {
                        *out += &format!(" {}=\"", k.as_str());
                        escape(v, true, out);
                        out.push('"');
                    }
                    out.push('>');
                    if e.ns == Ns::Html && VOID.contains(&e.tag.as_str()) {
                        return;
                    }
                    self.serialize(id, false, out);
                    *out += &format!("</{tag}>");
                }
                _ => self.serialize(id, false, out),
            }
            return;
        }
        let from = match &n.data {
            Data::Element(e) if e.content != 0 => e.content,
            _ => id,
        };
        for c in self.children(from) {
            self.serialize(c, true, out);
        }
    }
}
