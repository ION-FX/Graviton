//! Places in the document as scripts name them (a text node and a UTF-16 offset, or an element
//! and the number of a child), where the caret stands for them, and where the arrow keys lead.
use super::doc::Doc;
use crate::css::style::Display;
use crate::dom::{Data, Dom, NodeId};
use crate::gfx::Rect;
use crate::layout::{BoxId, Item, Kind, Layout};
use std::cmp::Ordering;

pub type Place = (NodeId, u32);

/// The element that is being edited when something is typed at `n`, or 0.
pub fn host_of(d: &Dom, n: NodeId) -> NodeId {
    let (mut host, mut p) = (0, n);
    while p != 0 {
        match d.attr(p, "contenteditable").map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("false") => break,
            Some("" | "true" | "plaintext-only") => host = p,
            _ => {}
        }
        p = d.n(p).parent;
    }
    host
}

/// Which child of its parent `n` is.
pub fn index(d: &Dom, n: NodeId) -> u32 {
    let (mut i, mut p) = (0, d.n(n).prev);
    while p != 0 {
        (i, p) = (i + 1, d.n(p).prev);
    }
    i
}
fn child(d: &Dom, n: NodeId, i: u32) -> NodeId {
    d.children(n).nth(i as usize).unwrap_or(0)
}
fn len16(s: &str) -> u32 {
    s.chars().map(|c| c.len_utf16() as u32).sum()
}
/// How far places in `n` go.
pub fn len(d: &Dom, n: NodeId) -> u32 {
    d.text_of(n).map_or_else(|| d.children(n).count() as u32, len16)
}

/// Which of two places comes first.
pub fn cmp(d: &Dom, a: Place, b: Place) -> Ordering {
    if a.0 == b.0 {
        return a.1.cmp(&b.1);
    }
    if d.contains(a.0, b.0) {
        let mut c = b.0;
        while d.n(c).parent != a.0 {
            c = d.n(c).parent;
        }
        return if index(d, c) < a.1 { Ordering::Greater } else { Ordering::Less };
    }
    if d.contains(b.0, a.0) {
        return cmp(d, b, a).reverse();
    }
    d.order(a.0, b.0)
}

// ---------------------------------------------------------------- text as written and as shown

/// Walks over the characters of a text node with those that are left of them on the page:
/// `f` gets the offset of each, the byte where it is shown, and whether it is shown at all.
fn along(raw: &str, shown: &str, pre: bool, mut f: impl FnMut(u32, u32, Option<char>) -> bool) {
    let (mut at, mut j) = (0, 0);
    for c in raw.chars() {
        let next = shown[j..].chars().next();
        let space = !pre && matches!(c, ' ' | '\n' | '\t' | '\r' | '\x0c');
        let here = next.filter(|n| !space || matches!(n, ' ' | '\n'));
        if !f(at, j as u32, here.map(|_| c)) {
            return;
        }
        j += here.map_or(0, char::len_utf8);
        at += c.len_utf16() as u32;
    }
    f(at, j as u32, None);
}

/// The box of a text node, the box around its lines, and its part of the text in there.
fn text_box(l: &Layout, n: NodeId) -> Option<(BoxId, BoxId, u32, u32)> {
    let b = l.box_of(n);
    if b == 0 || !matches!(l.b[b as usize].kind, Kind::Text(_)) {
        return None;
    }
    let c = l.b[b as usize].cp;
    let i = l.b[c as usize].inl.as_ref()?;
    i.items.iter().find_map(|i| if let Item::Text { b: k, s, e } = i { (*k == b).then_some((b, c, *s, *e)) } else { None })
}
fn words<'a>(d: &'a Doc, n: NodeId) -> Option<(&'a str, &'a str, bool)> {
    let (b, c, s, e) = text_box(&d.l, n)?;
    Some((d.d.text_of(n)?, &d.l.b[c as usize].inl.as_ref()?.text[s as usize..e as usize], d.l.b[b as usize].style.ws_pre))
}
/// Byte in the shown text of `n` for an offset, or the other way round.
pub fn shown(d: &Doc, n: NodeId, off: u32) -> u32 {
    let mut out = 0;
    if let Some((raw, text, pre)) = words(d, n) {
        along(raw, text, pre, |at, j, _| {
            out = j;
            at < off
        });
    }
    out
}
pub fn written(d: &Doc, n: NodeId, byte: u32) -> Place {
    let (mut out, mut there) = (0, false);
    if let Some((raw, text, pre)) = words(d, n) {
        along(raw, text, pre, |at, j, c| {
            // Spaces that do not show are not worth a place, but if nothing comes after them it is before them.
            if j < byte || !there || c.is_some() {
                (out, there) = (at, j >= byte);
            }
            j < byte || c.is_none()
        });
    }
    (n, out)
}

