//! Inline formatting: whitespace, tokens, line breaking and vertical alignment.
use super::block::Bfc;
use super::*;
use crate::gfx::font::Metrics;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TK {
    Word,
    Space,
    Open,
    Close,
    Atom,
    Float,
    Abs,
    Br,
}

#[derive(Clone, Debug)]
pub struct Tok {
    k: TK,
    b: BoxId,
    s: u32,
    e: u32,
    g: Rc<[Glyph]>,
    w: f32,
    /// How far apart the tab stops are for a tab, and the hyphen's width for a word that shows one
    /// if the line ends after it.
    x: f32,
    /// A line may end right after this token.
    brk: bool,
    done: bool,
}
impl Tok {
    /// Puts what comes next elsewhere.
    fn nudge(&mut self, d: f32) {
        if d != 0. && !self.g.is_empty() {
            let mut g = self.g.to_vec();
            g.last_mut().unwrap().adv += d;
            (self.g, self.w) = (g.into(), self.w + d);
        }
    }
}

pub(super) fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff01..=0xff60 | 0x1f300..=0x1faff | 0x20000..=0x3ffff)
}
fn no_start(c: char) -> bool {
    "、。，．：；！？」』）】〕〉》々…‥–-‐!),.:;?]}%/|'\"«»“”‘’\u{a0}\u{2009}\u{2060}\u{3000}".contains(c)
}
fn no_end(c: char) -> bool {
    "「『（【〔〈《([{$".contains(c)
}
/// Break opportunity between two adjacent non-space characters. `keep` is `word-break: keep-all`.
pub(super) fn may_break(p: Option<char>, a: char, b: char, keep: bool) -> bool {
    match a {
        '\u{200b}' | '\u{ad}' => true,
        '-' | '\u{2010}' if b == '-' => true,
        '?' if b == '-' => true,
        _ if no_start(b) || no_end(a) || a == '\u{200d}' || crate::gfx::font::invisible(b) || crate::gfx::emoji::is_skin(b) => false,
        '-' | '\u{2010}' => !b.is_ascii_digit() || p.is_some_and(|p| p.is_alphanumeric()),
        '\u{2013}' | '\u{2014}' | '…' | '?' => (a, b) != ('\u{2014}', '\u{2014}'),
        '!'..='~' if matches!(b, '(' | '[' | '{' | '<') => !a.is_alphanumeric() && !"'$/<@^_`".contains(a),
        '\'' | '"' | '«' | '»' | '“' | '”' | '‘' | '’' | '„' | '\u{a0}' | '\u{2060}' => false,
        _ => b == '\u{2014}' || (cjk(a) || cjk(b)) && !(keep && a.is_alphanumeric() && b.is_alphanumeric()),
    }
}
/// The distance from `x` to the next tab stop.
fn to_stop(x: f32, tab: f32, n: f32) -> f32 {
    let d = tab - x.rem_euclid(tab);
    // Less than half a space would be hard to see.
    if d < tab / n / 2. { d + tab } else { d }
}

struct Open {
    b: BoxId,
    /// Index of its box fragment on the current line.
    f: usize,
    shift: f32,
    rel: (f32, f32),
    layer: BoxId,
}

struct Vm {
    m: Metrics,
    top: f32,
    bot: f32,
}

