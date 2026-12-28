//! Font discovery, matching, simple shaping and glyph rasterisation.
//!
//! System fonts are memory-mapped once per process, so only touched pages count.
//! Shaping covers cmap mapping, GPOS/kern pair kerning and standard ligatures;
//! scripts that need contextual reordering are not supported.
use super::canvas::{rasterize, Bitmap, IRect, Mask};
use super::path::{Path, Poly};
use super::Mat;
use crate::util::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use ttf_parser::{gpos, gsub, Face, GlyphId, Tag};

pub struct SysFont {
    path: std::path::PathBuf,
    index: u32,
    pub family: String,
    weight: (u16, u16),
    italic: bool,
    data: OnceLock<&'static [u8]>,
}

impl SysFont {
    fn data(&self) -> &'static [u8] {
        // Kept for good.
        self.data.get_or_init(|| crate::util::Bytes::map(&self.path).or_else(|| self.lent()).map_or(&[], |b| Box::leak(Box::new(b))))
    }
    /// A tab cannot open the fonts that only this user has. The browser lends it those from its list.
    #[cfg(windows)]
    fn lent(&self) -> Option<crate::util::Bytes> {
        let (me, no) = (crate::apart::inside::me()?, system_fonts().iter().position(|f| std::ptr::eq(f, self))?);
        crate::util::Bytes::keep(&me.font(no)?)
    }
    #[cfg(not(windows))]
    fn lent(&self) -> Option<crate::util::Bytes> {
        None
    }
}

fn be16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// Reads just the name/OS2/fvar tables of a font file.
fn scan_file(path: &std::path::Path, out: &mut Vec<SysFont>) -> Option<()> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut read = |off: u64, len: usize| -> Option<Vec<u8>> {
        f.seek(SeekFrom::Start(off)).ok()?;
        let mut b = vec![0; len.min(1 << 16)];
        let mut n = 0;
        while n < b.len() {
            match f.read(&mut b[n..]).ok()? {
                0 => break,
                k => n += k,
            }
        }
        b.truncate(n);
        Some(b)
    };
    let head = read(0, 12)?;
    let offs: Vec<u32> = if head.starts_with(b"ttcf") {
        let n = be32(&head, 8)?.min(64) as usize;
        let t = read(12, n * 4)?;
        (0..n).filter_map(|i| be32(&t, i * 4)).collect()
    } else {
        vec![0]
    };
    for (index, o) in offs.into_iter().enumerate() {
        let n = be16(&read(o as u64, 12)?, 4)? as usize;
        let dir = read(o as u64 + 12, n * 16)?;
        let mut tab = |tag: &[u8]| {
            let e = dir.chunks_exact(16).find(|e| &e[..4] == tag)?;
            read(be32(e, 8)? as u64, be32(e, 12)? as usize)
        };
        let name = tab(b"name")?;
        let store = be16(&name, 4)? as usize;
        let mut family = String::new();
        let mut best = 0;
        for i in 0..be16(&name, 2)? as usize {
            let r = 6 + i * 12;
            let (Some(pid), Some(lang), Some(id), Some(len), Some(off)) = (be16(&name, r), be16(&name, r + 4), be16(&name, r + 6), be16(&name, r + 8), be16(&name, r + 10)) else { break };
            // Typographic family (16) beats legacy family (1); English beats others.
            let score = match id {
                16 => 4,
                1 => 2,
                _ => continue,
            } + (pid != 3 || lang == 0x409) as i32;
            if score <= best {
                continue;
            }
            let Some(raw) = name.get(store + off as usize..store + off as usize + len as usize) else { continue };
            family = if pid == 1 { raw.iter().map(|&b| b as char).collect() } else { String::from_utf16_lossy(&raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()) };
            best = score;
        }
        let os2 = tab(b"OS/2").unwrap_or_default();
        let w = be16(&os2, 4).unwrap_or(400);
        let sel = be16(&os2, 62).unwrap_or(0);
        let mut weight = (w, w);
        if let Some(fv) = tab(b"fvar") {
            let (ao, ac, asz) = (be16(&fv, 4)? as usize, be16(&fv, 8)? as usize, be16(&fv, 10)? as usize);
            for i in 0..ac {
                let a = ao + i * asz;
                if fv.get(a..a + 4) == Some(b"wght") {
                    weight = (be16(&fv, a + 4)?, be16(&fv, a + 12)?);
                }
            }
        }
        if !family.is_empty() {
            out.push(SysFont { path: path.into(), index: index as u32, family, weight, italic: sel & 0x201 != 0, data: OnceLock::new() });
        }
    }
    Some(())
}