/// The selected parts of text, in tree order.
pub fn ranges(d: &Doc) -> Vec<(BoxId, u32, u32)> {
    between(d, d.d.sel, false)
}
/// The parts of texts that are between two places, as they are shown. `all`: also those that nobody can select.
pub fn between(d: &Doc, (a, z): (Place, Place), all: bool) -> Vec<(BoxId, u32, u32)> {
    if a.0 == 0 || a == z || !d.d.connected(a.0) || !d.d.connected(z.0) {
        return vec![];
    }
    let (a, z) = if cmp(&d.d, a, z) == Ordering::Greater { (z, a) } else { (a, z) };
    let text = |p: Place| d.d.text_of(p.0).is_some();
    let after = |p: Place| match child(&d.d, p.0, p.1) {
        0 => d.d.next_skip(p.0, d.d.root),
        c => c,
    };
    let (mut n, end) = (if text(a) { a.0 } else { after(a) }, if text(z) { z.0 } else { after(z) });
    let mut out = vec![];
    while n != 0 && (n != end || text(z)) {
        let b = d.l.box_of(n);
        if b != 0 && matches!(d.l.b[b as usize].kind, Kind::Text(_)) && (all || d.l.b[b as usize].style.user_select) {
            out.push((b, if n == a.0 { shown(d, n, a.1) } else { 0 }, if n == z.0 { shown(d, n, z.1) } else { u32::MAX }));
        }
        if n == end {
            break;
        }
        n = d.d.next_in(n, d.d.root);
    }
    out
}

// ---------------------------------------------------------------- on the screen

/// Where the caret stands for a place, in the viewport.
pub fn spot(d: &Doc, p: Place) -> Option<Rect> {
    look(d, p, 0)
}
fn look(d: &Doc, (n, off): Place, depth: u8) -> Option<Rect> {
    if depth > 40 {
        return None;
    }
    let view = |b: BoxId, x: f32, y: f32, h: f32| d.l.to_view(&d.d, b).map_rect(&Rect::new(x, y, 0., h));
    if d.d.text_of(n).is_some() {
        let Some((b, c, s, _)) = text_box(&d.l, n) else { return look(d, (d.d.n(n).parent, index(&d.d, n)), depth + 1) };
        let (x, y, h) = d.l.caret_in(c, s + shown(d, n, off), b);
        return Some(view(c, x, y, h));
    }
    let boxed = |n: NodeId| d.l.box_of(n);
    // Before the next child that shows, else after the last one.
    let mut k = child(&d.d, n, off);
    while k != 0 && boxed(k) == 0 {
        k = d.d.n(k).next;
    }
    if k != 0 {
        let b = boxed(k);
        return match d.l.b[b as usize].kind {
            Kind::Br => {
                let c = d.l.b[b as usize].cp;
                let l = d.l.b[c as usize].inl.as_ref()?.lines.iter().find(|l| l.br == b)?;
                Some(view(c, d.l.sides(c, l).1, l.y, l.h))
            }
            _ if atom(d, k) => {
                let r = d.l.bounding(&d.d, k);
                Some(Rect::new(r.x, r.y, 0., r.h))
            }
            _ => look(d, (k, 0), depth + 1),
        };
    }
    let mut k = if off == 0 { 0 } else { child(&d.d, n, off - 1) };
    if k == 0 && off > 0 {
        k = d.d.n(n).last;
    }
    while k != 0 && boxed(k) == 0 {
        k = d.d.n(k).prev;
    }
    if k != 0 {
        if matches!(d.l.b[boxed(k) as usize].kind, Kind::Br) {
            let c = d.l.b[boxed(k) as usize].cp;
            let l = &d.l.b[c as usize].inl.as_ref()?.lines;
            let i = l.iter().position(|l| l.br == boxed(k))?;
            let l = l.get(i + 1).unwrap_or(&l[i]);
            return Some(view(c, d.l.sides(c, l).0, l.y, l.h));
        }
        if atom(d, k) {
            let r = d.l.bounding(&d.d, k);
            return Some(Rect::new(r.right(), r.y, 0., r.h));
        }
        return look(d, (k, len(&d.d, k)), depth + 1);
    }
    let b = boxed(n);
    if b == 0 {
        return None;
    }
    let e = &d.l.b[b as usize];
    let h = (e.style.font_size * 1.25).min((e.h - e.pad[0] - e.pad[2]).max(e.style.font_size));
    Some(view(b, e.bw[3] + e.pad[3], e.bw[0] + e.pad[0], h))
}

