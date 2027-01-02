//! Keeping the box tree up to date: which boxes are made again after a change, and which
//! have to be laid out again because of it.
use super::*;
use std::collections::BinaryHeap;

/// Results for a box from before its contents changed.
struct Old {
    cache: Option<(Key, Size)>,
    sizes: Vec<(Key, Size)>,
    intr: Option<(f32, f32, f32)>,
    asked: u32,
}

#[derive(Default)]
struct Flow {
    /// Boxes to try on their own, deepest first.
    todo: BinaryHeap<(u32, BoxId)>,
    old: HashMap<BoxId, Old>,
}

/// What the changes in the tree and in styles come to.
#[derive(Default)]
struct Patch {
    /// Elements whose child boxes are collected again.
    scopes: Vec<NodeId>,
    /// Boxes with changed contents.
    flow: Vec<BoxId>,
    /// Boxes came, went or paint in another order.
    order: bool,
    /// Something other than colours changed.
    moved: bool,
}

/// Lays out the whole document from scratch.
#[cfg(test)]
pub fn layout(d: &mut Dom, st: &Stylist, fonts: &mut Fonts, res: &dyn Res, vw: f32, vh: f32) -> Layout {
    let mut l = Layout::default();
    l.update(d, st, fonts, res, (vw, vh), true);
    l
}

impl Layout {
    /// Forgets what only makes it faster to break lines again.
    pub fn rest(&mut self) {
        self.b.iter_mut().filter_map(|b| b.inl.as_mut()).for_each(|i| i.toks = None);
    }
    /// Runs `update`, and again while size containers came out different from what styles
    /// assumed. Returns whether boxes may have moved.
    pub fn flush(&mut self, d: &mut Dom, st: &mut Stylist, fonts: &mut Fonts, res: &dyn Res, size: (f32, f32), all: bool) -> bool {
        for i in 0..3 {
            if !self.update(d, st, fonts, res, size, all && i == 0) {
                return i > 0;
            }
            let mut cw = HashMap::default();
            for &b in &self.conts {
                let b = &self.b[b as usize];
                cw.insert(b.node, (b.w - b.bw[1] - b.bw[3] - b.pad[1] - b.pad[3], b.h - b.bw[0] - b.bw[2] - b.pad[0] - b.pad[2]));
            }
            if cw == st.cont_w || i == 2 {
                if self.again && i < 2 {
                    continue;
                }
                break;
            }
            if st.has_cont || crate::css::values::OF_CONTAINERS.load(std::sync::atomic::Ordering::Relaxed) {
                let gone = st.cont_w.keys().filter(|n| !cw.contains_key(n) && d.connected(**n));
                let list: Vec<_> = cw.iter().filter(|(n, size)| st.cont_w.get(n) != Some(size)).map(|c| c.0).chain(gone).copied().collect();
                list.into_iter().for_each(|n| d.restyle_below(n));
            }
            st.cont_w = cw;
            if d.dirty.is_empty() {
                break;
            }
            st.restyle(d);
            if d.moved.is_empty() {
                break;
            }
        }
        true
    }

