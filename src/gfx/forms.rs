//! What a page asks of the letters of a font beyond family, weight and slope: other forms of them, which the font has
//! as features, and places on the axes along which its outlines vary.
use super::font::Glyph;
use std::rc::Rc;
use ttf_parser::gsub::{SingleSubstitution, SubstitutionSubtable as Sub};
use ttf_parser::opentype_layout::{ChainedContextLookup, Class, ContextLookup, Coverage, LayoutTable, SequenceLookupRecord};
use ttf_parser::{GlyphId, LazyArray16, Tag};

pub type Name = [u8; 4];

/// The properties, all inherited. Each of the first five is a set of words, by their place in the lists below.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Forms {
    pub ligatures: u16,
    pub caps: u16,
    pub numeric: u16,
    pub east_asian: u16,
    pub place: u16,
    /// `font-feature-settings`.
    pub feats: Option<Rc<[(Name, u32)]>>,
    /// `font-variation-settings`, with the numbers as their bits.
    pub axes: Option<Rc<[(Name, u32)]>>,
    /// `font-stretch`: how many tenths of a percent wider than normal.
    pub wide: i16,
    /// `font-kerning: none`.
    pub no_kern: bool,
    /// `font-optical-sizing: none`.
    pub no_size: bool,
    /// The language is written with Arabic letters, for which names like `sans-serif` stand for other fonts.
    pub arabic: bool,
}

/// A word, what it cannot stand together with (all of the same number), and what it asks of a font.
pub type Words = [(&'static str, u8, &'static [(&'static Name, u32)])];
#[rustfmt::skip]
pub const LIGATURES: &Words = &[
    ("none", 0, &[(b"liga", 0), (b"clig", 0), (b"dlig", 0), (b"hlig", 0), (b"calt", 0)]),
    ("common-ligatures", 1, &[(b"liga", 1), (b"clig", 1)]), ("no-common-ligatures", 1, &[(b"liga", 0), (b"clig", 0)]),
    ("discretionary-ligatures", 2, &[(b"dlig", 1)]), ("no-discretionary-ligatures", 2, &[(b"dlig", 0)]),
    ("historical-ligatures", 3, &[(b"hlig", 1)]), ("no-historical-ligatures", 3, &[(b"hlig", 0)]),
    ("contextual", 4, &[(b"calt", 1)]), ("no-contextual", 4, &[(b"calt", 0)]),
];
pub const CAPS: &Words = &[
    ("small-caps", 0, &[(b"smcp", 1)]),
    ("all-small-caps", 0, &[(b"smcp", 1), (b"c2sc", 1)]),
    ("petite-caps", 0, &[(b"pcap", 1)]),
    ("all-petite-caps", 0, &[(b"pcap", 1), (b"c2pc", 1)]),
    ("unicase", 0, &[(b"unic", 1)]),
    ("titling-caps", 0, &[(b"titl", 1)]),
];
#[rustfmt::skip]
pub const NUMERIC: &Words = &[
    ("lining-nums", 0, &[(b"lnum", 1)]), ("oldstyle-nums", 0, &[(b"onum", 1)]),
    ("proportional-nums", 1, &[(b"pnum", 1)]), ("tabular-nums", 1, &[(b"tnum", 1)]),
    ("diagonal-fractions", 2, &[(b"frac", 1)]), ("stacked-fractions", 2, &[(b"afrc", 1)]),
    ("ordinal", 3, &[(b"ordn", 1)]), ("slashed-zero", 4, &[(b"zero", 1)]),
];
#[rustfmt::skip]
pub const EAST_ASIAN: &Words = &[
    ("jis78", 0, &[(b"jp78", 1)]), ("jis83", 0, &[(b"jp83", 1)]), ("jis90", 0, &[(b"jp90", 1)]), ("jis04", 0, &[(b"jp04", 1)]),
    ("simplified", 0, &[(b"smpl", 1)]), ("traditional", 0, &[(b"trad", 1)]),
    ("full-width", 1, &[(b"fwid", 1)]), ("proportional-width", 1, &[(b"pwid", 1)]), ("ruby", 2, &[(b"ruby", 1)]),
];
pub const PLACE: &Words = &[("sub", 0, &[(b"subs", 1)]), ("super", 0, &[(b"sups", 1)])];

impl Forms {
    fn words(&self) -> impl Iterator<Item = &'static (&'static str, u8, &'static [(&'static Name, u32)])> + '_ {
        let all = [(self.ligatures, LIGATURES), (self.caps, CAPS), (self.numeric, NUMERIC), (self.east_asian, EAST_ASIAN), (self.place, PLACE)];
        all.into_iter().flat_map(|(on, l)| l.iter().enumerate().filter(move |w| on >> w.0 & 1 != 0).map(|w| w.1))
    }
    /// Features and their numbers; a later one wins over an earlier. `spaced` is for text with space between the letters.
    pub fn features(&self, spaced: bool) -> Vec<(Name, u32)> {
        let mut out: Vec<(Name, u32)> = [b"ccmp", b"rlig", b"liga", b"clig", b"calt", b"rclt", b"kern"].map(|t| (*t, 1)).into();
        if spaced && self.ligatures & 0b110 == 0 {
            out.extend([(*b"liga", 0), (*b"clig", 0)]);
        }
        if self.no_kern {
            out.push((*b"kern", 0));
        }
        out.extend(self.words().flat_map(|w| w.2.iter().map(|f| (*f.0, f.1))));
        out.extend(self.feats.iter().flat_map(|f| f.iter()));
        out
    }
}

