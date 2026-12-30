//! Which way text runs, after the bidirectional algorithm of Unicode (UAX 9) and the rules of CSS Writing Modes for boxes:
//! the levels of a paragraph, and the order in which the pieces of a line are seen.
//!
//! Lines are first built as if all of it ran from left to right. Only contexts that have an `Order` are then arranged.
use super::inline::{Tok, TK};
use super::*;
use crate::gfx::shape::{is_mark, plain};
use unicode_bidi::{get_base_direction, BidiInfo, Direction, Level};

/// Set in a level if the paragraph as a whole runs from right to left.
pub(super) const BACK: u8 = 0x80;

/// The levels of a context, each with `BACK`. Those with odd ones run from right to left.
#[derive(Debug)]
pub struct Order {
    /// Where each part of the text ends, and its level.
    text: Vec<(u32, u8)>,
    /// Those of the items; that of a text says nothing.
    items: Vec<u8>,
}
impl Order {
    pub(super) fn at(&self, byte: u32) -> u8 {
        self.text.get(self.text.partition_point(|r| r.0 <= byte)).map_or(0, |r| r.1)
    }
    pub(super) fn item(&self, i: usize) -> u8 {
        self.items[i]
    }
}

/// What stands for the start and the end of a box in the text that the algorithm sees.
fn controls(s: &Style) -> (&'static str, &'static str) {
    match (s.bidi, s.rtl) {
        (Bidi::Normal, _) => ("", ""),
        (Bidi::Embed, false) => ("\u{202a}", "\u{202c}"),
        (Bidi::Embed, true) => ("\u{202b}", "\u{202c}"),
        (Bidi::Override, false) => ("\u{202d}", "\u{202c}"),
        (Bidi::Override, true) => ("\u{202e}", "\u{202c}"),
        (Bidi::Isolate, false) => ("\u{2066}", "\u{2069}"),
        (Bidi::Isolate, true) => ("\u{2067}", "\u{2069}"),
        (Bidi::IsolateOverride, false) => ("\u{2066}\u{202d}", "\u{202c}\u{2069}"),
        (Bidi::IsolateOverride, true) => ("\u{2067}\u{202e}", "\u{202c}\u{2069}"),
        (Bidi::Plaintext, _) => ("\u{2068}", "\u{2069}"),
    }
}
/// The algorithm counts no deeper than this.
const DEEP: usize = 125;

enum Part {
    Text(u32, u32),
    Item(usize),
}
#[derive(Default)]
struct Para {
    buf: String,
    /// Where in it each part of the context starts.
    parts: Vec<(usize, Part)>,
}
impl Para {
    /// Finds the levels, and empties the paragraph. `rtl` is what the text itself decides without a value.
    fn end(&mut self, o: &mut Order, rtl: Option<bool>, or: bool) {
        let rtl = rtl.unwrap_or_else(|| match get_base_direction(&*self.buf) {
            Direction::Ltr => false,
            Direction::Rtl => true,
            Direction::Mixed => or,
        });
        let (base, flag) = if rtl { (Level::rtl(), BACK) } else { (Level::ltr(), 0) };
        let l = BidiInfo::new(&self.buf, Some(base)).levels;
        for (at, p) in self.parts.drain(..) {
            match p {
                Part::Item(i) => o.items[i] = l.get(at).or(at.checked_sub(1).and_then(|at| l.get(at))).unwrap_or(&base).number() | flag,
                Part::Text(s, e) => {
                    for (k, l) in l[at..at + (e - s) as usize].iter().enumerate() {
                        let l = l.number() | flag;
                        match o.text.last_mut().filter(|r| r.1 == l) {
                            Some(r) => r.0 = s + k as u32 + 1,
                            None => o.text.push((s + k as u32 + 1, l)),
                        }
                    }
                }
            }
        }
        self.buf.clear();
    }
}

