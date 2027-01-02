//! Boxes that go by where another one is: which one that is, the place beside it, and the next one to try where that
//! does not fit. When something scrolls they are not laid out again, but shifted along with their anchor.
use super::*;
use crate::css::anchor::{self, Flip, Name, Order, Place, Scope, To, What};
use pos::Frame;

/// An element, or something before or after it. Unlike its box it stays the same when that is made again.
type Who = (NodeId, Option<Pseudo>);
/// How far what is around an anchor was scrolled when the box got its place.
type Seen = Vec<(Who, (f32, f32))>;
type Scroll<'a> = &'a dyn Fn(BoxId) -> (f32, f32);

/// What is closer than this fits.
const SLACK: f32 = 0.02;
/// How many anchors are looked at in one go. After that nobody finds another one.
const STEPS: u32 = 2_000_000;

/// How a box came to its place.
#[derive(Clone, Debug)]
pub struct Held {
    b: BoxId,
    /// The style as it is on the page, and with lengths instead of anchors. That one is on the box.
    own: Rc<Style>,
    pub used: Rc<Style>,
    /// The style of the place that it has, if that is not its own one.
    pub shown: Option<Rc<Style>>,
    /// Which place it is, 0 for that of its own style.
    pub spot: usize,
    /// Its own anchor, or 0, and the box that both are in.
    to: BoxId,
    stop: BoxId,
    seen: Seen,
    /// The place that was there when something was shown last.
    kept: (usize, Option<Seen>),
    sure: bool,
    /// Whether it moves with its anchor to the left and right, and up and down.
    follows: [bool; 2],
    /// How far it can go up, right, down and left before it does not fit any more.
    room: [f32; 4],
    fits: bool,
    /// It asks for an anchor that is not there.
    lost: bool,
    pub inset: [f32; 4],
    shift: (f32, f32),
}

/// What is known of the tree while boxes are placed.
pub(super) struct Marks {
    /// The order of boxes in the tree. What is above everything comes last, as it was opened.
    no: Vec<(u32, u32)>,
    done: Vec<bool>,
    /// Boxes with a name in the order of the tree, by that, the tree that it is from, and where it is known.
    names: HashMap<(Atom, NodeId, Who), Vec<BoxId>>,
    steps: u32,
}

/// A place that a box may have, before it is laid out there.
struct Plan {
    spot: usize,
    shown: Option<Rc<Style>>,
    style: Style,
    /// The part of the box around it that it is in.
    frame: Frame,
    by: By,
    to: BoxId,
    seen: Seen,
    follows: [bool; 2],
    /// Sides that move with the anchor.
    tied: [bool; 4],
    lost: bool,
    /// Whether insets count as they are written, across and down, and not as what they came to.
    on: [bool; 2],
}
/// What an anchor changes of how a box is aligned.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct By {
    /// The middle of the anchor, to the right and down.
    pub mid: [Option<f32>; 2],
    /// It may stick out.
    pub loose: [bool; 2],
}

