//! Text of scripts that are written from right to left. Which way the letters of a text run follows from the bidirectional
//! algorithm of Unicode; how the letters of Arabic join, and where their marks go, from the tables of the font.
//!
//! All other text never gets here: `plain` tells the two apart, and `Fonts::shape` does the rest.
use super::font::{invisible, FontSet, Fonts, Glyph, Inst};
use rustybuzz::{BufferFlags, Direction, Feature, ShapePlan, UnicodeBuffer};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};
use ttf_parser::gpos::PositioningSubtable as Pos;
use ttf_parser::gsub::SubstitutionSubtable as Sub;
use ttf_parser::opentype_layout::{ChainedContextLookup as Chain, ContextLookup as Context, Coverage, LookupSubtable};
use ttf_parser::Tag;
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};

/// Whether nothing in the text can run from right to left, unless what is around it does.
pub fn plain(t: &str) -> bool {
    let b = t.as_bytes();
    // Nearly all text ends here, so this looks at many bytes at once.
    if !b.chunks(64).any(|c| c.iter().fold(false, |a, b| a | (*b >= 0xd6))) {
        return true;
    }
    !t.chars().any(|c| turns(c as u32))
}
fn turns(c: u32) -> bool {
    c >= 0x590 && matches!(c, 0x590..=0x8ff | 0x200f | 0x202a..=0x202e | 0x2066..=0x2069 | 0xfb1d..=0xfdff | 0xfe70..=0xfefe | 0x10800..=0x10fff | 0x1e800..=0x1efff)
}
/// Whether the first letter with a direction runs from right to left.
pub fn first_strong(t: &str) -> Option<bool> {
    t.chars().find_map(|c| match c {
        'a'..='z' | 'A'..='Z' => Some(false),
        '\0'..='\u{7f}' => None,
        _ => match bidi_class(c) {
            BidiClass::L => Some(false),
            BidiClass::R | BidiClass::AL => Some(true),
            _ => None,
        },
    })
}
/// Whether a character sits on the one before it.
pub fn is_mark(c: char) -> bool {
    c >= '\u{300}' && bidi_class(c) == BidiClass::NSM
}

/// The scripts here that fonts have rules for. Digits and punctuation belong to none.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Hebrew,
    Arabic,
    /// The letters of these join, too.
    Joined,
    Other,
}
fn kind(c: char) -> Option<Kind> {
    Some(match c as u32 {
        0x591..=0x5f4 | 0xfb1d..=0xfb4f => Kind::Hebrew,
        0x60c | 0x61b | 0x61f | 0x640 | 0x660..=0x66c | 0x6dd | 0x6f0..=0x6f9 => return None,
        0x600..=0x6ff | 0x750..=0x77f | 0x870..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfefe => Kind::Arabic,
        0x700..=0x74f | 0x7c0..=0x7ff | 0x840..=0x86f | 0x10ac0..=0x10aff | 0x10b80..=0x10baf | 0x10d00..=0x10d3f | 0x10f30..=0x10fdf | 0x1e900..=0x1e95f => Kind::Joined,
        0x780..=0x7bf | 0x800..=0x83f | 0x10800..=0x10fff | 0x1e800..=0x1efff => Kind::Other,
        _ => return None,
    })
}
/// Whether the letter joins with those next to it.
pub fn cursive(c: char) -> bool {
    c == '\u{640}' || matches!(kind(c), Some(Kind::Arabic | Kind::Joined))
}
/// Whether the simple way of `Fonts::shape` is not enough even if the text runs from left to right.
fn special(t: &str) -> bool {
    !plain(t) && t.chars().any(|c| kind(c).is_some())
}