/// The lookups of a font that some features need, in their order, each with the number of its feature.
pub fn lookups(t: Option<LayoutTable<'static>>, feats: &[(Name, u32)]) -> Vec<(u16, u32)> {
    let Some(t) = t else { return vec![] };
    let script = t.scripts.find(Tag::from_bytes(b"latn")).or_else(|| t.scripts.find(Tag::from_bytes(b"DFLT"))).or_else(|| t.scripts.get(0));
    let Some(l) = script.and_then(|s| s.default_language.or_else(|| s.languages.get(0))) else { return vec![] };
    let mut out = vec![];
    for f in l.feature_indices.into_iter().filter_map(|i| t.features.get(i)) {
        if let Some((_, v)) = feats.iter().rev().find(|x| Tag::from_bytes(&x.0) == f.tag).filter(|x| x.1 != 0) {
            out.extend(f.lookup_indices.into_iter().map(|i| (i, *v)));
        }
    }
    out.sort_unstable();
    out.dedup_by_key(|l| l.0);
    out
}

/// How deep a rule can use other rules, as in other browsers.
const DEEP: u8 = 6;

/// Puts other letters in place of those of one face, as the rules of its font say.
pub struct Changer<'a> {
    pub table: LayoutTable<'static>,
    pub face: u16,
    pub g: &'a mut Vec<Glyph>,
    /// How many more rules may be looked at. Fonts come from the network.
    pub left: usize,
}