/// Where what is known about the fonts is kept between starts: some systems have thousands of them.
pub static LIST: OnceLock<std::path::PathBuf> = OnceLock::new();

/// The folders of the system and of the user.
fn folders() -> Vec<std::path::PathBuf> {
    let of = |var: &str| std::env::var_os(var).map(std::path::PathBuf::from).unwrap_or_default();
    if cfg!(windows) {
        let system = Some(of("SystemRoot")).filter(|d| d.is_absolute()).unwrap_or("C:\\Windows".into());
        vec![system.join("Fonts"), of("LOCALAPPDATA").join("Microsoft\\Windows\\Fonts")]
    } else if cfg!(target_os = "macos") {
        vec!["/System/Library/Fonts".into(), "/Library/Fonts".into(), of("HOME").join("Library/Fonts")]
    } else {
        vec!["/usr/share/fonts".into(), "/usr/local/share/fonts".into(), of("HOME").join(".fonts"), of("HOME").join(".local/share/fonts")]
    }
}

pub fn system_fonts() -> &'static [SysFont] {
    static DB: OnceLock<Vec<SysFont>> = OnceLock::new();
    DB.get_or_init(|| {
        #[cfg(windows)]
        if let Some(l) = LISTED.get().and_then(|t| fonts_of(t)) {
            return l;
        }
        let mut dirs = folders();
        let old = LIST.get().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        if let Some(l) = known(&old, &dirs) {
            return l;
        }
        let (mut files, mut seen) = (vec![], vec![]);
        while let Some(d) = dirs.pop() {
            seen.push(stamp(&d));
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|e| ["ttf", "otf", "ttc", "otc"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
                    files.push(p);
                }
            }
        }
        files.sort();
        let mut out = vec![];
        for f in files {
            scan_file(&f, &mut out);
        }
        if let (Some(f), Some(t)) = (LIST.get(), listing(&seen, &out)) {
            let tmp = f.with_extension("tmp");
            let _ = std::fs::write(&tmp, t).and_then(|_| std::fs::rename(&tmp, f));
        }
        out
    })
}

/// The process of a tab has them from the browser, and does not look for them.
#[cfg(windows)]
static LISTED: OnceLock<String> = OnceLock::new();
#[cfg(windows)]
pub fn listed(l: String) {
    let _ = LISTED.set(l);
}
#[cfg(windows)]
pub fn list() -> String {
    system_fonts().iter().filter_map(line_of).collect()
}
/// The file of the one on this line of the list.
#[cfg(windows)]
pub fn nth(no: usize) -> Option<std::fs::File> {
    std::fs::File::open(&system_fonts().iter().filter(|f| line_of(f).is_some()).nth(no)?.path).ok()
}

/// A folder and when something was last added to it or removed.
fn stamp(d: &std::path::Path) -> String {
    let t = std::fs::metadata(d).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}\t{}", t.map_or(0, |t| t.as_nanos()), d.display())
}
/// Nothing if some name does not fit into a line of text.
fn listing(dirs: &[String], l: &[SysFont]) -> Option<String> {
    let dirs = dirs.iter().map(|d| Some(format!("{d}\n")));
    dirs.chain([Some("\n".to_string())]).chain(l.iter().map(line_of)).collect()
}
fn line_of(f: &SysFont) -> Option<String> {
    Some(format!("{}\t{}\t{}\t{}\t{}\t{}\n", f.index, f.weight.0, f.weight.1, f.italic as u8, f.family.replace(['\t', '\n', '\r'], " "), f.path.to_str().filter(|p| !p.contains('\n'))?))
}
/// The fonts from the list, unless a folder has changed since.
fn known(t: &str, roots: &[std::path::PathBuf]) -> Option<Vec<SysFont>> {
    let (dirs, fonts) = t.split_once("\n\n")?;
    let dir = |l: &str| l.split_once('\t').map(|d| std::path::PathBuf::from(d.1));
    if !roots.iter().all(|r| dirs.lines().any(|l| dir(l).as_ref() == Some(r))) || !dirs.lines().all(|l| dir(l).is_some_and(|d| stamp(&d) == l)) {
        return None;
    }
    fonts_of(fonts)
}
fn fonts_of(t: &str) -> Option<Vec<SysFont>> {
    let font = |l: &str| {
        let f: Vec<&str> = l.splitn(6, '\t').collect();
        let n = |i: usize| f.get(i)?.parse::<u16>().ok();
        Some(SysFont { index: n(0)? as u32, weight: (n(1)?, n(2)?), italic: n(3)? != 0, family: f.get(4)?.to_string(), path: f.get(5)?.into(), data: OnceLock::new() })
    };
    t.lines().map(font).collect()
}

