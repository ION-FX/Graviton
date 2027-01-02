//! Hit testing, carets and text extraction on a finished layout.
use super::*;

impl Layout {
    /// Whether the user can scroll the viewport horizontally / vertically.
    pub fn root_scrolls(&self, d: &Dom) -> (bool, bool) {
        if self.covered(d) != 0 || d.no_scroll {
            return (false, false);
        }
        let f = |o| !matches!(o, Overflow::Hidden | Overflow::Clip);
        (f(self.view_overflow.0), f(self.view_overflow.1))
    }

    /// The box that fills the screen and hides the page, if there is one.
    pub fn covered(&self, d: &Dom) -> BoxId {
        d.full.last().map(|&n| self.box_of(n)).filter(|&b| b != 0 && self.b[b as usize].style.top).unwrap_or(0)
    }

    /// Element that owns a box (host element for pseudo and anonymous boxes).
    pub fn owner(&self, d: &Dom, mut b: BoxId) -> NodeId {
        while b != 0 {
            let n = self.b[b as usize].node;
            if n != 0 && d.el(n).is_some() {
                return n;
            }
            b = self.b[b as usize].parent;
        }
        0
    }

    /// All elements at viewport point (x, y), the topmost first.
    pub fn hits(&self, d: &Dom, x: f32, y: f32) -> Vec<NodeId> {
        *self.every.borrow_mut() = Some(vec![]);
        let last = self.hit(d, x, y);
        let mut out = vec![];
        for b in self.every.take().into_iter().flatten().chain([last]) {
            let n = self.owner(d, b);
            if n != 0 && !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }
    /// Whether the box `b` at the point ends the search.
    fn found(&self, b: BoxId) -> bool {
        self.every.borrow_mut().as_mut().map(|l| l.push(b)).is_none()
    }

    /// Topmost box at viewport point (x, y).
    pub fn hit(&self, d: &Dom, x: f32, y: f32) -> BoxId {
        if self.root == 0 {
            return 0;
        }
        let empty = vec![];
        let st = self.stacks.get(&0).unwrap_or(&empty);
        for &(z, b) in st.iter().rev() {
            if z >= 0 {
                let h = self.hit_layer(d, b, x, y);
                if h != 0 {
                    return h;
                }
            }
        }
        let (sx, sy) = self.scroll_of(d, 0);
        let r = &self.b[self.root as usize];
        let h = self.hit_box(d, self.root, x + sx - r.x, y + sy - r.y);
        if h != 0 {
            return h;
        }
        for &(z, b) in st.iter().rev() {
            if z < 0 {
                let h = self.hit_layer(d, b, x, y);
                if h != 0 {
                    return h;
                }
            }
        }
        self.root
    }

    fn hit_layer(&self, d: &Dom, b: BoxId, x: f32, y: f32) -> BoxId {
        if self.away(b) {
            return 0;
        }
        let e = &self.b[b as usize];
        // A menu that `clip-path` closes is not in the way.
        if e.style.clip_path != ClipPath::None && !matches!(e.kind, Kind::Inline) {
            let at = self.to_view(d, b).invert().map(|m| m.apply(x, y));
            if at.is_some_and(|at| crate::paint::clip_outline(&e.style.clip_path, &Rect::new(0., 0., e.w, e.h)).is_some_and(|p| !p.covers(at.0, at.1))) {
                return 0;
            }
        }
        if let Some(r) = e.style.clip_rect(e.w, e.h) {
            let Some((x, y)) = self.to_view(d, b).invert().map(|m| m.apply(x, y)) else { return 0 };
            if !r.contains(x, y) {
                return 0;
            }
        }
        let ctx = self.is_ctx(b);
        let empty = vec![];
        let st = if ctx { self.stacks.get(&b).unwrap_or(&empty) } else { &empty };
        for &(z, k) in st.iter().rev() {
            if z >= 0 {
                let h = self.hit_layer(d, k, x, y);
                if h != 0 {
                    return h;
                }
            }
        }
        let own = 'own: {
            if !self.unclipped(d, b, x, y) {
                break 'own 0;
            }
            if matches!(e.kind, Kind::Inline) {
                let c = e.cp;
                let Some(m) = self.to_view(d, c).invert() else { break 'own 0 };
                let (lx, ly) = m.apply(x, y);
                break 'own self.hit_lines(d, c, lx, ly, b);
            }
            let Some(m) = self.to_view(d, b).invert() else { break 'own 0 };
            let (lx, ly) = m.apply(x, y);
            self.hit_box(d, b, lx, ly)
        };
        // Its own background is below everything.
        if own != 0 && own != b {
            return own;
        }
        for &(z, k) in st.iter().rev() {
            if z < 0 {
                let h = self.hit_layer(d, k, x, y);
                if h != 0 {
                    return h;
                }
            }
        }
        own
    }

    /// Whether no clipping ancestor hides viewport point (x, y) from `b`.
    fn unclipped(&self, d: &Dom, b: BoxId, x: f32, y: f32) -> bool {
        let mut p = self.b[b as usize].cp;
        while p != 0 {
            let e = &self.b[p as usize];
            let cut = e.style.clip_rect(e.w, e.h);
            if e.style.clips() || cut.is_some() {
                let Some(m) = self.to_view(d, p).invert() else { return false };
                let (lx, ly) = m.apply(x, y);
                if e.style.clips() && !Rect::new(0., 0., e.w, e.h).inset(e.bw).contains(lx, ly) || cut.is_some_and(|r| !r.contains(lx, ly)) {
                    return false;
                }
            }
            p = e.cp;
        }
        true
    }

    /// (x, y) relative to the border box of `b`.
    fn hit_box(&self, d: &Dom, b: BoxId, x: f32, y: f32) -> BoxId {
        let e = &self.b[b as usize];
        let own = Rect::new(0., 0., e.w, e.h);
        if !e.style.clips() || own.inset(e.bw).contains(x, y) {
            let (sx, sy) = if b == self.root { (0., 0.) } else { self.scroll_of(d, b) };
            for back in [false, true] {
                let h = self.hit_flow(d, b, x + sx, y + sy, back);
                if h != 0 {
                    return h;
                }
            }
        }
        self.hit_own(b, x, y)
    }

    /// What is in the flow of `b`, in the order of painting: text and floats are above the backgrounds of blocks.
    fn hit_flow(&self, d: &Dom, b: BoxId, x: f32, y: f32, back: bool) -> BoxId {
        let e = &self.b[b as usize];
        let at = |k: BoxId| {
            let c = &self.b[k as usize];
            (!self.is_layer(k) && c.ink.contains(x - c.x, y - c.y) && !self.away(k)).then_some((x - c.x, y - c.y))
        };
        if let Some(i) = &e.inl {
            if back {
                return 0;
            }
            let h = self.hit_lines(d, b, x, y, 0);
            if h != 0 {
                return h;
            }
            let floats = i.items.iter().rev().filter_map(|t| if let Item::Float(k) = *t { Some(k) } else { None });
            return floats.filter_map(|k| at(k).map(|(x, y)| self.hit_box(d, k, x, y))).find(|h| *h != 0).unwrap_or(0);
        }
        for &k in e.kids.iter().rev() {
            let Some((x, y)) = at(k) else { continue };
            let c = &self.b[k as usize];
            // Items are painted one after the other, each with all that is in it.
            let h = if c.style.float != Float::None || matches!(e.kind, Kind::Flex | Kind::Grid) {
                if back { 0 } else { self.hit_box(d, k, x, y) }
            } else {
                let inside = !c.style.clips() || Rect::new(0., 0., c.w, c.h).inset(c.bw).contains(x, y);
                let (sx, sy) = self.scroll_of(d, k);
                match if inside { self.hit_flow(d, k, x + sx, y + sy, back) } else { 0 } {
                    0 if back || matches!(c.kind, Kind::Rep(_)) => self.hit_own(k, x, y),
                    h => h,
                }
            };
            if h != 0 {
                return h;
            }
        }
        0
    }

    fn hit_own(&self, b: BoxId, x: f32, y: f32) -> BoxId {
        let e = &self.b[b as usize];
        let own = Rect::new(0., 0., e.w, e.h);
        if self.cuts.get(&b).is_some_and(|c| !c.parts.is_empty() && !c.parts.iter().any(|p| p.0.contains(x, y))) {
            return 0;
        }
        if own.contains(x, y) && e.style.pointer_events && e.style.visible && !(e.node == 0 && e.pseudo.is_none()) {
            // Rounded corners do not catch clicks.
            let r = crate::paint::radii(&e.style, e.w, e.h);
            let out = |cx: f32, cy: f32, q: (f32, f32)| q.0 > 0. && ((x - cx) / q.0).powi(2) + ((y - cy) / q.1).powi(2) > 1.;
            let corner = (x < r[0].0 && y < r[0].1 && out(r[0].0, r[0].1, r[0]))
                || (x > e.w - r[1].0 && y < r[1].1 && out(e.w - r[1].0, r[1].1, r[1]))
                || (x > e.w - r[2].0 && y > e.h - r[2].1 && out(e.w - r[2].0, e.h - r[2].1, r[2]))
                || (x < r[3].0 && y > e.h - r[3].1 && out(r[3].0, e.h - r[3].1, r[3]));
            if !corner && self.found(b) {
                return b;
            }
        }
        0
    }

    fn hit_lines(&self, d: &Dom, b: BoxId, x: f32, y: f32, only: BoxId) -> BoxId {
        let Some(i) = &self.b[b as usize].inl else { return 0 };
        for f in i.lines.iter().rev().flat_map(|l| l.frags.iter().rev()) {
            if f.layer != only {
                continue;
            }
            if let FragKind::Atom = f.k {
                if !self.is_layer(f.b) {
                    let h = self.hit_box(d, f.b, x - f.x, y - f.y);
                    if h != 0 {
                        return h;
                    }
                }
                continue;
            }
            let s = &self.b[f.b as usize].style;
            if Rect::new(f.x, f.y, f.w, f.h).contains(x, y) && s.pointer_events && s.visible && self.found(f.b) {
                return f.b;
            }
        }
        0
    }

    /// Byte offset in the container's text nearest to a point in its coordinates.
    pub fn text_at(&self, b: BoxId, x: f32, y: f32) -> u32 {
        let Some(i) = &self.b[b as usize].inl else { return 0 };
        let Some(l) = i.lines.iter().find(|l| y < l.y + l.h).or(i.lines.last()) else { return 0 };
        // A line without text is one newline after the line before.
        let mut best = (f32::MAX, 0);
        for (k, p) in i.lines.iter().enumerate().take_while(|(_, p)| p.y <= l.y) {
            let end = p.frags.iter().filter_map(|f| if let FragKind::Text { e, .. } = &f.k { Some(*e) } else { None }).max();
            best.1 = end.unwrap_or(best.1 + (k > 0 && i.text.as_bytes().get(best.1 as usize) == Some(&b'\n')) as u32);
        }
        for f in &l.frags {
            if let FragKind::Text { .. } = &f.k {
                // Where text turns around, two places are the same, and the one on this side of it counts.
                let far = if i.order.is_some() && (x < f.x || x > f.x + f.w) { 0.01 } else { 0. };
                f.stops(&i.text, |px, at| {
                    let d = (f.x + px - x).abs() + far;
                    if d < best.0 {
                        best = (d, at);
                    }
                });
            }
        }
        best.1
    }

    /// Caret geometry (x, y, height) for a byte offset, in container coordinates.
    pub fn caret(&self, b: BoxId, at: u32) -> (f32, f32, f32) {
        self.caret_in(b, at, 0)
    }
    /// The same in the text of one box, if `own` is not 0.
    pub fn caret_in(&self, b: BoxId, at: u32, own: BoxId) -> (f32, f32, f32) {
        let e = &self.b[b as usize];
        let Some(i) = &e.inl else { return (0., 0., e.h) };
        let mut r = i.lines.first().map_or((e.pad[3], 0., e.h), |l| (l.x, l.y, l.h));
        let (mut end, mut sure) = (0, false);
        for (k, l) in i.lines.iter().enumerate() {
            let mut any = false;
            for f in &l.frags {
                if let FragKind::Text { s, e, .. } = &f.k {
                    any = true;
                    // Where one text ends and the next starts, the caret is at the start of that.
                    if at >= *s && at <= *e && (at < *e || !sure) && (own == 0 || own == f.b) {
                        r = (f.x + f.x_of(&i.text, at), l.y, l.h);
                        sure = at < *e;
                    }
                    end = end.max(*e);
                }
            }
            // An empty line after a newline has no fragments of its own.
            if !any && at > end && k > 0 {
                end += 1;
                r = (l.x, l.y, l.h);
            }
        }
        r
    }

    /// Where a line of the text in `b` starts and where it ends, which is the other way round if it runs to the left.
    pub fn sides(&self, b: BoxId, l: &Line) -> (f32, f32) {
        let e = &self.b[b as usize];
        let first = l.frags.iter().filter_map(|f| if let FragKind::Text { s, .. } = &f.k { Some(*s) } else { None }).min();
        let back = first.map_or(e.style.rtl, |s| self.back(b, s));
        let (x0, x1) = l.frags.iter().fold((f32::MAX, f32::MIN), |a, f| (a.0.min(f.x), a.1.max(f.x + f.w)));
        match (l.frags.is_empty(), back) {
            (true, _) => (l.x, l.x),
            (_, true) => (x1, x0),
            _ => (l.x, x1),
        }
    }

    /// Whether the paragraph with that byte of the text in `b` runs from right to left.
    pub fn back(&self, b: BoxId, at: u32) -> bool {
        let e = &self.b[b as usize];
        let i = e.inl.as_ref().filter(|i| !i.text.is_empty());
        i.map_or(e.style.rtl, |i| i.order.as_ref().is_some_and(|o| o.at(at.min(i.text.len() as u32 - 1)) & super::bidi::BACK != 0))
    }
    /// The bytes at which the line with the caret for `at` starts and ends.
    pub fn row(&self, b: BoxId, at: u32) -> (u32, u32) {
        let y = self.caret(b, at).1;
        let l = self.b[b as usize].inl.iter().flat_map(|i| &i.lines).find(|l| l.y == y);
        let own = l.iter().flat_map(|l| &l.frags).filter_map(|f| if let FragKind::Text { s, e, .. } = &f.k { Some((*s, *e)) } else { None });
        own.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).unwrap_or((at, at))
    }

    /// Inline container holding the text of a form field.
    pub fn field_text(&self, n: NodeId) -> BoxId {
        let b = self.box_of(n);
        if b == 0 { 0 } else { self.b[b as usize].kids.first().copied().unwrap_or(0) }
    }

    /// Selection of a text field as byte offsets into its rendered text.
    pub fn input_sel(&self, d: &Dom, n: NodeId) -> Option<(u32, u32)> {
        let e = d.el(n)?;
        let v = crate::css::select::control_value(d, n);
        let dots = d.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("password"));
        let conv = |c: usize| -> u32 {
            if dots { (c.min(v.chars().count()) * '•'.len_utf8()) as u32 } else { v.char_indices().nth(c).map_or(v.len(), |x| x.0) as u32 }
        };
        Some((conv(e.sel.0), conv(e.sel.1)))
    }

    pub fn text_of_ranges(&self, r: &[(BoxId, u32, u32)]) -> String {
        let mut out = String::new();
        let mut last = 0;
        for &(b, a, z) in r {
            let c = self.b[b as usize].cp;
            let Some(i) = &self.b[c as usize].inl else { continue };
            for it in &i.items {
                if let Item::Text { b: k, s, e } = it {
                    if *k == b {
                        let t = &i.text[*s as usize..*e as usize];
                        let (a, z) = ((a as usize).min(t.len()), (z as usize).min(t.len()));
                        if last != 0 && last != c {
                            out.push('\n');
                        }
                        last = c;
                        out.push_str(t.get(a..z).unwrap_or(""));
                    }
                }
            }
        }
        out
    }
}

impl Layout {
}