fn who(l: &[LBox], b: BoxId) -> Who {
    (l[b as usize].node, l[b as usize].pseudo)
}
/// Whether the style needs more than what is around the box to find its place.
fn asks(s: &Style) -> bool {
    s.area.is_some() || s.spots.is_some() || !matches!(s.anchor_to, To::Normal | To::None) || [s.align_self, s.justify_self].contains(&Align::AnchorCenter) || Place::asks(s)
}
/// How far `a` is from where it is in the contents of `stop` because of scrolling. `fixed` says that it is about a box that
/// stays while the page scrolls.
fn scrolled(l: &[LBox], a: BoxId, stop: BoxId, fixed: bool, scroll: Scroll, more: Scroll) -> (f32, f32) {
    let (mut o, mut x) = ((0., 0.), a);
    loop {
        let e = &l[x as usize];
        if o != (0., 0.) && e.style.has_transform() && e.kind != Kind::Inline {
            let m = pos::own_matrix(&e.style, e.w, e.h);
            let (from, to) = (m.apply(0., 0.), m.apply(o.0, o.1));
            o = (to.0 - from.0, to.1 - from.1);
        }
        let v = more(x);
        o = (o.0 + v.0, o.1 + v.1);
        if e.cp == stop || e.cp == 0 {
            let still = e.cp == 0 && e.style.position == Position::Fixed;
            if stop == 0 && still != fixed {
                let (v, k) = (scroll(0), if fixed { -1. } else { 1. });
                o = (o.0 + v.0 * k, o.1 + v.1 * k);
            }
            return o;
        }
        let v = scroll(e.cp);
        o = (o.0 - v.0, o.1 - v.1);
        x = e.cp;
    }
}
/// The closest box around `a` in `stop` that scrolls, or else `stop`.
fn scroller(l: &[LBox], a: BoxId, stop: BoxId) -> BoxId {
    let mut x = l[a as usize].cp;
    while x != stop && x != 0 && !l[x as usize].style.scrolls() {
        x = l[x as usize].cp;
    }
    x
}