/// Preference lists for generic names and common proprietary families.
fn aliases(f: &str) -> &'static [&'static str] {
    #[cfg(windows)]
    match f {
        "serif" | "ui-serif" | "times" => return &["Times New Roman", "Georgia", "Cambria"],
        "monospace" | "ui-monospace" | "courier" | "menlo" | "monaco" | "sfmono-regular" | "sf mono" => return &["Consolas", "Cascadia Mono", "Courier New"],
        "sans-serif" | "helvetica" | "helvetica neue" => return &["Arial", "Segoe UI", "Tahoma"],
        "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" | "ui-rounded" => return &["Segoe UI", "Tahoma", "Arial"],
        "emoji" => return &["Segoe UI Emoji"],
        _ => {}
    }
    #[cfg(target_os = "macos")]
    match f {
        "serif" | "ui-serif" | "times" => return &["Times New Roman", "Times", "Georgia"],
        "monospace" | "ui-monospace" | "courier" | "consolas" | "sfmono-regular" | "sf mono" => return &["SF Mono", ".SF NS Mono", "Menlo", "Monaco", "Courier New"],
        "sans-serif" | "arial" => return &["Helvetica", "Arial", "Helvetica Neue"],
        "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" | "segoe ui" | "ui-rounded" => return &["System Font", ".SF NS", "Helvetica Neue", "Helvetica", "Arial"],
        "emoji" => return &["Apple Color Emoji"],
        _ => {}
    }
    match f {
        "serif" | "ui-serif" | "times" | "times new roman" | "georgia" => &["Noto Serif", "Liberation Serif", "Tinos", "DejaVu Serif", "FreeSerif"],
        "monospace" | "ui-monospace" | "courier" | "courier new" | "menlo" | "consolas" | "monaco" | "sfmono-regular" | "sf mono" => {
            &["JetBrains Mono", "Fira Code", "Ubuntu Mono", "Ubuntu Sans Mono", "Noto Sans Mono", "Liberation Mono", "DejaVu Sans Mono", "FreeMono"]
        }
        "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" | "segoe ui" | "ui-rounded" => {
            &["Inter", "Adwaita Sans", "Cantarell", "Ubuntu", "Ubuntu Sans", "Noto Sans", "Roboto", "Open Sans", "Liberation Sans", "Arimo", "DejaVu Sans", "FreeSans"]
        }
        "arial" | "helvetica" | "helvetica neue" => &["Liberation Sans", "Arimo", "Noto Sans", "DejaVu Sans"],
        "emoji" => &["Noto Color Emoji"],
        _ => &[],
    }
}

/// A face at one weight, ready to draw.
pub struct Inst {
    face: Face<'static>,
    _own: Option<Arc<Vec<u8>>>,
    upem: f32,
    asc: f32,
    desc: f32,
    gap: f32,
    x_height: f32,
    underline: (f32, f32),
    fake_bold: bool,
    skew: bool,
    kern: Vec<u16>,
    liga: Vec<u16>,
}

