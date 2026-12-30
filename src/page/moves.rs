//! Nodes on their way into another document. Every window has a thread, a document and a script engine of its own, so
//! what a script moves from one to the other, or copies, is written down here as plain bytes and made anew over there.
//! `js/moves.js` lets the objects of scripts go along.
//!
//! The bytes come through the bridge (`frame_doc.rs`), so from a window of the same origin. Still, nothing here trusts
//! them: what makes no sense ends the reading.
use super::host::Host;
use crate::dom::*;

/// What a record begins with. The children of a node are after it, up to `END`.
const END: u8 = 0;
const ELEMENT: u8 = 1;
const TEXT: u8 = 2;
const COMMENT: u8 = 3;
const DOCTYPE: u8 = 4;
const FRAGMENT: u8 = 5;
const DOCUMENT: u8 = 6;
/// The shadow tree of the element that it is in, and what is in a `<template>`.
const SHADOW: u8 = 7;
const CONTENT: u8 = 8;

/// How much of a tree goes along.
#[derive(Clone, Copy, PartialEq)]
pub enum Much {
    All,
    /// Only the node and its children, to see whether they can be somewhere.
    Top,
}

struct Out(Vec<u8>);
impl Out {
    fn num(&mut self, n: u32) {
        self.0.extend(n.to_le_bytes());
    }
    fn text(&mut self, s: &str) {
        self.num(s.len() as u32);
        self.0.extend(s.as_bytes());
    }
}
struct In<'a>(&'a [u8]);
impl<'a> In<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }
    fn num(&mut self) -> Option<u32> {
        let (b, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*b))
    }
    fn text(&mut self) -> Option<&'a str> {
        let n = self.num()? as usize;
        let (b, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        std::str::from_utf8(b).ok()
    }
}

/// Writes down `root` with all that is in it. `started` says which scripts must not run again. Also returns the nodes, in
/// the order in which `read` makes them.
fn write(d: &Dom, root: NodeId, much: Much, started: impl Fn(NodeId) -> bool) -> (Vec<u8>, Vec<NodeId>) {
    let (mut o, mut ids) = (Out(vec![]), vec![]);
    // Nodes with how deep they are, and 0 for the end of one: trees can be deeper than the stack.
    let mut todo = vec![(root, 0)];
    while let Some((n, deep)) = todo.pop() {
        if n == 0 {
            o.0.push(END);
            continue;
        }
        ids.push(n);
        let mut more = vec![];
        match &d.n(n).data {
            Data::Element(e) => {
                o.0.push(ELEMENT);
                o.text(e.tag.as_str());
                o.0.push(e.ns as u8);
                // What the policy of the page has said about it holds over there as well.
                let (nonce, mute) = (d.nonces.get(&n), d.mute.get(&n).map_or(&[][..], |l| l));
                o.0.push(started(n) as u8 | (d.barred.contains_key(&n) as u8) << 1 | (d.twice.contains_key(&n) as u8) << 2 | (nonce.is_some() as u8) << 3);
                nonce.into_iter().for_each(|t| o.text(t));
                o.num(mute.len() as u32);
                for (k, why) in mute {
                    o.text(k.as_str());
                    o.0.push(*why as u8);
                }
                o.0.push(e.checked.map_or(2, |c| c as u8));
                match d.odd.get(&n) {
                    Some(Odd::Name { space, prefix }) => {
                        o.0.push(1);
                        o.text(space);
                        o.text(prefix);
                    }
                    _ => o.0.push(0),
                }
                o.num(e.attrs.len() as u32);
                for (k, v) in &e.attrs {
                    o.text(k.as_str());
                    o.text(v);
                }
                let spaces = d.spaces.get(&n).map_or(&[][..], |l| l);
                o.num(spaces.len() as u32);
                for (k, s) in spaces {
                    o.text(k.as_str());
                    o.text(s);
                }
                match &e.value {
                    Some(v) => {
                        o.0.push(1);
                        o.text(v);
                    }
                    None => o.0.push(0),
                }
                [e.sel.0, e.sel.1].into_iter().for_each(|v| o.num(v as u32));
                [e.scroll.0, e.scroll.1].into_iter().for_each(|v| o.num(v.to_bits()));
                more.extend([e.content, e.shadow].into_iter().filter(|&t| t != 0 && much == Much::All));
            }
            Data::Text(t) => {
                o.0.extend([TEXT, matches!(d.odd.get(&n), Some(Odd::Cdata)) as u8]);
                o.text(t);
            }
            Data::Comment(t) => {
                let to = if let Some(Odd::Pi(to)) = d.odd.get(&n) { Some(to) } else { None };
                o.0.extend([COMMENT, to.is_some() as u8]);
                to.into_iter().for_each(|t| o.text(t));
                o.text(t);
            }
            Data::Doctype(t) => {
                o.0.push(DOCTYPE);
                o.text(t);
            }
            Data::Shadow { .. } if n != root => o.0.extend([SHADOW, d.shades.get(&n).copied().unwrap_or(0)]),
            Data::Fragment if n != root && d.n(n).parent == 0 => o.0.push(CONTENT),
            Data::Document => o.0.push(DOCUMENT),
            _ => o.0.push(FRAGMENT),
        }
        todo.push((0, 0));
        let at = todo.len();
        if much == Much::All || deep == 0 {
            more.extend(d.children(n));
        }
        todo.extend(more.into_iter().map(|c| (c, deep + 1)));
        todo[at..].reverse();
    }
    (o.0, ids)
}