impl Lx<'_> {
    /// The levels of a context, unless all of it simply runs from left to right.
    pub(super) fn order(&self, b: BoxId, inl: &Inl) -> Option<Box<Order>> {
        let rtl = self.b[b as usize].style.rtl;
        let turned = |i: &Item| matches!(*i, Item::Open(k) if self.b[k as usize].style.rtl);
        if !rtl && plain(&inl.text) && !inl.items.iter().any(turned) {
            return None;
        }
        // Boxes that no element made are part of the one around them.
        let mut own = b;
        while self.b[own as usize].node == 0 && self.b[own as usize].parent != 0 {
            own = self.b[own as usize].parent;
        }
        let own = self.b[own as usize].style.bidi;
        let start = match (own, rtl) {
            (Bidi::Override | Bidi::IsolateOverride, false) => "\u{202d}",
            (Bidi::Override | Bidi::IsolateOverride, true) => "\u{202e}",
            _ => "",
        };
        let way = (own != Bidi::Plaintext).then_some(rtl);
        let mut o = Order { text: vec![], items: vec![0; inl.items.len()] };
        let mut open: Vec<(&str, &str)> = vec![];
        let mut p = Para { buf: start.into(), parts: vec![] };
        // The boxes around a line break start again after it.
        let next = |p: &mut Para, o: &mut Order, open: &[(&str, &str)]| {
            p.end(o, way, rtl);
            p.buf.push_str(start);
            open.iter().take(DEEP).for_each(|c| p.buf.push_str(c.0));
        };
        for (i, it) in inl.items.iter().enumerate() {
            match *it {
                Item::Text { s, e, .. } => {
                    let mut s = s;
                    for t in inl.text[s as usize..e as usize].split_inclusive('\n') {
                        p.parts.push((p.buf.len(), Part::Text(s, s + t.len() as u32)));
                        p.buf.push_str(t);
                        s += t.len() as u32;
                        if t.ends_with('\n') {
                            next(&mut p, &mut o, &open);
                        }
                    }
                }
                Item::Br(_) => {
                    p.parts.push((p.buf.len(), Part::Item(i)));
                    p.buf.push('\n');
                    next(&mut p, &mut o, &open);
                }
                Item::Atom(_) => {
                    p.parts.push((p.buf.len(), Part::Item(i)));
                    p.buf.push('\u{fffc}');
                }
                Item::Open(k) => {
                    let c = controls(&self.b[k as usize].style);
                    p.parts.push((p.buf.len().saturating_sub(1), Part::Item(i)));
                    p.buf.push_str(c.0);
                    open.push(c);
                }
                // These have the level of what comes before them.
                Item::Close(_) | Item::Float(_) | Item::Abs(_) => {
                    p.parts.push((p.buf.len().saturating_sub(1), Part::Item(i)));
                    if let Item::Close(_) = it {
                        p.buf.push_str(open.pop().map_or("", |c| c.1));
                    }
                }
            }
        }
        p.end(&mut o, way, rtl);
        o.text.shrink_to_fit();
        // The rare text that has such letters, but none that runs the other way.
        (rtl || inl.items.iter().any(turned) || o.text.iter().any(|t| t.1 != 0) || o.items.iter().any(|l| *l != 0)).then(|| Box::new(o))
    }
}

/// The part of a box that is on a line.
struct Held {
    b: BoxId,
    /// Its fragment, and the number of the box around it plus one.
    f: usize,
    up: usize,
    rel: f32,
    /// Whether it starts and ends here.
    start: bool,
    end: bool,
    empty: bool,
}
/// Something that stays together.
struct Leaf {
    f: Option<usize>,
    lv: u8,
    w: f32,
    /// How far from its start the fragment is.
    off: f32,
    up: usize,
}
/// A line while it is built.
pub(super) struct Row {
    /// The levels of the tokens; spaces at the end of a line are at its end for whoever reads it.
    lv: Vec<u8>,
    pub(super) rtl: bool,
    boxes: Vec<Held>,
    open: Vec<usize>,
    leaves: Vec<Leaf>,
}
enum Step {
    In(usize),
    Leaf(usize),
    Out(usize),
}