impl Changer<'_> {
    pub fn run(&mut self, all: &[(u16, u32)], can: impl Fn(u16, u16) -> bool) {
        for &(l, v) in all {
            let mut i = 0;
            while i < self.g.len() && self.left > 0 {
                let on = self.at(i).is_some_and(|g| can(l, g.0));
                i += if on { self.lookup(l, v, i, 0).unwrap_or(1).max(1) } else { 1 };
            }
        }
    }

    fn at(&self, i: usize) -> Option<GlyphId> {
        self.g.get(i).filter(|g| g.face == self.face).map(|g| GlyphId(g.id))
    }

    /// Uses a lookup at a place. Says how many letters it was about, if it was about any.
    fn lookup(&mut self, l: u16, v: u32, i: usize, deep: u8) -> Option<usize> {
        let l = self.table.lookups.get(l)?;
        for s in 0..l.subtables.len() {
            self.left = self.left.checked_sub(1)?;
            let Some(s) = l.subtables.get::<Sub>(s) else { continue };
            if let Some(n) = self.rule(&s, v, i, deep) {
                return Some(n);
            }
        }
        None
    }

    fn rule(&mut self, s: &Sub, v: u32, i: usize, deep: u8) -> Option<usize> {
        let me = self.at(i)?;
        let c = s.coverage().get(me)?;
        match s {
            Sub::Single(s) => {
                self.g[i].id = match s {
                    SingleSubstitution::Format1 { delta, .. } => me.0.wrapping_add(*delta as u16),
                    SingleSubstitution::Format2 { substitutes, .. } => substitutes.get(c)?.0,
                };
                Some(1)
            }
            Sub::Alternate(a) => {
                self.g[i].id = a.alternate_sets.get(c)?.alternates.get(u16::try_from(v).ok()?.checked_sub(1)?)?.0;
                Some(1)
            }
            Sub::Ligature(l) => {
                for lig in l.ligature_sets.get(c)? {
                    self.left = self.left.checked_sub(1)?;
                    let n = lig.components.len() as usize;
                    if lig.components.into_iter().enumerate().all(|(k, g)| self.at(i + 1 + k) == Some(g)) {
                        self.g[i].id = lig.glyph.0;
                        self.g.drain(i + 1..i + 1 + n);
                        return Some(1);
                    }
                }
                None
            }
            Sub::Context(x) => {
                let (n, then) = self.context(x, i, c)?;
                Some(self.then(then, i, n, deep))
            }
            Sub::ChainContext(x) => {
                let (n, then) = self.chain(x, i, c)?;
                Some(self.then(then, i, n, deep))
            }
            _ => None,
        }
    }

    /// Whether the letters from `i` on, or back from it, are these.
    fn ids(&self, l: LazyArray16<u16>, i: usize, back: bool) -> bool {
        self.all(l, i, back, |g, want| g.0 == want)
    }
    fn all(&self, l: LazyArray16<u16>, i: usize, back: bool, is: impl Fn(GlyphId, u16) -> bool) -> bool {
        l.into_iter().enumerate().all(|(k, want)| step(i, k, back).and_then(|i| self.at(i)).is_some_and(|g| is(g, want)))
    }
    fn covered<'a>(&self, l: impl IntoIterator<Item = Coverage<'a>>, i: usize, back: bool) -> bool {
        l.into_iter().enumerate().all(|(k, c)| step(i, k, back).and_then(|i| self.at(i)).is_some_and(|g| c.contains(g)))
    }

    /// How many letters a rule about neighbours is about, and what is then to be done with them.
    fn context<'a>(&mut self, x: &ContextLookup<'a>, i: usize, c: u16) -> Option<(usize, LazyArray16<'a, SequenceLookupRecord>)> {
        let (set, classes) = match x {
            ContextLookup::Format1 { sets, .. } => (sets.get(c)?, None),
            ContextLookup::Format2 { classes, sets, .. } => (sets.get(classes.get(self.at(i)?))?, Some(classes)),
            ContextLookup::Format3 { coverages, lookups, .. } => return self.covered(*coverages, i + 1, false).then(|| (1 + coverages.len() as usize, *lookups)),
        };
        for r in set {
            self.left = self.left.checked_sub(1)?;
            if self.all(r.input, i + 1, false, |g, want| classes.map_or(g.0, |c| c.get(g)) == want) {
                return Some((1 + r.input.len() as usize, r.lookups));
            }
        }
        None
    }
    fn chain<'a>(&mut self, x: &ChainedContextLookup<'a>, i: usize, c: u16) -> Option<(usize, LazyArray16<'a, SequenceLookupRecord>)> {
        match x {
            ChainedContextLookup::Format1 { sets, .. } => {
                for r in sets.get(c)? {
                    self.left = self.left.checked_sub(1)?;
                    let n = 1 + r.input.len() as usize;
                    if self.ids(r.input, i + 1, false) && self.ids(r.backtrack, i, true) && self.ids(r.lookahead, i + n, false) {
                        return Some((n, r.lookups));
                    }
                }
                None
            }
            ChainedContextLookup::Format2 { backtrack_classes, input_classes, lookahead_classes, sets, .. } => {
                for r in sets.get(input_classes.get(self.at(i)?))? {
                    self.left = self.left.checked_sub(1)?;
                    let n = 1 + r.input.len() as usize;
                    let is = |c: &ttf_parser::opentype_layout::ClassDefinition, g, want: Class| c.get(g) == want;
                    if self.all(r.input, i + 1, false, |g, w| is(input_classes, g, w))
                        && self.all(r.backtrack, i, true, |g, w| is(backtrack_classes, g, w))
                        && self.all(r.lookahead, i + n, false, |g, w| is(lookahead_classes, g, w))
                    {
                        return Some((n, r.lookups));
                    }
                }
                None
            }
            ChainedContextLookup::Format3 { backtrack_coverages, input_coverages, lookahead_coverages, lookups, .. } => {
                let n = 1 + input_coverages.len() as usize;
                let fits = self.covered(*input_coverages, i + 1, false) && self.covered(*backtrack_coverages, i, true) && self.covered(*lookahead_coverages, i + n, false);
                fits.then_some((n, *lookups))
            }
        }
    }

    /// Does what a rule asks for at some of its `n` letters. Says how many they are after that.
    fn then(&mut self, l: LazyArray16<SequenceLookupRecord>, i: usize, mut n: usize, deep: u8) -> usize {
        for r in l.into_iter().filter(|_| deep < DEEP) {
            if (r.sequence_index as usize) < n {
                let was = self.g.len();
                self.lookup(r.lookup_list_index, 1, i + r.sequence_index as usize, deep + 1);
                n = n.saturating_sub(was - self.g.len()).max(1);
            }
        }
        n
    }
}

/// The `k`th place from `i` on, or before it.
fn step(i: usize, k: usize, back: bool) -> Option<usize> {
    if back { i.checked_sub(k + 1) } else { Some(i + k) }
}

/// The letters that a lookup can begin at, as bits.
pub fn firsts(t: &LayoutTable, l: u16, letters: u16) -> Rc<[u64]> {
    let mut out = vec![0u64; letters as usize / 64 + 1];
    let Some(l) = t.lookups.get(l) else { return out.into() };
    let mut n = 0u32;
    for c in (0..l.subtables.len()).filter_map(|i| l.subtables.get::<Sub>(i)).map(|s| s.coverage()) {
        if n > 1 << 20 {
            // No real font has as many. They are all tried then.
            return vec![u64::MAX; out.len()].into();
        }
        let mut add = |g: u16| {
            n += 1;
            if let Some(w) = out.get_mut(g as usize / 64) {
                *w |= 1 << (g % 64);
            }
        };
        match c {
            Coverage::Format1 { glyphs } => glyphs.into_iter().for_each(|g| add(g.0)),
            Coverage::Format2 { records } => {
                // They stand in order.
                let mut from = 0;
                for r in records {
                    (r.start.0.max(from)..=r.end.0.min(letters)).for_each(&mut add);
                    from = from.max(r.end.0);
                }
            }
        }
    }
    out.into()
}
