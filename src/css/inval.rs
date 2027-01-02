//! Works out which elements need new styles after a change to the document.
//!
//! Every selector is broken into the places where a class, attribute, state or tree
//! position is mentioned. Each place knows whom a change can affect: the element itself,
//! its descendants, its following siblings, or (`:has()`) its ancestors.
use super::select::{has_name, Buckets, Comb, Ctx, Selector, Sels, Simple, State};
use crate::dom::{Atom, Data, Dom, NodeId, BUILD, KIDS};
use crate::util::{HashMap, HashSet};
use std::rc::Rc;

pub const SELF: u8 = 1;
pub const DEEP: u8 = 2;
pub const SIB: u8 = 4;
pub const SIB_DEEP: u8 = 8;
pub const HAS: u8 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Name {
    Class(Atom),
    Id(Atom),
    Attr(Atom),
}
/// `rest` is the remainder of the compound; if it cannot match, neither can the selector.
struct Entry {
    mask: u8,
    rest: Box<[Simple]>,
    /// Which descendants `DEEP` is about, as an index into `Inval::ends`, or `ALL`.
    end: u32,
}
const ALL: u32 = u32::MAX;
/// Entries filed under what the rest of their compound asks for: large sites have thousands,
/// and hardly any is about a given element.
#[derive(Default)]
struct Filed {
    list: Vec<Entry>,
    by: Buckets<u32>,
}
impl Filed {
    fn push(&mut self, e: Entry) {
        self.by.add(&e.rest, self.list.len() as u32);
        self.list.push(e);
    }
    fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}
struct HasEntry {
    at: Entry,
    test: Simple,
    subjects: Vec<Box<[Simple]>>,
    /// Siblings after the element count.
    sib: bool,
    /// Something has to come right after something else.
    next: bool,
}
#[derive(Default)]
pub struct Inval {
    names: HashMap<Name, Vec<Entry>>,
    /// Names that say something about the element itself.
    own: HashSet<Name>,
    /// Last compounds of selectors, which tell whom a rule is for.
    ends: Vec<(Sels, u32)>,
    states: Vec<(State, Filed)>,
    /// `:first-child`, `:last-child`.
    edge: Filed,
    nth: Filed,
    empty: Filed,
    /// Compounds left of `+` and of `~`.
    next: Filed,
    later: Filed,
    has: Vec<HasEntry>,
}

fn could(rest: &[Simple], d: &Dom, n: NodeId) -> bool {
    rest.iter().all(|s| match s {
        Simple::Tag(_) | Simple::Space(_) | Simple::Id(_) | Simple::Class(_) | Simple::Attr(..) => s.matches(d, n, Ctx::default()),
        Simple::Is(l) | Simple::Where(l) => l.iter().any(|s| could(s.last(), d, n)),
        _ => true,
    })
}

/// Whom a change affects.
#[derive(Default)]
pub struct Hit {
    mask: u8,
    /// Descendants described by those `Inval::ends`.
    ends: Vec<u32>,
}
impl Hit {
    fn add(&mut self, e: &Entry) {
        if e.mask & DEEP == 0 || e.end == ALL {
            self.mask |= e.mask;
        } else {
            self.mask |= e.mask & !DEEP;
            if !self.ends.contains(&e.end) {
                self.ends.push(e.end);
            }
        }
    }
    fn total(&mut self, l: &[Entry], d: &Dom, n: NodeId) {
        for e in l {
            if e.mask & !self.mask != 0 && could(&e.rest, d, n) {
                self.add(e);
            }
        }
    }
    /// Everything in `l` that `n` can be about.
    fn all(&mut self, l: &Filed, d: &Dom, n: NodeId) {
        let Some(x) = d.el(n) else { return };
        l.by.any(x, |i| {
            let e = &l.list[i as usize];
            if e.mask & !self.mask != 0 && could(&e.rest, d, n) {
                self.add(e);
            }
            false
        });
    }
    fn bits(mask: u8) -> Hit {
        Hit { mask, ends: vec![] }
    }
}