/// The parts of one line that run one way, in the order they are seen. `rtl` is for the line as a whole.
pub fn runs(t: &str, rtl: bool) -> Vec<(Range<usize>, bool)> {
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let mut l = BidiInfo::new(t, Some(base)).levels;
    // Spaces at the end are at the end for whoever reads the line.
    let end = t.trim_end_matches([' ', '\t']).len();
    l[end..].iter_mut().for_each(|l| *l = base);
    let mut parts: Vec<Range<usize>> = vec![];
    for i in 0..l.len() {
        match parts.last_mut().filter(|p| l[p.start] == l[i]) {
            Some(p) => p.end = i + 1,
            None => parts.push(i..i + 1),
        }
    }
    let levels: Vec<Level> = parts.iter().map(|p| l[p.start]).collect();
    BidiInfo::reorder_visual(&levels).into_iter().map(|i| (parts[i].clone(), levels[i].is_rtl())).collect()
}

/// A glyph that draws nothing: it moves those after it by its advance, and up or down by this much, until the next of its
/// kind. Marks have places of their own above and below the letters.
pub const MOVE: u16 = u16::MAX;
impl Glyph {
    fn moved(x: f32, y: f32, cl: u32) -> Glyph {
        Glyph { id: MOVE, face: (y * 32.).clamp(-32000., 32000.) as i16 as u16, adv: x, cl }
    }
    /// How far down a glyph of that kind puts the next ones.
    pub fn down(&self) -> f32 {
        -(self.face as i16 as f32) / 32.
    }
}

/// Hands out the glyphs that draw something, with where they are from the start of the line and how far below it.
/// `gap` is the space after one. Returns where the line ends.
pub fn places(g: &[Glyph], gap: impl Fn(&Glyph) -> f32, mut f: impl FnMut(&Glyph, f32, f32)) -> f32 {
    let (mut x, mut y) = (0., 0.);
    for q in g {
        if q.id == MOVE {
            y = q.down();
        } else {
            f(q, x, y);
            x += gap(q);
        }
        x += q.adv;
    }
    x
}

/// How much of a text is shaped at once.
const LONG: usize = 4096;
/// How often a font may take far too long before its rules are left alone.
const STRIKES: u8 = 3;

/// Whether the rules of a font are few enough to be used. Fonts come from the network, and a small file can have
/// tables that use the same bytes thousands of times.
fn fits(f: &ttf_parser::Face) -> bool {
    let t = f.tables();
    let mut left = Left { subs: 1 << 15, steps: 1 << 22, tests: 1 << 17 };
    let ok = t.gsub.is_none_or(|t| (0..t.lookups.len()).all(|i| t.lookups.get(i).is_none_or(|l| left.lookup::<Sub>(&l.subtables, of_sub))));
    ok && t.gpos.is_none_or(|t| (0..t.lookups.len()).all(|i| t.lookups.get(i).is_none_or(|l| left.lookup::<Pos>(&l.subtables, of_pos))))
}
struct Left {
    subs: usize,
    /// What it takes to make a list of all the rules.
    steps: usize,
    /// How many rules can be looked at for one letter.
    tests: usize,
}
impl Left {
    fn lookup<'a, T: LookupSubtable<'a>>(&mut self, l: &ttf_parser::opentype_layout::LookupSubtables<'a>, of: fn(&T, &mut usize) -> Option<usize>) -> bool {
        let mut most = 0;
        for i in 0..l.len() {
            if self.subs == 0 {
                return false;
            }
            self.subs -= 1;
            let Some(s) = l.get::<T>(i) else { continue };
            let Some(n) = of(&s, &mut self.steps) else { return false };
            most += n + 1;
        }
        self.tests = self.tests.saturating_sub(most);
        // One rule can use a lookup again and again.
        self.tests > 0 && most <= 1 << 14
    }
}
fn take(steps: &mut usize, n: usize) -> Option<()> {
    *steps = steps.checked_sub(n + 1)?;
    Some(())
}
fn covers(c: &Coverage, steps: &mut usize) -> Option<()> {
    take(steps, match c {
        Coverage::Format1 { glyphs } => glyphs.len() as usize,
        Coverage::Format2 { records } => records.len() as usize,
    })
}
/// The largest of some sets of rules.
fn largest(n: u16, steps: &mut usize, of: impl Fn(u16) -> Option<u16>) -> Option<usize> {
    take(steps, n as usize)?;
    Some((0..n).filter_map(of).max().unwrap_or(0) as usize)
}
fn of_sub(s: &Sub, steps: &mut usize) -> Option<usize> {
    covers(&s.coverage(), steps)?;
    match s {
        Sub::Ligature(l) => largest(l.ligature_sets.len(), steps, |i| l.ligature_sets.get(i).map(|s| s.len())),
        Sub::Context(c) => of_context(c, steps),
        Sub::ChainContext(c) => of_chain(c, steps),
        _ => Some(1),
    }
}
fn of_pos(s: &Pos, steps: &mut usize) -> Option<usize> {
    covers(&s.coverage(), steps)?;
    match s {
        Pos::Context(c) => of_context(c, steps),
        Pos::ChainContext(c) => of_chain(c, steps),
        _ => Some(1),
    }
}
fn of_context(c: &Context, steps: &mut usize) -> Option<usize> {
    match c {
        Context::Format1 { sets, .. } | Context::Format2 { sets, .. } => largest(sets.len(), steps, |i| sets.get(i).map(|s| s.len())),
        Context::Format3 { .. } => Some(1),
    }
}
fn of_chain(c: &Chain, steps: &mut usize) -> Option<usize> {
    match c {
        Chain::Format1 { sets, .. } | Chain::Format2 { sets, .. } => largest(sets.len(), steps, |i| sets.get(i).map(|s| s.len())),
        Chain::Format3 { .. } => Some(1),
    }
}