/// Nodes that have come.
#[derive(Default)]
struct Came {
    /// All of them, the topmost one first.
    ids: Vec<NodeId>,
    started: Vec<NodeId>,
    /// Handlers that are attributes, like `onclick`, and say something.
    on: Vec<(NodeId, String)>,
}

/// Makes what `write` has written down, in no document yet. `None` if that is nothing of the kind: then nothing of it stays.
fn read(d: &mut Dom, b: &[u8]) -> Option<Came> {
    let mut c = Came::default();
    let ok = read_all(d, &mut In(b), &mut c).is_some();
    if !ok {
        c.ids.first().into_iter().for_each(|&n| d.free(n));
    }
    ok.then_some(c)
}
fn read_all(d: &mut Dom, i: &mut In, c: &mut Came) -> Option<()> {
    let mut open: Vec<NodeId> = vec![];
    loop {
        let kind = i.byte()?;
        if kind == END {
            open.pop()?;
            if open.is_empty() {
                // Nothing comes after the topmost node.
                return i.0.is_empty().then_some(());
            }
            continue;
        }
        let up = open.last().copied().unwrap_or(0);
        // Only the topmost node has nothing around it, and only some have something in them.
        if up != 0 && matches!(d.n(up).data, Data::Text(_) | Data::Comment(_) | Data::Doctype(_)) {
            return None;
        }
        let n = match kind {
            ELEMENT => element(d, i, c)?,
            TEXT => {
                let cdata = i.byte()? != 0;
                let n = d.text(i.text()?);
                if cdata {
                    d.odd.insert(n, Odd::Cdata);
                }
                n
            }
            COMMENT => {
                let to = if i.byte()? != 0 { Some(i.text()?) } else { None };
                let n = d.alloc(Data::Comment(i.text()?.into()));
                if let Some(to) = to {
                    d.odd.insert(n, Odd::Pi(to.into()));
                }
                n
            }
            DOCTYPE => d.alloc(Data::Doctype(i.text()?.into())),
            FRAGMENT if up == 0 => d.alloc(Data::Fragment),
            DOCUMENT if up == 0 => d.alloc(Data::Document),
            SHADOW => {
                let how = i.byte()?;
                if d.el(up)?.shadow != 0 {
                    return None;
                }
                let s = d.attach(up, how);
                d.new_shades.push(s);
                s
            }
            CONTENT => Some(d.el(up)?.content).filter(|&t| t != 0 && !c.ids.contains(&t))?,
            _ => return None,
        };
        c.ids.push(n);
        if up != 0 && !matches!(kind, SHADOW | CONTENT) {
            d.append(up, n);
        }
        open.push(n);
    }
}
fn element(d: &mut Dom, i: &mut In, c: &mut Came) -> Option<NodeId> {
    let tag = i.text()?;
    let ns = *[Ns::Html, Ns::Svg, Ns::MathMl, Ns::Other].get(i.byte()? as usize)?;
    let marks = i.byte()?;
    let nonce = if marks & 8 != 0 { Some(i.text()?) } else { None };
    let mut mute = vec![];
    for _ in 0..i.num()? {
        mute.push((Atom::new(i.text()?), *[Mute::Stopped, Mute::Replaced].get(i.byte()? as usize)?));
    }
    let checked = [Some(false), Some(true), None].get(i.byte()? as usize).copied()?;
    let name = if i.byte()? != 0 { Some((i.text()?, i.text()?)) } else { None };
    let mut attrs = vec![];
    for _ in 0..i.num()? {
        attrs.push((i.text()?, i.text()?));
    }
    let mut spaces = vec![];
    for _ in 0..i.num()? {
        spaces.push((Atom::new(i.text()?), i.text()?.into()));
    }
    let value = if i.byte()? != 0 { Some(i.text()?.to_string()) } else { None };
    let (sel, scroll) = ((i.num()? as usize, i.num()? as usize), (f32::from_bits(i.num()?), f32::from_bits(i.num()?)));

    let n = d.element(tag, ns);
    if marks & 1 != 0 {
        c.started.push(n);
    }
    c.on.extend(attrs.iter().filter(|a| a.0.starts_with("on") && !mute.iter().any(|m| m.0.as_str() == a.0)).map(|a| (n, a.0.to_string())));
    for (bit, l) in [(2, &mut d.barred), (4, &mut d.twice)] {
        if marks & bit != 0 {
            l.insert(n, ());
        }
    }
    if let Some(t) = nonce {
        d.nonces.insert(n, t.into());
    }
    if !mute.is_empty() {
        d.mute.insert(n, mute);
    }
    let e = d.el_mut(n)?;
    e.checked = checked;
    attrs.into_iter().for_each(|(k, v)| e.give(k, v));
    if value.is_some() || sel != (0, 0) || scroll != (0., 0.) {
        (e.value, e.sel, e.scroll) = (value, sel, scroll);
    }
    if let Some((space, prefix)) = name {
        d.odd.insert(n, Odd::Name { space: space.into(), prefix: prefix.into() });
    }
    if !spaces.is_empty() {
        d.spaces.insert(n, spaces);
    }
    Some(n)
}