impl Inval {
    pub fn add(&mut self, l: &Sels, i: u32) {
        let s = &l[i as usize];
        fn crosses(s: &Selector) -> bool {
            s.parts().any(|(comp, c)| {
                c == Comb::Part
                    || comp.iter().any(|x| match x {
                        Simple::Host(_) | Simple::Slotted(_) => true,
                        Simple::Is(l) | Simple::Where(l) | Simple::Not(l) => l.iter().any(crosses),
                        _ => false,
                    })
            })
        }
        let first = s.last();
        let nested = first.iter().any(|x| matches!(x, Simple::Is(_) | Simple::Where(_) | Simple::Not(_)) || matches!(x, Simple::Nth(t) if t.of.is_some()));
        let mut end = ALL;
        // Rules that reach into another tree are for elements that a walk down does not meet.
        if (!s.single() || nested) && has_name(first) && !crosses(s) {
            end = self.ends.len() as u32;
            self.ends.push((l.clone(), i));
        }
        self.scan(s, SELF, &[], false, end);
    }

    /// Selectors that decide which rules are for an element and everything in it.
    pub fn around(&mut self, l: &Sels) {
        for s in l.iter() {
            self.scan(s, SELF, &[], false, ALL);
            self.scan(s, DEEP, &[], false, ALL);
        }
    }