/// Something in the text that the caret goes around as a whole.
fn atom(d: &Doc, n: NodeId) -> bool {
    let b = d.l.box_of(n);
    matches!(d.l.b[b as usize].kind, Kind::Rep(_))
        || matches!(d.d.tag(n), "button" | "input" | "select" | "textarea" | "iframe" | "video" | "audio" | "object")
        || d.d.attr(n, "contenteditable").is_some_and(|v| v.eq_ignore_ascii_case("false"))
}

// ---------------------------------------------------------------- movement

/// A place where the caret can stand, and what comes after it.
struct Stop {
    at: Place,
    ch: char,
}

/// All of them in an edited element, in order.
fn stops(d: &Doc, host: NodeId) -> Vec<Stop> {
    let mut out: Vec<Stop> = vec![];
    let inline = |b: BoxId| d.l.b[d.l.b[b as usize].cp as usize].inl.as_ref().is_some_and(|i| i.items.iter().any(|i| matches!(i, Item::Atom(k) if *k == b)));
    // Where the last thing ended, the box with its line, and whether nothing is on that line yet.
    let (mut last, mut line, mut fresh): (Place, BoxId, bool) = ((host, 0), 0, true);
    let mut n = d.d.next_in(host, host);
    while n != 0 {
        let b = d.l.box_of(n);
        let text = d.d.text_of(n).is_some();
        let gone = !text && d.st.styles.get(n as usize).is_none_or(|s| s.as_ref().is_none_or(|s| s.display == Display::None));
        let br = b != 0 && matches!(d.l.b[b as usize].kind, Kind::Br);
        let whole = !text && b != 0 && !br && atom(d, n);
        let c = match text_box(&d.l, n) {
            Some(t) => t.1,
            None if br || whole && inline(b) => d.l.b[b as usize].cp,
            None => b,
        };
        if gone || text && text_box(&d.l, n).is_none() {
            n = d.d.next_skip(n, host);
            continue;
        }
        if text || br || whole {
            if c != line && !fresh {
                out.push(Stop { at: last, ch: '\n' });
                fresh = true;
            }
            line = c;
        }
        let here = |fresh: bool, last: Place| if fresh { (d.d.n(n).parent, index(&d.d, n)) } else { last };
        if text {
            let (raw, shown, pre) = words(d, n).unwrap();
            along(raw, shown, pre, |at, _, c| {
                let Some(c) = c else { return true };
                // Fillers that some editors put into empty lines are there, but no step of their own.
                if !crate::gfx::font::invisible(c) || c == '\n' || c == '\t' {
                    out.push(Stop { at: (n, at), ch: c });
                }
                last = (n, at + c.len_utf16() as u32);
                fresh = c == '\n';
                true
            });
        } else if br {
            out.push(Stop { at: here(fresh, last), ch: '\n' });
            (last, fresh) = ((d.d.n(n).parent, index(&d.d, n) + 1), true);
        } else if whole {
            out.push(Stop { at: here(fresh, last), ch: '\u{fffc}' });
            (last, fresh) = ((d.d.n(n).parent, index(&d.d, n) + 1), false);
        }
        n = if whole { d.d.next_skip(n, host) } else { d.d.next_in(n, host) };
    }
    if !fresh || out.is_empty() {
        out.push(Stop { at: last, ch: '\0' });
    }
    out
}

/// Whether the character at `i` belongs to the one before it.
pub fn joined(ch: impl Fn(usize) -> char, i: usize) -> bool {
    let flag = |c: char| matches!(c as u32, 0x1f1e6..=0x1f1ff);
    // Flags are made of two letters each.
    flag(ch(i)) && (0..i).rev().take_while(|&k| flag(ch(k))).count() % 2 == 1
        || ch(i - 1) == '\u{200d}'
        || crate::gfx::shape::is_mark(ch(i))
        || matches!(ch(i) as u32, 0x200d | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f)
}

fn level(a: &Rect, b: &Rect) -> bool {
    (a.y + a.h / 2. - b.y - b.h / 2.).abs() < a.h.min(b.h).max(2.) / 2.
}