impl Row {
    pub(super) fn new(toks: &[Tok]) -> Row {
        let rtl = toks.first().is_some_and(|t| t.lv & BACK != 0);
        let mut lv: Vec<u8> = toks.iter().map(|t| t.lv & !BACK).collect();
        let mut end = true;
        for (l, t) in lv.iter_mut().zip(toks).rev() {
            match t.k {
                // A tab is as good as the end.
                TK::Space if end || t.x > 0. => (*l, end) = (rtl as u8, true),
                TK::Word | TK::Atom => end = false,
                _ => {}
            }
        }
        Row { lv, rtl, boxes: vec![], open: vec![], leaves: vec![] }
    }
    pub(super) fn level(&self, n: usize) -> u8 {
        self.lv[n]
    }
    pub(super) fn open(&mut self, b: BoxId, f: usize, rel: f32, start: bool) {
        self.boxes.push(Held { b, f, up: self.open.last().map_or(0, |o| o + 1), rel, start, end: false, empty: true });
        self.open.push(self.boxes.len() - 1);
    }
    pub(super) fn close(&mut self, lv: u8) {
        if let Some(&o) = self.open.last() {
            self.boxes[o].end = true;
            self.leave(lv);
        }
    }
    /// Boxes with nothing in them have a place, too.
    fn leave(&mut self, lv: u8) {
        if let Some(&o) = self.open.last() {
            if self.boxes[o].empty {
                self.leaf(None, lv, 0., 0.);
            }
            self.open.pop();
        }
    }
    pub(super) fn leaf(&mut self, f: Option<usize>, lv: u8, w: f32, off: f32) {
        let mut o = self.open.last().map_or(0, |o| o + 1);
        self.leaves.push(Leaf { f, lv, w, off, up: o });
        while o != 0 && std::mem::take(&mut self.boxes[o - 1].empty) {
            o = self.boxes[o - 1].up;
        }
    }
    /// Whether text of this level can go into the last fragment.
    pub(super) fn same(&self, lv: u8) -> bool {
        self.leaves.last().is_some_and(|l| l.lv == lv)
    }
    pub(super) fn wider(&mut self, w: f32) {
        if let Some(l) = self.leaves.last_mut() {
            l.w += w;
        }
    }

    /// Puts the fragments in the order in which they are seen, from `x` on. Returns where the line ends.
    /// A box that others are seen in the middle of is in several pieces.
    pub(super) fn arrange(mut self, l: &[LBox], frags: &mut Vec<Frag>, mut x: f32) -> f32 {
        let last = self.leaves.last().map_or(self.rtl as u8, |l| l.lv);
        while !self.open.is_empty() {
            self.leave(last);
        }
        let levels: Vec<Level> = self.leaves.iter().map(|l| Level::new(l.lv).unwrap_or(Level::ltr())).collect();
        let mut steps: Vec<Step> = Vec::with_capacity(self.leaves.len());
        let (mut stack, mut on) = (vec![], vec![false; self.boxes.len() + 1]);
        let mut pieces = vec![0u32; self.boxes.len()];
        let mut path = vec![];
        for i in BidiInfo::reorder_visual(&levels) {
            let mut o = self.leaves[i].up;
            while o != 0 && !on[o] {
                path.push(o);
                o = self.boxes[o - 1].up;
            }
            while stack.last().is_some_and(|s| *s != o) {
                let s = stack.pop().unwrap();
                on[s] = false;
                steps.push(Step::Out(s - 1));
            }
            for o in path.drain(..).rev() {
                stack.push(o);
                on[o] = true;
                pieces[o - 1] += 1;
                steps.push(Step::In(o - 1));
            }
            steps.push(Step::Leaf(i));
        }
        steps.extend(stack.into_iter().rev().map(|s| Step::Out(s - 1)));

        let mut old: Vec<Option<Frag>> = std::mem::take(frags).into_iter().map(Some).collect();
        // How many pieces there were, and the fragment of the last one.
        let mut done = vec![(0u32, 0usize); self.boxes.len()];
        for s in steps {
            match s {
                Step::In(i) => {
                    let (p, e) = (&self.boxes[i], &l[self.boxes[i].b as usize]);
                    let first = done[i].0 == 0 && if e.style.rtl { p.end } else { p.start };
                    if first {
                        x += e.m[3];
                    }
                    let Some(f) = &old[p.f] else { continue };
                    done[i] = (done[i].0 + 1, frags.len());
                    frags.push(Frag { b: f.b, layer: f.layer, k: FragKind::Box { first, last: false }, x: x + p.rel, y: f.y, w: 0., h: f.h });
                    if first {
                        x += e.bw[3] + e.pad[3];
                    }
                }
                Step::Leaf(i) => {
                    let l = &self.leaves[i];
                    if let Some(mut f) = l.f.and_then(|f| old[f].take()) {
                        f.x = x + l.off;
                        frags.push(f);
                    }
                    x += l.w;
                }
                Step::Out(i) => {
                    let (p, e) = (&self.boxes[i], &l[self.boxes[i].b as usize]);
                    let ends = done[i].0 == pieces[i] && if e.style.rtl { p.start } else { p.end };
                    if ends {
                        x += e.pad[1] + e.bw[1];
                    }
                    let f = &mut frags[done[i].1];
                    f.w = x + p.rel - f.x;
                    if let FragKind::Box { last, .. } = &mut f.k {
                        *last = ends;
                    }
                    if ends {
                        x += e.m[1];
                    }
                }
            }
        }
        x
    }
}