impl Lx<'_> {
    /// Collects a block's inline-level descendants into one context, collapsing whitespace.
    pub(super) fn inline_ctx(&mut self, b: BoxId) {
        let mut inl = Inl::default();
        let mut space = true;
        for k in self.b[b as usize].kids.clone() {
            self.collect(k, b, &mut inl, &mut space);
        }
        inl.text.shrink_to_fit();
        inl.items.shrink_to_fit();
        self.b[b as usize].inl = Some(Box::new(inl));
    }

    fn collect(&mut self, k: BoxId, ifc: BoxId, inl: &mut Inl, space: &mut bool) {
        if !self.is_abs(k) {
            self.b[k as usize].cp = ifc;
        }
        let kind = self.b[k as usize].kind.clone();
        match kind {
            Kind::Text(t) => {
                let st = self.b[k as usize].style.clone();
                let s = inl.text.len() as u32;
                if st.ws_pre {
                    if t.contains('\r') {
                        inl.text.push_str(&t.replace("\r\n", "\n").replace('\r', "\n"));
                    } else {
                        inl.text.push_str(&t);
                    }
                    if !st.ws_lines {
                        // Single-line fields keep spaces but no line breaks.
                        let tail = inl.text.split_off(s as usize).replace('\n', " ");
                        inl.text.push_str(&tail);
                    }
                    *space = false;
                } else {
                    for c in t.chars() {
                        match c {
                            '\n' if st.ws_lines => {
                                while inl.text.len() > s as usize && inl.text.ends_with(' ') {
                                    inl.text.pop();
                                }
                                inl.text.push('\n');
                                *space = true;
                            }
                            ' ' | '\n' | '\t' | '\r' | '\x0c' => {
                                if !*space {
                                    inl.text.push(' ');
                                    *space = true;
                                }
                            }
                            c => {
                                inl.text.push(c);
                                *space &= c == '\u{200b}';
                            }
                        }
                    }
                }
                let e = inl.text.len() as u32;
                if e > s {
                    inl.items.push(Item::Text { b: k, s, e });
                } else {
                    self.clear(k);
                }
            }
            Kind::Br => {
                inl.items.push(Item::Br(k));
                *space = true;
            }
            _ if self.is_abs(k) => inl.items.push(Item::Abs(k)),
            _ if self.is_float(k) => inl.items.push(Item::Float(k)),
            Kind::Inline => {
                inl.items.push(Item::Open(k));
                for c in self.b[k as usize].kids.clone() {
                    self.collect(c, ifc, inl, space);
                }
                inl.items.push(Item::Close(k));
            }
            _ => {
                inl.items.push(Item::Atom(k));
                *space = false;
            }
        }
    }

    /// Whether the context produces any line boxes.
    pub(super) fn has_lines(&self, b: BoxId) -> bool {
        let Some(i) = &self.b[b as usize].inl else { return false };
        i.items.iter().any(|it| match *it {
            Item::Text { b, s, e } => self.b[b as usize].style.ws_pre || i.text[s as usize..e as usize].contains(|c| c != ' '),
            Item::Atom(_) | Item::Br(_) => true,
            Item::Open(b) => {
                let s = &self.b[b as usize].style;
                s.border_w[1] + s.border_w[3] > 0. || [&s.padding[1], &s.padding[3], &s.margin[1], &s.margin[3]].iter().any(|l| !matches!(l, Len::Auto) && **l != Len::ZERO)
            }
            _ => false,
        })
    }

    fn glyph_w(g: &[Glyph], st: &Style) -> f32 {
        g.iter().map(|g| g.adv).sum::<f32>() + st.letter_spacing * g.len() as f32
    }

    fn make_toks(&mut self, b: BoxId) -> Vec<Tok> {
        let inl = self.b[b as usize].inl.as_ref().unwrap();
        let (text, items) = (inl.text.clone(), inl.items.clone());
        let none: Rc<[Glyph]> = Vec::new().into();
        let mut out: Vec<Tok> = Vec::with_capacity(items.len() * 2);
        let simple = |k: TK, b: BoxId| Tok { k, b, s: 0, e: 0, g: none.clone(), w: 0., x: 0., brk: false, done: false };
        // The last characters, if nothing that separates words came after them.
        let (mut p2, mut p1): (Option<char>, Option<char>) = (None, None);
        for it in items {
            if let Item::Atom(_) | Item::Br(_) = it {
                (p2, p1) = (None, None);
            }
            match it {
                Item::Open(b) => out.push(simple(TK::Open, b)),
                Item::Close(b) => out.push(simple(TK::Close, b)),
                Item::Atom(k) => {
                    let wrap = self.b[self.b[k as usize].parent as usize].style.ws_wrap;
                    // Replaced and inline-block boxes allow a break on either side.
                    if wrap {
                        if let Some(p) = out.iter_mut().rev().find(|t| !matches!(t.k, TK::Open)) {
                            p.brk |= matches!(p.k, TK::Word | TK::Atom);
                        }
                    }
                    out.push(Tok { brk: wrap, ..simple(TK::Atom, k) });
                }
                Item::Float(b) => out.push(simple(TK::Float, b)),
                Item::Abs(b) => out.push(simple(TK::Abs, b)),
                Item::Br(b) => out.push(simple(TK::Br, b)),
                Item::Text { b, s, e } => {
                    let st = self.b[b as usize].style.clone();
                    let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
                    let t = &text[s as usize..e as usize];
                    // `<wbr>` works where nothing else may break.
                    let wbr = t == "\u{200b}" && self.d.is_html(self.b[self.b[b as usize].parent as usize].node, "wbr");
                    let word = |me: &mut Self, a: usize, z: usize, brk: bool, out: &mut Vec<Tok>| {
                        let g = me.fonts.shape(&set, st.font_size, &t[a..z]);
                        let w = Self::glyph_w(&g, &st);
                        if let Some(p) = out.last_mut().filter(|p| p.k == TK::Space && p.b == b) {
                            let d = me.fonts.kern(&set, st.font_size, p.g.last(), g.first());
                            p.nudge(d);
                        }
                        let x = if t[a..z].ends_with('\u{ad}') { Self::glyph_w(&me.fonts.shape(&set, st.font_size, "-"), &st) } else { 0. };
                        out.push(Tok { k: TK::Word, b, s: s + a as u32, e: s + z as u32, g, w, x, brk: brk && st.ws_wrap || wbr, done: false });
                    };
                    let keep = st.word_break == WordBreak::KeepAll;
                    let all = |c: char| st.word_break == WordBreak::BreakAll && !no_start(c);
                    if let (Some(p), Some(c)) = (p1, t.chars().next().filter(|c| !matches!(c, ' ' | '\t' | '\n'))) {
                        if may_break(p2, p, c, keep) || all(c) {
                            // Whether lines may end between two elements is up to the one around both.
                            let i = out.iter().rposition(|t| t.k == TK::Word).unwrap();
                            let near = &out[i + 1..];
                            let k = near.iter().rfind(|t| t.k == TK::Close).or(near.iter().find(|t| t.k == TK::Open)).map_or(b, |t| t.b);
                            out[i].brk |= self.b[self.b[k as usize].parent as usize].style.ws_wrap;
                        }
                    }
                    let mut st_w: Option<usize> = None;
                    let mut it = t.char_indices().peekable();
                    while let Some((i, c)) = it.next() {
                        if matches!(c, ' ' | '\t' | '\n') {
                            if let Some(a) = st_w.take() {
                                word(self, a, i, false, &mut out);
                            }
                            if c == '\n' {
                                out.push(Tok { k: TK::Br, b, s: s + i as u32, e: s + i as u32 + 1, g: none.clone(), w: 0., x: 0., brk: false, done: false });
                            } else {
                                let mut z = i + 1;
                                if c == ' ' {
                                    while it.peek().is_some_and(|n| n.1 == ' ') {
                                        z = it.next().unwrap().0 + 1;
                                    }
                                }
                                let g = self.fonts.shape(&set, st.font_size, if c == ' ' { &t[i..z] } else { " " });
                                let w = Self::glyph_w(&g, &st) + st.word_spacing * g.len() as f32;
                                let x = if c == '\t' { w * st.ink.tab_size } else { 0. };
                                let d = match out.last() {
                                    Some(p) if c == ' ' && p.k == TK::Word && p.b == b => self.fonts.kern(&set, st.font_size, p.g.last(), g.first()),
                                    _ => 0.,
                                };
                                out.push(Tok { k: TK::Space, b, s: s + i as u32, e: s + z as u32, g: if c == ' ' { g } else { none.clone() }, w: if x > 0. { x } else { w }, x, brk: st.ws_wrap, done: false });
                                out.last_mut().unwrap().nudge(d);
                            }
                            (p2, p1) = (None, None);
                            continue;
                        }
                        if let (Some(a), Some(p)) = (st_w, p1) {
                            if may_break(p2, p, c, keep) || all(c) {
                                word(self, a, i, true, &mut out);
                                st_w = Some(i);
                            }
                        }
                        st_w = st_w.or(Some(i));
                        (p2, p1) = (p1, Some(c));
                    }
                    if let Some(a) = st_w {
                        word(self, a, t.len(), false, &mut out);
                    }
                }
            }
        }
        out
    }

    fn take_toks(&mut self, b: BoxId) -> Vec<Tok> {
        match self.b[b as usize].inl.as_mut().unwrap().toks.take() {
            Some(t) => t,
            None => self.make_toks(b),
        }
    }

    fn edge(&self, b: BoxId, left: bool) -> f32 {
        let (x, i) = (&self.b[b as usize], if left { 3 } else { 1 });
        x.bw[i] + x.pad[i] + x.m[i]
    }

    pub(super) fn inline_intrinsic(&mut self, b: BoxId) -> (f32, f32) {
        let toks = self.take_toks(b);
        let st = self.b[b as usize].style.clone();
        let (mut mn, mut mx, mut chunk, mut line, mut space, mut floats) = (0f32, 0f32, 0f32, st.text_indent.px(0.), 0f32, 0f32);
        // Spaces that allow no break, counted once something follows them.
        let mut glue = 0f32;
        let mut has = false;
        for t in &toks {
            let w = match t.k {
                TK::Word => t.w,
                TK::Space => {
                    if has || self.b[t.b as usize].style.ws_pre {
                        space += if t.x > 0. { to_stop(line + space, t.x, self.b[t.b as usize].style.ink.tab_size) } else { t.w };
                    }
                    if t.brk {
                        mn = mn.max(chunk);
                        (chunk, glue) = (0., 0.);
                    } else if has || self.b[t.b as usize].style.ws_pre {
                        glue += t.w;
                    }
                    if self.b[t.b as usize].style.ws_pre {
                        chunk += std::mem::take(&mut glue);
                        line += std::mem::take(&mut space);
                    }
                    continue;
                }
                TK::Open | TK::Close => {
                    if t.k == TK::Open {
                        self.edges(t.b, 0.);
                    }
                    let e = self.edge(t.b, t.k == TK::Open);
                    chunk += e;
                    line += e;
                    continue;
                }
                TK::Atom => {
                    let (a, z) = self.contrib(t.b);
                    chunk += std::mem::take(&mut glue);
                    if t.brk {
                        mn = mn.max(chunk).max(a);
                        chunk = 0.;
                    } else {
                        chunk += a;
                    }
                    line += std::mem::take(&mut space) + z;
                    has = true;
                    continue;
                }
                TK::Float => {
                    let (a, z) = self.contrib(t.b);
                    mn = mn.max(a);
                    floats += z;
                    continue;
                }
                TK::Abs => continue,
                TK::Br => {
                    mn = mn.max(chunk);
                    mx = mx.max(line);
                    (chunk, line, space, glue, has) = (0., 0., 0., 0., false);
                    continue;
                }
            };
            has = true;
            line += std::mem::take(&mut space) + w;
            let s = &self.b[t.b as usize].style;
            if (s.overflow_wrap == OverflowWrap::Anywhere || s.word_break == WordBreak::BreakWord) && s.ws_wrap {
                // A line may be as narrow as a letter.
                mn = mn.max(chunk + t.g.iter().map(|g| g.adv + s.letter_spacing).fold(0., f32::max));
                (chunk, glue) = (0., 0.);
                continue;
            }
            chunk += std::mem::take(&mut glue) + w;
            if t.brk {
                mn = mn.max(chunk + t.x);
                chunk = 0.;
            }
        }
        mn = mn.max(chunk);
        mx = mx.max(line) + floats;
        self.b[b as usize].inl.as_mut().unwrap().toks = Some(toks);
        // Rounding up a hair keeps shrink-to-fit boxes from wrapping their own text.
        (mn, mx + 0.01)
    }

    /// How far a line with nothing but the strut of `b` reaches above and below its baseline.
    pub(super) fn strut(&mut self, b: BoxId) -> (f32, f32) {
        let v = self.vm(b);
        (v.top, v.bot)
    }
    fn vm(&mut self, b: BoxId) -> Vm {
        let s = self.b[b as usize].style.clone();
        let set = self.fonts.set(&s.font_family, s.font_weight, s.italic, &s.ink.forms, s.letter_spacing != 0.);
        let m = self.fonts.metrics(&set, s.font_size);
        let lh = match s.line_height {
            LineHeight::Normal => m.asc + m.desc + m.gap,
            LineHeight::Mul(k) => k * s.font_size,
            LineHeight::Px(p) => p,
        };
        // Browsers round the upper half of the leading down.
        let top = m.asc + ((lh - m.asc - m.desc) / 2.).floor();
        Vm { m, top, bot: lh - top }
    }

    /// The narrowest measure that needs no more lines than `iw` does, for `text-wrap: balance`.
    fn balanced(&self, toks: &[Tok], iw: f32, indent: f32) -> Option<f32> {
        if toks.len() > 400 || toks.iter().any(|t| matches!(t.k, TK::Float | TK::Br)) {
            return None;
        }
        // (width, is a space, a break may follow)
        let t: Vec<(f32, bool, bool)> = toks
            .iter()
            .map(|t| match t.k {
                TK::Open | TK::Close => (self.edge(t.b, t.k == TK::Open), true, false),
                TK::Abs => (0., true, false),
                _ => (t.w, t.k == TK::Space, t.brk),
            })
            .collect();
        let count = |max: f32| {
            let (mut lines, mut i) = (1, 0);
            while i < t.len() {
                let (mut w, mut any, mut brk, mut j) = (if i == 0 { indent } else { 0. }, false, None, i);
                while j < t.len() {
                    if t[j].1 {
                        w += if any { t[j].0 } else { 0. };
                    } else {
                        if w + t[j].0 > max + 0.02 && brk.is_some() {
                            break;
                        }
                        if t[j].0 > max + 0.02 {
                            return usize::MAX;
                        }
                        w += t[j].0;
                        any = true;
                    }
                    if t[j].2 {
                        brk = Some(j + 1);
                    }
                    j += 1;
                }
                if j >= t.len() {
                    break;
                }
                i = brk.unwrap_or(j);
                lines += 1;
            }
            lines
        };
        let n = count(iw);
        if !(2..=6).contains(&n) {
            return None;
        }
        let (mut lo, mut hi) = (iw / 2., iw);
        while hi - lo > 1. {
            let m = (lo + hi) / 2.;
            if count(m) <= n { hi = m } else { lo = m }
        }
        Some(hi)
    }

    /// Breaks lines and positions fragments; returns the content height.
    pub(super) fn layout_inline(&mut self, b: BoxId, iw: f32, ih: Option<f32>, bfc: &mut Bfc, ox: f32, oy: f32) -> f32 {
        let has = self.has_lines(b);
        let mut toks = self.take_toks(b);
        toks.iter_mut().for_each(|t| t.done = false);
        let st = self.b[b as usize].style.clone();
        let (left, top) = (self.b[b as usize].bw[3] + self.b[b as usize].pad[3], self.b[b as usize].bw[0] + self.b[b as usize].pad[0]);
        // Lines that are cut off leave no trace of what would be on them.
        for i in 0..self.b[b as usize].inl.as_ref().unwrap().items.len() {
            match self.b[b as usize].inl.as_ref().unwrap().items[i] {
                Item::Text { b: k, .. } | Item::Open(k) => self.clear(k),
                Item::Atom(k) | Item::Abs(k) | Item::Float(k) => self.put(k, 0., 0.),
                _ => {}
            }
        }
        for t in &mut toks {
            match t.k {
                TK::Open => self.edges(t.b, iw),
                TK::Atom => {
                    self.edges(t.b, iw);
                    let avail = iw - self.mw(t.b);
                    let w = self.fit_w(t.b, iw, avail, ih);
                    let h = self.def_h(t.b, w, ih);
                    self.layout(t.b, w, h, ih, None);
                    t.w = w + self.mw(t.b);
                }
                _ => {}
            }
        }
        let root = self.vm(b);
        let limit = if st.balance { self.balanced(&toks, iw, st.text_indent.px(iw)) } else { None }.unwrap_or(f32::INFINITY);
        let mut lines: Vec<Line> = vec![];
        let mut open: Vec<Open> = vec![];
        let mut cut = false;
        let (mut i, mut y) = (0, 0f32);
        let clamp = if st.line_clamp > 0 && st.display == Display::WebkitBox { st.line_clamp as usize } else { usize::MAX };
        // Text beside blocks is in a box of its own, but the ellipsis is up to the one around it.
        let dots = |s: &Style| s.text_overflow && s.clips();
        let x = &self.b[b as usize];
        let ellipsis = dots(&st) || x.node == 0 && dots(&self.b[x.parent as usize].style);
        while i < toks.len() {
            let indent = if i == 0 { st.text_indent.px(iw) } else { 0. };
            let lh = root.top + root.bot;
            let (mut l, mut r) = bfc.band(oy + y, lh, ox, ox + iw);
            let (mut w, mut any, mut brk, mut j) = (indent, false, None, i);
            let mut forced = false;
            let mut below: Vec<BoxId> = vec![];
            let mut end = loop {
                if j >= toks.len() {
                    break j;
                }
                if toks[j].k == TK::Space && toks[j].x > 0. {
                    toks[j].w = to_stop(w, toks[j].x, self.b[toks[j].b as usize].style.ink.tab_size);
                }
                let t = &toks[j];
                match t.k {
                    TK::Space => {
                        if any || self.b[t.b as usize].style.ws_pre {
                            w += t.w;
                        }
                        if t.brk {
                            brk = Some(j + 1);
                        }
                    }
                    TK::Open => w += self.edge(t.b, true),
                    TK::Close => w += self.edge(t.b, false),
                    TK::Abs => {}
                    TK::Br => {
                        forced = true;
                        // Elements that only end after it do not make another line.
                        let more = toks[j + 1..].iter().any(|t| !matches!(t.k, TK::Close | TK::Abs));
                        break if more { j + 1 } else { toks.len() };
                    }
                    TK::Float => {
                        if !t.done {
                            let k = t.b;
                            toks[j].done = true;
                            self.edges(k, iw);
                            let avail = iw - self.mw(k);
                            let fw = self.fit_w(k, iw, avail, ih) + self.mw(k);
                            // A float that does not fit beside the text goes below this line.
                            // The space before it is not in its way.
                            let last = toks[i..j].iter().rev().find(|t| !matches!(t.k, TK::Open | TK::Close | TK::Abs | TK::Float));
                            let free = last.filter(|t| t.k == TK::Space && !self.b[t.b as usize].style.ws_pre).map_or(0., |t| t.w);
                            if any && w - free + fw > r - l + 0.02 || !below.is_empty() {
                                below.push(k);
                            } else {
                                self.place_float(k, iw, ih, bfc, ox, oy, oy + y, left, top);
                                (l, r) = bfc.band(oy + y, lh, ox, ox + iw);
                            }
                        }
                    }
                    TK::Word | TK::Atom => {
                        if w + t.w > (r - l).min(limit) + 0.02 {
                            if let Some(b) = brk {
                                break b;
                            }
                        }
                        if w + t.w > r - l + 0.02 {
                            if r - l < iw - 0.01 && !any {
                                // Nothing fits beside the floats: continue below them.
                                if let Some(n) = bfc.next(oy + y) {
                                    y = n - oy;
                                    (l, r) = bfc.band(oy + y, lh, ox, ox + iw);
                                    continue;
                                }
                            }
                            let s = &self.b[t.b as usize].style;
                            if t.k == TK::Word && (s.overflow_wrap != OverflowWrap::Normal || s.word_break == WordBreak::BreakWord) && s.ws_wrap && t.g.len() > 1 {
                                let (mut n, mut acc) = (0, w);
                                while n < t.g.len() && acc + t.g[n].adv + s.letter_spacing <= r - l + 0.02 {
                                    acc += t.g[n].adv + s.letter_spacing;
                                    n += 1;
                                }
                                if n == 0 && !any {
                                    n = 1;
                                }
                                if n == 0 {
                                    break j;
                                }
                                if n < t.g.len() {
                                    let mid = t.s + t.g[n].cl;
                                    let ga: Rc<[Glyph]> = t.g[..n].into();
                                    let gb: Rc<[Glyph]> = t.g[n..].iter().map(|g| Glyph { cl: g.cl - (mid - t.s), ..*g }).collect();
                                    let (wa, wb) = (Self::glyph_w(&ga, s), Self::glyph_w(&gb, s));
                                    let tail = Tok { s: mid, g: gb, w: wb, ..t.clone() };
                                    let t = &mut toks[j];
                                    (t.e, t.g, t.w, t.x, t.brk) = (mid, ga, wa, 0., true);
                                    toks.insert(j + 1, tail);
                                    cut = true;
                                    break j + 1;
                                }
                            }
                        }
                        w += toks[j].w;
                        any = true;
                        if toks[j].brk && (brk.is_none() || w + toks[j].x <= (r - l).min(limit) + 0.02) {
                            brk = Some(j + 1);
                        }
                    }
                }
                j += 1;
            };
            // Closing tags stay with the text they follow.
            while !forced && end < toks.len() && matches!(toks[end].k, TK::Close | TK::Abs) {
                end += 1;
            }
            let last = end >= toks.len();
            if !has && last && !any {
                // Only floats, positioned boxes or collapsed space: no line box.
                for t in &toks[i..] {
                    if matches!(t.k, TK::Abs | TK::Open) {
                        // Floats are only in the way of what is in a line.
                        let x = if self.b[t.b as usize].style.was_inline { l - ox + self.lone_x(b, t.b, r - l) } else { 0. };
                        self.put(t.b, left + x, top + y);
                    }
                    if t.k == TK::Open {
                        let c = &mut self.b[t.b as usize];
                        (c.w, c.h) = (0., 0.);
                    }
                }
                break;
            }
            let mut line = self.build_line(b, &toks[i..end], &mut open, &root, indent);
            let clamped = lines.len() + 1 == clamp && !last;
            let avail = r - l;
            // What was too long starts at the edge, however much room the ellipsis leaves.
            let mut free = avail - line.w;
            if clamped || (ellipsis && line.w > avail + 0.5) {
                self.truncate(b, &mut line, avail);
            } else if let Some(t) = toks[i..end].iter().rfind(|t| !matches!(t.k, TK::Close | TK::Abs)).filter(|t| t.k == TK::Word && t.x > 0. && !last) {
                self.hyphen(t.b, t.x, &mut line);
            }
            free = free.min(avail - line.w);
            let align = match st.text_align {
                TextAlign::Start | TextAlign::Justify if st.rtl => TextAlign::Right,
                TextAlign::End => if st.rtl { TextAlign::Left } else { TextAlign::Right },
                a => a,
            };
            // The first line of a paragraph starts on the other side, too.
            let mut dx = l - ox - if st.rtl { indent } else { 0. };
            match align {
                TextAlign::Center => dx += (free / 2.).max(0.),
                TextAlign::Right => dx += if st.rtl { free } else { free.max(0.) },
                TextAlign::Justify if !last && !forced && free > 0. => justify(&mut line, free, &self.b[b as usize].inl.as_ref().unwrap().text),
                _ => {}
            }
            self.shift_line(&mut line, left + dx, top + y, left);
            y += line.h;
            let br = line.br;
            lines.push(line);
            for k in below {
                self.place_float(k, iw, ih, bfc, ox, oy, oy + y, left, top);
            }
            if self.b[br as usize].kind == Kind::Br && self.b[br as usize].style.clear != Clear::None {
                y = y.max(bfc.clear(self.b[br as usize].style.clear) - oy);
            }
            i = end;
            if lines.len() == clamp {
                break;
            }
        }
        // Union of fragments gives inline boxes their geometry.
        let mut seen: HashMap<BoxId, Rect> = HashMap::default();
        for f in lines.iter().flat_map(|l| &l.frags) {
            // An ellipsis may belong to the container itself.
            if !matches!(f.k, FragKind::Atom) && f.b != b {
                let r = Rect::new(f.x, f.y, f.w, f.h);
                seen.entry(f.b).and_modify(|e| {
                    let (x, y) = (e.x.min(r.x), e.y.min(r.y));
                    *e = Rect::new(x, y, e.right().max(r.right()) - x, e.bottom().max(r.bottom()) - y);
                }).or_insert(r);
            }
        }
        for (k, r) in seen {
            self.put(k, r.x, r.y);
            let c = &mut self.b[k as usize];
            (c.w, c.h) = (r.w, r.h);
            self.grow(k);
        }
        let x = &mut self.b[b as usize];
        x.base = lines.first().map(|l| l.base);
        x.last_base = lines.last().map(|l| l.base);
        let inl = x.inl.as_mut().unwrap();
        lines.shrink_to_fit();
        inl.lines = lines;
        inl.rects.set(None);
        // Words cut to fit this width must not stay so for another one.
        inl.toks = if cut { None } else { Some(toks) };
        y
    }

    /// Positions tokens on one line. Coordinates start at (0, 0) = line's top-left.
    fn build_line(&mut self, ifc: BoxId, toks: &[Tok], open: &mut Vec<Open>, root: &Vm, indent: f32) -> Line {
        let mut frags: Vec<Frag> = vec![];
        let mut x = indent;
        // Extents above and below the root baseline.
        let (mut up, mut down) = (root.top, root.bot);
        let mut late: Vec<(usize, bool)> = vec![];
        // Inline boxes at the top or bottom of the line, with all that is in them: where their
        // fragments begin and end and how far they reach. The extents above are theirs meanwhile.
        let mut apart: Vec<(std::ops::Range<usize>, bool, f32, f32)> = vec![];
        let mut side: Option<(BoxId, usize, f32, f32)> = None;
        let to_side = |s: &Style| matches!(s.vertical_align, VAlign::Top | VAlign::Bottom) && s.valign_len.is_none();
        for o in open.iter_mut() {
            let v = self.vm(o.b);
            if side.is_none() && to_side(&self.b[o.b as usize].style) {
                side = Some((o.b, frags.len(), up, down));
                (up, down) = (v.top, v.bot);
            }
            up = up.max(v.top - o.shift);
            down = down.max(v.bot + o.shift);
            o.f = frags.len();
            let e = &self.b[o.b as usize];
            let (t, bt) = (e.bw[0] + e.pad[0], e.bw[2] + e.pad[2]);
            frags.push(Frag { b: o.b, layer: o.layer, k: FragKind::Box { first: false, last: false }, x: x + o.rel.0, y: o.shift - v.m.asc - t + o.rel.1, w: 0., h: v.m.asc + v.m.desc + t + bt });
        }
        let mut last_solid = toks.len();
        while last_solid > 0 {
            let t = &toks[last_solid - 1];
            let skip = match t.k {
                TK::Space => !self.b[t.b as usize].style.ws_pre,
                TK::Word | TK::Atom => false,
                _ => true,
            };
            if !skip {
                break;
            }
            last_solid -= 1;
        }
        let mut any = false;
        let mut vms: Vec<(BoxId, Vm)> = vec![];
        for (n, t) in toks.iter().enumerate() {
            let (shift, rel, layer) = open.last().map_or((0., (0., 0.), 0), |o| (o.shift, o.rel, o.layer));
            match t.k {
                TK::Open => {
                    let v = self.vm(t.b);
                    let pm = match open.last() {
                        Some(o) => self.vm(o.b).m,
                        None => root.m,
                    };
                    let fs = self.b[open.last().map_or(ifc, |o| o.b) as usize].style.font_size;
                    let e = &self.b[t.b as usize];
                    let mut sh = shift + Self::valign(&e.style, (&pm, fs), v.top, v.bot, v.top + v.bot);
                    if side.is_none() && to_side(&e.style) {
                        side = Some((t.b, frags.len(), up, down));
                        (up, down, sh) = (v.top, v.bot, 0.);
                    }
                    let (mut rel, mut layer) = (rel, layer);
                    if e.style.position == Position::Relative {
                        let ins = &e.style.inset;
                        rel.0 += ins[3].resolve(Some(self.b[ifc as usize].w)).or(ins[1].resolve(Some(self.b[ifc as usize].w)).map(|v| -v)).unwrap_or(0.);
                        rel.1 += ins[0].resolve(None).or(ins[2].resolve(None).map(|v| -v)).unwrap_or(0.);
                    }
                    if layer == 0 && (e.style.stacking() || e.style.position != Position::Static) {
                        layer = t.b;
                    }
                    let (pt, pb) = (e.bw[0] + e.pad[0], e.bw[2] + e.pad[2]);
                    up = up.max(v.top - sh);
                    down = down.max(v.bot + sh);
                    x += e.m[3];
                    open.push(Open { b: t.b, f: frags.len(), shift: sh, rel, layer });
                    frags.push(Frag { b: t.b, layer, k: FragKind::Box { first: true, last: false }, x: x + rel.0, y: sh - v.m.asc - pt + rel.1, w: 0., h: v.m.asc + v.m.desc + pt + pb });
                    x += e.bw[3] + e.pad[3];
                }
                TK::Close => {
                    let e = &self.b[t.b as usize];
                    x += e.bw[1] + e.pad[1];
                    if let Some(o) = open.pop() {
                        let f = &mut frags[o.f];
                        f.w = x + o.rel.0 - f.x;
                        if let FragKind::Box { last, .. } = &mut f.k {
                            *last = true;
                        }
                    }
                    x += e.m[1];
                    if let Some((_, at, u, d)) = side.take_if(|s| s.0 == t.b) {
                        apart.push((at..frags.len(), e.style.vertical_align == VAlign::Top, up, down));
                        (up, down) = (u, d);
                    }
                }
                TK::Space | TK::Word => {
                    let st = self.b[t.b as usize].style.clone();
                    if t.k == TK::Space && !st.ws_pre && (!any || n >= last_solid) {
                        continue;
                    }
                    any = true;
                    if !vms.iter().any(|v| v.0 == t.b) {
                        let v = self.vm(t.b);
                        vms.push((t.b, v));
                    }
                    let v = &vms.iter().find(|v| v.0 == t.b).unwrap().1;
                    let merge = matches!(frags.last(), Some(f) if f.b == t.b && matches!(f.k, FragKind::Text { e, .. } if e == t.s));
                    if !merge {
                        frags.push(Frag { b: t.b, layer, k: FragKind::Text { s: t.s, e: t.s, g: vec![], base: shift + rel.1 }, x: x + rel.0, y: shift - v.m.asc + rel.1, w: 0., h: v.m.asc + v.m.desc });
                    }
                    let f = frags.last_mut().unwrap();
                    if let FragKind::Text { s, e, g, .. } = &mut f.k {
                        let extra = st.letter_spacing + if t.k == TK::Space { st.word_spacing } else { 0. };
                        g.extend(t.g.iter().map(|q| Glyph { cl: q.cl + t.s - *s, adv: q.adv + extra, ..*q }));
                        *e = t.e;
                        if t.g.is_empty() && t.w > 0. {
                            // Tab: an advance without a glyph.
                            g.push(Glyph { id: u16::MAX, face: 0, adv: t.w, cl: t.s - *s });
                        }
                    }
                    f.w += t.w;
                    x += t.w;
                }
                TK::Atom => {
                    any = true;
                    let pm = match open.last() {
                        Some(o) => self.vm(o.b).m,
                        None => root.m,
                    };
                    let fs = self.b[open.last().map_or(ifc, |o| o.b) as usize].style.font_size;
                    let lh = if self.b[t.b as usize].style.valign_len.as_ref().is_some_and(|l| l.has_pct()) { let v = self.vm(t.b); v.top + v.bot } else { 0. };
                    let e = &self.b[t.b as usize];
                    let mh = e.h + e.m[0] + e.m[2];
                    let bl = match (&e.kind, e.style.scrolls() && !e.shrink && !matches!(e.kind, Kind::Flex | Kind::Grid)) {
                        // Those of the system stand on the line, whatever room is below them.
                        (Kind::Rep(Rep::Control), _) if e.style.appearance && self.d.tag(e.node) == "input" => {
                            let swatch = self.d.attr(e.node, "type").is_some_and(|t| t.eq_ignore_ascii_case("color"));
                            e.m[0] + e.h - if swatch { e.bw[2] + e.pad[2] + 4. } else { 0. }
                        }
                        (Kind::Rep(_), _) | (_, true) => mh,
                        _ => e.last_base.map_or(mh, |b| b + e.m[0]),
                    };
                    let (asc, desc) = (bl, mh - bl);
                    let mut rel = rel;
                    if e.style.position == Position::Relative {
                        // `positioned` applies the box's own offset.
                        rel = (rel.0, rel.1);
                    }
                    let top = match e.style.vertical_align {
                        VAlign::Top | VAlign::Bottom if e.style.valign_len.is_none() => {
                            late.push((frags.len(), e.style.vertical_align == VAlign::Top));
                            0.
                        }
                        _ => {
                            let sh = shift + Self::valign(&e.style, (&pm, fs), asc, desc, lh);
                            up = up.max(asc - sh);
                            down = down.max(desc + sh);
                            sh - asc
                        }
                    };
                    frags.push(Frag { b: t.b, layer, k: FragKind::Atom, x: x + e.m[3] + rel.0, y: top + e.m[0] + rel.1, w: e.w, h: e.h });
                    x += t.w;
                }
                TK::Abs => {
                    // Static position; made relative to the container in `shift_line`.
                    frags.push(Frag { b: t.b, layer: u32::MAX, k: FragKind::Atom, x, y: 0., w: 0., h: 0. });
                }
                TK::Float | TK::Br => {}
            }
        }
        for o in open.iter() {
            let f = &mut frags[o.f];
            f.w = x + o.rel.0 - f.x;
        }
        if let Some((b, at, u, d)) = side {
            apart.push((at..frags.len(), self.b[b as usize].style.vertical_align == VAlign::Top, up, down));
            (up, down) = (u, d);
        }
        for (h, top) in late.iter().map(|&(i, top)| (frags[i].h + self.mh(frags[i].b), top)).chain(apart.iter().map(|a| (a.2 + a.3, a.1))) {
            if h > up + down {
                (up, down) = if top { (up, h - up) } else { (h - down, down) };
            }
        }
        for (r, top, u, d) in apart {
            let dy = if top { u - up } else { down - d };
            for f in &mut frags[r] {
                f.y += dy;
                if let FragKind::Text { base, .. } = &mut f.k {
                    *base += dy;
                }
            }
        }
        for &(i, top) in &late {
            let m = self.b[frags[i].b as usize].m;
            let f = &mut frags[i];
            f.y += if top { -up } else { down - f.h - m[2] - m[0] };
        }
        // Most of these stay as they are for as long as the page does.
        frags.iter_mut().for_each(|f| if let FragKind::Text { g, .. } = &mut f.k { g.shrink_to_fit() });
        frags.shrink_to_fit();
        let br = toks.iter().rfind(|t| t.k == TK::Br).map_or(0, |t| t.b);
        Line { y: 0., h: up + down, x: 0., w: x, base: up, br, frags }
    }

    /// Shows the soft hyphen that the line ends with.
    fn hyphen(&mut self, b: BoxId, w: f32, l: &mut Line) {
        let st = self.b[b as usize].style.clone();
        let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
        let hy = self.fonts.shape(&set, st.font_size, "-");
        let Some(at) = l.frags.iter().rposition(|f| f.b == b) else { return };
        if let FragKind::Text { s, e, g, .. } = &mut l.frags[at].k {
            g.extend(hy.iter().map(|q| Glyph { cl: *e - *s - 2, adv: w, ..*q }));
        }
        l.frags[at].w += w;
        l.w += w;
        l.frags[..at].iter_mut().filter(|f| matches!(f.k, FragKind::Box { last: false, .. })).for_each(|f| f.w += w);
    }

    /// Baseline shift (positive is down) of a box with the given ascent and descent and line
    /// height in one with the font size `fs`.
    fn valign(s: &Style, (pm, fs): (&Metrics, f32), asc: f32, desc: f32, lh: f32) -> f32 {
        if let Some(l) = &s.valign_len {
            return -l.px(lh);
        }
        match s.vertical_align {
            VAlign::Baseline | VAlign::Top | VAlign::Bottom => 0.,
            VAlign::Middle => -pm.x_height / 2. + (asc - desc) / 2.,
            VAlign::Sub => fs / 5. + 1.,
            VAlign::Super => -fs / 3. - 1.,
            VAlign::TextTop => asc - pm.asc,
            VAlign::TextBottom => pm.desc - desc,
        }
    }

    /// Where a box outside the flow would start in a line of `b` that has nothing else.
    pub(super) fn lone_x(&self, b: BoxId, k: BoxId, iw: f32) -> f32 {
        let s = &self.b[b as usize].style;
        match s.text_align {
            TextAlign::Start | TextAlign::Justify if s.rtl && self.b[k as usize].style.was_inline => iw,
            TextAlign::Center if self.b[k as usize].style.was_inline => iw / 2.,
            TextAlign::Right if self.b[k as usize].style.was_inline => iw,
            _ => 0.,
        }
    }

    /// `x0` is where a block would start.
    fn shift_line(&mut self, l: &mut Line, dx: f32, dy: f32, x0: f32) {
        let (base, h, mut solid) = (dy + l.base, l.h, false);
        l.frags.retain_mut(|f| {
            f.x += dx;
            f.y += base;
            if let FragKind::Text { base: b, .. } = &mut f.k {
                *b += base;
            }
            if f.layer == u32::MAX {
                // Static position of an absolutely positioned box: block-level ones start a new line.
                let (x, y) = if self.b[f.b as usize].style.was_inline { (f.x, dy) } else { (x0, if solid { dy + h } else { dy }) };
                self.put(f.b, x, y);
                return false;
            }
            solid |= !matches!(f.k, FragKind::Box { .. });
            if let FragKind::Atom = f.k {
                self.put(f.b, f.x, f.y);
            }
            true
        });
        (l.x, l.y, l.base) = (l.x + dx, dy, base);
    }

    /// Cuts the line at `avail`, counted like the places in it, and appends an ellipsis.
    pub(super) fn truncate(&mut self, b: BoxId, l: &mut Line, avail: f32) {
        let st = self.b[b as usize].style.clone();
        let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
        let dots = self.fonts.shape(&set, st.font_size, "…");
        let ew: f32 = dots.iter().map(|g| g.adv).sum();
        let lim = (avail - ew).max(0.);
        let mut cut = None;
        for (i, f) in l.frags.iter_mut().enumerate() {
            if f.layer == u32::MAX {
                continue;
            }
            match &mut f.k {
                FragKind::Text { s, e, g, .. } => {
                    if f.x + f.w > lim + 0.01 {
                        let mut x = f.x;
                        let n = g.iter().take_while(|q| {
                            x += q.adv;
                            x <= lim + 0.01
                        }).count();
                        if n < g.len() {
                            *e = *s + g[n].cl;
                            g.truncate(n);
                        }
                        f.w = g.iter().map(|q| q.adv).sum();
                        cut = Some((i, f.x + f.w));
                        break;
                    }
                }
                FragKind::Atom if f.x + f.w > lim + 0.01 => {
                    cut = Some((i, f.x));
                    break;
                }
                _ => {}
            }
        }
        let at = match cut {
            Some((i, x)) => {
                let keep = if matches!(l.frags[i].k, FragKind::Atom) { i } else { i + 1 };
                // Fragments past the cut disappear, enclosing boxes shrink to it.
                let rest = l.frags.split_off(keep);
                for f in rest {
                    if f.layer == u32::MAX {
                        l.frags.push(f);
                    }
                }
                l.frags.iter_mut().for_each(|f| if matches!(f.k, FragKind::Box { .. }) { f.w = f.w.min((x + ew - f.x).max(0.)) });
                x
            }
            None => l.x + l.w,
        };
        let m = self.fonts.metrics(&set, st.font_size);
        let owner = l.frags.iter().rev().find(|f| matches!(f.k, FragKind::Text { .. })).map(|f| (f.b, f.y, f.h, f.layer, if let FragKind::Text { base, e, .. } = f.k { (base, e) } else { (0., 0) }));
        let (fb, y, h, layer, (base, e)) = owner.unwrap_or((b, -m.asc, m.asc + m.desc, 0, (0., 0)));
        l.frags.push(Frag { b: fb, layer, k: FragKind::Text { s: e, e, g: dots.to_vec(), base }, x: at, y, w: ew, h });
        l.w = at + ew - l.x;
    }
}