fn feature_lookups(t: Option<ttf_parser::opentype_layout::LayoutTable<'static>>, tags: &[&[u8; 4]]) -> Vec<u16> {
    let Some(t) = t else { return vec![] };
    let script = t.scripts.find(Tag::from_bytes(b"latn")).or_else(|| t.scripts.find(Tag::from_bytes(b"DFLT"))).or_else(|| t.scripts.get(0));
    let Some(l) = script.and_then(|s| s.default_language.or_else(|| s.languages.get(0))) else { return vec![] };
    let mut out = vec![];
    for i in l.feature_indices {
        if let Some(f) = t.features.get(i) {
            if tags.iter().any(|t| f.tag == Tag::from_bytes(t)) {
                out.extend(f.lookup_indices);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

impl Inst {
    fn new(data: &'static [u8], own: Option<Arc<Vec<u8>>>, index: u32, weight: u16, italic: bool, have: ((u16, u16), bool)) -> Option<Inst> {
        let mut face = Face::parse(data, index).ok()?;
        let mut covered = have.0;
        if face.is_variable() {
            for a in face.variation_axes() {
                if a.tag == Tag::from_bytes(b"wght") {
                    covered = (a.min_value as u16, a.max_value as u16);
                }
            }
            face.set_variation(Tag::from_bytes(b"wght"), (weight as f32).clamp(covered.0 as f32, covered.1 as f32));
        }
        let upem = face.units_per_em() as f32;
        let u = face.underline_metrics();
        let (kern, liga) = (feature_lookups(face.tables().gpos, &[b"kern"]), feature_lookups(face.tables().gsub, &[b"liga", b"rlig", b"clig"]));
        Some(Inst {
            upem,
            asc: face.ascender() as f32 / upem,
            desc: -face.descender() as f32 / upem,
            gap: face.line_gap() as f32 / upem,
            x_height: face.x_height().filter(|h| *h > 0).map_or(0.5, |h| h as f32 / upem),
            underline: u.map_or((-0.1, 0.05), |u| (u.position as f32 / upem, u.thickness as f32 / upem)),
            fake_bold: weight >= 600 && covered.1 < 550,
            skew: italic && !have.1 && !face.is_italic(),
            kern,
            liga,
            face,
            _own: own,
        })
    }

    fn pair_kern(&self, a: u16, b: u16) -> f32 {
        let (a, b) = (GlyphId(a), GlyphId(b));
        if let Some(t) = self.face.tables().gpos.filter(|_| !self.kern.is_empty()) {
            for &l in &self.kern {
                let Some(l) = t.lookups.get(l) else { continue };
                for i in 0..l.subtables.len() {
                    let Some(gpos::PositioningSubtable::Pair(p)) = l.subtables.get(i) else { continue };
                    let Some(c) = p.coverage().get(a) else { continue };
                    let v = match p {
                        gpos::PairAdjustment::Format1 { sets, .. } => match sets.get(c).and_then(|s| s.get(b)) {
                            Some(v) => v.0,
                            None => continue,
                        },
                        gpos::PairAdjustment::Format2 { classes, matrix, .. } => match matrix.get((classes.0.get(a), classes.1.get(b))) {
                            Some(v) => v.0,
                            None => continue,
                        },
                    };
                    return v.x_advance as f32 / self.upem;
                }
            }
            return 0.;
        }
        if let Some(k) = self.face.tables().kern {
            for s in k.subtables {
                if s.horizontal && !s.variable {
                    if let Some(v) = s.glyphs_kerning(a, b) {
                        return v as f32 / self.upem;
                    }
                }
            }
        }
        0.
    }

    /// Standard ligatures (also what icon fonts use to map names to glyphs).
    fn ligate(&self, g: &mut Vec<Glyph>) {
        let Some(t) = self.face.tables().gsub else { return };
        for &l in &self.liga {
            let Some(l) = t.lookups.get(l) else { continue };
            let mut i = 0;
            while i < g.len() {
                for s in 0..l.subtables.len() {
                    let Some(gsub::SubstitutionSubtable::Ligature(ls)) = l.subtables.get(s) else { continue };
                    let Some(set) = ls.coverage.get(GlyphId(g[i].id)).and_then(|c| ls.ligature_sets.get(c)) else { continue };
                    let hit = set.into_iter().find(|lg| {
                        let n = lg.components.len() as usize;
                        i + n < g.len() && lg.components.into_iter().zip(&g[i + 1..]).all(|(c, x)| c.0 == x.id && x.face == g[i].face)
                    });
                    if let Some(lg) = hit {
                        g[i].id = lg.glyph.0;
                        g.drain(i + 1..i + 1 + lg.components.len() as usize);
                        break;
                    }
                }
                i += 1;
            }
        }
    }

    /// Whether a letter is a picture, like an emoji.
    pub fn picture(&self, id: u16) -> bool {
        self.layered(id) || self.face.glyph_raster_image(GlyphId(id), 1).is_some()
    }
    /// Whether it is made of coloured layers. In the newer kind of them, layers can use others so often
    /// that drawing never ends, so web fonts only get the simple kind.
    fn layered(&self, id: u16) -> bool {
        self.face.tables().colr.is_some_and(|t| (self._own.is_none() || t.is_simple()) && t.contains(GlyphId(id)))
    }
    /// Outline in pixels, y down, origin on the baseline.
    pub fn outline(&self, id: u16, size: f32) -> Path {
        let mut b = Trace(Path::new());
        self.face.outline_glyph(GlyphId(id), &mut b);
        let s = size / self.upem;
        let sk = if self.skew { 0.21 } else { 0. };
        let mut p = b.0.transform(&Mat([s, 0., sk * s, -s, 0., 0.]));
        if self.fake_bold {
            let d = (size / 28.).max(0.4);
            let q = p.transform(&Mat::translate(d, 0.));
            let half = p.transform(&Mat::translate(d / 2., 0.));
            p.extend(&half);
            p.extend(&q);
        }
        p
    }
}

/// Takes down the outline of a letter.
pub struct Trace(pub Path);
impl ttf_parser::OutlineBuilder for Trace {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y)
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, b, x, y)
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, b, c, d, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub id: u16,
    pub face: u16,
    pub adv: f32,
    /// Byte offset of the first source character.
    pub cl: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    pub asc: f32,
    pub desc: f32,
    pub gap: f32,
    pub x_height: f32,
    pub underline: (f32, f32),
}

pub struct WebFont {
    pub family: String,
    pub weight: (u16, u16),
    pub italic: bool,
    pub ranges: Vec<(u32, u32)>,
    pub srcs: Vec<(String, Option<String>)>,
    /// How many of the sources have failed or cannot be used.
    pub tried: usize,
    pub state: WebState,
}
pub enum WebState {
    Idle,
    Loading,
    Ready(Arc<Vec<u8>>),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Cand {
    Sys(usize),
    Web(usize),
}

/// Resolved font stack for one (families, weight, style).
pub struct FontSet {
    id: u32,
    cands: Vec<Cand>,
    weight: u16,
    italic: bool,
    pub first: u16,
}

pub enum GlyphBm {
    Mask(Mask),
    Color(Arc<Bitmap>, i32, i32),
    Empty,
}

type SetKey = (Rc<[Rc<str>]>, u16, bool);
type GlyphKey = (u16, u16, u32, u8);

#[derive(Default)]
pub struct Fonts {
    pub web: Vec<WebFont>,
    pub insts: Vec<Rc<Inst>>,
    inst_ix: HashMap<(bool, usize, u16, bool), Option<u16>>,
    sets: HashMap<SetKey, Rc<FontSet>>,
    next_set: u32,
    /// By set and size. Words come from the network, so their hash must not be easy to foresee.
    words: HashMap<(u32, u32), std::collections::HashMap<Box<str>, Rc<[Glyph]>>>,
    word_bytes: usize,
    glyphs: HashMap<GlyphKey, Arc<GlyphBm>>,
    glyph_bytes: usize,
    fallback: HashMap<(char, bool), Option<usize>>,
    /// Web fonts that text asked for and that still need loading.
    pub wanted: Vec<usize>,
}

fn match_score(have: (u16, u16), italic: bool, want: u16, want_it: bool) -> i32 {
    let w = want as i32;
    let (lo, hi) = (have.0 as i32, have.1 as i32);
    let d = if w < lo { lo - w } else if w > hi { w - hi } else { 0 };
    // CSS prefers lighter faces below 400 and heavier ones above 500; in between, first up to 500, then lighter, then heavier.
    let class = match w {
        ..=399 => (w < lo) as i32,
        400..=500 => if lo > 500 { 2 } else { (w > hi) as i32 },
        _ => (w > hi) as i32,
    };
    d + class * 1000 + (italic != want_it) as i32 * 5000
}

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1f000..=0x1faff | 0x2600..=0x27bf | 0x2b00..=0x2bff)
}
/// Characters that take no space and draw nothing.
pub fn invisible(c: char) -> bool {
    matches!(c as u32, 0..=0x1f | 0x7f..=0x9f | 0xad | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x2064 | 0xfe00..=0xfe0f | 0xfeff)
}

impl Fonts {
    fn inst(&mut self, c: Cand, weight: u16, italic: bool) -> Option<u16> {
        let key = match c {
            Cand::Sys(i) => (false, i, weight, italic),
            Cand::Web(i) => (true, i, weight, italic),
        };
        if let Some(i) = self.inst_ix.get(&key) {
            return *i;
        }
        let r = match c {
            Cand::Sys(i) => {
                let s = &system_fonts()[i];
                Inst::new(s.data(), None, s.index, weight, italic, (s.weight, s.italic))
            }
            Cand::Web(i) => {
                let w = &self.web[i];
                let WebState::Ready(d) = &w.state else { return None };
                // SAFETY: the Arc stored in `_own` keeps the bytes alive as long as the face.
                let s: &'static [u8] = unsafe { std::slice::from_raw_parts(d.as_ptr(), d.len()) };
                Inst::new(s, Some(d.clone()), 0, weight, italic, (w.weight, w.italic))
            }
        };
        let r = r.map(|i| {
            self.insts.push(Rc::new(i));
            (self.insts.len() - 1) as u16
        });
        self.inst_ix.insert(key, r);
        r
    }

    /// Drops resolution caches after the set of web fonts changed.
    pub fn invalidate(&mut self) {
        self.sets.clear();
        self.words.clear();
        self.word_bytes = 0;
    }
    /// Drops caches that have grown past a few megabytes.
    pub fn trim(&mut self) {
        if self.word_bytes > 2 << 20 || self.glyph_bytes > 3 << 20 {
            self.drop_glyphs();
        }
    }
    pub fn drop_glyphs(&mut self) {
        self.words = HashMap::default();
        self.glyphs = Default::default();
        (self.word_bytes, self.glyph_bytes) = (0, 0);
    }

    /// Web fonts, shaped words and glyph pictures.
    pub fn bytes(&self) -> usize {
        self.word_bytes + self.glyph_bytes + self.web.iter().map(|w| if let WebState::Ready(b) = &w.state { b.len() } else { 0 }).sum::<usize>()
    }

    pub fn set(&mut self, families: &Rc<[Rc<str>]>, weight: u16, italic: bool) -> Rc<FontSet> {
        let key = (families.clone(), weight, italic);
        if let Some(s) = self.sets.get(&key) {
            return s.clone();
        }
        let sys = system_fonts();
        let mut cands: Vec<Cand> = vec![];
        let best_sys = |name: &str| {
            sys.iter().enumerate().filter(|(_, s)| s.family.eq_ignore_ascii_case(name)).min_by_key(|(_, s)| match_score(s.weight, s.italic, weight, italic)).map(|(i, _)| Cand::Sys(i))
        };
        for f in families.iter() {
            // All faces of a web family with the best descriptor match take part (split by unicode-range).
            let web: Vec<(i32, usize)> = self.web.iter().enumerate().filter(|(_, w)| w.family.eq_ignore_ascii_case(f)).map(|(i, w)| (match_score(w.weight, w.italic, weight, italic), i)).collect();
            if let Some(m) = web.iter().map(|w| w.0).min() {
                // Later rules win for overlapping ranges.
                cands.extend(web.iter().rev().filter(|w| w.0 == m).map(|w| Cand::Web(w.1)));
                continue;
            }
            if let Some(c) = best_sys(f) {
                cands.push(c);
                continue;
            }
            let l = f.to_ascii_lowercase();
            cands.extend(aliases(&l).iter().find_map(|a| best_sys(a)));
        }
        if !cands.iter().any(|c| matches!(c, Cand::Sys(_))) {
            cands.extend(aliases("sans-serif").iter().find_map(|a| best_sys(a)).or(if sys.is_empty() { None } else { Some(Cand::Sys(0)) }));
        }
        let first = cands.clone().into_iter().find_map(|c| self.inst(c, weight, italic)).unwrap_or(0);
        self.next_set += 1;
        let s = Rc::new(FontSet { id: self.next_set, cands, weight, italic, first });
        self.sets.insert(key, s.clone());
        s
    }

    pub fn metrics(&self, set: &FontSet, size: f32) -> Metrics {
        match self.insts.get(set.first as usize) {
            Some(i) => Metrics { asc: (i.asc * size).round(), desc: (i.desc * size).round(), gap: i.gap * size, x_height: i.x_height * size, underline: (i.underline.0 * size, i.underline.1 * size) },
            None => Metrics { asc: size * 0.9, desc: size * 0.25, gap: 0., x_height: size * 0.5, underline: (-size * 0.1, size * 0.05) },
        }
    }

    /// The web fonts of a stack that some of the letters need. With `ask` they get loaded.
    pub fn needed(&mut self, set: &FontSet, text: &str, ask: bool) -> Vec<usize> {
        let mut out = vec![];
        for c in &set.cands {
            let Cand::Web(i) = *c else { continue };
            let w = &mut self.web[i];
            if w.ranges.is_empty() || text.chars().any(|c| w.ranges.iter().any(|r| (r.0..=r.1).contains(&(c as u32)))) {
                if ask && matches!(w.state, WebState::Idle) {
                    w.state = WebState::Loading;
                    self.wanted.push(i);
                }
                out.push(i);
            }
        }
        out
    }

    /// How the size of a font is divided by the baseline.
    pub fn em_box(&self, set: &FontSet) -> (f32, f32) {
        let f = self.insts.get(set.first as usize).map(|i| (i.face.typographic_ascender(), i.face.typographic_descender(), i));
        let (a, d) = f.map_or((0.8, 0.2), |(a, d, i)| if let (Some(a), Some(d)) = (a, d) { (a as f32, -d as f32) } else { (i.asc, i.desc) });
        if a + d > 0. { (a / (a + d), d / (a + d)) } else { (0.8, 0.2) }
    }

    fn face_for(&mut self, set: &FontSet, c: char) -> Option<(u16, u16)> {
        let emoji = is_emoji(c) && c as u32 >= 0x1f000;
        if !emoji {
            for &cd in &set.cands {
                if let Cand::Web(i) = cd {
                    let w = &mut self.web[i];
                    if !w.ranges.is_empty() && !w.ranges.iter().any(|r| (c as u32) >= r.0 && (c as u32) <= r.1) {
                        continue;
                    }
                    if let WebState::Idle = w.state {
                        w.state = WebState::Loading;
                        self.wanted.push(i);
                    }
                }
                if let Some(k) = self.inst(cd, set.weight, set.italic) {
                    if let Some(g) = self.insts[k as usize].face.glyph_index(c) {
                        return Some((k, g.0));
                    }
                }
            }
        }
        let bold = set.weight >= 600;
        let sys = system_fonts();
        let f = *self.fallback.entry((c, bold)).or_insert_with(|| {
            let has = |i: &usize| Face::parse(sys[*i].data(), sys[*i].index).is_ok_and(|f| f.glyph_index(c).is_some());
            let mut order: Vec<usize> = (0..sys.len()).collect();
            order.sort_by_key(|&i| (sys[i].family.contains("Emoji") != is_emoji(c), sys[i].family.contains("Mono"), match_score(sys[i].weight, sys[i].italic, if bold { 700 } else { 400 }, false)));
            order.into_iter().find(has)
        });
        let k = self.inst(Cand::Sys(f?), set.weight, set.italic)?;
        let g = self.insts[k as usize].face.glyph_index(c)?;
        Some((k, g.0))
    }

    /// Maps text to positioned glyphs. Advances exclude letter-spacing.
    pub fn shape(&mut self, set: &FontSet, size: f32, text: &str) -> Rc<[Glyph]> {
        let key = (set.id, size.to_bits());
        if let Some(g) = self.words.get(&key).and_then(|w| w.get(text)) {
            return g.clone();
        }
        let mut out: Vec<Glyph> = Vec::with_capacity(text.len());
        for (i, c) in text.char_indices() {
            if invisible(c) {
                continue;
            }
            let c = if c == '\u{a0}' || c == '\u{202f}' { ' ' } else { c };
            let (face, id) = self.face_for(set, c).unwrap_or((set.first, 0));
            out.push(Glyph { id, face, adv: 0., cl: i as u32 });
        }
        let mut faces: Vec<u16> = out.iter().map(|g| g.face).collect();
        faces.dedup();
        for f in faces {
            if let Some(i) = self.insts.get(f as usize).filter(|i| !i.liga.is_empty()).cloned() {
                i.ligate(&mut out);
            }
        }
        for k in 0..out.len() {
            let Some(i) = self.insts.get(out[k].face as usize).cloned() else {
                out[k].adv = size * 0.5;
                continue;
            };
            let mut a = i.face.glyph_hor_advance(GlyphId(out[k].id)).unwrap_or(0) as f32 / i.upem;
            if out.get(k + 1).is_some_and(|n| n.face == out[k].face) {
                a += i.pair_kern(out[k].id, out[k + 1].id);
            }
            out[k].adv = a * size;
        }
        let r: Rc<[Glyph]> = out.into();
        self.word_bytes += text.len() + r.len() * 12 + 80;
        if self.word_bytes > 2 << 20 {
            self.words.clear();
            self.word_bytes = 0;
        }
        self.words.entry(key).or_default().insert(text.into(), r.clone());
        r
    }

    /// Coverage bitmap relative to the pen position; `sub` is the x phase in quarters of a pixel.
    pub fn raster(&mut self, face: u16, id: u16, size: f32, sub: u8) -> Arc<GlyphBm> {
        let key = (face, id, size.to_bits(), sub);
        if let Some(g) = self.glyphs.get(&key) {
            return g.clone();
        }
        let Some(inst) = self.insts.get(face as usize).cloned() else { return Arc::new(GlyphBm::Empty) };
        let mut bytes = 96;
        let layers = if inst.layered(id) { super::colr::draw(&inst.face, id, size) } else { None };
        let p = if layers.is_some() { Path::new() } else { inst.outline(id, size) };
        let g = if let Some((b, x, y)) = layers {
            bytes += b.px.len() * 4;
            GlyphBm::Color(Arc::new(b), x, y)
        } else if !p.is_empty() {
            let polys: Vec<Poly> = p.flatten(&Mat::translate(sub as f32 / 4., 0.));
            match rasterize(&polys, false, &IRect { x0: -4000, y0: -4000, x1: 4000, y1: 4000 }) {
                Some(mut m) => {
                    // Slight contrast boost; unhinted grayscale text otherwise looks washed out.
                    m.a.iter_mut().for_each(|a| *a = BOOST[*a as usize]);
                    bytes += m.a.len();
                    GlyphBm::Mask(m)
                }
                None => GlyphBm::Empty,
            }
        } else if let Some(img) = inst.face.glyph_raster_image(GlyphId(id), size.ceil() as u16).filter(|i| i.format == ttf_parser::RasterImageFormat::PNG) {
            match super::image::decode_png(img.data) {
                Some(b) => {
                    let k = size / img.pixels_per_em as f32;
                    let (w, h) = ((b.w as f32 * k).round().max(1.) as i32, (b.h as f32 * k).round().max(1.) as i32);
                    let b = super::image::resize(&b, w, h);
                    bytes += b.px.len() * 4;
                    let top = (-(img.y as f32 + img.height as f32) * k).round() as i32;
                    GlyphBm::Color(Arc::new(b), (img.x as f32 * k).round() as i32, top)
                }
                None => GlyphBm::Empty,
            }
        } else {
            GlyphBm::Empty
        };
        self.glyph_bytes += bytes;
        if self.glyph_bytes > 3 << 20 {
            self.glyphs.clear();
            self.glyph_bytes = bytes;
        }
        let g = Arc::new(g);
        self.glyphs.insert(key, g.clone());
        g
    }
}

static BOOST: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        // a + a(1-a)/4 in integer arithmetic.
        t[i] = (i + i * (255 - i) / (255 * 4)) as u8;
        i += 1;
    }
    t
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_fonts() {
        let d = std::env::temp_dir().join(format!("graviton-fonts-{}", std::process::id()));
        std::fs::create_dir_all(d.join("b")).unwrap();
        let l = vec![SysFont { path: d.join("b/x y.ttf"), index: 2, family: "A B".into(), weight: (100, 900), italic: true, data: OnceLock::new() }];
        let (roots, gone) = (vec![d.clone(), "/nonexistent".into()], d.join("c"));
        let t = listing(&[stamp(&roots[0]), stamp(&roots[1]), stamp(&d.join("b"))], &l).unwrap();
        let k = known(&t, &roots).unwrap();
        assert_eq!((k.len(), &k[0].path, k[0].index, k[0].family.as_str(), k[0].weight, k[0].italic), (1, &l[0].path, 2, "A B", (100, 900), true));
        assert!(known(&t, &[gone.clone()]).is_none() && known("", &roots).is_none() && known(&t[..t.len() - 9], &roots).is_none_or(|k| k[0].path != l[0].path));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir(gone).unwrap();
        assert!(known(&t, &roots).is_none());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn shapes_with_system_fonts() {
        if system_fonts().is_empty() {
            return;
        }
        let mut f = Fonts::default();
        let fam: Rc<[Rc<str>]> = vec!["Nope".into(), "sans-serif".into()].into();
        let s = f.set(&fam, 400, false);
        let g = f.shape(&s, 16., "Hello");
        assert_eq!(g.len(), 5);
        let w: f32 = g.iter().map(|g| g.adv).sum();
        assert!(w > 25. && w < 60., "{w}");
        assert!(f.metrics(&s, 16.).asc > 10.);
        assert!(matches!(&*f.raster(g[0].face, g[0].id, 16., 0), GlyphBm::Mask(m) if m.r.h() >= 10));
        // Both systems come with fonts for these, in very different formats.
        if cfg!(any(windows, target_os = "macos")) {
            let e = f.shape(&s, 32., "\u{1f600}");
            let GlyphBm::Color(b, ..) = &*f.raster(e[0].face, e[0].id, 32., 0) else { panic!("no coloured emoji") };
            let yellow = b.px.iter().filter(|p| **p >> 24 == 255 && **p >> 16 & 255 > 200 && **p & 255 < 120).count();
            assert!(b.w > 20 && b.h > 20 && yellow > 100, "{} {} {yellow}", b.w, b.h);
        }
        // Bold resolves to a different, wider face or a synthesised one.
        let b = f.set(&fam, 700, false);
        let wb: f32 = f.shape(&b, 16., "Hello").iter().map(|g| g.adv).sum();
        assert!(wb >= w);
    }
}