impl Frag {
    /// Leaves only what is left of the glyph `n` of a text.
    pub(super) fn keep_left(&mut self, mut n: usize) {
        let FragKind::Text { s, e, g, rtl, .. } = &mut self.k else { return };
        if *rtl {
            // Letters and what sits on them stay together.
            while n > 0 && g.get(n).is_some_and(|q| q.cl == g[n - 1].cl) {
                n -= 1;
            }
            let from = if n == 0 { *e - *s } else { g[n - 1].cl };
            g.truncate(n);
            g.iter_mut().for_each(|q| q.cl -= from);
            *s += from;
        } else if n < g.len() {
            *e = *s + g[n].cl;
            g.truncate(n);
        }
        self.w = g.iter().map(|q| q.adv).sum();
    }
    /// Leaves only the glyph `n` of a text and what is right of it.
    pub(super) fn keep_right(&mut self, mut n: usize) {
        let FragKind::Text { s, e, g, rtl, .. } = &mut self.k else { return };
        while n > 0 && g.get(n).is_some_and(|q| q.cl == g[n - 1].cl) {
            n += 1;
        }
        if n == 0 {
            return;
        }
        let rest = g.split_off(n.min(g.len()));
        if *rtl {
            *e = *s + g.last().map_or(0, |q| q.cl);
            *g = rest;
        } else {
            let from = rest.first().map_or(*e - *s, |q| q.cl);
            *g = rest;
            g.iter_mut().for_each(|q| q.cl -= from);
            *s += from;
        }
        let w = g.iter().map(|q| q.adv).sum();
        self.x += self.w - w;
        self.w = w;
    }

    /// How far from the left of a text the place before its byte `at` is. `text` is that of the context.
    pub fn x_of(&self, text: &str, at: u32) -> f32 {
        let FragKind::Text { s, e, g, rtl, .. } = &self.k else { return 0. };
        if !rtl {
            return g.iter().take_while(|q| s + q.cl < at).map(|q| q.adv).sum();
        }
        let mut x = 0.;
        let mut next = *e;
        for q in g.chunk_by(|a, b| a.cl == b.cl) {
            let (from, w) = (s + q[0].cl, q.iter().map(|q| q.adv).sum::<f32>());
            if at > from {
                if at >= next {
                    return x;
                }
                // Several letters can be drawn as one. The caret then stands between parts of it.
                let n = letters(text, from, next);
                return x + w * (1. - letters(text, from, at) as f32 / n.max(1) as f32);
            }
            (x, next) = (x + w, from);
        }
        x
    }
    /// The places in a text where a caret can stand, each with the byte after it.
    pub fn stops(&self, text: &str, mut f: impl FnMut(f32, u32)) {
        let FragKind::Text { s, e, g, rtl, .. } = &self.k else { return };
        let mut x = 0.;
        if !rtl {
            for (n, q) in g.iter().enumerate() {
                f(x, s + q.cl);
                x += q.adv;
                f(x, g.get(n + 1).map_or(*e, |q| s + q.cl));
            }
            return;
        }
        let mut next = *e;
        for q in g.chunk_by(|a, b| a.cl == b.cl) {
            let (from, w) = (s + q[0].cl, q.iter().map(|q| q.adv).sum::<f32>());
            f(x, next);
            let n = letters(text, from, next);
            if n > 1 {
                let t = &text[from as usize..next as usize];
                t.char_indices().filter(|c| !is_mark(c.1)).skip(1).zip(1..).for_each(|((i, _), k)| f(x + w * (1. - k as f32 / n as f32), from + i as u32));
            }
            x += w;
            f(x, from);
            next = from;
        }
    }
}
/// How many letters there are, without marks.
fn letters(t: &str, a: u32, z: u32) -> usize {
    t.get(a as usize..z as usize).map_or(0, |t| t.chars().filter(|c| !is_mark(*c) && !crate::gfx::font::invisible(*c)).count())
}