impl Inst {
    /// The font with its rules at hand, if they can be used.
    fn ruled(&self) -> Option<&rustybuzz::Face<'static>> {
        if self.strikes.get() >= STRIKES {
            return None;
        }
        self.ruled.get_or_init(|| fits(&self.face).then(|| Box::new(rustybuzz::Face::from_face(self.face.clone())))).as_deref()
    }
}

/// The other one of a pair, for text that runs from right to left.
fn mirrored(c: char) -> char {
    const PAIRS: [char; 16] = ['(', ')', '<', '>', '[', ']', '{', '}', '«', '»', '‹', '›', '≤', '≥', '⟨', '⟩'];
    PAIRS.iter().position(|p| *p == c).map_or(c, |i| PAIRS[i ^ 1])
}

/// Letters that one font draws.
struct Piece {
    face: u16,
    kind: Option<Kind>,
    /// With what goes to the font, and where that is in the text.
    text: Vec<(char, u32)>,
    done: Option<Vec<Glyph>>,
}

impl Fonts {
    /// Maps text that runs one way to glyphs from left to right, as they are seen. Letters join with those in `before`
    /// and `after`, which are not drawn.
    pub fn shape_run(&mut self, set: &FontSet, size: f32, rtl: bool, before: &str, text: &str, after: &str) -> Rc<[Glyph]> {
        if !rtl && !special(text) {
            return self.shape(set, size, text);
        }
        let key = (set.id | 1 << 31, size.to_bits());
        let word = format!("{}{before}\0{after}\0{text}", if rtl { 'r' } else { 'l' });
        if let Some(g) = self.words.get(&key).and_then(|w| w.get(&*word)) {
            return g.clone();
        }
        let pieces = self.pieces(set, size, text);
        let mut out: Vec<Vec<Glyph>> = Vec::with_capacity(pieces.len());
        for (i, p) in pieces.iter().enumerate() {
            if let Some(g) = &p.done {
                out.push(g.clone());
                continue;
            }
            // Letters of two fonts do not touch, but each has the form that it would have next to the other.
            let near = |q: Option<&Piece>, back: bool| -> Option<String> {
                let t = &q?.text;
                let l: Vec<char> = if back { t.iter().rev().take(5).rev().map(|c| c.0).collect() } else { t.iter().take(5).map(|c| c.0).collect() };
                Some(l.into_iter().collect())
            };
            let a = if i == 0 { before.into() } else { near(pieces.get(i - 1), true).unwrap_or_default() };
            let b = if i + 1 == pieces.len() { after.into() } else { near(pieces.get(i + 1), false).unwrap_or_default() };
            out.push(self.piece(set, size, rtl, &a, p, &b));
        }
        if rtl {
            out.reverse();
        }
        let r: Rc<[Glyph]> = out.concat().into();
        self.keep(key, word, &r);
        r
    }