/// Whether the text around a place runs from right to left, so that the next letter is on the left.
pub fn turned(d: &Doc, p: Place) -> bool {
    if let Some((_, c, s, _)) = text_box(&d.l, p.0) {
        return d.l.back(c, s + shown(d, p.0, p.1));
    }
    let mut n = p.0;
    while n != 0 && d.l.box_of(n) == 0 {
        n = d.d.n(n).parent;
    }
    d.l.rtl(d.l.box_of(n))
}
/// Where a step leads from `p`. `goal` is the horizontal position that up and down keep to.
pub fn step(d: &Doc, host: NodeId, p: Place, how: &str, goal: Option<f32>) -> Place {
    let l = stops(d, host);
    let i = l.iter().position(|s| cmp(&d.d, s.at, p) != Ordering::Less).unwrap_or(l.len() - 1);
    let chars = || l.iter().map(|s| s.ch).collect::<Vec<_>>();
    let rect = |k: usize| spot(d, l[k].at).unwrap_or_default();
    let nearest = |of: usize, up: bool, x: f32| {
        let r = rect(of);
        let (mut k, mut best) = (of, (f32::MAX, of));
        loop {
            let q = rect(k);
            if !level(&q, &r) {
                break;
            }
            if (q.x - x).abs() < best.0 {
                best = ((q.x - x).abs(), k);
            }
            if if up { k == 0 } else { k + 1 >= l.len() } {
                break;
            }
            k = if up { k - 1 } else { k + 1 };
        }
        best.1
    };
    let k = match how {
        "left" => {
            let mut k = i.saturating_sub(1);
            while k > 0 && joined(|k| l[k].ch, k) {
                k -= 1;
            }
            k
        }
        "right" => {
            let mut k = (i + 1).min(l.len() - 1);
            while k + 1 < l.len() && joined(|k| l[k].ch, k) {
                k += 1;
            }
            k
        }
        "wordLeft" => super::input::word_step(&chars(), i, true),
        "wordRight" => super::input::word_step(&chars(), i, false).min(l.len() - 1),
        "lineStart" | "lineEnd" | "up" | "down" => {
            let r = rect(i);
            let x = goal.unwrap_or(r.x);
            let (mut a, mut z) = (i, i);
            while a > 0 && level(&rect(a - 1), &r) {
                a -= 1;
            }
            while z + 1 < l.len() && level(&rect(z + 1), &r) {
                z += 1;
            }
            match how {
                "lineStart" => a,
                "lineEnd" => z,
                "up" if a > 0 => nearest(a - 1, true, x),
                "up" => 0,
                _ if z + 1 < l.len() => nearest(z + 1, false, x),
                _ => z,
            }
        }
        "start" => 0,
        "end" => l.len() - 1,
        _ => i,
    };
    l[k].at
}

/// The paragraph around a place in a text: up to where the page starts a new line by itself.
pub fn paragraph(d: &Doc, p: Place) -> (Place, Place) {
    let whole = ((p.0, 0), (p.0, len(&d.d, p.0)));
    let Some((_, c, ..)) = text_box(&d.l, p.0) else { return whole };
    let Some(l) = d.l.b[c as usize].inl.as_ref().map(|i| &i.items) else { return whole };
    let node = |i: &Item| if let Item::Text { b, .. } = i { d.l.b[*b as usize].node } else { 0 };
    let Some(at) = l.iter().position(|i| node(i) == p.0) else { return whole };
    // Where the text of an item has line breaks of its own: the offsets behind them.
    let breaks = |i: &Item| -> Vec<u32> {
        let Item::Text { b, .. } = i else { return vec![] };
        let mut n = 0;
        let text = d.d.text_of(node(i)).filter(|_| d.l.b[*b as usize].style.ws_lines).unwrap_or("");
        text.chars().filter_map(|c| { n += c.len_utf16() as u32; (c == '\n').then_some(n) }).collect()
    };
    let (mut a, mut z) = whole;
    for i in l[..=at].iter().rev().take_while(|i| !matches!(i, Item::Br(_))).filter(|i| node(i) != 0) {
        let n = node(i);
        let cut = breaks(i).into_iter().rfind(|&o| n != p.0 || o <= p.1);
        if cut.is_none_or(|o| o < len(&d.d, n)) {
            a = (n, cut.unwrap_or(0));
        }
        if cut.is_some() {
            break;
        }
    }
    for i in l[at..].iter().take_while(|i| !matches!(i, Item::Br(_))).filter(|i| node(i) != 0) {
        let n = node(i);
        let cut = breaks(i).into_iter().find(|&o| n != p.0 || o > p.1);
        z = (n, cut.map_or(len(&d.d, n), |o| o - 1));
        if cut.is_some() {
            break;
        }
    }
    (a, z)
}