fn justify(l: &mut Line, free: f32, text: &str) {
    let is_space = |s: u32, g: &Glyph| text.as_bytes().get((s + g.cl) as usize) == Some(&b' ');
    let n: usize = l.frags.iter().map(|f| if let FragKind::Text { s, g, .. } = &f.k { g.iter().filter(|q| is_space(*s, q)).count() } else { 0 }).sum();
    if n == 0 {
        return;
    }
    let add = free / n as f32;
    let mut dx = 0.;
    let mut ends: Vec<(usize, f32)> = vec![];
    for (i, f) in l.frags.iter_mut().enumerate() {
        let x1 = f.x + f.w;
        f.x += dx;
        match &mut f.k {
            FragKind::Text { s, g, .. } => {
                let s = *s;
                for q in g.iter_mut() {
                    if is_space(s, q) {
                        q.adv += add;
                        dx += add;
                        f.w += add;
                    }
                }
            }
            FragKind::Box { .. } => ends.push((i, x1)),
            FragKind::Atom => {}
        }
    }
    // Stretch enclosing boxes to the end of their last child.
    for (i, x1) in ends {
        let grown = l.frags[i + 1..].iter().filter(|f| matches!(f.k, FragKind::Text { .. })).map(|f| f.x + f.w).filter(|e| *e <= x1 + dx + 0.01).fold(0f32, f32::max);
        let f = &mut l.frags[i];
        f.w = f.w.max(grown - f.x);
    }
    l.w += free;
}