    fn scan(&mut self, s: &Selector, base: u8, outer: &[Simple], in_has: bool, end: u32) {
        let sibling = |c: &Comb| matches!(c, Comb::Next | Comb::Later);
        let parts: Vec<_> = s.parts().collect();
        for (k, &(comp, _)) in parts.iter().enumerate() {
            let mask = if in_has {
                HAS
            } else if k == 0 {
                base
            } else if sibling(&parts[k - 1].1) {
                if base != SELF || parts[..k - 1].iter().any(|p| !sibling(&p.1)) { SIB_DEEP } else { SIB }
            } else {
                DEEP
            };
            if k > 0 && mask & (SIB | SIB_DEEP) != 0 {
                let l = if parts[k - 1].1 == Comb::Next { &mut self.next } else { &mut self.later };
                l.push(Entry { mask, rest: comp.into(), end });
            }
            for (i, x) in comp.iter().enumerate() {
                let entry = || {
                    let outer = if k == 0 { outer } else { &[] };
                    let rest = comp.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, s)| s).chain(outer).cloned().collect();
                    Entry { mask, rest, end }
                };
                let name = match x {
                    Simple::Class(a) => Some(Name::Class(*a)),
                    Simple::Id(a) => Some(Name::Id(*a)),
                    Simple::Attr(a, ..) => Some(Name::Attr(*a)),
                    _ => None,
                };
                if let Some(k) = name {
                    // Most entries are of this kind; one more element to look at is cheaper.
                    if mask == SELF {
                        self.own.insert(k);
                    } else {
                        self.names.entry(k).or_insert_with(|| Vec::with_capacity(1)).push(entry());
                    }
                    continue;
                }
                match x {
                    Simple::State(State::Empty) => self.empty.push(entry()),
                    Simple::State(s) => match self.states.iter_mut().find(|x| x.0 == *s) {
                        Some(x) => x.1.push(entry()),
                        None => {
                            let mut l = Filed::default();
                            l.push(entry());
                            self.states.push((*s, l));
                        }
                    },
                    Simple::Nth(t) if t.is_edge() => self.edge.push(entry()),
                    Simple::Nth(t) => {
                        self.nth.push(entry());
                        for s in t.of.iter().flat_map(|l| l.iter()) {
                            self.scan(s, mask | SIB_DEEP, &[], in_has, end);
                        }
                    }
                    Simple::Slotted(l) => l.iter().for_each(|s| self.scan(s, mask, &[], in_has, end)),
                    Simple::Is(l) | Simple::Where(l) | Simple::Not(l) | Simple::Host(Some(l)) => {
                        let e = entry();
                        for s in l.iter() {
                            self.scan(s, mask, &e.rest, in_has, end);
                        }
                    }
                    Simple::Has(l) => {
                        self.has.push(HasEntry { at: entry(), test: x.clone(), subjects: l.iter().map(|(_, s)| s.last().into()).collect(), sib: l.iter().any(|(c, _)| sibling(c)), next: l.iter().any(|(c, s)| *c == Comb::Next || s.parts().any(|p| p.1 == Comb::Next)) });
                        for (_, s) in l.iter() {
                            self.scan(s, HAS, &[], true, ALL);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn end(&self, e: u32) -> &[Simple] {
        let (l, i) = &self.ends[e as usize];
        l[*i as usize].last()
    }
    fn name(&self, d: &Dom, n: NodeId, k: Name, h: &mut Hit) {
        if self.own.contains(&k) {
            h.mask |= SELF;
        }
        if let Some(l) = self.names.get(&k) {
            h.total(l, d, n);
        }
    }
    fn states(&self, d: &Dom, n: NodeId, want: impl Fn(State) -> bool, h: &mut Hit) {
        self.states.iter().filter(|x| want(x.0)).for_each(|x| h.all(&x.1, d, n));
    }
}

/// States that follow the pointer or focus; they have their own notifications.
fn moving(s: State) -> bool {
    matches!(s, State::Hover | State::Active | State::Focus | State::FocusVisible | State::FocusWithin)
}

impl Dom {
    pub(super) fn flag(&mut self, id: NodeId, bits: u8) {
        let f = &mut self.nodes[id as usize].dirty;
        if *f == 0 {
            self.dirty.push(id);
        }
        *f |= bits | SELF;
    }

    /// The rules or the state of `id` changed in some other way.
    pub fn restyle(&mut self, id: NodeId) {
        self.flag(id, 0);
    }

    /// Everything inside `id` may look different, for example because a container was resized.
    pub fn restyle_below(&mut self, id: NodeId) {
        self.flag(id, DEEP);
    }

    /// Marks whatever a change of `id` can affect.
    fn mark(&mut self, id: NodeId, h: Hit) {
        let mask = h.mask;
        if mask == 0 && h.ends.is_empty() || self.full_restyle || !self.connected(id) {
            return;
        }
        if !h.ends.is_empty() && mask & DEEP == 0 {
            self.flag(id, 0);
            self.deep.extend(h.ends.iter().map(|&e| (id, e)));
        }
        if mask & (SELF | DEEP) != 0 {
            self.flag(id, mask & DEEP);
        }
        if mask & (SIB | SIB_DEEP) != 0 {
            let next = self.n(id).next;
            self.mark_from(next, mask);
        }
        if mask & HAS != 0 {
            self.mark_has(id, 0, self.n(id).parent, false);
        }
    }
    fn mark_from(&mut self, mut n: NodeId, mask: u8) {
        while n != 0 {
            if self.el(n).is_some() {
                self.flag(n, if mask & SIB_DEEP != 0 { DEEP } else { 0 });
            }
            n = self.n(n).next;
        }
    }
    /// Notes `:has()` anchors around `id`. With `new`, only those the subtree of `new` could satisfy.
    /// `row` is where siblings may have been affected; `between` tells that `new` has some on both sides.
    fn mark_has(&mut self, id: NodeId, new: NodeId, row: NodeId, between: bool) {
        let inv = self.inval.clone();
        let inside = |n: NodeId| n != 0 && (new == 0 || self.contains(new, n));
        let (hover, active, focus) = (self.hover.iter().any(|&n| inside(n)), self.active.iter().any(|&n| inside(n)), inside(self.focus));
        // What comes or goes is rarely under the pointer or has the focus.
        let still = |s: &Simple| match s {
            Simple::State(State::Hover) => !hover,
            Simple::State(State::Active) => !active,
            Simple::State(State::Focus | State::FocusVisible | State::FocusWithin) => !focus,
            _ => false,
        };
        let live: Vec<(usize, &HasEntry)> = inv
            .has
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if between && e.next {
                    return true;
                }
                let mut c = new;
                for _ in 0..400 {
                    if c == 0 {
                        return new == 0;
                    }
                    if self.el(c).is_some() && e.subjects.iter().any(|s| !s.iter().any(still) && could(s, self, c)) {
                        return true;
                    }
                    c = self.next_in(c, new);
                }
                true
            })
            .collect();
        if live.is_empty() {
            return;
        }
        let rows: Vec<usize> = live.iter().filter(|e| e.1.sib).map(|e| e.0).collect();
        self.has_rows.extend(rows.iter().map(|&i| (row, i)));
        let mut p = id;
        while p != 0 {
            if self.el(p).is_some() {
                for (i, e) in &live {
                    if could(&e.at.rest, self, p) {
                        self.has_checks.insert((p, *i));
                    }
                }
            }
            let up = self.n(p).parent;
            self.has_rows.extend(rows.iter().map(|&i| (up, i)));
            p = self.flat_parent(p);
        }
    }

    /// Compares the `:has()` selectors that changes may have affected with what they gave
    /// before, and marks the elements for which one came out differently.
    fn settle_has(&mut self) {
        let inv = self.inval.clone();
        for (row, i) in std::mem::take(&mut self.has_rows) {
            let Some(e) = inv.has.get(i) else { continue };
            let mut x = self.n(row).first;
            while x != 0 {
                if self.el(x).is_some() && could(&e.at.rest, self, x) {
                    self.has_checks.insert((x, i));
                }
                x = self.n(x).next;
            }
        }
        for (x, i) in std::mem::take(&mut self.has_checks) {
            let Some(e) = inv.has.get(i).filter(|_| self.connected(x)) else { continue };
            let now = e.test.matches(self, x, Ctx::default());
            let seen = self.has_seen.entry(x).or_default();
            match seen.iter_mut().find(|s| s.0 == i) {
                Some(s) if s.1 == now => continue,
                Some(s) => s.1 = now,
                None => seen.push((i, now)),
            }
            let mut h = Hit::default();
            h.add(&e.at);
            h.mask &= !HAS;
            self.mark(x, h);
        }
    }

    /// Marks an element for restyling after a change of its form or link state.
    pub fn touch(&mut self, id: NodeId) {
        if self.full_restyle || self.el(id).is_none() {
            return;
        }
        let inv = self.inval.clone();
        let mut h = Hit::bits(SELF);
        inv.states(self, id, |s| !moving(s), &mut h);
        self.mark(id, h);
        // Forms are as right or wrong as what is in them.
        if matches!(self.tag(id), "input" | "select" | "textarea") && inv.states.iter().any(|x| matches!(x.0, State::Valid | State::Invalid)) {
            let mut p = self.n(id).parent;
            while p != 0 {
                if matches!(self.tag(p), "form" | "fieldset") {
                    self.touch_states(p, &[State::Valid, State::Invalid]);
                }
                p = self.n(p).parent;
            }
        }
    }
    pub fn touch_states(&mut self, id: NodeId, l: &[State]) {
        if self.full_restyle || self.el(id).is_none() {
            return;
        }
        let inv = self.inval.clone();
        let mut h = Hit::default();
        inv.states(self, id, |s| l.contains(&s), &mut h);
        self.mark(id, h);
    }
    /// The focus went to or left `id`.
    pub fn touch_focus(&mut self, id: NodeId) {
        let mut a = id;
        while a != 0 {
            self.touch_states(a, &[State::Focus, State::FocusVisible, State::FocusWithin]);
            a = self.flat_parent(a);
        }
    }
    /// Notes a custom element name, for `:defined`.
    pub fn define(&mut self, name: Atom) {
        self.defined.push(name);
        if self.inval.states.iter().any(|x| x.0 == State::Defined) {
            let l: Vec<_> = (1..self.nodes.len() as NodeId).filter(|&n| self.el(n).is_some_and(|e| e.tag == name)).collect();
            l.into_iter().for_each(|n| self.touch(n));
        }
    }

    /// Classes `a` were replaced by the element's current ones.
    pub(crate) fn class_changed(&mut self, id: NodeId, a: &Rc<[Atom]>) {
        if self.full_restyle || !self.connected(id) {
            return;
        }
        let inv = self.inval.clone();
        let Some(b) = self.el(id).map(|e| e.classes.clone()) else { return };
        // The element is checked in its new state; classes that left with others are treated as matching.
        let mut h = Hit::default();
        inv.name(self, id, Name::Attr(Atom::new("class")), &mut h);
        for c in b.iter().filter(|c| !a.contains(c)) {
            inv.name(self, id, Name::Class(*c), &mut h);
        }
        let gone: Vec<Atom> = a.iter().filter(|c| !b.contains(c)).copied().collect();
        if !gone.is_empty() {
            let new = std::mem::replace(&mut self.el_mut(id).unwrap().classes, a.clone());
            for c in gone {
                inv.name(self, id, Name::Class(c), &mut h);
            }
            self.el_mut(id).unwrap().classes = new;
        }
        self.mark(id, h);
    }
    pub(crate) fn id_changed(&mut self, id: NodeId, old: Option<Atom>) {
        let inv = self.inval.clone();
        let new = self.el(id).and_then(|e| e.id);
        let mut h = Hit::default();
        inv.name(self, id, Name::Attr(Atom::new("id")), &mut h);
        for k in [old, new].into_iter().flatten().map(Name::Id) {
            if inv.own.contains(&k) {
                h.mask |= SELF;
            }
            inv.names.get(&k).into_iter().flatten().for_each(|e| h.add(e));
        }
        self.mark(id, h);
    }
    pub(crate) fn attr_changed(&mut self, id: NodeId, name: Atom) {
        if self.full_restyle || !self.connected(id) {
            return;
        }
        let inv = self.inval.clone();
        let mut h = Hit::default();
        inv.name(self, id, Name::Attr(name), &mut h);
        let m = &mut h.mask;
        let k = name.as_str();
        match k {
            "lang" | "dir" => *m |= SELF | DEEP,
            "disabled" | "checked" | "required" | "readonly" | "placeholder" | "open" | "href" | "value" | "type" | "min" | "max" | "pattern" | "selected" | "multiple" => {
                self.touch(id);
                if matches!(self.tag(id), "fieldset" | "optgroup" | "details" | "select") {
                    *m |= SELF | DEEP;
                }
            }
            "slot" | "part" | "exportparts" => *m |= SELF | DEEP,
            "size" if self.tag(id) == "select" => *m |= SELF | DEEP,
            _ if k.starts_with("data-") || k.starts_with("aria-") => {}
            // Presentational attributes; those of tables also apply to cells.
            _ => *m |= if self.tag(id) == "table" && k != "style" { SELF | DEEP } else { SELF },
        }
        self.mark(id, h);
    }

    /// `id` was inserted into or removed from `parent`, between `prev` and `next`.
    pub(crate) fn kids_changed(&mut self, parent: NodeId, id: NodeId, prev: NodeId, next: NodeId) {
        if matches!(self.n(id).data, Data::Element(_) | Data::Text(_)) {
            self.nodes[id as usize].lay |= BUILD;
            self.lay(parent, KIDS);
        }
        if self.full_restyle || !self.connected(parent) {
            return;
        }
        self.text_turned(parent);
        if let Data::Shadow { host } = self.n(self.root_of(parent, false)).data {
            let mut n = id;
            while n != 0 && !self.is_html(n, "slot") {
                n = self.next_in(n, id);
            }
            if n != 0 {
                // The children of the host show up elsewhere.
                self.restyle_below(host);
                self.lay(host, KIDS);
            }
        }
        let inv = self.inval.clone();
        if self.el(parent).is_some() && !inv.empty.is_empty() {
            let mut h = Hit::default();
            h.all(&inv.empty, self, parent);
            self.mark(parent, h);
        }
        let own = matches!(self.n(id).data, Data::Element(_));
        let ends = self.quirks && matches!(self.tag(parent), "body" | "td" | "th");
        if !own && !ends {
            return;
        }
        let (mut p, mut n) = (prev, next);
        while p != 0 && self.el(p).is_none() {
            p = self.n(p).prev;
        }
        while n != 0 && self.el(n).is_none() {
            n = self.n(n).next;
        }
        if ends {
            [p, n].into_iter().filter(|x| *x != 0).for_each(|x| self.flag(x, 0));
        }
        if !own {
            return;
        }
        if !inv.edge.is_empty() {
            for x in [p, n] {
                if x != 0 {
                    let mut h = Hit::default();
                    h.all(&inv.edge, self, x);
                    self.mark(x, h);
                }
            }
        }
        if !inv.nth.is_empty() && self.dirty_kids.last() != Some(&parent) {
            self.dirty_kids.push(parent);
        }
        if n != 0 {
            let mut h = Hit::default();
            h.all(&inv.later, self, id);
            h.all(&inv.next, self, id);
            h.all(&inv.next, self, p);
            if h.mask != 0 {
                self.mark_from(n, h.mask);
            }
        }
        if !inv.has.is_empty() {
            self.mark_has(if self.n(id).parent != 0 { id } else { parent }, id, parent, p != 0 && n != 0);
        }
    }
    /// In quirks mode the first and the last in a cell have other margins, which goes by whether there is text beside
    /// them or in them, see `presentational`. The text in `id` is another.
    pub(crate) fn ends_turned(&mut self, id: NodeId) {
        let p = if self.el(id).is_some() { id } else { self.n(id).parent };
        let of = |n: NodeId| matches!(self.tag(n), "body" | "td" | "th");
        let mut hit = vec![];
        if of(p) && p != id {
            let (mut a, mut b) = (self.n(id).prev, self.n(id).next);
            while a != 0 && self.el(a).is_none() {
                a = self.n(a).prev;
            }
            while b != 0 && self.el(b).is_none() {
                b = self.n(b).next;
            }
            hit.extend([a, b]);
        } else if p != 0 && of(self.n(p).parent) {
            hit.push(p);
        }
        hit.into_iter().filter(|x| *x != 0).for_each(|x| self.flag(x, 0));
    }
    /// Applies `:nth-*` changes collected since the last restyle.
    fn settle_kids(&mut self) {
        let inv = self.inval.clone();
        for k in std::mem::take(&mut self.dirty_kids) {
            if matches!(self.n(k).data, Data::Free) || self.full_restyle {
                continue;
            }
            let kids: Vec<_> = self.children(k).filter(|&c| self.el(c).is_some()).collect();
            // What one child does to those after it, and to elements around them, is done once.
            let (mut after, mut has) = (0, false);
            for &c in &kids {
                if after != 0 {
                    self.flag(c, if after & SIB_DEEP != 0 { DEEP } else { 0 });
                }
                let mut h = Hit::default();
                h.all(&inv.nth, self, c);
                after |= h.mask & (SIB | SIB_DEEP);
                has |= h.mask & HAS != 0;
                h.mask &= SELF | DEEP;
                self.mark(c, h);
            }
            if has && self.connected(k) {
                self.mark_has(k, 0, k, false);
            }
        }
    }
    /// Marks the descendants that collected changes are about.
    fn settle_deep(&mut self) {
        let mut l: Vec<(NodeId, u32)> = std::mem::take(&mut self.deep).into_iter().collect();
        if self.full_restyle {
            return;
        }
        l.sort_unstable();
        let inv = self.inval.clone();
        for g in l.chunk_by(|a, b| a.0 == b.0) {
            let top = g[0].0;
            if self.nodes[top as usize].dirty & DEEP != 0 || !self.connected(top) {
                continue;
            }
            let mut ends = Buckets::default();
            g.iter().for_each(|&(_, e)| ends.add(inv.end(e), e));
            let mut n = self.next_in(top, top);
            while n != 0 {
                if self.el(n).is_some_and(|x| ends.any(x, |e| could(inv.end(e), self, n))) {
                    self.flag(n, 0);
                }
                n = self.next_in(n, top);
            }
        }
    }
    /// Turns everything collected so far into marks on elements.
    pub(super) fn settle(&mut self) {
        self.settle_kids();
        if self.full_restyle {
            self.has_seen.clear();
            self.has_checks.clear();
            self.has_rows.clear();
        }
        self.settle_has();
        self.settle_deep();
    }
}
