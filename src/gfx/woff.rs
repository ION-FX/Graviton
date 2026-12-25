//! WOFF and WOFF2 containers, converted to plain sfnt data.

struct R<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> Self {
        R { b, p: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }
    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
    fn base128(&mut self) -> Option<u32> {
        let mut v = 0u32;
        for i in 0..5 {
            let b = self.u8()?;
            if (i == 0 && b == 0x80) || v & 0xfe00_0000 != 0 {
                return None;
            }
            v = v << 7 | (b & 0x7f) as u32;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    fn u255(&mut self) -> Option<u16> {
        Some(match self.u8()? {
            253 => self.u16()?,
            254 => self.u8()? as u16 + 506,
            255 => self.u8()? as u16 + 253,
            b => b as u16,
        })
    }
}

type Table = ([u8; 4], Vec<u8>);

fn build(flavor: u32, mut tables: Vec<Table>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let mut out = vec![];
    out.extend(flavor.to_be_bytes());
    let log = 15 - n.max(1).leading_zeros() as u16;
    let sr = (1u16 << log) * 16;
    for v in [n, sr, log, n * 16 - sr.min(n * 16)] {
        out.extend(v.to_be_bytes());
    }
    let mut off = 12 + tables.len() * 16;
    for (tag, d) in &tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((off as u32).to_be_bytes());
        out.extend((d.len() as u32).to_be_bytes());
        off += d.len().next_multiple_of(4);
    }
    for (_, d) in &tables {
        out.extend(d);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// Accepts sfnt, WOFF or WOFF2 bytes; returns sfnt bytes.
pub fn to_sfnt(b: &[u8]) -> Option<Vec<u8>> {
    match b.get(..4)? {
        b"wOFF" => woff1(b),
        b"wOF2" => woff2(b),
        [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf" => Some(b.to_vec()),
        _ => None,
    }
}

fn woff1(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = R::new(b);
    r.take(4)?;
    let flavor = r.u32()?;
    r.take(4)?;
    let n = r.u16()?;
    r.take(30)?;
    let mut t = vec![];
    for _ in 0..n {
        let tag: [u8; 4] = r.take(4)?.try_into().ok()?;
        let (off, clen, len) = (r.u32()? as usize, r.u32()? as usize, r.u32()? as usize);
        r.u32()?;
        let d = b.get(off..off.checked_add(clen)?)?;
        t.push((tag, if clen < len { miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(d, len).ok()? } else { d.to_vec() }));
    }
    Some(build(flavor, t))
}

const TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE",
    b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty", b"just", b"lcar",
    b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat", b"Gloc", b"Feat", b"Sill",
];

fn woff2(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = R::new(b);
    r.take(4)?;
    let flavor = r.u32()?;
    if flavor == u32::from_be_bytes(*b"ttcf") {
        return None;
    }
    r.take(4)?;
    let n = r.u16()?;
    r.take(6)?;
    let clen = r.u32()? as usize;
    r.take(24)?;
    let mut dir = vec![];
    for _ in 0..n {
        let f = r.u8()?;
        let tag: [u8; 4] = if f & 63 == 63 { r.take(4)?.try_into().ok()? } else { **TAGS.get((f & 63) as usize)? };
        let ver = f >> 6;
        let len = r.base128()? as usize;
        let transformed = if &tag == b"glyf" || &tag == b"loca" { ver != 3 } else { ver != 0 };
        let stored = if transformed { r.base128()? as usize } else { len };
        dir.push((tag, transformed, stored));
    }
    let data = crate::net::unbrotli(r.take(clen)?).ok()?;
    let mut d = R::new(&data);
    let mut tables: Vec<Table> = vec![];
    let mut hmtx = None;
    let mut xmins = vec![];
    for (tag, tr, len) in dir {
        let raw = d.take(len)?;
        match (&tag, tr) {
            (b"glyf", true) => {
                let (g, l, x) = glyf(raw)?;
                xmins = x;
                tables.push((*b"glyf", g));
                tables.push((*b"loca", l));
            }
            (b"loca", true) => {}
            (b"hmtx", true) => hmtx = Some(raw),
            _ => tables.push((tag, raw.to_vec())),
        }
    }
    if let Some(raw) = hmtx {
        let hhea = &tables.iter().find(|t| &t.0 == b"hhea")?.1;
        let nm = u16::from_be_bytes(hhea.get(34..36)?.try_into().ok()?) as usize;
        let mut r = R::new(raw);
        let fl = r.u8()?;
        let adv: Vec<u16> = (0..nm).map(|_| r.u16()).collect::<Option<_>>()?;
        let total = xmins.len();
        let mut side = |on: bool, i: usize| if on { xmins.get(i).copied() } else { r.i16() };
        let lsb: Vec<i16> = (0..nm).map(|i| side(fl & 1 != 0, i)).collect::<Option<_>>()?;
        let rest: Vec<i16> = (nm..total).map(|i| side(fl & 2 != 0, i)).collect::<Option<_>>()?;
        let mut o = vec![];
        for (a, l) in adv.iter().zip(&lsb) {
            o.extend(a.to_be_bytes());
            o.extend(l.to_be_bytes());
        }
        rest.iter().for_each(|l| o.extend(l.to_be_bytes()));
        tables.push((*b"hmtx", o));
    }
    // We always emit long loca offsets.
    if let Some(h) = tables.iter_mut().find(|t| &t.0 == b"head") {
        if !xmins.is_empty() {
            *h.1.get_mut(51)? = 1;
        }
    }
    Some(build(flavor, tables))
}

/// Reverses the WOFF2 glyf transform. Returns glyf, loca and per-glyph xMin.
#[allow(clippy::type_complexity)]
fn glyf(b: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<i16>)> {
    let mut r = R::new(b);
    r.u16()?;
    let opt = r.u16()?;
    let n = r.u16()? as usize;
    r.u16()?;
    let sz: Vec<usize> = (0..7).map(|_| r.u32().map(|v| v as usize)).collect::<Option<_>>()?;
    let mut s: Vec<R> = sz.iter().map(|&l| r.take(l).map(R::new)).collect::<Option<_>>()?;
    let overlap = if opt & 1 != 0 { r.take(n.div_ceil(8))? } else { &[] };
    let bitmap_len = n.div_ceil(32) * 4;
    let bbox_bits = s[5].take(bitmap_len)?;
    let (mut out, mut loca, mut xmins) = (vec![], vec![], Vec::with_capacity(n));
    for g in 0..n {
        loca.extend((out.len() as u32).to_be_bytes());
        let nc = s[0].i16()?;
        let has_bbox = bbox_bits[g / 8] & (0x80 >> (g % 8)) != 0;
        if nc == 0 {
            xmins.push(0);
            continue;
        }
        if nc < 0 {
            // Composite glyph: copy component records verbatim.
            let st = s[4].p;
            let mut instr = false;
            loop {
                let fl = s[4].u16()?;
                instr |= fl & 0x100 != 0;
                let n = 2 + if fl & 1 != 0 { 4 } else { 2 } + if fl & 8 != 0 { 2 } else if fl & 0x40 != 0 { 4 } else if fl & 0x80 != 0 { 8 } else { 0 };
                s[4].take(n)?;
                if fl & 0x20 == 0 {
                    break;
                }
            }
            let comp = &s[4].b[st..s[4].p];
            out.extend((-1i16).to_be_bytes());
            let bb = s[5].take(8)?;
            xmins.push(i16::from_be_bytes([bb[0], bb[1]]));
            out.extend(bb);
            out.extend(comp);
            if instr {
                let l = s[3].u255()?;
                out.extend(l.to_be_bytes());
                out.extend(s[6].take(l as usize)?);
            }
        } else {
            let mut ends = vec![];
            let mut total = 0usize;
            for _ in 0..nc {
                total += s[1].u255()? as usize;
                ends.push((total as u16).wrapping_sub(1));
            }
            let mut pts: Vec<(i16, i16, bool)> = Vec::with_capacity(total);
            let (mut x, mut y) = (0i16, 0i16);
            for _ in 0..total {
                let f = s[2].u8()?;
                let on = f & 0x80 == 0;
                let f = (f & 0x7f) as i32;
                let t = &mut s[3];
                let sg = |f: i32, v: i32| if f & 1 != 0 { v } else { -v };
                let (dx, dy) = if f < 10 {
                    (0, sg(f, ((f & 14) << 7) + t.u8()? as i32))
                } else if f < 20 {
                    (sg(f, (((f - 10) & 14) << 7) + t.u8()? as i32), 0)
                } else if f < 84 {
                    let b0 = f - 20;
                    let b1 = t.u8()? as i32;
                    (sg(f, 1 + (b0 & 0x30) + (b1 >> 4)), sg(f >> 1, 1 + ((b0 & 0x0c) << 2) + (b1 & 15)))
                } else if f < 120 {
                    let b0 = f - 84;
                    let (a, b) = (t.u8()? as i32, t.u8()? as i32);
                    (sg(f, 1 + ((b0 / 12) << 8) + a), sg(f >> 1, 1 + (((b0 % 12) >> 2) << 8) + b))
                } else if f < 124 {
                    let (a, b, c) = (t.u8()? as i32, t.u8()? as i32, t.u8()? as i32);
                    (sg(f, (a << 4) + (b >> 4)), sg(f >> 1, ((b & 15) << 8) + c))
                } else {
                    let (a, b, c, d) = (t.u8()? as i32, t.u8()? as i32, t.u8()? as i32, t.u8()? as i32);
                    (sg(f, (a << 8) + b), sg(f >> 1, (c << 8) + d))
                };
                x = x.wrapping_add(dx as i16);
                y = y.wrapping_add(dy as i16);
                pts.push((x, y, on));
            }
            let il = s[3].u255()?;
            let ins = s[6].take(il as usize)?;
            out.extend(nc.to_be_bytes());
            if has_bbox {
                let bb = s[5].take(8)?;
                xmins.push(i16::from_be_bytes([bb[0], bb[1]]));
                out.extend(bb);
            } else {
                let f = |g: &dyn Fn(&(i16, i16, bool)) -> i16, max: bool| if max { pts.iter().map(g).max() } else { pts.iter().map(g).min() }.unwrap_or(0);
                let bb = [f(&|p| p.0, false), f(&|p| p.1, false), f(&|p| p.0, true), f(&|p| p.1, true)];
                xmins.push(bb[0]);
                bb.iter().for_each(|v| out.extend(v.to_be_bytes()));
            }
            ends.iter().for_each(|e| out.extend(e.to_be_bytes()));
            out.extend(il.to_be_bytes());
            out.extend(ins);
            let ov = overlap.get(g / 8).is_some_and(|b| b & (0x80 >> (g % 8)) != 0);
            let (mut px, mut py) = (0i16, 0i16);
            let (mut xs, mut ys) = (vec![], vec![]);
            for (i, &(x, y, on)) in pts.iter().enumerate() {
                let mut fl = on as u8 | if i == 0 && ov { 0x40 } else { 0 };
                let mut put = |d: i16, short: u8, same: u8, v: &mut Vec<u8>| {
                    if d == 0 {
                        fl |= same;
                    } else if d.unsigned_abs() < 256 {
                        fl |= short | if d > 0 { same } else { 0 };
                        v.push(d.unsigned_abs() as u8);
                    } else {
                        v.extend(d.to_be_bytes());
                    }
                };
                put(x.wrapping_sub(px), 2, 16, &mut xs);
                put(y.wrapping_sub(py), 4, 32, &mut ys);
                out.push(fl);
                (px, py) = (x, y);
            }
            out.extend(xs);
            out.extend(ys);
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    loca.extend((out.len() as u32).to_be_bytes());
    Some((out, loca, xmins))
}