    /// Divides text by the fonts for its letters. Marks stay with the letter that they are on.
    fn pieces(&mut self, set: &FontSet, size: f32, text: &str) -> Vec<Piece> {
        let mut known = vec![None; set.cands.len()];
        let mut out: Vec<Piece> = vec![];
        let mut it = text.char_indices().peekable();
        while let Some((i, c)) = it.next() {
            let how = super::emoji::cluster(&text[i..]);
            if let Some((n, super::emoji::As::Picture)) = how {
                let mut g = self.shape(set, size, &text[i..i + n]).to_vec();
                g.iter_mut().for_each(|g| g.cl = i as u32);
                out.push(Piece { face: 0, kind: None, text: vec![], done: Some(g) });
                while it.next_if(|c| c.0 < i + n).is_some() {}
                continue;
            }
            // These say whether the letters next to them join.
            let joiner = |c: char| matches!(c, '\u{200c}' | '\u{200d}');
            if invisible(c) && !joiner(c) {
                continue;
            }
            let c = if c == '\u{a0}' || c == '\u{202f}' { ' ' } else { c };
            let mut l = vec![(c, i as u32)];
            while let Some((i, c)) = it.next_if(|c| is_mark(c.1) || invisible(c.1)) {
                if !invisible(c) || joiner(c) {
                    l.push((c, i as u32));
                }
            }
            let last = out.last_mut().filter(|p| p.done.is_none());
            if joiner(c) {
                match last {
                    Some(p) => p.text.append(&mut l),
                    None => out.push(Piece { face: set.first, kind: None, text: l, done: None }),
                }
                continue;
            }
            let face = self.face_of_all(set, size, &l, how.map(|h| h.1), &mut known);
            let of = kind(c);
            match last.filter(|p| p.face == face && (of.is_none() || p.kind.is_none() || p.kind == of) && p.text.len() < LONG) {
                Some(p) => {
                    p.kind = p.kind.or(of);
                    p.text.append(&mut l);
                }
                None => out.push(Piece { face, kind: of, text: l, done: None }),
            }
        }
        out
    }
    /// The font for a letter with its marks: the first that has all of them, or else that of the letter.
    fn face_of_all(&mut self, set: &FontSet, size: f32, l: &[(char, u32)], how: Option<super::emoji::As>, known: &mut [Option<Option<u16>>]) -> u16 {
        let base = self.face_for(set, size, l[0].0, how, known).map_or(set.first, |f| f.0);
        let has = |me: &Fonts, f: u16| me.insts.get(f as usize).is_some_and(|i| l.iter().all(|c| invisible(c.0) || i.face.glyph_index(c.0).is_some()));
        if l.len() == 1 || has(self, base) {
            return base;
        }
        let more = l[1..].iter().take(8).filter_map(|c| self.face_for(set, size, c.0, None, known).map(|f| f.0)).collect::<Vec<_>>();
        more.into_iter().find(|f| has(self, *f)).unwrap_or(base)
    }

