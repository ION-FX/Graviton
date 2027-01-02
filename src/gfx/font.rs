//! Font discovery, matching, simple shaping and glyph rasterisation.
//!
//! System fonts are memory-mapped once per process, so only touched pages count.
//! Shaping covers cmap mapping, GPOS/kern pair kerning and most substitutions (see `forms`), and `shape` has what is
//! written from right to left. Other scripts that need contextual reordering are not supported.
use super::canvas::{rasterize, Bitmap, IRect, Mask};
use super::emoji::{self, As};
use super::forms::{self, Forms, Name};
use super::hint::{self, Zones};
use super::path::Path;
use super::Mat;
use crate::util::HashMap;
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use ttf_parser::{gpos, Face, GlyphId, Tag};

pub struct SysFont {
    path: std::path::PathBuf,
    pub(super) index: u32,
    pub family: String,
    /// What programs call it that know no more than four faces of a family: `Arial Black`.
    also: String,
    /// What the face itself is called, for people and for printers: `Arial Bold` and `Arial-BoldMT`.
    own: [String; 2],
    weight: (u16, u16),
    italic: bool,
    data: OnceLock<&'static [u8]>,
}

impl SysFont {
    pub(super) fn data(&self) -> &'static [u8] {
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
        let (mut family, mut also) = (String::new(), String::new());
        let mut own = [(0, String::new()), (0, String::new())];
        let (mut best, mut best_also) = (0, 0);
        for i in 0..be16(&name, 2)? as usize {
            let r = 6 + i * 12;
            let (Some(pid), Some(lang), Some(id), Some(len), Some(off)) = (be16(&name, r), be16(&name, r + 4), be16(&name, r + 6), be16(&name, r + 8), be16(&name, r + 10)) else { break };
            // Typographic family (16) beats legacy family (1); English beats others.
            let score = match id {
                16 => 4,
                1 | 4 | 6 => 2,
                _ => continue,
            } + (pid != 3 || lang == 0x409) as i32;
            let face = [4, 6].iter().position(|f| *f == id);
            if face.map_or(score <= best && (id != 1 || score <= best_also), |f| score <= own[f].0) {
                continue;
            }
            let Some(raw) = name.get(store + off as usize..store + off as usize + len as usize) else { continue };
            let text: String = if pid == 1 { raw.iter().map(|&b| b as char).collect() } else { String::from_utf16_lossy(&raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()) };
            if let Some(f) = face {
                own[f] = (score, text);
                continue;
            }
            if id == 1 && score > best_also {
                (also, best_also) = (text.clone(), score);
            }
            if score > best {
                (family, best) = (text, score);
            }
        }
        if also == family {
            also.clear();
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
            out.push(SysFont { path: path.into(), index: index as u32, family, also, own: own.map(|o| o.1), weight, italic: sel & 0x201 != 0, data: OnceLock::new() });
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
    let plain = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    Some(format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", plain(&f.also), plain(&f.own[0]), plain(&f.own[1]), f.index, f.weight.0, f.weight.1, f.italic as u8, plain(&f.family), f.path.to_str().filter(|p| !p.contains('\n'))?))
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
        let f: Vec<&str> = l.splitn(9, '\t').collect();
        let n = |i: usize| f.get(i)?.parse::<u16>().ok();
        Some(SysFont { also: f.first()?.to_string(), own: [f.get(1)?.to_string(), f.get(2)?.to_string()], index: n(3)? as u32, weight: (n(4)?, n(5)?), italic: n(6)? != 0, family: f.get(7)?.to_string(), path: f.get(8)?.into(), data: OnceLock::new() })
    };
    t.lines().map(font).collect()
}

/// Preference lists for generic names and common proprietary families. `arabic`: for a language with those letters.
fn aliases(f: &str, arabic: bool) -> &'static [&'static str] {
    #[cfg(windows)]
    match f {
        "sans-serif" if arabic => return &["Segoe UI", "Tahoma", "Arial"],
        "monospace" if arabic => return &["Courier New", "Consolas"],
        _ => {}
    }
    #[cfg(not(windows))]
    let _ = arabic;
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
    /// See `shape`. Made when it is first needed.
    pub(super) ruled: std::cell::OnceCell<Option<Box<rustybuzz::Face<'static>>>>,
    /// How often its rules took far too long.
    pub(super) strikes: std::cell::Cell<u8>,
    pub(super) face: Face<'static>,
    _own: Option<Arc<Vec<u8>>>,
    /// How many units of the font are as high as the letters are asked for.
    pub(super) upem: f32,
    /// How much larger than that the letters are, see `Fit`.
    scale: f32,
    asc: f32,
    desc: f32,
    gap: f32,
    /// Between the farthest points left and right of all letters.
    span: f32,
    x_height: f32,
    caps: f32,
    underline: (f32, f32),
    fake_bold: bool,
    skew: bool,
    /// See `hint`. Found when they are first needed, if letters of this font are fitted to pixels at all.
    zones: std::cell::OnceCell<Option<Zones>>,
    /// The same font for the system, which draws its own better.
    #[cfg(windows)]
    system: std::cell::OnceCell<Option<super::dwrite::Face>>,
    #[cfg_attr(not(windows), allow(dead_code))]
    index: u32,
    kern: Vec<u16>,
    /// The smallest and the largest size that it has outlines for, and the one that it is made for.
    sizes: Option<(f32, f32, f32)>,
    /// See `forms::firsts`.
    firsts: RefCell<HashMap<u16, Rc<[u64]>>>,
}