impl Lx<'_> {
    /// Gives every positioned box its place.
    pub(super) fn place_all(&mut self, pos: &[BoxId]) {
        self.ways.clear();
        if !anchor::USED.get() || !pos.iter().any(|&b| self.by_anchor(b)) {
            self.held.clear();
            return pos.iter().for_each(|&b| self.positioned(b));
        }
        self.turn.clear();
        self.marks = Some(self.mark());
        let no = |l: &Self, b: BoxId| l.marks.as_ref().unwrap().no[b as usize];
        let mut order = pos.to_vec();
        order.sort_by_key(|&b| no(self, b));
        order.iter().for_each(|&b| self.once(b));
        self.marks = None;
        let here: HashSet<Who> = pos.iter().filter(|&&b| self.by_anchor(b)).map(|&b| who(&self.b, b)).collect();
        self.held.retain(|k, _| here.contains(k));
        for h in self.held.values() {
            let mut x = h.to;
            while x != 0 && x != h.stop && self.ways.insert(x) {
                x = self.b[x as usize].cp;
            }
        }
    }
    pub(super) fn by_anchor(&self, b: BoxId) -> bool {
        let x = &self.b[b as usize];
        // What is on the box may have lengths already.
        x.abs && x.node != 0 && (asks(&x.style) || self.held.get(&(x.node, x.pseudo)).is_some_and(|h| Rc::ptr_eq(&h.used, &x.style)))
    }

    /// The style for a box that stays where it is, when its own one is `st` now.
    pub(super) fn stays(&mut self, b: BoxId, st: Rc<Style>) -> Rc<Style> {
        let k = who(&self.b, b);
        let Some(h) = self.held.get_mut(&k).filter(|h| h.b == b && Rc::ptr_eq(&h.used, &self.b[b as usize].style)) else { return st };
        let at = |old: &Rc<Style>| {
            let mut s = (*st).clone();
            Place::of(old).put(&mut s);
            Rc::new(s)
        };
        (h.used, h.shown) = (at(&h.used), h.shown.as_ref().map(at));
        h.own = st;
        h.used.clone()
    }

    fn mark(&self) -> Marks {
        let mut m = Marks { no: vec![(0, 0); self.b.len()], done: vec![false; self.b.len()], names: HashMap::default(), steps: 0 };
        let mut todo = vec![(self.root, 0)];
        let mut n = 0;
        while let Some((b, top)) = todo.pop() {
            let x = &self.b[b as usize];
            let text = matches!(x.kind, Kind::Text(_) | Kind::Br);
            let top = if x.style.top && x.abs {
                top.max(1 + self.d.pop.iter().position(|p| *p == x.node).map_or(0, |i| i as u32))
            } else {
                top
            };
            n += 1;
            m.no[b as usize] = (top, n);
            if let (Some(l), true, false) = (&x.style.anchors, x.node != 0, text) {
                for name in l.iter() {
                    m.names.entry((name.0, name.1, self.home(b, *name))).or_default().push(b);
                }
            }
            todo.extend(x.kids.iter().rev().map(|&k| (k, top)));
        }
        m
    }
    /// The element around `b` that keeps the name to itself.
    fn home(&self, b: BoxId, name: Name) -> Who {
        let has = |s: &Style| match &s.anchor_scope {
            Scope::None => false,
            Scope::All(t) => name.1 == *t,
            Scope::Names(l) => l.contains(&name),
        };
        let x = &self.b[b as usize];
        if x.pseudo.is_some() && has(&x.style) {
            return (x.node, x.pseudo);
        }
        let mut n = x.node;
        while n != 0 {
            if self.style(n).is_some_and(|s| has(s)) {
                return (n, None);
            }
            n = self.d.flat_parent(n);
        }
        (0, None)
    }
    fn once(&mut self, b: BoxId) {
        if let Some(m) = &mut self.marks {
            if std::mem::replace(&mut m.done[b as usize], true) {
                return;
            }
        }
        self.positioned(b);
    }
    /// Gives `b` its place, and all that it is in.
    fn ensure(&mut self, b: BoxId) {
        let mut l = vec![];
        let mut p = b;
        while p != 0 {
            if self.b[p as usize].style.position != Position::Static && self.marks.as_ref().is_some_and(|m| !m.done[p as usize]) {
                l.push(p);
            }
            p = self.b[p as usize].parent;
        }
        l.into_iter().rev().for_each(|p| self.once(p));
    }

    /// Whether `a` has its place before `b` gets one in the box `f` is about.
    fn before(&self, a: BoxId, b: BoxId, f: &Frame, steps: &mut u32) -> bool {
        let Some(m) = &self.marks else { return false };
        let mut x = a;
        loop {
            *steps += 1;
            if x == b || *steps > STEPS {
                return false;
            }
            let e = &self.b[x as usize];
            let cb = if e.abs {
                self.holder(x, &e.style)
            } else if f.cb != f.stop && e.cp == f.stop && self.around(f.cb, x) {
                // An inline box holds what is in it, although it is only a part of the lines of another one.
                f.cb
            } else {
                e.cp
            };
            if cb == f.cb {
                let (i, k) = (m.no[x as usize], m.no[b as usize]);
                return (!e.abs || i < k) && i.0 <= k.0;
            }
            if cb == 0 {
                return false;
            }
            x = cb;
        }
    }
    fn around(&self, outer: BoxId, b: BoxId) -> bool {
        let mut p = self.b[b as usize].parent;
        while p != 0 && p != outer {
            p = self.b[p as usize].parent;
        }
        p == outer
    }
    /// The anchor of that name for `b`: the last one that is there before it.
    fn find(&mut self, b: BoxId, name: Name, f: &Frame) -> Option<BoxId> {
        let key = (name.0, name.1, self.home(b, name));
        let m = self.marks.as_mut()?;
        let (l, mut steps) = (m.names.remove(&key)?, m.steps);
        let found = l.iter().rev().copied().find(|&a| {
            steps < STEPS && a != b && self.before(a, b, f, &mut steps)
        });
        let m = self.marks.as_mut()?;
        m.steps = steps;
        m.names.insert(key, l);
        found
    }
    /// The anchor that `b` has without naming one.
    fn given(&self, b: BoxId, f: &Frame) -> Option<BoxId> {
        let x = &self.b[b as usize];
        let n = if x.pseudo.is_some() { x.node } else { *self.d.opener.get(&x.node)? };
        self.of.get(n as usize).copied().filter(|&a| a != 0 && self.before(a, b, f, &mut 0))
    }

    /// Where an anchor is in the contents of `f.stop`, as if nothing had been scrolled.
    fn spot_of(&self, a: BoxId, f: &Frame) -> Rect {
        let e = &self.b[a as usize];
        let (mut r, mut x) = if let Kind::Inline = e.kind {
            let l = self.b[e.cp as usize].inl.iter().flat_map(|i| &i.lines).flat_map(|l| &l.frags).filter(|f| f.b == a).map(|f| Rect::new(f.x, f.y, f.w, f.h));
            (Layout::union(&l.collect::<Vec<_>>()), e.cp)
        } else {
            let r = match self.cuts.get(&a).filter(|c| !c.parts.is_empty()) {
                Some(c) => Layout::union(&c.parts.iter().map(|p| p.0).collect::<Vec<_>>()),
                None => Rect::new(0., 0., e.w, e.h),
            };
            (r, a)
        };
        while x != f.stop && x != 0 {
            let e = &self.b[x as usize];
            if e.style.has_transform() && e.kind != Kind::Inline {
                r = pos::own_matrix(&e.style, e.w, e.h).map_rect(&r);
            }
            r = r.shift(e.x, e.y);
            x = e.cp;
        }
        if f.cb != f.stop { r.shift(-self.b[f.cb as usize].x, -self.b[f.cb as usize].y) } else { r }
    }
    /// How far what is around `a` is scrolled now.
    fn scrolled(&self, a: BoxId, f: &Frame) -> (f32, f32) {
        let scroll = |b: BoxId| {
            let x = &self.b[b as usize];
            let n = if b == 0 { self.d.html() } else { x.node };
            self.d.el(n).filter(|_| b == 0 || x.style.scrolls() && x.pseudo.is_none()).map_or((0., 0.), |e| e.scroll)
        };
        let more = |b: BoxId| self.held.get(&who(&self.b, b)).filter(|h| h.b == b).map_or((0., 0.), |h| h.shift);
        scrolled(&self.b, a, f.stop, f.fixed, &scroll, &more)
    }

    /// Finds out what the style with one of its places means for the box. `seen` is how far things were scrolled when
    /// it got that place, if it has it already.
    fn plan(&mut self, b: BoxId, own: &Rc<Style>, f: &Frame, spot: usize, seen: Option<&Seen>) -> Plan {
        let mut p = Place::of(own);
        let mut shown = None;
        if let Some(s) = own.spots.as_ref().and_then(|l| l.get(spot.checked_sub(1)?)) {
            if let Some(q) = &s.place {
                p = (**q).clone();
            }
            p.area = s.area.or(p.area);
            s.flips.iter().for_each(|x: &Flip| p.flip(*x, f.rtl));
            let mut s = (**own).clone();
            p.clone().put(&mut s);
            shown = Some(Rc::new(s));
        }
        let to = match p.to {
            To::None => None,
            To::Normal if p.area.is_none() => None,
            To::Normal | To::Auto => self.given(b, f),
            To::Name(n) => self.find(b, n, f),
        };
        let mut frame = *f;
        let mut new: Seen = vec![];
        // Where anchors are that were asked for.
        let mut got: Vec<(Option<Name>, Option<(BoxId, Rect)>)> = vec![];
        let mut look = |l: &mut Self, a: Option<BoxId>| {
            let a = a?;
            l.ensure(a);
            let k = who(&l.b, a);
            let at = seen.and_then(|s| s.iter().find(|s| s.0 == k)).map_or_else(|| l.scrolled(a, f), |s| s.1);
            if !new.iter().any(|s| s.0 == k) {
                new.push((k, at));
            }
            Some((a, l.spot_of(a, f).shift(at.0, at.1)))
        };
        got.push((None, look(self, to)));
        let mine = got[0].1;
        if mine.is_some() {
            if let Some(r) = self.port(f) {
                frame.r = r;
            }
        }
        let tracks = p.area.zip(mine).map(|(a, _)| a.tracks(f.rtl, own.rtl));
        if let (Some((tx, ty)), Some((_, a))) = (tracks, mine) {
            let [x, y, w, h] = frame.r;
            let side = |t: u8, from: f32, to: f32, a: f32, z: f32| {
                let at = [from.min(a), a, z, to.max(z)];
                let (i, k) = (t.trailing_zeros() as usize, 8 - t.leading_zeros() as usize);
                (at[i], at[k] - at[i])
            };
            let ((x, w), (y, h)) = (side(tx, x, x + w, a.x, a.right()), side(ty, y, y + h, a.y, a.bottom()));
            frame.r = [x, y, w, h];
        }
        let port = mine.map(|m| scroller(&self.b, m.0, f.stop));
        let (mut ties, mut missed);
        let from = p;
        let [x, y, w, h] = frame.r;
        let mut p = loop {
            let mut want = None;
            (ties, missed) = ([false; 4], false);
            let mut q = from.clone();
            q.fill(&mut |i, across, ask| {
                let Some(at) = got.iter().find(|g| g.0 == ask.name) else {
                    want = ask.name.or(want);
                    return None;
                };
                let Some((a, r)) = at.1 else {
                    missed |= ask.name.is_none();
                    return None;
                };
                if ask.is_size() {
                    let wide = match ask.what {
                        What::Same => across,
                        What::Width | What::Inline | What::SelfInline => true,
                        _ => false,
                    };
                    return Some(if wide { r.w } else { r.h });
                }
                let (lo, hi) = if across { (r.x, r.right()) } else { (r.y, r.bottom()) };
                let (first, rtl) = (i == 3 || i == 0, |r: bool| r && across);
                let part = |p: f32, r: bool| if r { hi - p * (hi - lo) } else { lo + p * (hi - lo) };
                let at = match ask.what {
                    What::Inside => if first { lo } else { hi },
                    What::Outside => if first { hi } else { lo },
                    What::Left | What::Right if !across => return None,
                    What::Top | What::Bottom if across => return None,
                    What::Left | What::Top => lo,
                    What::Right | What::Bottom => hi,
                    What::Start => part(0., rtl(f.rtl)),
                    What::End => part(1., rtl(f.rtl)),
                    What::SelfStart => part(0., rtl(own.rtl)),
                    What::SelfEnd => part(1., rtl(own.rtl)),
                    What::Part(p) => part(p, rtl(f.rtl)),
                    _ => part(0.5, false),
                };
                let side = *[3usize, 0, 1, 2].iter().find(|s| **s as i32 == i)?;
                ties[side] |= port == Some(scroller(&self.b, a, f.stop));
                Some(match side {
                    3 => at - x,
                    0 => at - y,
                    1 => x + w - at,
                    _ => y + h - at,
                })
            });
            let Some(n) = want.filter(|_| got.len() < 50) else { break q };
            let a = self.find(b, n, f);
            let a = look(self, a);
            got.push((Some(n), a));
        };
        // What is left of an anchor that is not there.
        let mut lost = (missed || p.area.is_some()) && mine.is_none();
        let (mut by, mut on, mut follows) = (By::default(), [false; 2], [false; 2]);
        for across in [true, false] {
            let (a, z) = if across { (3, 1) } else { (0, 2) };
            let t = tracks.map(|t| if across { t.0 } else { t.1 });
            let auto = [a, z].map(|i| p.inset[i].is_auto());
            let i = !across as usize;
            let al = &mut p.align[across as usize];
            if let (Some(t), Align::Normal) = (t, *al) {
                let near = if auto[0] != auto[1] {
                    by.loose[i] = true;
                    Some(auto[1])
                } else {
                    (t != 2 && t != 7).then_some(t & 1 == 0)
                };
                *al = near.map_or(if t == 2 { Align::Center } else { Align::AnchorCenter }, |n| if n { Align::Left } else { Align::Right });
            }
            if *al == Align::AnchorCenter {
                match mine {
                    Some((_, r)) => by.mid[i] = Some(if across { r.x + r.w / 2. } else { r.y + r.h / 2. }),
                    None => {
                        *al = Align::Center;
                        lost = true;
                    }
                }
            }
            on[i] = t.is_some() || by.mid[i].is_some();
            if on[i] {
                [a, z].into_iter().flat_map(|k| [(0, k), (1, k)]).for_each(|(m, k)| {
                    let l = if m == 1 { &mut p.margin[k] } else { &mut p.inset[k] };
                    if l.is_auto() {
                        *l = Len::ZERO;
                    }
                });
            }
            follows[i] = mine.is_some() && (on[i] || ties[a] || ties[z]);
            if let Some(t) = t {
                ties[a] |= t & 1 == 0;
                ties[z] |= t & 4 == 0;
            }
        }
        let mut style = (**own).clone();
        p.put(&mut style);
        Plan { spot, shown, style, frame, by, to: mine.map_or(0, |m| m.0), seen: new, follows, tied: ties, lost, on }
    }
    /// All that one can scroll to in the box around an anchored one, as far as it comes from what is in the flow.
    fn port(&self, f: &Frame) -> Option<[f32; 4]> {
        let e = &self.b[f.cb as usize];
        if f.fixed || f.area || f.cb != 0 && (!e.style.scrolls() || e.kind == Kind::Inline) {
            return None;
        }
        let ([x, y, w, h], [top, right, bottom, left]) = (f.r, self.contents(f.cb));
        let back = if f.cb == 0 { (self.view_rtl, false) } else { pos::runs_back(&e.style) };
        let (x, w) = if back.0 { (x.min(left), x + w - x.min(left)) } else { (x, w.max(right - x)) };
        let (y, h) = if back.1 { (y.min(top), y + h - y.min(top)) } else { (y, h.max(bottom - y)) };
        Some([x, y, w, h])
    }

    /// Lays the box out at a place.
    fn try_out(&mut self, b: BoxId, own: &Rc<Style>, p: Plan) -> Held {
        let x = &self.b[b as usize];
        // The same one is taken again if nothing is different, so that what is known of the box stays.
        let style = if *x.style == p.style { x.style.clone() } else { Rc::new(p.style) };
        if !Rc::ptr_eq(&style, &x.style) {
            if Place::of(&style) != Place::of(&x.style) {
                self.forget(b);
            }
            self.b[b as usize].style = style.clone();
        }
        let f = &p.frame;
        self.put_abs(b, &style, f, &p.by);
        let e = &self.b[b as usize];
        let (mut ex, mut ey) = (e.x, e.y);
        if f.cb != f.stop {
            (ex, ey) = (ex - self.b[f.cb as usize].x, ey - self.b[f.cb as usize].y);
        }
        let [x, y, w, h] = f.r;
        let outer = [ey - e.m[0], ex + e.w + e.m[1], ey + e.h + e.m[2], ex - e.m[3]];
        let ins: [f32; 4] = std::array::from_fn(|i| style.inset[i].resolve(Some(if i % 2 == 1 { w } else { h })).unwrap_or(0.));
        // The edges of what is left of the box around it.
        let edge = [y + ins[0], x + w - ins[1], y + h - ins[2], x + ins[3]];
        let way = |i: usize| if i == 0 || i == 3 { outer[i] - edge[i] } else { edge[i] - outer[i] };
        let room = std::array::from_fn(|i| if p.tied[i] { f32::INFINITY } else { way(i) });
        let inset = std::array::from_fn(|i| if p.on[i % 2 ^ 1] || !style.inset[i].is_auto() { ins[i] } else { [outer[0] - y, x + w - outer[1], y + h - outer[2], outer[3] - x][i] });
        let open = edge[1] - edge[3] >= -SLACK && edge[2] - edge[0] >= -SLACK;
        let mut h = Held { b, own: own.clone(), used: style, shown: p.shown, spot: p.spot, to: p.to, stop: f.stop, seen: p.seen, kept: (0, None), sure: false, follows: p.follows, room, fits: false, lost: p.lost, inset, shift: (0., 0.) };
        if h.to != 0 {
            let (now, then) = (self.scrolled(h.to, f), h.seen.iter().find(|s| s.0 == who(&self.b, h.to)).map_or((0., 0.), |s| s.1));
            h.shift = (if h.follows[0] { now.0 - then.0 } else { 0. }, if h.follows[1] { now.1 - then.1 } else { 0. });
        }
        h.fits = open && (0..4).all(|i| way(i) >= -SLACK) && h.inside();
        h
    }

    /// Places a box that goes by an anchor, or that has other places to go to.
    pub(super) fn place_by(&mut self, b: BoxId) {
        let now = self.b[b as usize].style.clone();
        let k = who(&self.b, b);
        let old = self.held.remove(&k);
        let own = match &old {
            Some(h) if Rc::ptr_eq(&h.used, &now) => h.own.clone(),
            _ => now,
        };
        let f = self.frame(b, &own);
        let (mut kept, mut sure) = match old {
            // What was there before counts as long as the style has the same places for the box.
            Some(h) if Rc::ptr_eq(&h.own, &own) || h.own.position == own.position && h.own.tries == own.tries && h.own.spots == own.spots && h.own.try_order == own.try_order && Place::of(&h.own) == Place::of(&own) => (h.kept, h.sure),
            Some(h) => ((0, h.kept.1.filter(|_| h.kept.0 == 0)), false),
            None => ((0, None), false),
        };
        let n = own.spots.as_ref().map_or(0, |l| l.len());
        if kept.0 > n {
            (kept, sure) = ((0, None), false);
        }
        let first = self.plan(b, &own, &f, kept.0, kept.1.as_ref());
        kept.1 = kept.1.or_else(|| Some(first.seen.clone()));
        let order = own.try_order;
        let mut best = None;
        if sure || order == Order::Normal || n == 0 {
            best = Some(self.try_out(b, &own, first)).filter(|h| h.fits || n == 0);
        }
        if best.is_none() {
            let mut l: Vec<(f32, Plan)> = vec![];
            for i in (0..=n).filter(|i| *i != kept.0 || !sure && order != Order::Normal) {
                let p = self.plan(b, &own, &f, i, None);
                if order == Order::Normal {
                    let h = self.try_out(b, &own, p);
                    if h.fits {
                        best = Some(h);
                        break;
                    }
                } else {
                    let (k, size) = if order == Order::Width { (3, p.frame.r[2]) } else { (0, p.frame.r[3]) };
                    let left = |i: usize| p.style.inset[i].resolve(Some(size)).unwrap_or(0.);
                    l.push((size - left(k) - left(if k == 3 { 1 } else { 2 }), p));
                }
            }
            l.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (_, p) in l {
                let h = self.try_out(b, &own, p);
                if h.fits {
                    best = Some(h);
                    break;
                }
            }
        }
        let mut h = match best {
            Some(h) => h,
            // It fits nowhere, so it stays.
            None => {
                let p = self.plan(b, &own, &f, kept.0, kept.1.as_ref());
                self.try_out(b, &own, p)
            }
        };
        (h.kept, h.sure) = (kept, sure);
        self.held.insert(k, h);
        self.turn.push(k);
    }
}

