//! Inline formatting: whitespace, tokens, line breaking and vertical alignment.
use super::bidi::Row;
use super::block::Bfc;
use super::*;
use crate::gfx::font::{FontSet, Metrics};
use crate::gfx::shape::{cursive, is_mark};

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
    pub(super) k: TK,
    b: BoxId,
    s: u32,
    e: u32,
    g: Rc<[Glyph]>,
    w: f32,
    /// How far apart the tab stops are for a tab, and the hyphen's width for a word that shows one
    /// if the line ends after it.
    pub(super) x: f32,
    /// A line may end right after this token.
    brk: bool,
    done: bool,
    /// Its level, see `bidi`. Glyphs of words with an odd one are in the order they are seen, with their spacing.
    pub(super) lv: u8,
}
impl Tok {
    fn rtl(&self) -> bool {
        self.lv & 1 != 0
    }
    /// The space after each glyph that is not part of its advance yet.
    fn spacing(&self, s: &Style) -> f32 {
        if self.k == TK::Word && self.rtl() { 0. } else { s.letter_spacing }
    }
    /// How many glyphs fit into `room`, counted from the first letter.
    fn fitting(&self, s: &Style, room: f32) -> usize {
        let (mut n, mut acc, ls) = (0, 0., self.spacing(s));
        if !self.rtl() {
            while n < self.g.len() && acc + self.g[n].adv + ls <= room {
                acc += self.g[n].adv + ls;
                n += 1;
            }
            return n;
        }
        for q in self.g.chunk_by(|a, b| a.cl == b.cl).rev() {
            acc += q.iter().map(|q| q.adv).sum::<f32>();
            if acc > room {
                break;
            }
            n += q.len();
        }
        n
    }
    /// Ends the token after its first `n` glyphs, and returns the rest.
    fn split(&mut self, n: usize, s: &Style) -> Tok {
        let (a, b, cl): (Rc<[Glyph]>, _, _) = if self.rtl() {
            let n = self.g.len() - n;
            (self.g[n..].into(), &self.g[..n], self.g[n - 1].cl)
        } else {
            (self.g[..n].into(), &self.g[n..], self.g[n].cl)
        };
        let b: Rc<[Glyph]> = b.iter().map(|g| Glyph { cl: g.cl - cl, ..*g }).collect();
        let (mid, ls) = (self.s + cl, self.spacing(s));
        let tail = Tok { s: mid, w: Lx::glyph_w(&b, ls), g: b, ..self.clone() };
        (self.e, self.w, self.g, self.x, self.brk) = (mid, Lx::glyph_w(&a, ls), a, 0., true);
        tail
    }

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
/// Letters and digits of the languages that are written from right to left.
fn eastern(c: char) -> bool {
    matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefc) && c.is_alphanumeric()
}
/// Break opportunity between two adjacent non-space characters. `keep` is `word-break: keep-all`.
pub(super) fn may_break(p: Option<char>, a: char, b: char, keep: bool) -> bool {
    match a {
        '\u{200b}' | '\u{ad}' => true,
        '-' | '\u{2010}' if b == '-' => true,
        '?' if b == '-' => true,
        _ if no_start(b) || no_end(a) || a == '\u{200d}' || crate::gfx::font::invisible(b) || crate::gfx::emoji::is_skin(b) => false,
        // A number stays with the word that it is joined to in Hebrew and Arabic, and a hyphen with the word that it begins.
        '-' | '\u{2010}' | '\u{2013}' if b.is_numeric() && p.is_some_and(eastern) => false,
        '-' | '\u{2010}' if p.is_none() && eastern(b) => false,
        '؟' | '؛' => b.is_alphanumeric(),
        '-' | '\u{2010}' => !b.is_ascii_digit() || p.is_some_and(|p| p.is_alphanumeric()),
        '\u{2013}' | '\u{2014}' | '…' | '?' => (a, b) != ('\u{2014}', '\u{2014}'),
        '!'..='~' if matches!(b, '(' | '[' | '{' | '<') => !a.is_alphanumeric() && !"'$/<@^_`".contains(a),
        '\'' | '"' | '«' | '»' | '“' | '”' | '‘' | '’' | '„' | '\u{a0}' | '\u{2060}' => false,
        _ => b == '\u{2014}' || (cjk(a) || cjk(b)) && !(keep && a.is_alphanumeric() && b.is_alphanumeric()),
    }
}
/// The distance from `x` to the next tab stop.
fn to_stop(x: f32, tab: f32, n: f32) -> f32 {
    let n = if n < 0. { 8. } else { n };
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

/// Heights of letters up to which a line can be cut; whatever else there is means those of the font.
const EDGES: [&str; 4] = ["text", "cap", "ex", "alphabetic"];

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
        inl.order = self.order(b, &inl);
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

    fn glyph_w(g: &[Glyph], spacing: f32) -> f32 {
        g.iter().map(|g| g.adv).sum::<f32>() + spacing * g.len() as f32
    }
    /// Puts space between the letters of a word that runs from right to left. Those that join stay together.
    fn spaced(g: Rc<[Glyph]>, t: &str, spacing: f32) -> Rc<[Glyph]> {
        if spacing == 0. || t.contains(cursive) {
            return g;
        }
        let mut g = g.to_vec();
        g.chunk_by_mut(|a, b| a.cl == b.cl).for_each(|q| q.last_mut().unwrap().adv += spacing);
        g.into()
    }
    /// The letters around a part of the text that those in it join with: for one that starts or ends at `at`.
    fn joins(text: &str, at: usize, back: bool) -> &str {
        let (a, z) = (&text[..at], &text[at..]);
        let on = |c: char| is_mark(c) || c == '\u{200d}';
        if !z.starts_with(|c| cursive(c) || on(c)) || !a.trim_end_matches(on).ends_with(cursive) && !a.ends_with('\u{200d}') {
            return "";
        }
        if back {
            &a[a.char_indices().rev().take(5).take_while(|c| !c.1.is_whitespace()).last().map_or(at, |c| c.0)..]
        } else {
            &z[..z.char_indices().take(5).take_while(|c| !c.1.is_whitespace()).last().map_or(0, |c| c.0 + c.1.len_utf8())]
        }
    }

    fn make_toks(&mut self, b: BoxId) -> Vec<Tok> {
        let inl = self.b[b as usize].inl.as_ref().unwrap();
        let (text, items) = (inl.text.clone(), inl.items.clone());
        // Taken out for as long as this takes.
        let order = self.b[b as usize].inl.as_mut().unwrap().order.take();
        let item = |i: usize| order.as_ref().map_or(0, |o| o.item(i));
        let level = |at: usize| order.as_ref().map_or(0, |o| o.at(at as u32));
        let none: Rc<[Glyph]> = Vec::new().into();
        let mut out: Vec<Tok> = Vec::with_capacity(items.len() * 2);
        let simple = |k: TK, b: BoxId, i: usize| Tok { k, b, s: 0, e: 0, g: none.clone(), w: 0., x: 0., brk: false, done: false, lv: item(i) };
        // The last characters, if nothing that separates words came after them.
        let (mut p2, mut p1): (Option<char>, Option<char>) = (None, None);
        for (no, it) in items.iter().copied().enumerate() {
            if let Item::Atom(_) | Item::Br(_) = it {
                (p2, p1) = (None, None);
            }
            match it {
                Item::Open(b) => out.push(simple(TK::Open, b, no)),
                Item::Close(b) => out.push(simple(TK::Close, b, no)),
                Item::Atom(k) => {
                    let wrap = self.b[self.b[k as usize].parent as usize].style.ws_wrap;
                    // Replaced and inline-block boxes allow a break on either side.
                    if wrap {
                        if let Some(p) = out.iter_mut().rev().find(|t| !matches!(t.k, TK::Open)) {
                            p.brk |= matches!(p.k, TK::Word | TK::Atom);
                        }
                    }
                    out.push(Tok { brk: wrap, ..simple(TK::Atom, k, no) });
                }
                Item::Float(b) => out.push(simple(TK::Float, b, no)),
                Item::Abs(b) => out.push(simple(TK::Abs, b, no)),
                Item::Br(b) => out.push(simple(TK::Br, b, no)),
                Item::Text { b, s, e } => {
                    let st = self.b[b as usize].style.clone();
                    let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
                    let t = &text[s as usize..e as usize];
                    // `<wbr>` works where nothing else may break.
                    let wbr = t == "\u{200b}" && self.d.is_html(self.b[self.b[b as usize].parent as usize].node, "wbr");
                    // Whether the letters next to the text are those next to it in the context.
                    let before = p1.is_some();
                    let after = order.is_some() && matches!(items[no + 1..].iter().find(|i| !matches!(i, Item::Open(_) | Item::Close(_))), Some(Item::Text { .. }));
                    let word = |me: &mut Self, a: usize, z: usize, brk: bool, out: &mut Vec<Tok>| {
                        let lv = level(s as usize + a);
                        let g = if order.is_some() {
                            let near = |at: usize, back: bool, on: bool| if on { Self::joins(&text, s as usize + at, back) } else { "" };
                            let g = me.fonts.shape_run(&set, st.font_size, lv & 1 != 0, near(a, true, a > 0 || before), &t[a..z], near(z, false, z < t.len() || after));
                            if lv & 1 != 0 { Self::spaced(g, &t[a..z], st.letter_spacing) } else { g }
                        } else {
                            me.fonts.shape(&set, st.font_size, &t[a..z])
                        };
                        let w = Self::glyph_w(&g, if lv & 1 != 0 { 0. } else { st.letter_spacing });
                        if let Some(p) = out.last_mut().filter(|p| p.k == TK::Space && p.b == b && (p.lv | lv) & 1 == 0) {
                            let d = me.fonts.kern(&set, st.font_size, p.g.last(), g.first());
                            p.nudge(d);
                        }
                        let x = if t[a..z].ends_with('\u{ad}') { Self::glyph_w(&me.fonts.shape(&set, st.font_size, "-"), st.letter_spacing) } else { 0. };
                        out.push(Tok { k: TK::Word, b, s: s + a as u32, e: s + z as u32, g, w, x, brk: brk && st.ws_wrap || wbr, done: false, lv });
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
                    let mut lv = level(s as usize);
                    let mut it = t.char_indices().peekable();
                    while let Some((i, c)) = it.next() {
                        if matches!(c, ' ' | '\t' | '\n') {
                            if let Some(a) = st_w.take() {
                                word(self, a, i, false, &mut out);
                            }
                            if c == '\n' {
                                out.push(Tok { k: TK::Br, b, s: s + i as u32, e: s + i as u32 + 1, g: none.clone(), w: 0., x: 0., brk: false, done: false, lv: level(s as usize + i) });
                            } else {
                                let mut z = i + 1;
                                if c == ' ' {
                                    while it.peek().is_some_and(|n| n.1 == ' ') {
                                        z = it.next().unwrap().0 + 1;
                                    }
                                }
                                let g = self.fonts.shape(&set, st.font_size, if c == ' ' { &t[i..z] } else { " " });
                                let w = Self::glyph_w(&g, st.letter_spacing) + st.word_spacing * g.len() as f32;
                                let x = if c != '\t' { 0. } else if st.ink.tab_size < 0. { -st.ink.tab_size } else { w * st.ink.tab_size };
                                let lv = level(s as usize + i);
                                let d = match out.last() {
                                    Some(p) if c == ' ' && p.k == TK::Word && p.b == b && (p.lv | lv) & 1 == 0 => self.fonts.kern(&set, st.font_size, p.g.last(), g.first()),
                                    _ => 0.,
                                };
                                out.push(Tok { k: TK::Space, b, s: s + i as u32, e: s + z as u32, g: if c == ' ' { g } else { none.clone() }, w: if x > 0. { x } else { w }, x, brk: st.ws_wrap, done: false, lv });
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
                        if order.is_some() {
                            // Text that runs the other way is a word of its own.
                            let now = level(s as usize + i);
                            if let Some(a) = st_w.filter(|a| now != lv && *a < i) {
                                word(self, a, i, false, &mut out);
                                st_w = Some(i);
                            }
                            lv = now;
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
        self.b[b as usize].inl.as_mut().unwrap().order = order;
        out
    }

    fn take_toks(&mut self, b: BoxId) -> Vec<Tok> {
        match self.b[b as usize].inl.as_mut().unwrap().toks.take() {
            Some(t) => t,
            None => self.make_toks(b),
        }
    }

    /// What a box takes at its start or its end.
    fn edge(&self, b: BoxId, start: bool) -> f32 {
        let x = &self.b[b as usize];
        let i = if start != x.style.rtl { 3 } else { 1 };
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
                mn = mn.max(chunk + t.g.iter().map(|g| g.adv + t.spacing(s)).fold(0., f32::max));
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
        // Rounding up a hair keeps shrink-to-fit boxes from wrapping their own text. Other browsers have no smaller
        // steps than these, so that whole numbers stay what they are.
        let up = |w: f32| ((w - 0.002) * 64.).ceil() / 64.;
        (up(mn), up(mx).max(up(mn)))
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

    /// Up to how far above the first baseline and below the last one a box reaches, where `text-box-trim` cuts it.
    fn trimmed(&self, b: BoxId, root: &Vm) -> (Option<f32>, Option<f32>) {
        let m = &root.m;
        let to = |i: u8| match EDGES[i as usize] {
            "cap" => Some(m.caps),
            "ex" => Some(m.x_height),
            "alphabetic" => Some(0.),
            _ => None,
        };
        let (over, under) = self.cut(b);
        (over.map(|i| to(i).unwrap_or(m.asc)), under.map(|i| to(i).unwrap_or(m.desc)))
    }
    /// The same by the places of the names in `EDGES`.
    pub(super) fn cut(&self, b: BoxId) -> (Option<u8>, Option<u8>) {
        let x = &self.b[b as usize];
        if x.inl.is_none() {
            return (None, None);
        }
        let (mut cut, mut ends) = (x.style.text_box(), (true, true));
        if x.node == 0 && cut.is_none() {
            // Text beside blocks.
            let p = &self.b[x.parent as usize];
            (cut, ends) = (p.style.text_box(), (p.kids.first() == Some(&b), p.kids.last() == Some(&b)));
        }
        let Some((over, under)) = cut else { return (None, None) };
        let at = |e: Option<&str>, here: bool| e.filter(|_| here).map(|e| EDGES.iter().position(|n| *n == e).unwrap_or(0) as u8);
        (at(over, ends.0), at(under, ends.1))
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
                Item::Br(k) => (self.b[k as usize].h, self.b[k as usize].base) = (0., None),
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
        let (over, under) = self.trimmed(b, &root);
        let quirks = self.d.thin;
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
            // How far what is in the line reaches, for the floats beside all of it.
            let mut ends = if quirks { (0f32, 0f32) } else { (root.top, root.bot) };
            let mut lh = ends.0 + ends.1;
            let mut of = 0;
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
                        if (t.k == TK::Atom || t.b != of) && bfc.below(oy + y + lh) {
                            of = t.b;
                            let (up, down) = self.spans(b, t, &root);
                            ends = (ends.0.max(up), ends.1.max(down));
                            if ends.0 + ends.1 > lh + 0.01 {
                                lh = ends.0 + ends.1;
                                let was = (l, r);
                                (l, r) = bfc.band(oy + y, lh, ox, ox + iw);
                                if was != (l, r) && any {
                                    // What is there already may not fit beside the floats further down.
                                    toks[i..j].iter_mut().filter(|t| below.contains(&t.b)).for_each(|t| t.done = false);
                                    below.clear();
                                    (w, any, brk, j, of) = (indent, false, None, i, 0);
                                    continue;
                                }
                            }
                        }
                        let t = &toks[j];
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
                                let mut n = t.fitting(s, r - l + 0.02 - w);
                                if n == 0 && !any {
                                    n = if t.rtl() { t.g.iter().rev().take_while(|q| q.cl == t.g[t.g.len() - 1].cl).count() } else { 1 };
                                }
                                if n == 0 {
                                    break j;
                                }
                                if n < t.g.len() {
                                    let s = s.clone();
                                    let tail = toks[j].split(n, &s);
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
            let clamped = lines.len() + 1 == clamp && !last;
            let hyphen = toks[i..end].iter().rfind(|t| !matches!(t.k, TK::Close | TK::Abs)).filter(|t| t.k == TK::Word && t.x > 0. && !last && !clamped).map(|t| (t.b, t.x));
            let row = self.b[b as usize].inl.as_ref().unwrap().order.is_some().then(|| Row::new(&toks[i..end]));
            // Of plain text each paragraph has a direction of its own.
            let (rtl, ordered) = (row.as_ref().is_some_and(|r| r.rtl), row.is_some());
            let mut line = self.build_line(b, &toks[i..end], &mut open, &root, (lines.is_empty(), indent), row.map(|r| (r, hyphen)));
            let avail = r - l;
            // What was too long starts at the edge, however much room the ellipsis leaves.
            let mut free = avail - line.w;
            if clamped || (ellipsis && line.w > avail + 0.5) {
                let edge = if rtl { line.w - avail + indent } else { avail };
                self.truncate(b, &mut line, edge, rtl);
            } else if let Some((b, w)) = hyphen.filter(|_| !ordered) {
                self.hyphen(b, w, &mut line);
            }
            free = free.min(avail - line.w);
            let tail = if last || forced { st.last_align() } else { None };
            let stop = (last || forced) && tail.is_none();
            let align = match tail.unwrap_or(st.text_align) {
                TextAlign::Justify if rtl && (stop || free <= 0.) => TextAlign::Right,
                TextAlign::Start if rtl => TextAlign::Right,
                TextAlign::End => if rtl { TextAlign::Left } else { TextAlign::Right },
                a => a,
            };
            // The first line of a paragraph starts on the other side, too.
            let mut dx = l - ox - if rtl { indent } else { 0. };
            match align {
                TextAlign::Center => dx += (free / 2.).max(0.),
                TextAlign::Right => dx += if rtl { free } else { free.max(0.) },
                TextAlign::Justify if !stop && free > 0. => justify(&mut line, free, &self.b[b as usize].inl.as_ref().unwrap().text),
                _ => {}
            }
            if let Some(a) = over.filter(|_| lines.is_empty()) {
                y -= line.base - a;
            }
            self.shift_line(&mut line, left + dx, top + y, left);
            y += line.h;
            let br = line.br;
            if self.b[br as usize].kind == Kind::Br {
                // It takes no room, but pages ask where it is: as high as its letters would be.
                let m = self.vm(br).m;
                let x = &mut self.b[br as usize];
                (x.h, x.base) = (m.asc + m.desc, Some(m.asc));
            }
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
        if let (Some(a), Some(l)) = (under, lines.last()) {
            y = (y - (l.y + l.h - l.base - a)).max(0.);
        }
        self.bound_lines(b, &lines);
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

    /// Union of fragments gives inline boxes their geometry.
    pub(super) fn bound_lines(&mut self, b: BoxId, lines: &[Line]) {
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
    }

    /// How far above and below the baseline of a line in `b` a word or a box reaches.
    fn spans(&mut self, b: BoxId, t: &Tok, root: &Vm) -> (f32, f32) {
        if t.k != TK::Atom {
            let v = self.vm(t.b);
            return (v.top, v.bot);
        }
        let (asc, desc) = self.stands(t.b);
        let lh = if self.b[t.b as usize].style.valign_len.as_ref().is_some_and(|l| l.has_pct()) { let v = self.vm(t.b); v.top + v.bot } else { 0. };
        let (s, fs) = (&self.b[t.b as usize].style, self.b[b as usize].style.font_size);
        if matches!(s.vertical_align, VAlign::Top | VAlign::Bottom) && s.valign_len.is_none() {
            return (asc + desc - root.bot, root.bot);
        }
        let sh = Self::valign(s, (&root.m, fs), asc, desc, lh);
        (asc - sh, desc + sh)
    }
    /// How far a box in a line reaches above and below its own baseline, margins included.
    fn stands(&self, b: BoxId) -> (f32, f32) {
        let e = &self.b[b as usize];
        let mh = e.h + e.m[0] + e.m[2];
        let bl = match (&e.kind, e.style.scrolls() && !e.shrink && !matches!(e.kind, Kind::Flex | Kind::Grid)) {
            // Those of the system stand on the line, whatever room is below them.
            (Kind::Rep(Rep::Control), _) if e.style.appearance && self.d.tag(e.node) == "input" => {
                let swatch = self.d.attr(e.node, "type").is_some_and(|t| t.eq_ignore_ascii_case("color"));
                e.m[0] + e.h - if swatch { e.bw[2] + e.pad[2] + 4. } else { 0. }
            }
            (Kind::Rep(_), _) | (_, true) => mh,
            (Kind::Flex | Kind::Grid | Kind::Table, _) => e.base.map_or(mh, |b| b + e.m[0]),
            _ => e.last_base.map_or(mh, |b| b + e.m[0]),
        };
        (bl, mh - bl)
    }

    /// Positions tokens on one line. Coordinates start at (0, 0) = line's top-left. If not all of it runs from left to
    /// right, there is a `Row`, with the hyphen that the line ends with.
    fn build_line(&mut self, ifc: BoxId, toks: &[Tok], open: &mut Vec<Open>, root: &Vm, (first, indent): (bool, f32), row: Option<(Row, Option<(BoxId, f32)>)>) -> Line {
        let (mut row, hyphen) = row.map_or((None, None), |r| (Some(r.0), r.1));
        let mut frags: Vec<Frag> = vec![];
        let mut x = indent;
        // In the quirks modes only text, the marker of a list and edges make a line as high as the font wants it.
        let said: Option<Vec<BoxId>> = self.d.thin.then(|| {
            let end = toks.iter().rposition(|t| t.k == TK::Word || t.k == TK::Atom).unwrap_or(0);
            let solid = toks.iter().position(|t| t.k == TK::Word || t.k == TK::Atom).unwrap_or(toks.len());
            let mut l: Vec<BoxId> = vec![];
            for (n, t) in toks.iter().enumerate() {
                let counts = match t.k {
                    TK::Word => true,
                    TK::Space => self.b[t.b as usize].style.ws_pre || n > solid && n < end,
                    TK::Open => self.edge(t.b, true) != 0. || self.edge(t.b, false) != 0.,
                    // A break counts only where there is nothing else.
                    TK::Br => solid == toks.len(),
                    _ => false,
                };
                if counts {
                    l.push(if t.k == TK::Open { t.b } else { self.b[t.b as usize].parent });
                }
            }
            l
        });
        let heavy = |b: BoxId| said.as_ref().is_none_or(|l| l.contains(&b));
        let some = |e: (f32, f32)| if e.0 + e.1 > f32::NEG_INFINITY { e } else { (0., 0.) };
        let none = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        // Extents above and below the root baseline.
        let (mut up, mut down) = if heavy(ifc) || first && self.b[ifc as usize].marker.is_some() { (root.top, root.bot) } else { none };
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
                (up, down) = if heavy(o.b) { (v.top, v.bot) } else { none };
            }
            if heavy(o.b) {
                up = up.max(v.top - o.shift);
                down = down.max(v.bot + o.shift);
            }
            o.f = frags.len();
            row.iter_mut().for_each(|r| r.open(o.b, o.f, o.rel.0, false));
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
                        ((up, down), sh) = (if heavy(t.b) { (v.top, v.bot) } else { none }, 0.);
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
                    if heavy(t.b) {
                        up = up.max(v.top - sh);
                        down = down.max(v.bot + sh);
                    }
                    x += e.m[3];
                    row.iter_mut().for_each(|r| r.open(t.b, frags.len(), rel.0, true));
                    open.push(Open { b: t.b, f: frags.len(), shift: sh, rel, layer });
                    frags.push(Frag { b: t.b, layer, k: FragKind::Box { first: true, last: false }, x: x + rel.0, y: sh - v.m.asc - pt + rel.1, w: 0., h: v.m.asc + v.m.desc + pt + pb });
                    x += e.bw[3] + e.pad[3];
                }
                TK::Close => {
                    let e = &self.b[t.b as usize];
                    row.iter_mut().for_each(|r| r.close(r.level(n)));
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
                        (up, down) = some((up, down));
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
                    let lv = row.as_ref().map_or(0, |r| r.level(n));
                    let merge = matches!(frags.last(), Some(f) if f.b == t.b && matches!(f.k, FragKind::Text { e, .. } if e == t.s)) && row.as_ref().is_none_or(|r| r.same(lv));
                    match &mut row {
                        Some(r) if merge => r.wider(t.w),
                        Some(r) => r.leaf(Some(frags.len()), lv, t.w, rel.0),
                        None => {}
                    }
                    if !merge {
                        frags.push(Frag { b: t.b, layer, k: FragKind::Text { s: t.s, e: t.s, g: vec![], base: shift + rel.1, rtl: lv & 1 != 0 }, x: x + rel.0, y: shift - v.m.asc + rel.1, w: 0., h: v.m.asc + v.m.desc });
                    }
                    let f = frags.last_mut().unwrap();
                    if let FragKind::Text { s, e, g, rtl, .. } = &mut f.k {
                        let extra = t.spacing(&st) + if t.k == TK::Space { st.word_spacing } else { 0. };
                        let own = t.g.iter().map(|q| Glyph { cl: q.cl + t.s - *s, adv: q.adv + extra, ..*q });
                        // Turned around as a whole once all of it is there. Spaces come from left to right.
                        if *rtl && t.k == TK::Word { g.extend(own.rev()) } else { g.extend(own) }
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
                    let (asc, desc) = self.stands(t.b);
                    let e = &self.b[t.b as usize];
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
                    row.iter_mut().for_each(|r| r.leaf(Some(frags.len()), r.level(n), t.w, e.m[3] + rel.0));
                    frags.push(Frag { b: t.b, layer, k: FragKind::Atom, x: x + e.m[3] + rel.0, y: top + e.m[0] + rel.1, w: e.w, h: e.h });
                    x += t.w;
                }
                TK::Abs => {
                    // Static position; made relative to the container in `shift_line`.
                    row.iter_mut().for_each(|r| r.leaf(Some(frags.len()), r.level(n), 0., 0.));
                    frags.push(Frag { b: t.b, layer: u32::MAX, k: FragKind::Atom, x, y: 0., w: 0., h: 0. });
                }
                TK::Float | TK::Br => {}
            }
        }
        for o in open.iter() {
            let f = &mut frags[o.f];
            f.w = x + o.rel.0 - f.x;
        }
        (up, down) = some((up, down));
        if let Some((b, at, u, d)) = side {
            apart.push((at..frags.len(), self.b[b as usize].style.vertical_align == VAlign::Top, up, down));
            (up, down) = some((u, d));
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
        if let Some(mut r) = row {
            if let (Some((b, w)), Some(at)) = (hyphen, frags.iter().rposition(|f| matches!(f.k, FragKind::Text { .. }))) {
                let st = self.b[b as usize].style.clone();
                let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
                let hy = self.fonts.shape(&set, st.font_size, "-");
                if let FragKind::Text { s, e, g, .. } = &mut frags[at].k {
                    g.extend(hy.iter().map(|q| Glyph { cl: *e - *s - 2, adv: w, ..*q }));
                }
                frags[at].w += w;
                r.wider(w);
            }
            frags.iter_mut().for_each(|f| if let FragKind::Text { g, rtl: true, .. } = &mut f.k { g.reverse() });
            x = r.arrange(&self.b, &mut frags, indent);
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
            // What `align=middle` has always meant for pictures.
            VAlign::Centre => (asc - desc) / 2.,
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

    /// Cuts the line at `avail`, counted like the places in it, and appends an ellipsis. Lines that run from right to
    /// left end on the left, so there it is the left edge.
    pub(super) fn truncate(&mut self, b: BoxId, l: &mut Line, avail: f32, rtl: bool) {
        let st = self.b[b as usize].style.clone();
        let set = self.fonts.set(&st.font_family, st.font_weight, st.italic, &st.ink.forms, st.letter_spacing != 0.);
        let dots = self.fonts.shape(&set, st.font_size, "…");
        let ew: f32 = dots.iter().map(|g| g.adv).sum();
        if rtl {
            return self.truncate_left(b, l, avail, &set, &dots);
        }
        let lim = (avail - ew).max(0.);
        let mut cut = None;
        for (i, f) in l.frags.iter_mut().enumerate() {
            if f.layer == u32::MAX {
                continue;
            }
            match &mut f.k {
                FragKind::Text { g, .. } => {
                    if f.x + f.w > lim + 0.01 {
                        let mut x = f.x;
                        let n = g.iter().take_while(|q| {
                            x += q.adv;
                            x <= lim + 0.01
                        }).count();
                        f.keep_left(n);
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
        l.frags.push(Frag { b: fb, layer, k: FragKind::Text { s: e, e, g: dots.to_vec(), base, rtl: false }, x: at, y, w: ew, h });
        l.w = at + ew - l.x;
    }
    fn truncate_left(&mut self, b: BoxId, l: &mut Line, edge: f32, set: &FontSet, dots: &[Glyph]) {
        let ew: f32 = dots.iter().map(|g| g.adv).sum();
        let right = l.x + l.w;
        let lim = (edge + ew).min(right);
        // Of what is past the edge, only the part of a text that still fits stays.
        let mut at = right;
        l.frags.retain_mut(|f| {
            if f.layer == u32::MAX || matches!(f.k, FragKind::Box { .. }) {
                return true;
            }
            if f.x < lim - 0.01 {
                let FragKind::Text { g, .. } = &f.k else { return false };
                let mut x = f.x;
                let n = g.iter().take_while(|q| {
                    let past = x < lim - 0.01;
                    x += if past { q.adv } else { 0. };
                    past
                }).count();
                f.keep_right(n);
                if !matches!(&f.k, FragKind::Text { g, .. } if !g.is_empty()) {
                    return false;
                }
            }
            at = at.min(f.x);
            true
        });
        l.frags.retain_mut(|f| {
            if !matches!(f.k, FragKind::Box { .. }) {
                return true;
            }
            let end = f.x + f.w;
            f.x = f.x.max(at - ew);
            f.w = end - f.x;
            f.w > 0.
        });
        let m = self.fonts.metrics(set, self.b[b as usize].style.font_size);
        let owner = l.frags.iter().find(|f| matches!(f.k, FragKind::Text { .. })).map(|f| (f.b, f.y, f.h, f.layer, if let FragKind::Text { base, e, .. } = f.k { (base, e) } else { (0., 0) }));
        let (fb, y, h, layer, (base, e)) = owner.unwrap_or((b, -m.asc, m.asc + m.desc, 0, (0., 0)));
        l.frags.push(Frag { b: fb, layer, k: FragKind::Text { s: e, e, g: dots.to_vec(), base, rtl: false }, x: at - ew, y, w: ew, h });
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