/// The place closest to a point of the viewport.
pub fn near(d: &Doc, host: NodeId, x: f32, y: f32) -> Place {
    let key = |s: &Stop| {
        let r = spot(d, s.at).unwrap_or_default();
        ((r.y - y).max(y - r.bottom()).max(0.), (r.x - x).abs())
    };
    let l = stops(d, host);
    let mut best = ((f32::MAX, f32::MAX), (host, 0));
    for s in &l {
        let k = key(s);
        if k.0 < best.0 .0 - 0.5 || k.0 < best.0 .0 + 0.5 && k.1 < best.0 .1 {
            best = (k, s.at);
        }
    }
    best.1
}

impl Doc {
    /// Whether what is typed goes into the page, so that there is a caret.
    pub fn typing(&self) -> bool {
        let f = self.d.focus;
        f != 0 && (crate::css::select::is_text_input(&self.d, f) || host_of(&self.d, f) != 0)
    }
    /// Where the caret of an edited element is to be drawn.
    pub fn caret_line(&self) -> Option<Rect> {
        let (a, z) = self.d.sel;
        let f = self.d.focus;
        if f == 0 || a != z || a.0 == 0 || !self.d.connected(z.0) || host_of(&self.d, f) == 0 || !self.d.contains(f, z.0) {
            return None;
        }
        let r = spot(self, z)?;
        // Not where something lies over it, or where it is scrolled out of its box.
        let seen = |x: f32| {
            let b = self.l.hit(&self.d, x, r.y + r.h / 2.);
            b != 0 && self.d.contains(f, self.l.owner(&self.d, b))
        };
        (seen(r.x + 0.5) || seen(r.x - 2.)).then_some(r)
    }
    /// Scrolls so that the moving end of the selection can be seen.
    pub fn follow_caret(&mut self) {
        self.flush();
        let z = self.d.sel.1;
        let mut n = z.0;
        while n != 0 && self.l.box_of(n) == 0 {
            n = self.d.n(n).parent;
        }
        if n != 0 {
            self.bring(self.l.box_of(n), |d| spot(d, z).unwrap_or_default(), "nearest", "nearest", Some(false));
        }
    }
    /// Chooses what is selected. Places that are not in the document do not count.
    pub fn select(&mut self, a: Place, z: Place) {
        let ok = |p: Place| p.0 != 0 && self.d.connected(p.0) && !matches!(self.d.n(p.0).data, Data::Free);
        let s = if ok(a) && ok(z) { ((a.0, a.1.min(len(&self.d, a.0))), (z.0, z.1.min(len(&self.d, z.0)))) } else { Default::default() };
        if s != self.d.sel {
            self.d.sel = s;
            (self.need_paint, self.caret_on) = (true, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_as_shown() {
        let map = |raw: &str, shown: &str, pre: bool| {
            let mut v = vec![];
            along(raw, shown, pre, |at, j, c| {
                v.push((at, j, c.is_some()));
                true
            });
            v
        };
        assert_eq!(map("a  é", "a é", false), [(0, 0, true), (1, 1, true), (2, 2, false), (3, 2, true), (4, 4, false)]);
        assert_eq!(map("\n x", "x", false), [(0, 0, false), (1, 0, false), (2, 0, true), (3, 1, false)]);
        assert_eq!(map("😀 ", "😀 ", true), [(0, 0, true), (2, 4, true), (3, 5, false)]);
    }
    #[test]
    fn order_of_places() {
        let d = crate::html::parse_document("<body><p id=p>ab<b id=b>c</b>d</p><i id=i>x</i>".into());
        let (p, b, i) = (d.by_id("p"), d.by_id("b"), d.by_id("i"));
        let (ab, c) = (d.n(p).first, d.n(b).first);
        let mut l = vec![(p, 0), (ab, 0), (ab, 2), (p, 1), (b, 0), (c, 0), (c, 1), (b, 1), (p, 2), (p, 3), (i, 0)];
        let right = l.clone();
        l.reverse();
        l.sort_by(|a, b| cmp(&d, *a, *b));
        assert_eq!(l, right);
    }
    #[test]
    fn who_is_edited() {
        let d = crate::html::parse_document("<body><div id=a contenteditable><p id=b><span id=c contenteditable=false>x<u id=d contenteditable=plaintext-only>y</u></span></p></div>".into());
        let at = |s: &str| host_of(&d, d.by_id(s));
        assert_eq!((at("a"), at("b"), at("c"), at("d")), (d.by_id("a"), d.by_id("a"), 0, d.by_id("d")));
    }
}