    /// Brings boxes and positions up to date with the changes noted in `d.moved`, or with
    /// everything if `all` is set. Returns whether boxes may have moved.
    pub fn update(&mut self, d: &mut Dom, st: &Stylist, fonts: &mut Fonts, res: &dyn Res, (vw, vh): (f32, f32), all: bool) -> bool {
        let moved = std::mem::take(&mut d.moved);
        let ends = (d.html(), d.body());
        let all = std::mem::take(&mut d.relayout) || all || (vw, vh) != (self.vw, self.vh) || ends != self.ends || self.root == 0;
        self.pass += 1;
        (self.vw, self.vh, self.ends) = (vw, vh, ends);
        self.of.resize(d.nodes.len(), 0);
        let mut lx = Lx {
            d,
            st,
            fonts,
            res,
            b: std::mem::take(&mut self.b),
            of: std::mem::take(&mut self.of),
            free: std::mem::take(&mut self.free),
            counters: HashMap::default(),
            counts: self.counts,
            gen_images: self.gen_images,
            grids: std::mem::take(&mut self.grids),
            cuts: std::mem::take(&mut self.cuts),
            over: None,
            work: 0,
            waste: 0,
            vw,
            vh,
            view_overflow: self.view_overflow,
            view_rtl: self.view_rtl,
            pass: self.pass,
            root: self.root,
            built: vec![],
            force: HashSet::default(),
            gone: vec![],
            flips: vec![],
            grown: vec![],
            ph: None,
            held: std::mem::take(&mut self.held),
            turn: std::mem::take(&mut self.turn),
            ways: std::mem::take(&mut self.ways),
            marks: None,
        };
        let mut p = if all { None } else { lx.patch(&moved) };
        if p.is_none() {
            lx.build_all();
        }
        let done = p.get_or_insert(Patch { order: true, moved: true, ..Patch::default() });
        if done.order {
            self.order(&mut lx);
        }
        done.moved |= std::mem::take(&mut self.again);
        if done.moved {
            lx.flow(std::mem::take(&mut done.flow));
            lx.place_all(&self.pos);
        }
        let moved_boxes = done.moved;
        lx.bounds(&self.pos);
        if self.fit && lx.root != 0 {
            self.needs = lx.needs(&self.pos);
        }
        self.wide.clear();
        for &b in self.pos.iter().filter(|&&b| lx.is_abs(b) && !lx.b[b as usize].style.top) {
            let (mut p, end) = (lx.b[b as usize].parent, lx.b[b as usize].cp);
            while p != end && p != 0 {
                if pos::is_ctx(&lx.b, p) {
                    self.wide.insert(p);
                }
                p = lx.b[p as usize].parent;
            }
        }
        let built = std::mem::take(&mut lx.built);
        lx.free.append(&mut lx.gone);
        (self.b, self.of, self.free, self.grids, self.cuts) = (lx.b, lx.of, lx.free, lx.grids, lx.cuts);
        (self.held, self.turn, self.ways) = (lx.held, lx.turn, lx.ways);
        (self.counts, self.gen_images, self.view_overflow, self.view_rtl, self.root) = (lx.counts, lx.gen_images, lx.view_overflow, lx.view_rtl, lx.root);
        if moved_boxes {
            self.fixed = self.pos.iter().copied().filter(|&b| self.b[b as usize].style.position == Position::Fixed && self.b[b as usize].cp == 0).collect();
        }
        for n in moved.into_iter().chain(built) {
            d.nodes[n as usize].lay = 0;
        }
        if moved_boxes {
            self.follow(d, false);
        }
        moved_boxes
    }

    /// Walks the tree for stacking order and the other lists.
    fn order(&mut self, lx: &mut Lx) {
        self.stacks.clear();
        self.conts.clear();
        self.pos.clear();
        if lx.root != 0 {
            self.visit(lx, lx.root, 0);
        }
        for v in self.stacks.values_mut() {
            v.sort_by_key(|s| s.0);
        }
        self.has_sticky = self.pos.iter().any(|&b| lx.b[b as usize].style.position == Position::Sticky);
    }

    fn visit(&mut self, lx: &mut Lx, b: BoxId, mut ctx: BoxId) {
        let x = &lx.b[b as usize];
        if !x.special {
            return;
        }
        if x.style.position != Position::Static {
            self.pos.push(b);
        }
        if x.style.container && x.pseudo.is_none() && x.node != 0 {
            self.conts.push(b);
        }
        let own = pos::is_ctx(&lx.b, b);
        if b != lx.root && (own || x.style.position != Position::Static) {
            let (at, z) = if x.style.top { (0, i32::MAX) } else { (ctx, x.style.z.filter(|_| x.style.position != Position::Static || pos::in_flex(&lx.b, b)).unwrap_or(0)) };
            self.stacks.entry(at).or_default().push((z, b));
            if own {
                ctx = b;
            }
        }
        for i in 0..x.kids.len() {
            let k = lx.b[b as usize].kids[i];
            self.visit(lx, k, ctx);
        }
    }
}