    fn piece(&mut self, set: &FontSet, size: f32, rtl: bool, before: &str, p: &Piece, after: &str) -> Vec<Glyph> {
        let Some(inst) = self.insts.get(p.face as usize).cloned() else { return vec![] };
        let Some(face) = inst.ruled() else { return self.simple(size, rtl, p, &inst) };
        let mut b = UnicodeBuffer::new();
        b.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        b.set_pre_context(before);
        p.text.iter().for_each(|(c, at)| b.add(*c, *at));
        b.set_post_context(after);
        let way = if rtl { Direction::RightToLeft } else { Direction::LeftToRight };
        b.set_direction(way);
        b.guess_segment_properties();
        let script = b.script();
        let plan = self.plans.entry((set.id, p.face, script.tag().0, rtl)).or_insert_with(|| Rc::new(ShapePlan::new(face, way, Some(script), None, &features(set)))).clone();
        let start = Instant::now();
        let g = rustybuzz::shape_with_plan(face, &plan, b);
        if start.elapsed() > Duration::from_millis(40) + Duration::from_micros(40) * p.text.len() as u32 {
            inst.strikes.set(inst.strikes.get() + 1);
        }
        let k = size / inst.upem;
        let mut out = Vec::with_capacity(g.len());
        for (i, at) in g.glyph_infos().iter().zip(g.glyph_positions()) {
            let (x, y) = (at.x_offset as f32 * k, at.y_offset as f32 * k);
            let away = x != 0. || y != 0.;
            if away {
                out.push(Glyph::moved(x, y, i.cluster));
            }
            out.push(Glyph { id: i.glyph_id as u16, face: p.face, adv: at.x_advance as f32 * k, cl: i.cluster });
            if away {
                out.push(Glyph::moved(-x, 0., i.cluster));
            }
        }
        out
    }
    /// Without the rules of the font: one glyph for each letter.
    fn simple(&self, size: f32, rtl: bool, p: &Piece, inst: &Inst) -> Vec<Glyph> {
        let one = |&(c, cl): &(char, u32)| {
            let id = inst.face.glyph_index(if rtl { mirrored(c) } else { c }).unwrap_or_default();
            let adv = if is_mark(c) { 0. } else { inst.face.glyph_hor_advance(id).unwrap_or(0) as f32 * size / inst.upem };
            Glyph { id: id.0, face: p.face, adv, cl }
        };
        let l = p.text.iter().filter(|c| !invisible(c.0)).map(one);
        if rtl { l.rev().collect() } else { l.collect() }
    }

    /// Maps a whole line to glyphs from left to right, as they are seen. `rtl` is for the line as a whole.
    pub fn line(&mut self, set: &FontSet, size: f32, text: &str, rtl: bool) -> Rc<[Glyph]> {
        if !rtl && plain(text) {
            return self.shape(set, size, text);
        }
        let mut out = vec![];
        for (r, rtl) in runs(text, rtl) {
            let g = self.shape_run(set, size, rtl, "", &text[r.clone()], "");
            out.extend(g.iter().map(|g| Glyph { cl: g.cl + r.start as u32, ..*g }));
        }
        out.into()
    }
}