impl Inst {
    fn new(data: &'static [u8], own: Option<Arc<Vec<u8>>>, index: u32, key: &InstKey, have: ((u16, u16), bool), fit: &Fit) -> Option<Inst> {
        let (weight, italic) = (key.weight, key.italic);
        let mut face = Face::parse(data, index).ok()?;
        let mut covered = have.0;
        let mut sizes = None;
        if face.is_variable() {
            for a in face.variation_axes() {
                match &a.tag.to_bytes() {
                    b"wght" => covered = (a.min_value as u16, a.max_value as u16),
                    b"opsz" => sizes = Some((a.min_value, a.max_value, a.def_value)),
                    _ => {}
                }
            }
            face.set_variation(Tag::from_bytes(b"wght"), (weight as f32).clamp(covered.0 as f32, covered.1 as f32));
            if key.wide != 0 {
                face.set_variation(Tag::from_bytes(b"wdth"), 100. + key.wide as f32 / 10.);
            }
            if key.size != 0 {
                face.set_variation(Tag::from_bytes(b"opsz"), key.size as f32);
            }
            for (t, v) in key.axes.iter().flat_map(|a| a.iter()) {
                face.set_variation(Tag::from_bytes(t), f32::from_bits(*v));
            }
            if key.axes.iter().any(|a| a.iter().any(|a| &a.0 == b"opsz")) {
                sizes = None;
            }
        }
        let upem = face.units_per_em() as f32 / fit.size;
        let u = face.underline_metrics();
        let (mut up, mut down, mut gap) = (face.ascender() as f32, -face.descender() as f32, face.line_gap() as f32);
        // Windows goes by measures of its own, and so do the browsers there, also for the fonts of pages.
        let has = |o: &ttf_parser::os2::Table| o.windows_ascender() as i32 - o.windows_descender() as i32 > 0;
        if let Some(o) = face.tables().os2.filter(|o| cfg!(windows) && !o.use_typographic_metrics() && has(o)) {
            let all = up + down + gap;
            (up, down) = (o.windows_ascender() as f32, -o.windows_descender() as f32);
            gap = (all - up - down).max(0.);
        }
        let kern = forms::lookups(face.tables().gpos, &[(*b"kern", 1)]).into_iter().map(|l| l.0).collect();
        let or = |own: Option<f32>, v: f32| own.map_or(v / upem, |o| o * fit.size);
        Some(Inst {
            upem,
            scale: fit.size,
            asc: or(fit.asc, up),
            desc: or(fit.desc, down),
            gap: or(fit.gap, gap),
            span: (face.global_bounding_box().x_max as f32 - face.global_bounding_box().x_min as f32) / upem,
            x_height: face.x_height().filter(|h| *h > 0).or_else(|| Some(face.glyph_bounding_box(face.glyph_index('x')?)?.y_max).filter(|h| *h > 0)).map_or(0.5, |h| h as f32 / upem),
            caps: face.capital_height().filter(|h| *h > 0).map_or(up / upem * 0.75, |h| h as f32 / upem),
            underline: u.map_or((-0.1, 0.05), |u| (u.position as f32 / upem, u.thickness as f32 / upem)),
            fake_bold: weight >= 600 && covered.1 < 550,
            skew: italic && !have.1 && !face.is_italic(),
            zones: Default::default(),
            #[cfg(windows)]
            system: Default::default(),
            index,
            kern,
            sizes,
            firsts: RefCell::default(),
            ruled: Default::default(),
            strikes: Default::default(),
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

    /// Whether a lookup can begin at a letter.
    fn begins(&self, l: u16, g: u16) -> bool {
        let Some(t) = self.face.tables().gsub else { return false };
        let mut f = self.firsts.borrow_mut();
        let bits = f.entry(l).or_insert_with(|| forms::firsts(&t, l, self.face.number_of_glyphs()));
        bits.get(g as usize / 64).is_some_and(|w| w >> (g % 64) & 1 != 0)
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
            let d = (size * self.scale / 28.).max(0.4);
            let q = p.transform(&Mat::translate(d, 0.));
            let half = p.transform(&Mat::translate(d / 2., 0.));
            p.extend(&half);
            p.extend(&q);
        }
        p
    }
}

impl Inst {
    /// What the system makes of a letter, if the font is one of its own.
    #[cfg(windows)]
    fn by_system(&self, id: u16, size: f32, sub: u8, fine: bool) -> Option<(IRect, Vec<u8>)> {
        // What pages bring along never gets there.
        if self._own.is_some() || self.fake_bold || self.skew || self.face.is_variable() {
            return None;
        }
        let f = self.system.get_or_init(|| super::dwrite::Face::new(self.face.raw_face().data, self.index, &self.face));
        f.as_ref()?.draw(id, size * self.scale, sub as f32 / 4., fine)
    }
    #[cfg(not(windows))]
    fn by_system(&self, _: u16, _: f32, _: u8, _: bool) -> Option<(IRect, Vec<u8>)> {
        None
    }

    /// The outline with what is level in it on whole pixels.
    fn fitted(&self, id: u16, size: f32) -> Path {
        let mut p = self.outline(id, size);
        // What is large looks sharp as it is.
        let real = size * self.scale;
        if real < 64. && !p.is_empty() {
            if let Some(z) = self.zones.get_or_init(|| hint::wanted(&self.face).then(|| Zones::of(&self.face, |g| self.outline(g, 1000. / self.scale)))) {
                hint::fit(&mut p, z, real);
            }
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
    pub span: f32,
    pub x_height: f32,
    /// How high capital letters are.
    pub caps: f32,
    pub underline: (f32, f32),
}

/// How a page changes the measures of a font, in parts of the size that it asks for.
#[derive(Clone, PartialEq, Debug)]
pub struct Fit {
    pub size: f32,
    pub asc: Option<f32>,
    pub desc: Option<f32>,
    pub gap: Option<f32>,
}
impl Fit {
    pub const NONE: Fit = Fit { size: 1., asc: None, desc: None, gap: None };
}
/// Where a page says that a font is.
#[derive(Clone, PartialEq, Debug)]
pub enum Src {
    /// An address, and what is said to be there.
    Url(String, Option<String>),
    /// A font of the system by the name of the face.
    Local(String),
}
impl Src {
    pub fn is(&self, url: &str) -> bool {
        matches!(self, Src::Url(u, _) if u == url)
    }
}

pub struct WebFont {
    pub family: String,
    pub weight: (u16, u16),
    /// How that is written.
    pub said: String,
    pub italic: bool,
    /// The widths that it is for, as in `Forms::wide`.
    pub wide: (i16, i16),
    pub ranges: Vec<(u32, u32)>,
    pub srcs: Vec<Src>,
    pub fit: Fit,
    /// How many of the sources have failed or cannot be used.
    pub tried: usize,
    pub state: WebState,
}
pub enum WebState {
    Idle,
    Loading,
    Ready(Arc<Vec<u8>>),
    /// It is this one of the system.
    Here(usize),
    Failed,
}
impl WebFont {
    /// Looks for the next source that can be used, and has its address if it is to be loaded.
    pub fn next(&mut self) -> Option<&str> {
        let usable = |f: &Option<String>| f.as_ref().is_none_or(|f| matches!(f.trim_end_matches("-variations"), "woff2" | "woff" | "truetype" | "opentype"));
        while let Some(s) = self.srcs.get(self.tried) {
            match s {
                Src::Url(_, f) if usable(f) => break,
                Src::Url(..) => {}
                Src::Local(n) => {
                    if let Some(i) = system_fonts().iter().position(|f| f.own.iter().any(|o| !o.is_empty() && o.eq_ignore_ascii_case(n))) {
                        self.state = WebState::Here(i);
                        return None;
                    }
                }
            }
            self.tried += 1;
        }
        match self.srcs.get(self.tried) {
            Some(Src::Url(u, _)) => Some(u),
            _ => {
                self.state = WebState::Failed;
                None
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Cand {
    Sys(usize),
    Web(usize),
}

/// Resolved font stack for one (families, weight, style).
pub struct FontSet {
    pub(super) id: u32,
    pub(super) cands: Vec<Cand>,
    look: Look,
    /// What it asks of its fonts.
    pub(super) feats: Vec<(Name, u32)>,
    pub first: u16,
}
impl FontSet {
    fn kerned(&self) -> bool {
        self.feats.iter().rfind(|f| &f.0 == b"kern").is_some_and(|f| f.1 != 0)
    }
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Look {
    weight: u16,
    italic: bool,
    forms: Forms,
    /// Whether there is space between the letters.
    spaced: bool,
}
/// What an `Inst` is made of: a web font or one of the system, and a place on each axis. A size of 0 is its own.
#[derive(Clone, PartialEq, Eq, Hash)]
struct InstKey {
    web: bool,
    at: usize,
    weight: u16,
    italic: bool,
    axes: Option<Rc<[(Name, u32)]>>,
    wide: i16,
    size: u16,
}
/// With more of them, axes are left alone.
const MANY: usize = 4000;

pub enum GlyphBm {
    Mask(Mask),
    /// How much is covered of the red, the green and the blue third of each pixel.
    Fine(IRect, Vec<u8>),
    Color(Arc<Bitmap>, i32, i32),
    Empty,
}

type SetKey = (Rc<[Rc<str>]>, Look);
type GlyphKey = (u16, u16, u32, u8);

/// A line from one place to another.
pub type Edge = ((f32, f32), (f32, f32));

#[derive(Default)]
pub struct Fonts {
    pub web: Vec<WebFont>,
    pub insts: Vec<Rc<Inst>>,
    inst_ix: HashMap<InstKey, Option<u16>>,
    sets: HashMap<SetKey, Rc<FontSet>>,
    next_set: u32,
    /// The lookups for a set in a face.
    looks: HashMap<(u32, u16), Rc<[(u16, u32)]>>,
    /// See `low`: by face and letter.
    lows: HashMap<(u16, u16), Rc<[Edge]>>,
    /// See `kern`: by face and both letters.
    gaps: HashMap<(u16, u16, u16), f32>,
    /// By set and size. Words come from the network, so their hash must not be easy to foresee.
    pub(super) words: HashMap<(u32, u32), std::collections::HashMap<Box<str>, Rc<[Glyph]>>>,
    /// What the rules of a font come to for a set, a script and a direction.
    pub(super) plans: HashMap<(u32, u16, u32, bool), Rc<rustybuzz::ShapePlan>>,
    word_bytes: usize,
    glyphs: HashMap<GlyphKey, Arc<GlyphBm>>,
    glyph_bytes: usize,
    /// By the letter, and whether it is bold, slanted and a picture.
    fallback: HashMap<(char, bool, bool, bool), Option<usize>>,
    /// Upright fonts of the same family as a slanted one.
    upright: HashMap<usize, Option<usize>>,
    /// Web fonts that text asked for and that still need loading.
    pub wanted: Vec<usize>,
    /// Whether the thirds of a pixel are looked at one by one.
    fine: bool,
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

/// Characters that take no space and draw nothing.
pub fn invisible(c: char) -> bool {
    matches!(c as u32, 0..=0x1f | 0x7f..=0x9f | 0xad | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0xfe00..=0xfe0f | 0xfeff)
}

impl Fonts {
    fn inst(&mut self, c: Cand, k: &Look, size: f32) -> Option<u16> {
        let (web, at) = match c {
            Cand::Sys(i) => (false, i),
            Cand::Web(i) => (true, i),
        };
        let few = self.insts.len() < MANY;
        let (axes, wide) = if few { (k.forms.axes.clone(), k.forms.wide) } else { (None, 0) };
        let mut key = InstKey { web, at, weight: k.weight, italic: k.italic, axes, wide, size: 0 };
        let base = self.made(c, &key)?;
        let Some((least, most, own)) = self.insts[base as usize].sizes.filter(|_| few && size > 0. && !k.forms.no_size) else { return Some(base) };
        key.size = size.min(most).max(least).round() as u16;
        if key.size as f32 == own { Some(base) } else { self.made(c, &key).or(Some(base)) }
    }
    fn made(&mut self, c: Cand, key: &InstKey) -> Option<u16> {
        if let Some(i) = self.inst_ix.get(key) {
            return *i;
        }
        let r = match c {
            Cand::Sys(i) => {
                let s = &system_fonts()[i];
                Inst::new(s.data(), None, s.index, key, (s.weight, s.italic), &Fit::NONE)
            }
            Cand::Web(i) => {
                let w = &self.web[i];
                let have = (w.weight, w.italic);
                match &w.state {
                    WebState::Ready(d) => {
                        // SAFETY: the Arc stored in `_own` keeps the bytes alive as long as the face.
                        let s: &'static [u8] = unsafe { std::slice::from_raw_parts(d.as_ptr(), d.len()) };
                        Inst::new(s, Some(d.clone()), 0, key, have, &w.fit)
                    }
                    WebState::Here(s) => system_fonts().get(*s).and_then(|s| Inst::new(s.data(), None, s.index, key, have, &w.fit)),
                    _ => return None,
                }
            }
        };
        let r = r.map(|i| {
            self.insts.push(Rc::new(i));
            (self.insts.len() - 1) as u16
        });
        self.inst_ix.insert(key.clone(), r);
        r
    }

    /// The web fonts have new places. `to` has them for the old ones, if they still are there.
    pub fn moved(&mut self, to: &[Option<usize>]) {
        if !to.iter().enumerate().all(|(i, t)| *t == Some(i)) {
            let old = std::mem::take(&mut self.inst_ix);
            self.inst_ix = old.into_iter().filter_map(|(k, i)| if k.web { Some((InstKey { at: (*to.get(k.at)?)?, ..k }, i)) } else { Some((k, i)) }).collect();
        }
    }
    /// Drops resolution caches after the set of web fonts changed.
    pub fn invalidate(&mut self) {
        self.sets.clear();
        self.looks.clear();
        self.plans.clear();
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
        self.gaps = HashMap::default();
        self.lows = HashMap::default();
        self.glyphs = Default::default();
        (self.word_bytes, self.glyph_bytes) = (0, 0);
    }

    /// The lines around that part of a letter that is below the others, for a size of 1. Most have none.
    pub fn low(&mut self, face: u16, id: u16) -> Rc<[Edge]> {
        if let Some(l) = self.lows.get(&(face, id)) {
            return l.clone();
        }
        let mut out: Vec<Edge> = vec![];
        if let Some(i) = self.insts.get(face as usize).filter(|i| !i.picture(id)) {
            let small = |p: (f32, f32)| (p.0 / 64., p.1 / 64.);
            for (pts, _) in i.outline(id, 64.).flatten(&Mat::ID) {
                let ends = pts.iter().skip(1).chain(pts.first());
                out.extend(pts.iter().zip(ends).filter(|(a, b)| a.1.max(b.1) > 2.).map(|(a, b)| (small(*a), small(*b))));
            }
        }
        let out: Rc<[Edge]> = out.into();
        self.glyph_bytes += 64 + out.len() * size_of::<Edge>();
        self.lows.insert((face, id), out.clone());
        out
    }

    /// Web fonts, shaped words and glyph pictures.
    pub fn bytes(&self) -> usize {
        self.word_bytes + self.glyph_bytes + self.web.iter().map(|w| if let WebState::Ready(b) = &w.state { b.len() } else { 0 }).sum::<usize>()
    }

    /// `spaced` is for text with space between its letters.
    pub fn set(&mut self, families: &Rc<[Rc<str>]>, weight: u16, italic: bool, forms: &Forms, spaced: bool) -> Rc<FontSet> {
        let key = (families.clone(), Look { weight, italic, forms: forms.clone(), spaced });
        if let Some(s) = self.sets.get(&key) {
            return s.clone();
        }
        if self.sets.len() > MANY {
            self.invalidate();
        }
        let sys = system_fonts();
        let mut cands: Vec<Cand> = vec![];
        let best_sys = |name: &str| {
            let best = |of: fn(&SysFont) -> &str| sys.iter().enumerate().filter(|(_, s)| of(s).eq_ignore_ascii_case(name)).min_by_key(|(_, s)| match_score(s.weight, s.italic, weight, italic)).map(|(i, _)| Cand::Sys(i));
            best(|s| &s.family).or_else(|| best(|s| &s.also).filter(|_| !name.is_empty()))
        };
        // How far the asked width is from those of a font.
        let off = |have: (i16, i16)| (have.0 as i32 - forms.wide as i32).max(forms.wide as i32 - have.1 as i32).max(0);
        for f in families.iter() {
            // All faces of a web family with the best descriptor match take part (split by unicode-range).
            let web: Vec<(i32, usize)> = self.web.iter().enumerate().filter(|(_, w)| w.family.eq_ignore_ascii_case(f)).map(|(i, w)| (match_score(w.weight, w.italic, weight, italic) + off(w.wide) * 10_000, i)).collect();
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
            cands.extend(aliases(&l, forms.arabic).iter().find_map(|a| best_sys(a)));
        }
        if !cands.iter().any(|c| matches!(c, Cand::Sys(_))) {
            cands.extend(aliases("sans-serif", forms.arabic).iter().find_map(|a| best_sys(a)).or(if sys.is_empty() { None } else { Some(Cand::Sys(0)) }));
        }
        let first = cands.clone().into_iter().find_map(|c| self.inst(c, &key.1, 0.)).unwrap_or(0);
        self.next_set += 1;
        let s = Rc::new(FontSet { id: self.next_set, cands, look: key.1.clone(), feats: forms.features(spaced), first });
        self.sets.insert(key, s.clone());
        s
    }

    pub fn metrics(&self, set: &FontSet, size: f32) -> Metrics {
        match self.insts.get(set.first as usize) {
            Some(i) => Metrics { asc: (i.asc * size).round(), desc: (i.desc * size).round(), gap: (i.gap * size).round(), span: i.span * size, x_height: i.x_height * size, caps: i.caps * size, underline: (i.underline.0 * size, i.underline.1 * size) },
            None => Metrics { asc: size * 0.9, desc: size * 0.25, gap: 0., span: 0., x_height: size * 0.5, caps: size * 0.7, underline: (-size * 0.1, size * 0.05) },
        }
    }

    /// For a size of 1: how high `x` and capital letters are, and the parts of a line.
    pub fn heights(&self, set: &FontSet) -> (f32, f32, [f32; 3]) {
        self.insts.get(set.first as usize).map_or((0.5, 0.7, [0.9, 0.3, 0.]), |i| (i.x_height, i.caps, [i.asc, i.desc, i.gap]))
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

    /// The font for a letter, and its number in that. `known` has what is found for the fonts of the set on the way.
    pub(super) fn face_for(&mut self, set: &FontSet, size: f32, c: char, how: Option<As>, known: &mut [Option<Option<u16>>]) -> Option<(u16, u16)> {
        // First what looks as it should, then what there is.
        for strict in [true, false] {
            if !strict && !matches!(how, Some(As::Picture | As::Never)) {
                break;
            }
            for (n, &cd) in set.cands.iter().enumerate() {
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
                if let Some(k) = *known[n].get_or_insert_with(|| self.inst(cd, &set.look, size)) {
                    let i = &self.insts[k as usize];
                    if let Some(g) = i.face.glyph_index(c) {
                        let fits = match how {
                            Some(As::Picture) => i.picture(g.0),
                            Some(As::Never) => !i.picture(g.0),
                            _ => true,
                        };
                        if fits || !strict {
                            return Some((k, g.0));
                        }
                    }
                }
            }
            if matches!(how, Some(As::Picture | As::Never)) && strict {
                if let Some(f) = self.fallback_for(set, size, c, how == Some(As::Picture)) {
                    return Some(f);
                }
            }
        }
        self.fallback_for(set, size, c, how == Some(As::Picture))
    }
    /// The font of the system for a letter that the fonts of the page do not have.
    fn fallback_for(&mut self, set: &FontSet, size: f32, c: char, picture: bool) -> Option<(u16, u16)> {
        let bold = set.look.weight >= 600;
        let sys = system_fonts();
        // Letters that are written from right to left are missing in many slanted fonts, where the upright ones have them.
        let back = matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefc);
        let slanted = back && set.look.italic;
        if slanted {
            for cd in &set.cands {
                let Cand::Sys(i) = *cd else { continue };
                let own = &sys[i];
                let up = *self.upright.entry(i).or_insert_with(|| {
                    let all = sys.iter().enumerate().filter(|(_, s)| own.italic && !s.italic && s.family == own.family);
                    all.min_by_key(|(_, s)| match_score(s.weight, false, own.weight.0, false)).map(|(k, _)| k)
                });
                if let Some(k) = up.and_then(|u| self.inst(Cand::Sys(u), &set.look, size)) {
                    if let Some(g) = self.insts[k as usize].face.glyph_index(c) {
                        return Some((k, g.0));
                    }
                }
            }
        }
        let f = *self.fallback.entry((c, bold, slanted, picture)).or_insert_with(|| {
            let has = |i: &usize| Face::parse(sys[*i].data(), sys[*i].index).is_ok_and(|f| f.glyph_index(c).is_some());
            let mut order: Vec<usize> = (0..sys.len()).collect();
            // Signs have a font of their own on Windows.
            let signs = matches!(c as u32, 0x2010..=0x2bff | 0x1f000..=0x1fbff);
            // These have the letters that are written from right to left in the shapes that people know.
            let usual: &[&str] = match c as u32 {
                0x590..=0x5ff | 0xfb1d..=0xfb4f => &["Times New Roman", "Segoe UI", "Arial Hebrew", "Noto Sans Hebrew", "DejaVu Sans"],
                0x600..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff if !slanted => &["Times New Roman", "Tahoma", "Segoe UI", "Geeza Pro", "Noto Sans Arabic", "Noto Naskh Arabic", "DejaVu Sans"],
                0x600..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff => &["Tahoma", "Segoe UI", "Geeza Pro", "Noto Sans Arabic", "Noto Naskh Arabic", "DejaVu Sans"],
                _ => &[],
            };
            let place = |i: usize| usual.iter().position(|u| *u == sys[i].family).unwrap_or(usual.len());
            order.sort_by_key(|&i| (sys[i].family.contains("Emoji") != picture, place(i), signs && sys[i].family != "Segoe UI Symbol", sys[i].family.contains("Mono"), match_score(sys[i].weight, sys[i].italic, if bold { 700 } else { 400 }, slanted)));
            order.into_iter().find(has)
        });
        let k = self.inst(Cand::Sys(f?), &set.look, size)?;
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
        let mut known = vec![None; set.cands.len()];
        let (mut past, mut quiet) = (0, vec![]);
        for (i, c) in text.char_indices() {
            if i < past {
                continue;
            }
            let how = emoji::cluster(&text[i..]);
            if let Some((n, As::Picture)) = how {
                if let Some((face, id)) = self.face_for(set, size, c, Some(As::Picture), &mut known) {
                    // The font may have one picture for all of it.
                    let f = self.insts[face as usize].clone();
                    let rest = text[i..i + n].chars().skip(1).filter(|&c| c != '\u{fe0f}').map(|c| (c, f.face.glyph_index(c)));
                    if rest.clone().all(|(c, g)| g.is_some() || emoji::is_quiet(c)) {
                        out.push(Glyph { id, face, adv: 0., cl: i as u32 });
                        for (c, g) in rest {
                            let Some(g) = g else { continue };
                            if emoji::is_quiet(c) {
                                quiet.push((face, g.0));
                            }
                            out.push(Glyph { id: g.0, face, adv: 0., cl: i as u32 });
                        }
                        past = i + n;
                        continue;
                    }
                }
            }
            if invisible(c) || emoji::is_quiet(c) {
                continue;
            }
            let c = if c == '\u{a0}' || c == '\u{202f}' { ' ' } else { c };
            let (face, id) = self.face_for(set, size, c, how.map(|h| h.1), &mut known).unwrap_or((set.first, 0));
            out.push(Glyph { id, face, adv: 0., cl: i as u32 });
        }
        let mut faces: Vec<u16> = out.iter().map(|g| g.face).collect();
        faces.sort_unstable();
        faces.dedup();
        for f in faces {
            let Some(i) = self.insts.get(f as usize).cloned() else { continue };
            let Some(table) = i.face.tables().gsub else { continue };
            let all = self.looks.entry((set.id, f)).or_insert_with(|| forms::lookups(Some(table), &set.feats).into()).clone();
            let left = (out.len() + 16) * 4000;
            forms::Changer { table, face: f, g: &mut out, left }.run(&all, |l, g| i.begins(l, g));
        }
        // Of what is only there for the rules, nothing was made here.
        if !quiet.is_empty() {
            out.retain(|g| !quiet.contains(&(g.face, g.id)));
        }
        let kern = set.kerned();
        for k in 0..out.len() {
            let Some(i) = self.insts.get(out[k].face as usize).cloned() else {
                out[k].adv = size * 0.5;
                continue;
            };
            let mut a = i.face.glyph_hor_advance(GlyphId(out[k].id)).unwrap_or(0) as f32 / i.upem;
            if kern && out.get(k + 1).is_some_and(|n| n.face == out[k].face) {
                a += i.pair_kern(out[k].id, out[k + 1].id);
            }
            out[k].adv = a * size;
        }
        let r: Rc<[Glyph]> = out.into();
        self.keep(key, text, &r);
        r
    }
    pub(super) fn keep(&mut self, key: (u32, u32), text: impl Into<Box<str>>, r: &Rc<[Glyph]>) {
        let text = text.into();
        self.word_bytes += text.len() + r.len() * 12 + 80;
        if self.word_bytes > 2 << 20 {
            self.words.clear();
            self.word_bytes = 0;
        }
        self.words.entry(key).or_default().insert(text, r.clone());
    }

    /// How much closer a letter and a space are than they would be. Words and spaces are shaped apart.
    pub fn kern(&mut self, set: &FontSet, size: f32, a: Option<&Glyph>, b: Option<&Glyph>) -> f32 {
        let (Some(a), Some(b)) = (a, b) else { return 0. };
        if a.face != b.face || !set.kerned() {
            return 0.;
        }
        let insts = &self.insts;
        *self.gaps.entry((a.face, a.id, b.id)).or_insert_with(|| insts.get(a.face as usize).map_or(0., |i| i.pair_kern(a.id, b.id))) * size
    }

    /// For a screen with so many pixels to one of the page.
    pub fn on(&mut self, scale: f32) {
        // Where pixels are small, they need no help.
        let fine = !cfg!(test) && scale < 1.5 && striped();
        if std::mem::replace(&mut self.fine, fine) != fine {
            self.glyphs.clear();
        }
    }

    /// How much larger the letters of a face are than they are asked for.
    pub fn grown(&self, face: u16) -> f32 {
        self.insts.get(face as usize).map_or(1., |i| i.scale)
    }

    /// Coverage bitmap relative to the pen position; `sub` is the x phase in quarters of a pixel.
    pub fn raster(&mut self, face: u16, id: u16, size: f32, sub: u8) -> Arc<GlyphBm> {
        let key = (face, id, size.to_bits(), sub);
        if let Some(g) = self.glyphs.get(&key) {
            return g.clone();
        }
        let Some(inst) = self.insts.get(face as usize).cloned() else { return Arc::new(GlyphBm::Empty) };
        let mut bytes = 96;
        let layers = if inst.layered(id) { super::colr::draw(&inst.face, id, size * inst.scale) } else { None };
        let p = if layers.is_some() { Path::new() } else { inst.fitted(id, size) };
        let g = if let Some((b, x, y)) = layers {
            bytes += b.px.len() * 4;
            GlyphBm::Color(Arc::new(b), x, y)
        } else if !p.is_empty() {
            let (r, a) = inst.by_system(id, size, sub, self.fine).unwrap_or_else(|| smooth(&p, sub, self.fine));
            bytes += a.len();
            if r.is_empty() {
                GlyphBm::Empty
            } else if self.fine {
                GlyphBm::Fine(r, a)
            } else {
                GlyphBm::Mask(Mask::new(r, a))
            }
        } else if let Some(img) = inst.face.glyph_raster_image(GlyphId(id), (size * inst.scale).ceil() as u16).filter(|i| i.format == ttf_parser::RasterImageFormat::PNG) {
            match super::image::decode_png(img.data) {
                Some(b) => {
                    let k = size * inst.scale / img.pixels_per_em as f32;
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

#[cfg(windows)]
use super::dwrite::striped;
/// Elsewhere, what screens are like is not known for sure.
#[cfg(not(windows))]
fn striped() -> bool {
    false
}

/// How much of each pixel an outline covers, or of each third of one.
fn smooth(p: &Path, sub: u8, fine: bool) -> (IRect, Vec<u8>) {
    let most = IRect { x0: -4000, y0: -4000, x1: 4000, y1: 4000 };
    let x = sub as f32 / 4.;
    if !fine {
        return rasterize(&p.flatten(&Mat::translate(x, 0.)), false, &most).map_or_else(Default::default, |m| (m.r, m.a));
    }
    let Some(m) = rasterize(&p.flatten(&Mat([3., 0., 0., 1., x * 3., 0.])), false, &most) else { return Default::default() };
    // Colours would be too strong if each third was on its own, so it shares with the ones beside it, as in Windows.
    let r = IRect { x0: (m.r.x0 - 1).div_euclid(3), y0: m.r.y0, x1: (m.r.x1 + 3).div_euclid(3), y1: m.r.y1 };
    let (w, from) = (r.w() as usize * 3, (m.r.x0 - r.x0 * 3) as usize);
    let mut out = vec![0u8; w * r.h() as usize];
    for (o, y) in out.chunks_mut(w).zip(m.r.y0..) {
        let row = m.row(y);
        for (i, o) in o.iter_mut().enumerate() {
            let at = |k: usize| (i + k).checked_sub(from + 1).and_then(|i| row.get(i)).map_or(0, |a| *a as u32);
            *o = ((at(0) + at(1) + at(2)) / 3) as u8;
        }
    }
    (r, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remembers_fonts() {
        let d = std::env::temp_dir().join(format!("graviton-fonts-{}", std::process::id()));
        std::fs::create_dir_all(d.join("b")).unwrap();
        let l = vec![SysFont { path: d.join("b/x y.ttf"), index: 2, family: "A B".into(), also: "A B Black".into(), own: ["A B Black".into(), "AB-Black".into()], weight: (100, 900), italic: true, data: OnceLock::new() }];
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
        let s = f.set(&fam, 400, false, &Forms::default(), false);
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
        let b = f.set(&fam, 700, false, &Forms::default(), false);
        let wb: f32 = f.shape(&b, 16., "Hello").iter().map(|g| g.adv).sum();
        assert!(wb >= w);
    }
    #[test]
    fn web_fonts_that_move() {
        let mut f = Fonts::default();
        let key = |web: bool, at: usize| InstKey { web, at, weight: 400, italic: false, axes: None, wide: 0, size: 0 };
        for (k, i) in [(key(true, 0), 7), (key(true, 1), 8), (key(false, 1), 9)] {
            f.inst_ix.insert(k, Some(i));
        }
        // The first one is gone, and the second one has its place.
        f.moved(&[None, Some(0)]);
        assert_eq!((f.inst_ix.len(), f.inst_ix.get(&key(true, 0)), f.inst_ix.get(&key(false, 1))), (2, Some(&Some(8)), Some(&Some(9))));
    }
    #[test]
    fn fonts_for_hebrew_and_arabic() {
        let have = |n: &str| system_fonts().iter().any(|s| s.family == n);
        if !cfg!(windows) || !have("Arial") || !have("Segoe UI") {
            return;
        }
        let mut f = Fonts::default();
        let mut name = |fam: &str, italic: bool, arabic: bool, c: char| {
            let s = f.set(&vec![fam.into()].into(), 400, italic, &Forms { arabic, ..Forms::default() }, false);
            let g = f.shape(&s, 20., &c.to_string())[0];
            let k = f.inst_ix.iter().find(|(_, i)| **i == Some(g.face)).unwrap().0;
            system_fonts()[k.at].family.clone()
        };
        // The slanted font lacks the letter, but the upright one of the same family has it.
        assert_eq!(name("Arial", true, false, 'א'), "Arial");
        // What a general name stands for depends on the language.
        assert_eq!((name("sans-serif", false, false, 'a'), name("sans-serif", false, true, 'a')), ("Arial".into(), "Segoe UI".into()));
    }
}