impl Lx<'_> {
    fn build_all(&mut self) {
        self.b.clear();
        self.free.clear();
        self.of.fill(0);
        self.counters.clear();
        self.force.clear();
        self.gone.clear();
        self.grown.clear();
        self.cuts.clear();
        (self.counts, self.gen_images, self.view_overflow, self.root) = (false, false, Default::default(), 0);
        self.mk(0, Rc::new(Style::default()), Kind::Block, 0);
        let html = self.d.html();
        if html != 0 && self.style(html).is_some_and(|s| s.display != Display::None) {
            let mut out = vec![];
            self.build(html, 0, &mut out);
            self.root = out.first().copied().unwrap_or(0);
        }
    }

    /// Applies single changes to the boxes. `None` means that everything has to be made again.
    fn patch(&mut self, moved: &[NodeId]) -> Option<Patch> {
        let mut p = Patch::default();
        // Shadow trees with new or removed children.
        let mut shadows = vec![];
        for &n in moved {
            let bits = self.d.n(n).lay;
            if bits & (BUILD | KIDS) != 0 {
                // Any slot may show other children now.
                let shadow = self.d.el(n).map_or(0, |e| e.shadow);
                for r in [shadow, self.d.root_of(n, false)] {
                    if matches!(self.d.n(r).data, Data::Shadow { .. }) && !shadows.contains(&r) {
                        shadows.push(r);
                    }
                }
            }
            // Whether a broken image shows its text depends on its size.
            if bits & BUILD != 0 || bits & SIZE != 0 && ["img", "input", "object", "embed"].iter().any(|t| self.d.is_html(n, t)) {
                self.force.insert(n);
                self.scope(self.d.flat_parent(n), &mut p.scopes);
                continue;
            }
            if bits & (PAINT | MOVE | SIZE) != 0 {
                self.swap(n, bits, &mut p);
            }
            if bits & KIDS != 0 {
                self.scope(n, &mut p.scopes);
            }
        }
        for r in shadows {
            let mut c = self.d.next_in(r, r);
            while c != 0 {
                if self.d.tag(c) == "slot" {
                    self.scope(c, &mut p.scopes);
                }
                c = self.d.next_in(c, r);
            }
        }
        let ends = [self.d.html(), self.d.body()];
        if ends.iter().any(|&n| n != 0 && self.again(n)) || self.counts && !p.scopes.is_empty() {
            return None;
        }
        let had = self.counts;
        // Outer ones first: what they drop is not looked at again.
        let mut list: Vec<(u32, NodeId)> = vec![];
        for &n in &p.scopes {
            let (mut depth, mut top) = (0, n);
            while let Some(p) = Some(self.d.flat_parent(top)).filter(|p| *p != 0) {
                (depth, top) = (depth + 1, p);
            }
            if top == self.d.root {
                list.push((depth, n));
            }
        }
        list.sort_unstable();
        for (_, n) in list {
            let b = self.of[n as usize];
            if b == 0 || self.again(n) {
                continue;
            }
            let x = &mut self.b[b as usize];
            if x.fresh && x.seen == self.pass {
                // Made with everything inside for one of the outer ones.
                continue;
            }
            let (st, old) = (x.style.clone(), std::mem::take(&mut x.kids));
            x.inl = None;
            if self.b[b as usize].kind == Kind::Rep(Rep::Svg) {
                let kids = self.foreign(n, b);
                if old.is_empty() && kids.is_empty() {
                    continue;
                }
                self.b[b as usize].kids = kids;
            } else if !self.hides(b) {
                let mut kids = vec![];
                self.kids_into(n, b, &st, &mut kids);
                self.adopt(b, kids);
            }
            p.order |= old.iter().chain(&self.b[b as usize].kids).any(|&k| self.b[k as usize].special);
            old.into_iter().for_each(|k| self.release(k));
            p.flow.push(b);
        }
        if self.counts != had {
            return None;
        }
        p.flow.append(&mut self.flips);
        p.moved |= !p.flow.is_empty();
        Some(p)
    }

    /// Drops a box that is not in the tree any more, and those in it that found no other place.
    fn release(&mut self, b: BoxId) {
        if self.b[b as usize].seen != self.pass {
            for k in self.drop_box(b) {
                self.release(k);
            }
        }
    }
    pub(super) fn drop_box(&mut self, b: BoxId) -> Vec<BoxId> {
        let gone = self.b[0].style.clone();
        self.cuts.remove(&b);
        let x = &mut self.b[b as usize];
        if x.node != 0 && self.of[x.node as usize] == b {
            self.of[x.node as usize] = 0;
        }
        if x.seen != 0 {
            self.gone.push(b);
        }
        let cp = x.cp;
        (x.node, x.pseudo, x.kind, x.parent, x.cp, x.seen) = (0, None, Kind::Block, 0, 0, 0);
        (x.special, x.abs, x.cache, x.marker, x.inl, x.sizes) = (false, false, None, None, None, vec![]);
        x.style = gone;
        self.grow(cp);
        std::mem::take(&mut self.b[b as usize].kids)
    }

    /// Whether `n` needs a new box.
    fn again(&self, n: NodeId) -> bool {
        self.d.n(n).lay & BUILD != 0 || self.force.contains(&n)
    }

    /// Finds the box that has to collect its children again when those of `n` changed.
    fn scope(&mut self, mut n: NodeId, out: &mut Vec<NodeId>) {
        while n != 0 {
            if let Data::Shadow { host } = self.d.n(n).data {
                n = host;
            }
            let b = self.of[n as usize];
            if b == 0 {
                if self.style(n).is_none_or(|s| s.display != Display::Contents) {
                    // Without boxes of its own, but a form control may show its text.
                    while n != 0 && self.of[n as usize] == 0 {
                        n = self.d.flat_parent(n);
                    }
                    if n != 0 && self.b[self.of[n as usize] as usize].kind == Kind::Rep(Rep::Svg) {
                        if self.d.n(n).lay & BUILD == 0 && !out.contains(&n) {
                            out.push(n);
                        }
                        return;
                    }
                    if n == 0 || !matches!(self.d.tag(n), "select" | "textarea" | "option") {
                        return;
                    }
                    continue;
                }
            } else {
                if self.d.n(n).lay & BUILD != 0 {
                    // Has its own entry, or its parent has.
                    return;
                }
                let flat = |s: &Self| s.style(n).is_some_and(|s| matches!(s.display, Display::Inline | Display::Ruby));
                let field = self.d.is_html(n, "input") || self.d.is_html(n, "textarea") || self.d.is_html(n, "select") || self.d.is_html(n, "option");
                match self.b[b as usize].kind {
                    Kind::Rep(Rep::Svg) => {
                        if !out.contains(&n) {
                            out.push(n);
                        }
                        return;
                    }
                    Kind::Rep(_) | Kind::Br => return,
                    // What is inside belongs to the lines of an outer box.
                    Kind::Inline => {}
                    Kind::Block if flat(self) => {}
                    _ if field => {}
                    _ => {
                        if !out.contains(&n) {
                            out.push(n);
                        }
                        return;
                    }
                }
                self.force.insert(n);
            }
            n = self.d.flat_parent(n);
        }
    }

    /// Takes over the box that `n` had before, with all that is in it.
    pub(super) fn claim(&mut self, n: NodeId, parent: BoxId) -> bool {
        let b = self.of[n as usize];
        if b == 0 || self.again(n) {
            return false;
        }
        let x = &self.b[b as usize];
        if let Kind::Text(_) = x.kind {
            if !Rc::ptr_eq(&x.style, &self.b[parent as usize].style) {
                return false;
            }
        } else if x.style.display == Display::ListItem
            && (!matches!(x.style.list_style, ListStyle::None | ListStyle::Disc | ListStyle::Circle | ListStyle::Square | ListStyle::Shut | ListStyle::Open) || self.st.pseudos.get(&(n, Pseudo::Marker)).is_some_and(|p| p.content.is_some()))
        {
            // Its number may be another one now.
            let st = x.style.clone();
            if st.list_inside {
                return false;
            }
            self.b[b as usize].marker = self.marker_text(n, &st);
        }
        let x = &mut self.b[b as usize];
        (x.seen, x.fresh) = (self.pass, false);
        self.attach(b, parent);
        true
    }

    /// Gives the box of `n` its new style, which left the shape of the tree alone.
    fn swap(&mut self, n: NodeId, bits: u8, p: &mut Patch) {
        let Some(mut st) = self.style(n).cloned() else { return };
        let b = self.of[n as usize];
        if b == 0 {
            if st.display == Display::Contents {
                self.scope(n, &mut p.scopes);
            }
            return;
        }
        let x = &self.b[b as usize];
        if self.b[x.parent as usize].kind == Kind::Rep(Rep::Svg) {
            st = Self::foreign_style(&st);
        } else if st.clips() && !x.style.clips() {
            // The viewport took over this element's overflow.
            st = Rc::new(Style { overflow_x: Overflow::Visible, overflow_y: Overflow::Visible, ..(*st).clone() });
        }
        if bits & (SIZE | MOVE) == 0 {
            // It stays beside its anchor.
            st = self.stays(b, st);
        }
        self.restyle(b, st, p);
        let x = &self.b[b as usize];
        let (inline, parent, cp) = (matches!(x.kind, Kind::Inline), x.parent, x.cp);
        if inline {
            if let Some(i) = &mut self.b[cp as usize].inl {
                i.rects.set(None);
            }
            self.grow(cp);
        }
        if bits & SIZE != 0 {
            self.note(b);
            self.forget(b);
            if !self.is_abs(b) {
                p.flow.push(parent);
            }
        } else if bits & MOVE != 0 && inline {
            p.flow.push(parent);
        }
        p.moved |= bits & (SIZE | MOVE) != 0;
    }

    /// Puts style `st` on `b` and passes it on to the boxes inside that have none of their own.
    fn restyle(&mut self, b: BoxId, st: Rc<Style>, p: &mut Patch) {
        let x = &mut self.b[b as usize];
        let node = x.node;
        // Inline boxes with blocks inside were turned into blocks.
        let turned = matches!(x.kind, Kind::Block) && matches!(st.display, Display::Inline | Display::Ruby);
        let new = if turned { split_style(&st) } else { st.clone() };
        // What is part of a line does less than what its style says.
        let (was, is) = [&x.style, &new].map(|s| (s.stacking(), s.stacking_inline(), s.z)).into();
        // So does one with blocks inside: what is outside of the flow may have another box to be placed in.
        let held = |s: &Style| [(true, true), (true, false), (false, true), (false, false)].map(|(fixed, inline)| s.holds(fixed, inline));
        p.moved |= held(&x.style) != held(&new);
        // An anchor that is turned takes along what goes by it.
        p.moved |= self.ways.contains(&b) && pos::own_matrix(&x.style, 100., 100.) != pos::own_matrix(&new, 100., 100.);
        x.style = new;
        x.special |= !matches!(x.kind, Kind::Br) && (st.stacking() || st.z.is_some());
        if let Some(i) = &mut x.inl {
            i.rects.set(None);
        }
        if was != is {
            p.order = true;
            if matches!(x.kind, Kind::Inline) {
                // Fragments know the layer they are painted in.
                p.moved = true;
                p.flow.push(x.parent);
            }
        }
        self.grow(b);
        self.note(b);
        for k in self.b[b as usize].kids.clone() {
            self.restyle_kid(k, node, &st, &st, p);
        }
    }
    /// `up` is the style of the element, `st` that of the anonymous box around `k`, if any.
    fn restyle_kid(&mut self, k: BoxId, node: NodeId, up: &Rc<Style>, st: &Rc<Style>, p: &mut Patch) {
        let x = &self.b[k as usize];
        match (&x.kind, x.pseudo) {
            (Kind::Text(_), _) => {
                if x.node == 0 && self.d.is_html(node, "option") && self.b[x.parent as usize].node == node && self.b[x.parent as usize].pseudo.is_none() {
                    self.b[k as usize].style = Rc::new(Style { ws_pre: true, ..Style::anon(up) });
                } else if x.node == 0 {
                    self.b[k as usize].style = st.clone();
                } else if self.d.flat_parent(x.node) == node {
                    self.b[k as usize].style = up.clone();
                }
            }
            (Kind::Inline, Some(Pseudo::Marker)) if x.node == node => {
                let s = self.st.pseudos.get(&(node, Pseudo::Marker)).unwrap_or(up);
                let s = Rc::new(Style { display: Display::Inline, ..Style::anon(s) });
                self.restyle(k, s, p);
            }
            (_, Some(e)) if x.node == node => {
                if let Some(s) = self.st.pseudos.get(&(node, e)).cloned() {
                    let s = self.stays(k, s);
                    self.restyle(k, s, p);
                }
            }
            _ if x.node == 0 => {
                let field = self.d.is_html(node, "input") || self.d.is_html(node, "textarea");
                let s = if field || self.d.is_html(node, "select") || x.style.display == Display::InlineBlock {
                    let hint = self.st.pseudos.get(&(node, Pseudo::Placeholder)).filter(|_| field && self.d.attr(node, "placeholder").is_some() && crate::css::select::control_value(self.d, node).is_empty());
                    let mut s = (*x.style).clone();
                    s.repaint_from(hint.unwrap_or(up));
                    s
                } else {
                    Style { display: x.style.display, ..Style::anon(up) }
                };
                let s = Rc::new(s);
                let x = &mut self.b[k as usize];
                x.style = s.clone();
                if let Some(i) = &mut x.inl {
                    i.rects.set(None);
                }
                let inner = if field || self.d.is_html(node, "select") { &s } else { up };
                let kids = x.kids.clone();
                self.grow(k);
                for c in kids {
                    self.restyle_kid(c, node, up, inner, p);
                }
            }
            _ => {}
        }
    }

    pub(super) fn forget(&mut self, b: BoxId) {
        let x = &mut self.b[b as usize];
        (x.cache, x.intr) = (None, None);
        x.sizes.clear();
    }

    /// Lays out what depends on the contents of `seeds`, and the root box in any case.
    fn flow(&mut self, seeds: Vec<BoxId>) {
        if self.root == 0 {
            return;
        }
        let mut f = Flow::default();
        for b in seeds {
            if self.b[b as usize].seen != 0 {
                self.spoil(b, &mut f);
            }
        }
        while let Some((_, b)) = f.todo.pop() {
            let old = f.old.remove(&b).unwrap();
            if !self.settle(b, old) {
                self.spoil(self.b[b as usize].parent, &mut f);
            }
        }
        let (root, vw, vh) = (self.root, self.vw, self.vh);
        self.view_rtl = [self.d.body(), self.d.html()].into_iter().find(|n| *n != 0).and_then(|n| self.style(n)).is_some_and(|s| s.rtl);
        self.edges(root, vw);
        let w = self.flow_w(root, vw, vw - self.mw(root), Some(vh));
        let h = self.def_h(root, w, Some(vh));
        self.layout(root, w, h, Some(vh), None);
        let m = self.b[root as usize].m;
        let free = vw - w - m[1] - m[3];
        let auto = |i: usize| self.b[root as usize].style.margin[i].is_auto();
        let x = m[3] + match (auto(3), auto(1)) {
            (true, true) if free > 0. => free / 2.,
            (true, false) if free > 0. => free,
            (false, true) if free > 0. => 0.,
            _ if self.view_rtl => free,
            _ => 0.,
        };
        self.put(root, x, m[0]);
    }

    /// Drops the results that a change inside `b` makes invalid, up to the next box that
    /// may keep its size.
    fn spoil(&mut self, mut b: BoxId, f: &mut Flow) {
        while b != 0 {
            if self.is_abs(b) || b == self.root {
                return self.forget(b);
            }
            if self.is_bfc(b) && !matches!(self.b[b as usize].kind, Kind::Cell { .. } | Kind::Row | Kind::RowGroup | Kind::Col { .. } | Kind::Inline | Kind::Rep(_)) {
                if !f.old.contains_key(&b) {
                    let x = &mut self.b[b as usize];
                    let sizes = x.sizes.drain(..).filter(|s| s.2 == x.asked).map(|s| (s.0, s.1)).collect();
                    f.old.insert(b, Old { cache: x.cache, sizes, intr: x.intr, asked: x.asked });
                    let (mut depth, mut p) = (0, b);
                    while p != 0 {
                        (depth, p) = (depth + 1, self.b[p as usize].parent);
                    }
                    f.todo.push((depth, b));
                }
                return self.forget(b);
            }
            self.forget(b);
            b = self.b[b as usize].parent;
        }
    }

    /// Lays out `b` alone. Returns whether every size its parent saw came out as before, so
    /// that nothing around it has to be looked at.
    fn settle(&mut self, b: BoxId, old: Old) -> bool {
        let Some((key, size)) = old.cache else { return false };
        if old.sizes.len() >= MAX_SIZES || self.relied_on(b, old.asked) || self.in_columns(b) {
            return false;
        }
        let x = &self.b[b as usize];
        let (w, h) = (x.w, x.h);
        let mut same = !x.tall && old.intr.is_none_or(|r| {
            self.intrinsic(b);
            self.b[b as usize].intr == Some(r)
        });
        let last = (key, size);
        for (k, s) in old.sizes.iter().filter(|s| **s != last).chain([&last]) {
            same = same && {
                self.layout(b, k.w, k.h, k.cb_h, None);
                let x = &self.b[b as usize];
                s.same(x.h, x.base, x.last_base)
            };
        }
        if same {
            let x = &mut self.b[b as usize];
            (x.w, x.h, x.asked) = (w, h, old.asked);
            x.sizes = old.sizes.into_iter().map(|(k, s)| (k, s, old.asked, self.pass)).collect();
        }
        same
    }

    /// Whether a box around `b` keeps a size from a pass before the one that last asked the box
    /// in it. It may come from sizes that are forgotten and cannot be compared any more.
    fn relied_on(&self, mut b: BoxId, mut asked: u32) -> bool {
        while b != self.root && !self.is_abs(b) {
            b = self.b[b as usize].parent;
            let x = &self.b[b as usize];
            if b == 0 || x.sizes.iter().any(|s| s.2 == x.asked && s.3 < asked) {
                return b != 0;
            }
            asked = x.asked;
        }
        false
    }
}