/// What the page asks of the font, other than what is always so.
fn features(set: &FontSet) -> Vec<Feature> {
    let on = |t: &[u8; 4]| [b"ccmp", b"rlig", b"liga", b"clig", b"calt", b"rclt", b"kern"].contains(&t);
    let mut out: Vec<Feature> = vec![];
    for (i, (t, v)) in set.feats.iter().enumerate() {
        let last = !set.feats[i + 1..].iter().any(|f| f.0 == *t);
        if last && !(on(t) && *v == 1) {
            out.push(Feature::new(Tag::from_bytes(t), *v, ..));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_what_turns() {
        assert!(plain("") && plain("Hello, wörld – 你好 \u{1f600} привет \u{200b}"));
        assert!(!plain("a שלום") && !plain("مرحبا") && !plain("x\u{202e}y") && !plain("\u{1e900}"));
        // Each letter that runs from right to left is known to be one.
        for c in (0x80..0x20000).filter_map(char::from_u32) {
            assert!(!matches!(bidi_class(c), BidiClass::R | BidiClass::AL | BidiClass::AN) || !plain(&c.to_string()), "{:x}", c as u32);
        }
        assert_eq!((first_strong("12 (שלום) a"), first_strong("1. a ש"), first_strong("12 +")), (Some(true), Some(false), None));
    }
    #[test]
    fn orders_lines() {
        let see = |t: &str, rtl: bool| runs(t, rtl).into_iter().map(|(r, back)| if back { t[r].chars().rev().collect::<String>() } else { t[r].to_string() }).collect::<String>();
        assert_eq!(see("ab גד 12 ef", false), "ab 12 דג ef");
        assert_eq!(see("אב cd 12.", true), ".cd 12 בא");
        assert_eq!(see("אב! ", true), " !בא");
        assert_eq!(see("אב! ", false), "בא! ");
        assert_eq!(see("Hello!", true), "!Hello");
    }
    #[test]
    fn arabic_letters_join() {
        let have = |c: char| super::super::font::system_fonts().iter().any(|f| f.family == "Arial") && c != '\0';
        if !cfg!(windows) || !have('ب') {
            return;
        }
        let mut f = Fonts::default();
        let s = f.set(&vec!["Arial".into()].into(), 400, false, &Default::default(), false);
        let ids = |g: &[Glyph]| g.iter().filter(|g| g.id != MOVE).map(|g| g.id).collect::<Vec<_>>();
        // The same letter alone, and at the start, in the middle and at the end of a word: this one looks different in all of them.
        let one = ids(&f.shape_run(&s, 16., true, "", "ع", ""));
        let all = f.shape_run(&s, 16., true, "", "ععع", "");
        let l = ids(&all);
        assert!(l.len() == 3 && !l.contains(&one[0]) && l[0] != l[1] && l[1] != l[2] && l[0] != l[2], "{one:?} {l:?}");
        // They are seen from right to left.
        assert_eq!(all.iter().map(|g| g.cl).collect::<Vec<_>>(), [4, 2, 0]);
        // A word can be in two parts, and still joins.
        assert_eq!(ids(&f.shape_run(&s, 16., true, "", "ع", "عع")), l[2..]);
        assert_eq!(ids(&f.shape_run(&s, 16., true, "ع", "عع", "")), l[..2]);
        // What keeps letters apart, and what stands for one.
        assert_eq!(ids(&f.shape_run(&s, 16., true, "", "ع\u{200c}ع", "")), [one[0], one[0]]);
        assert_eq!(ids(&f.shape_run(&s, 16., true, "", "ع\u{200d}", "")), l[2..]);
        // Two letters that are always written as one.
        assert_eq!(ids(&f.shape_run(&s, 16., true, "", "لا", "")).len(), 1);
        // Marks take no room.
        let w = |g: &[Glyph]| g.iter().map(|g| g.adv).sum::<f32>();
        let (bare, marked) = (f.shape_run(&s, 16., true, "", "بب", ""), f.shape_run(&s, 16., true, "", "بَبِ", ""));
        assert!((w(&bare) - w(&marked)).abs() < 0.01 && marked.iter().any(|g| g.id == MOVE), "{marked:?}");
        // Brackets open to the other side.
        let (open, close) = (ids(&f.shape(&s, 16., "(")), ids(&f.shape(&s, 16., ")")));
        assert_eq!(ids(&f.shape_run(&s, 16., true, "", "(ב)", "")).iter().map(|g| [open[0], close[0]].iter().position(|o| o == g)).collect::<Vec<_>>(), [Some(0), None, Some(1)]);
        // Of text in both directions, each part has its own way.
        assert_eq!(f.line(&s, 16., "אב cd", true).iter().map(|g| g.cl).collect::<Vec<_>>(), [5, 6, 4, 2, 0]);
    }
    #[test]
    fn fonts_that_ask_too_much() {
        let mut left = Left { subs: 1, steps: 9, tests: 9 };
        assert!(take(&mut left.steps, 4).is_some() && take(&mut left.steps, 4).is_none() && left.subs == 1 && left.tests == 9);
        // The rules of fonts that people use are far fewer.
        for f in super::super::font::system_fonts().iter().take(400) {
            let Ok(face) = ttf_parser::Face::parse(f.data(), f.index) else { continue };
            assert!(fits(&face), "{}", f.family);
        }
    }
}