/// What `read` needs to make `root` in another document, and which nodes that are, in the same order.
pub fn pack(h: &Host, root: NodeId, much: Much) -> (Vec<u8>, Vec<NodeId>) {
    let s = h.s.borrow();
    write(&h.doc.borrow().d, root, much, |n| s.started.contains(&n))
}
/// Makes the nodes of `pack` here: all of them, the topmost one first, and which attributes of them are handlers.
/// Then whether there are shadow trees among them.
pub fn unpack(h: &Host, b: &[u8]) -> Option<(Vec<NodeId>, Vec<(NodeId, String)>, bool)> {
    let c = read(&mut h.doc.borrow_mut().d, b)?;
    let shades = h.shaded();
    let mut s = h.s.borrow_mut();
    s.started.extend(&c.started);
    s.orphans.push(c.ids[0]);
    Some((c.ids, c.on, shades))
}
/// A copy of `root` for another document. It is made here first, so that it has what copies have.
pub fn copy(h: &Host, root: NodeId, deep: bool) -> Vec<u8> {
    let told = h.doc.borrow().d.new_shades.len();
    let n = h.doc.borrow_mut().d.clone_node(root, deep);
    h.copy_started(root, n);
    let (b, ids) = pack(h, n, Much::All);
    let mut s = h.s.borrow_mut();
    for n in &ids {
        s.started.remove(n);
    }
    let mut d = h.doc.borrow_mut();
    d.d.new_shades.truncate(told);
    d.d.free(n);
    b
}
/// Looks at what is in `b` without keeping it.
pub fn with<R>(h: &Host, b: &[u8], f: impl FnOnce(&Dom, NodeId) -> R) -> Option<R> {
    let mut d = h.doc.borrow_mut();
    let told = d.d.new_shades.len();
    let c = read(&mut d.d, b)?;
    let r = f(&d.d, c.ids[0]);
    d.d.new_shades.truncate(told);
    d.d.free(c.ids[0]);
    Some(r)
}
/// Whether the frame of the window `win`, or one around it, is in `n`: then `n` cannot go there.
pub fn frame_within(h: &Host, n: NodeId, win: u32) -> bool {
    let mut r = super::frames::node_of_win(h, super::frame_doc::kid_towards(h, win));
    let d = &h.doc.borrow().d;
    // Also by way of shadow trees.
    while r != 0 && !d.contains(n, r) {
        r = if let Data::Shadow { host } = d.n(d.root_of(r, false)).data { host } else { 0 };
    }
    r != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::Parser;

    fn parsed(d: &mut Dom, s: &str) -> NodeId {
        Parser::parse_fragment(d, "div", Ns::Html, s, true)
    }
    fn text(d: &Dom, n: NodeId) -> String {
        let mut o = String::new();
        d.serialize(n, false, &mut o);
        o
    }

    #[test]
    fn there_and_back() {
        let s = "<p id=\"a\" class=\"b c\" onclick=\"x()\">Å<b>1</b><!--c--></p><svg viewBox=\"0 0 1 1\"><path xlink:href=\"#a\"></path></svg><template><i>t</i></template><input value=\"1\">";
        let (mut a, mut b) = (Dom::new(), Dom::new());
        // The numbers of the nodes are not the same over there.
        b.text("x");
        let f = parsed(&mut a, s);
        let p = a.n(f).first;
        let field = a.n(f).last;
        let e = a.el_mut(field).unwrap();
        (e.value, e.checked, e.sel) = (Some("ö".into()), Some(true), (1, 1));
        let sh = a.attach(p, shade::CLOSED | shade::DECLARED);
        let t = a.text("s");
        a.append(sh, t);
        let (bytes, ids) = write(&a, f, Much::All, |n| n == p);
        let c = read(&mut b, &bytes).unwrap();
        assert_eq!((ids[0], ids.len()), (f, c.ids.len()));
        assert_eq!(text(&b, c.ids[0]), text(&a, f));
        let p2 = b.n(c.ids[0]).first;
        assert_eq!((c.started, c.on), (vec![p2], vec![(p2, "onclick".into())]));
        let e = b.el(b.n(c.ids[0]).last).unwrap();
        assert_eq!((e.value.as_deref(), e.checked, e.sel), (Some("ö"), Some(true), (1, 1)));
        let s2 = b.el(p2).unwrap().shadow;
        assert_eq!((b.shades[&s2], b.text_content(s2)), (shade::CLOSED | shade::DECLARED, "s".into()));
        assert_eq!(b.new_shades, [s2]);
        // Each node is at the place of the one that it was.
        for (x, y) in ids.iter().zip(&c.ids) {
            assert_eq!((a.tag(*x), a.text_of(*x)), (b.tag(*y), b.text_of(*y)));
        }
        let t = b.el(ids.iter().zip(&c.ids).find(|x| a.tag(*x.0) == "template").map(|x| *x.1).unwrap()).unwrap().content;
        assert_eq!(b.text_content(t), "t");
    }

    /// What a policy has said about a node goes with it: the style that does not count, the torn tag, the nonce, and the
    /// handlers that say nothing. What is cut off anywhere is nothing at all.
    #[test]
    fn what_a_policy_has_said() {
        let (mut a, mut b) = (Dom::new(), Dom::new());
        let f = parsed(&mut a, "<p onclick=\"x()\" onkeyup=\"y()\" onkeydown=\"y()\" style=\"color: red\"></p><b onclick=\"z()\"></b>");
        let (p, q) = (a.n(f).first, a.n(f).last);
        a.barred.insert(p, ());
        a.nonces.insert(p, "ö".into());
        let mute = vec![(Atom::new("onclick"), Mute::Stopped), (Atom::new("onkeydown"), Mute::Replaced)];
        a.mute.insert(p, mute.clone());
        a.twice.insert(q, ());
        let bytes = write(&a, f, Much::All, |_| false).0;
        let c = read(&mut b, &bytes).unwrap();
        let (p, q) = (b.n(c.ids[0]).first, b.n(c.ids[0]).last);
        assert_eq!(c.on, [(p, "onkeyup".to_string()), (q, "onclick".into())]);
        assert_eq!((b.barred.contains_key(&p), b.barred.contains_key(&q), b.twice.contains_key(&p), b.twice.contains_key(&q)), (true, false, false, true));
        assert_eq!((b.nonces.get(&p).map(|t| &t[..]), b.nonces.get(&q).is_some()), (Some("ö"), false));
        assert_eq!((b.mute.get(&p), b.mute.get(&q)), (Some(&mute), None));
        // A copy has the attributes, so it has the handler that a script has replaced as well.
        let r = b.clone_node(p, true);
        assert_eq!((b.mute.get(&r), b.handlers(r)), (Some(&mute[..1].to_vec()), vec![(r, "onkeyup"), (r, "onkeydown")]));
        for n in 0..bytes.len() {
            assert!(read(&mut b, &bytes[..n]).is_none(), "{n}");
        }
    }

    #[test]
    fn what_is_seldom() {
        let (mut a, mut b) = (Dom::new(), Dom::new());
        let doc = a.alloc(Data::Document);
        let (ty, e, cd, pi) = (a.alloc(Data::Doctype("x\0p\0s".into())), a.element("e", Ns::Other), a.text("<"), a.alloc(Data::Comment("d".into())));
        a.odd.insert(e, Odd::Name { space: "urn:x".into(), prefix: "p".into() });
        a.odd.insert(cd, Odd::Cdata);
        a.odd.insert(pi, Odd::Pi("to".into()));
        a.set_attr(e, "q:k", "v");
        a.spaces.insert(e, vec![(Atom::new("q:k"), "urn:q".into())]);
        [ty, pi, e].into_iter().for_each(|n| a.append(doc, n));
        a.append(e, cd);
        let c = read(&mut b, &write(&a, doc, Much::All, |_| false).0).unwrap();
        // Compared where both are.
        let l = c.ids.iter().map(|&n| b.n(n).data.clone()).map(|d| std::mem::discriminant(&d)).collect::<Vec<_>>();
        assert_eq!(l, [doc, ty, pi, e, cd].map(|n| std::mem::discriminant(&a.n(n).data)));
        assert_eq!((b.space(c.ids[3]), b.prefix(c.ids[3]), b.attr_space(c.ids[3], "q:k")), ("urn:x", "p", "urn:q"));
        assert_eq!((b.odd.get(&c.ids[2]), b.odd.get(&c.ids[4])), (Some(&Odd::Pi("to".into())), Some(&Odd::Cdata)));
        // Only the top: the element is there without its text.
        assert_eq!(write(&a, doc, Much::Top, |_| false).1, [doc, ty, pi, e]);
    }

    #[test]
    fn deep_and_broken() {
        let (mut a, mut b) = (Dom::new(), Dom::new());
        let top = a.element("div", Ns::Html);
        let mut at = top;
        for _ in 0..50_000 {
            let n = a.element("div", Ns::Html);
            a.append(at, n);
            at = n;
        }
        let (bytes, _) = write(&a, top, Much::All, |_| false);
        assert_eq!(read(&mut b, &bytes).unwrap().ids.len(), 50_001);

        let f = parsed(&mut a, "<p a=1>x</p><template>y</template>");
        let (bytes, _) = write(&a, f, Much::All, |_| false);
        let mut b = Dom::new();
        for n in 0..bytes.len() {
            assert!(read(&mut b, &bytes[..n]).is_none());
            let mut bad = bytes.clone();
            bad[n] ^= 0xff;
            // It may say something else, but it ends.
            if let Some(c) = read(&mut b, &bad) {
                b.free(c.ids[0]);
            }
        }
        // All that was made on the way is free again.
        assert_eq!(b.nodes.len() - b.free.len(), 2);
    }
}