impl Held {
    /// Whether it still fits after it was shifted.
    fn inside(&self) -> bool {
        let (x, y) = self.shift;
        let r = &self.room;
        r[0] + y >= -SLACK && r[1] - x >= -SLACK && r[2] - y >= -SLACK && r[3] + x >= -SLACK
    }
}

impl Layout {
    /// Lets boxes move along with their anchors after something was scrolled or laid out, and hides those that should
    /// not be seen now. Where another place may be better, they are placed again with the next layout.
    pub fn follow(&mut self, d: &Dom, moved: bool) {
        if self.held.is_empty() {
            self.hidden.clear();
            return;
        }
        self.hidden.clear();
        // An anchor comes before those that go by it.
        for k in std::mem::take(&mut self.turn) {
            self.turn.push(k);
            let Some(h) = self.held.get(&k) else { continue };
            let (b, to, stop) = (h.b, h.to, h.stop);
            let fixed = self.b[b as usize].style.position == Position::Fixed && self.b[b as usize].cp == 0;
            let mut shift = (0., 0.);
            if to != 0 {
                let now = scrolled(&self.b, to, stop, fixed, &|b| self.scroll_of(d, b), &|b| self.sticky(d, b));
                let then = h.seen.iter().find(|s| s.0 == who(&self.b, to)).map_or((0., 0.), |s| s.1);
                shift = (if h.follows[0] { now.0 - then.0 } else { 0. }, if h.follows[1] { now.1 - then.1 } else { 0. });
            }
            let sight = h.own.sight;
            let gone = sight & anchor::VISIBLE != 0 && to != 0 && !self.seen(d, to, stop);
            let h = self.held.get_mut(&k).unwrap();
            let (was, fit) = (std::mem::replace(&mut h.shift, shift), h.fits);
            let fits = h.inside();
            if h.own.spots.is_some() && was != shift && (fit && !fits || moved && !fit) {
                self.again = true;
            }
            if gone || sight & anchor::VALID != 0 && h.lost || sight & anchor::FITS != 0 && !(fits && (h.fits || moved && was != shift)) {
                self.hidden.insert(b);
            }
        }
    }
    /// Whether something of the anchor can be seen in the boxes up to `stop`.
    fn seen(&self, d: &Dom, a: BoxId, stop: BoxId) -> bool {
        let e = &self.b[a as usize];
        if !e.style.visible || self.shut(a) {
            return false;
        }
        let inline = e.kind == Kind::Inline;
        let (mut r, mut x) = if inline {
            let l = self.b[e.cp as usize].inl.iter().flat_map(|i| &i.lines).flat_map(|l| &l.frags).filter(|f| f.b == a).map(|f| Rect::new(f.x, f.y, f.w, f.h));
            (Self::union(&l.collect::<Vec<_>>()), e.cp)
        } else {
            (e.ink, a)
        };
        let mut first = !inline;
        while x != 0 {
            let e = &self.b[x as usize];
            if !first && x != stop {
                let (sx, sy) = self.scroll_of(d, x);
                r = r.shift(-sx, -sy);
                if e.style.clips() {
                    let c = Rect::new(0., 0., e.w, e.h).inset(e.bw);
                    let (w, h) = (r.right().min(c.right()) - r.x.max(c.x), r.bottom().min(c.bottom()) - r.y.max(c.y));
                    if w < 0. || h < 0. || w == 0. && r.w > 0. || h == 0. && r.h > 0. {
                        return false;
                    }
                }
            }
            if x == stop {
                break;
            }
            first = false;
            if e.style.has_transform() && e.kind != Kind::Inline {
                r = pos::own_matrix(&e.style, e.w, e.h).map_rect(&r);
            }
            let (sx, sy) = self.sticky(d, x);
            r = r.shift(e.x + sx, e.y + sy);
            x = e.cp;
        }
        true
    }
    /// Whether it is in a box that is hidden because of its anchor.
    pub fn shut(&self, mut b: BoxId) -> bool {
        if self.hidden.is_empty() {
            return false;
        }
        while b != 0 && !self.hidden.contains(&b) {
            b = self.b[b as usize].parent;
        }
        b != 0
    }
    /// How far a box is shifted from where it was laid out, because its anchor was scrolled.
    pub(super) fn shifted(&self, b: BoxId) -> (f32, f32) {
        if self.held.is_empty() || !self.b[b as usize].abs {
            return (0., 0.);
        }
        self.held.get(&who(&self.b, b)).filter(|h| h.b == b).map_or((0., 0.), |h| h.shift)
    }
    /// What is known of the place of `b`, if that goes by an anchor or if there are others to try.
    pub fn held(&self, n: NodeId, p: Option<Pseudo>) -> Option<&Held> {
        self.held.get(&(n, p))
    }
    /// Something is shown now: the places that boxes have are the ones that they keep as long as they fit.
    pub fn settled(&mut self) {
        for h in self.held.values_mut().filter(|h| h.own.spots.is_some()) {
            (h.kept, h.sure) = ((h.spot, Some(h.seen.clone())), true);
        }
    }
}
