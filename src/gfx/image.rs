//! Raster image decoding (PNG, JPEG, WebP, GIF, BMP, ICO) and resampling.
use crate::media::avif;
use super::canvas::{Bitmap, IRect};
use super::{moving, row};

pub(super) fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
pub(super) fn le16(b: &[u8], o: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?) as u32)
}
pub(super) fn le32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

const MAX_PIXELS: u64 = 64_000_000;
pub(super) fn sane(w: u32, h: u32) -> Option<()> {
    (w > 0 && h > 0 && w < 32768 && h < 32768 && (w as u64 * h as u64) < MAX_PIXELS).then_some(())
}

#[inline]
pub(super) fn px(r: u8, g: u8, b: u8, a: u8) -> u32 {
    if a == 255 {
        return 0xff00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
    }
    let m = |c: u8| (c as u32 * a as u32 + 127) / 255;
    (a as u32) << 24 | m(r) << 16 | m(g) << 8 | m(b)
}
/// The same, or with the colours as they are in the file: those of a pixel that nobody sees are gone otherwise.
#[inline]
fn px_as<const PLAIN: bool>(r: u8, g: u8, b: u8, a: u8) -> u32 {
    if PLAIN { u32::from_be_bytes([a, r, g, b]) } else { px(r, g, b, a) }
}

pub fn is_svg(b: &[u8]) -> bool {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b).trim_ascii_start();
    // The licence comes first in some, and entities in others.
    let head = &b[..b.len().min(1 << 16)];
    b.starts_with(b"<svg") || ((b.starts_with(b"<?xml") || b.starts_with(b"<!")) && head.windows(4).any(|w| w == b"<svg"))
}

/// How a photo has to be turned, as its EXIF data say: 1 to 8.
pub(super) fn turned(b: &[u8]) -> u8 {
    let read = |t: &[u8]| -> Option<u8> {
        let small = t.starts_with(b"II");
        let u16_ = |o: usize| le16(t, o).map(|v| if small { v } else { (v as u16).swap_bytes() as u32 });
        let first = le32(t, 4).map(|v| if small { v } else { v.swap_bytes() })? as usize;
        (0..u16_(first)? as usize).map(|i| first + 2 + i * 12).find(|&e| u16_(e) == Some(0x112)).and_then(|e| u16_(e + 8)).map(|v| v as u8)
    };
    let find = || {
        if b.starts_with(b"\x89PNG") {
            let mut i = 33;
            loop {
                let len = be32(b, i)? as usize;
                if b.get(i + 4..i + 8)? == b"eXIf" {
                    return read(b.get(i + 8..(i + 8).checked_add(len)?)?);
                }
                i = i.checked_add(len)?.checked_add(12)?;
            }
        }
        let mut i = 2;
        while b.starts_with(b"\xff\xd8") && *b.get(i)? == 0xff && !matches!(b.get(i + 1)?, 0xda | 0xd9) {
            let len = le16(b, i + 2)?.swap_bytes() as usize >> 16;
            let d = b.get(i + 4..i + 2 + len.max(2))?;
            if let Some(t) = d.strip_prefix(b"Exif\0\0").filter(|_| b[i + 1] == 0xe1) {
                return read(t);
            }
            i += 2 + len.max(2);
        }
        None
    };
    find().filter(|o| matches!(o, 1..=8)).unwrap_or(1)
}
fn turn(b: Bitmap, how: u8) -> Bitmap {
    if how == 1 {
        return b;
    }
    let (w, h) = (b.w, b.h);
    let mut o = if how < 5 { Bitmap::new(w, h) } else { Bitmap::new(h, w) };
    o.solid = b.solid;
    for (i, p) in o.px.iter_mut().enumerate() {
        let (x, y) = (i as i32 % o.w, i as i32 / o.w);
        let (x, y) = match how {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (y, h - 1 - x),
            7 => (w - 1 - y, h - 1 - x),
            _ => (w - 1 - y, x),
        };
        *p = b.px[(y * w + x) as usize];
    }
    o
}

/// Natural size from the header alone.
pub fn dimensions(b: &[u8]) -> Option<(u32, u32)> {
    let d = if b.starts_with(b"\x89PNG") {
        (be32(b, 16)?, be32(b, 20)?)
    } else if b.starts_with(b"\xff\xd8") {
        let mut i = 2;
        loop {
            if *b.get(i)? != 0xff {
                i += 1;
                continue;
            }
            let m = *b.get(i + 1)?;
            if matches!(m, 0xc0..=0xcf) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                let v = |o: usize| Some((*b.get(o)? as u32) << 8 | *b.get(o + 1)? as u32);
                break (v(i + 7)?, v(i + 5)?);
            }
            if matches!(m, 0xff | 0x01 | 0xd0..=0xd8) {
                i += if m == 0xff { 1 } else { 2 };
                continue;
            }
            i += 2 + ((*b.get(i + 2)? as usize) << 8 | *b.get(i + 3)? as usize);
        }
    } else if b.starts_with(b"GIF8") {
        moving::gif_size(b)?
    } else if b.starts_with(b"RIFF") {
        image_webp::WebPDecoder::new(std::io::Cursor::new(b)).ok()?.dimensions()
    } else if b.starts_with(b"BM") {
        (le32(b, 18)?, (le32(b, 22)? as i32).unsigned_abs())
    } else if b.starts_with(&[0, 0, 1, 0]) {
        let e = best_ico(b)?;
        let f = |v: u8| if v == 0 { 256 } else { v as u32 };
        (f(b[e]), f(b[e + 1]))
    } else if avif::is(b) {
        avif::size(b)?
    } else {
        return None;
    };
    sane(d.0, d.1)?;
    Some(if turned(b) < 5 { d } else { (d.1, d.0) })
}

pub fn decode(b: &[u8]) -> Option<Bitmap> {
    dimensions(b)?;
    if b.starts_with(b"\x89PNG") {
        decode_png(b).map(|p| turn(p, turned(b)))
    } else if b.starts_with(b"\xff\xd8") {
        decode_jpeg(b).map(|p| turn(p, turned(b)))
    } else if b.starts_with(b"GIF8") {
        moving::first_of_gif(b)
    } else if b.starts_with(b"RIFF") {
        decode_webp(b)
    } else if b.starts_with(b"BM") {
        decode_dib(b.get(14..)?, Some((le32(b, 10)? as usize).checked_sub(14)?), false)
    } else if avif::is(b) {
        avif::decode(b, false)
    } else {
        let e = best_ico(b)?;
        let (len, off) = (le32(b, e + 8)? as usize, le32(b, e + 12)? as usize);
        let d = b.get(off..off.checked_add(len)?.min(b.len()))?;
        if d.starts_with(b"\x89PNG") {
            decode_png(d)
        } else {
            decode_dib(d, None, true)
        }
    }
}

/// A picture whose colours have not been multiplied with how much one sees of them, as 3D graphics want them.
pub fn decode_plain(b: &[u8]) -> Option<Bitmap> {
    dimensions(b)?;
    if b.starts_with(b"\x89PNG") {
        png::<true>(b).map(|p| turn(p, turned(b)))
    } else if b.starts_with(b"RIFF") {
        webp::<true>(b)
    } else if avif::is(b) {
        avif::decode(b, true)
    } else {
        // Of these all pixels are either there or not, but for icons.
        decode(b)
    }
}

/// Directory entry offset of the largest icon.
fn best_ico(b: &[u8]) -> Option<usize> {
    let n = le16(b, 4)? as usize;
    (0..n).map(|i| 6 + i * 16).filter(|&e| b.len() >= e + 16).max_by_key(|&e| (if b[e] == 0 { 256 } else { b[e] as u32 }, le16(b, e + 6)))
}

fn decode_jpeg(b: &[u8]) -> Option<Bitmap> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let o = DecoderOptions::new_fast().jpeg_set_out_colorspace(ColorSpace::RGB).set_strict_mode(false);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(b), o);
    let v = d.decode().ok()?;
    let i = d.info()?;
    let (w, h) = (i.width as usize, i.height as usize);
    if v.len() < w * h * 3 {
        return None;
    }
    let bm = Bitmap { w: w as i32, h: h as i32, px: v.chunks_exact(3).take(w * h).map(|c| px(c[0], c[1], c[2], 255)).collect(), solid: true };
    Some(bm)
}

pub(super) fn decode_webp(b: &[u8]) -> Option<Bitmap> {
    webp::<false>(b)
}
fn webp<const PLAIN: bool>(b: &[u8]) -> Option<Bitmap> {
    let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(b)).ok()?;
    let (w, h) = d.dimensions();
    let mut v = vec![0; d.output_buffer_size()?];
    d.read_image(&mut v).ok()?;
    let p = if d.has_alpha() { v.chunks_exact(4).map(|c| px_as::<PLAIN>(c[0], c[1], c[2], c[3])).collect() } else { v.chunks_exact(3).map(|c| px(c[0], c[1], c[2], 255)).collect() };
    Some(Bitmap { w: w as i32, h: h as i32, px: p, solid: !d.has_alpha() })
}

/// The parts of a PNG from `i` on: what they are, what is in them, and where they begin. Of a cut
/// file, those that are there.
pub(super) fn chunks(b: &[u8], mut i: usize) -> impl Iterator<Item = (&[u8], &[u8], usize)> {
    std::iter::from_fn(move || {
        let end = (i + 8).checked_add(be32(b, i)? as usize)?;
        let r = (b.get(i + 4..i + 8)?, &b[i + 8..end.min(b.len())], i);
        i = end.checked_add(4)?;
        Some(r)
    })
}
/// How the pixels of a PNG are written down.
#[derive(Default)]
pub(super) struct Kind<'a> {
    depth: u8,
    color: u8,
    laced: bool,
    pal: Vec<[u8; 3]>,
    trns: &'a [u8],
}
impl<'a> Kind<'a> {
    pub fn new(b: &[u8]) -> Option<Kind<'a>> {
        Some(Kind { depth: *b.get(24)?, color: *b.get(25)?, laced: *b.get(28)? == 1, ..Default::default() })
    }
    /// Takes over a part that belongs to all pictures in the file.
    pub fn part(&mut self, name: &[u8], d: &'a [u8]) {
        match name {
            b"PLTE" => self.pal = d.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            b"tRNS" => self.trns = d,
            _ => {}
        }
    }
    pub fn opaque(&self) -> bool {
        self.trns.is_empty() && matches!(self.color, 0 | 2 | 3)
    }
}

pub fn decode_png(b: &[u8]) -> Option<Bitmap> {
    png::<false>(b)
}
fn png<const PLAIN: bool>(b: &[u8]) -> Option<Bitmap> {
    let (w, h) = (be32(b, 16)?, be32(b, 20)?);
    let (mut k, mut z) = (Kind::new(b)?, vec![]);
    for (name, d, _) in chunks(b, 33).take_while(|c| c.0 != b"IEND") {
        k.part(name, d);
        if name == b"IDAT" {
            z.extend_from_slice(d);
        }
    }
    png_pixels::<PLAIN>(&k, w, h, z)
}

pub(super) fn png_pixels<const PLAIN: bool>(k: &Kind, w: u32, h: u32, z: Vec<u8>) -> Option<Bitmap> {
    sane(w, h)?;
    let Kind { depth, color: ct, laced, ref pal, trns } = *k;
    let ch = match ct {
        0 if matches!(depth, 1 | 2 | 4 | 8 | 16) => 1,
        3 if matches!(depth, 1 | 2 | 4 | 8) => 1,
        2 if matches!(depth, 8 | 16) => 3,
        4 if matches!(depth, 8 | 16) => 2,
        6 if matches!(depth, 8 | 16) => 4,
        _ => return None,
    };
    let bits = ch * depth as usize;
    let bpp = bits.div_ceil(8);
    let passes: &[(usize, usize, usize, usize)] = if laced { &[(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)] } else { &[(0, 0, 1, 1)] };
    let (w, h) = (w as usize, h as usize);
    let need: usize = passes.iter().map(|p| {
        let (pw, ph) = ((w.saturating_sub(p.0)).div_ceil(p.2), (h.saturating_sub(p.1)).div_ceil(p.3));
        if pw == 0 { 0 } else { ph * (1 + (pw * bits).div_ceil(8)) }
    }).sum();
    let mut raw = match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&z, need) {
        Ok(v) => v,
        // Truncated downloads still show what arrived.
        Err(e) => e.output,
    };
    drop(z);
    let mut out = Bitmap::new(w as i32, h as i32);
    let key: Option<Vec<u16>> = if matches!(ct, 0 | 2) && trns.len() >= ch * 2 { Some(trns.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect()) } else { None };
    let mut p = 0;
    for &(x0, y0, dx, dy) in passes {
        let (pw, ph) = ((w.saturating_sub(x0)).div_ceil(dx), (h.saturating_sub(y0)).div_ceil(dy));
        if pw == 0 || ph == 0 {
            continue;
        }
        let stride = (pw * bits).div_ceil(8);
        for y in 0..ph {
            if p + stride >= raw.len() {
                return Some(out);
            }
            let f = raw[p];
            let (before, cur) = raw.split_at_mut(p + 1);
            let cur = &mut cur[..stride];
            let up: &[u8] = if y > 0 { &before[p - stride..p] } else { &[] };
            match f {
                1 => (bpp..stride).for_each(|i| cur[i] = cur[i].wrapping_add(cur[i - bpp])),
                2 if y > 0 => cur.iter_mut().zip(up).for_each(|(c, u)| *c = c.wrapping_add(*u)),
                3 => {
                    for i in 0..stride {
                        let l = if i >= bpp { cur[i - bpp] as u32 } else { 0 };
                        let u = up.get(i).copied().unwrap_or(0) as u32;
                        cur[i] = cur[i].wrapping_add(((l + u) / 2) as u8);
                    }
                }
                4 => {
                    for i in 0..stride {
                        let a = if i >= bpp { cur[i - bpp] as i32 } else { 0 };
                        let b = up.get(i).copied().unwrap_or(0) as i32;
                        let c = if i >= bpp { up.get(i - bpp).copied().unwrap_or(0) as i32 } else { 0 };
                        let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                        let pr = if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c };
                        cur[i] = cur[i].wrapping_add(pr as u8);
                    }
                }
                _ => {}
            }
            let row = &mut out.px[(y0 + y * dy) * w..(y0 + y * dy + 1) * w];
            let samp = |x: usize, c: usize| -> u16 {
                match depth {
                    8 => cur[x * ch + c] as u16,
                    16 => u16::from_be_bytes([cur[(x * ch + c) * 2], cur[(x * ch + c) * 2 + 1]]),
                    d => (cur[x * d as usize / 8] >> (8 - d as usize - (x * d as usize) % 8)) as u16 & ((1 << d) - 1),
                }
            };
            let to8 = |v: u16| match depth {
                8 => v as u8,
                16 => (v >> 8) as u8,
                d => (v * 255 / ((1 << d) - 1)) as u8,
            };
            for x in 0..pw {
                let s = |c| samp(x, c);
                row[x0 + x * dx] = match ct {
                    3 => {
                        let i = s(0) as usize;
                        let c = pal.get(i).copied().unwrap_or([0; 3]);
                        px_as::<PLAIN>(c[0], c[1], c[2], trns.get(i).copied().unwrap_or(255))
                    }
                    0 => {
                        let v = to8(s(0));
                        px_as::<PLAIN>(v, v, v, if key.as_ref().is_some_and(|k| k[0] == s(0)) { 0 } else { 255 })
                    }
                    4 => {
                        let v = to8(s(0));
                        px_as::<PLAIN>(v, v, v, to8(s(1)))
                    }
                    2 => px_as::<PLAIN>(to8(s(0)), to8(s(1)), to8(s(2)), if key.as_ref().is_some_and(|k| (0..3).all(|c| k[c] == s(c))) { 0 } else { 255 }),
                    _ => px_as::<PLAIN>(to8(s(0)), to8(s(1)), to8(s(2)), to8(s(3))),
                };
            }
            p += 1 + stride;
        }
    }
    Some(out)
}

pub(super) fn lzw(d: &[u8], min: u32, max: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(max);
    if min > 11 {
        return out;
    }
    let clear = 1usize << min;
    // Each code is a (start, length) slice of earlier output.
    let mut tab: Vec<(usize, usize)> = vec![];
    let (mut size, mut acc, mut nb) = (min + 1, 0u32, 0);
    let mut prev: Option<(usize, usize)> = None;
    for &b in d {
        acc |= (b as u32) << nb;
        nb += 8;
        while nb >= size {
            let c = (acc & ((1 << size) - 1)) as usize;
            acc >>= size;
            nb -= size;
            if c == clear {
                tab.clear();
                size = min + 1;
                prev = None;
                continue;
            }
            if c == clear + 1 || out.len() >= max {
                return out;
            }
            let st = out.len();
            if c < clear {
                out.push(c as u8);
            } else if let Some(&(s, l)) = tab.get(c - clear - 2) {
                (s..s + l).for_each(|k| out.push(out[k]));
            } else if let Some((s, l)) = prev {
                (s..s + l).for_each(|k| out.push(out[k]));
                out.push(out[s]);
            } else {
                return out;
            }
            if let Some((s, l)) = prev {
                if tab.len() + clear + 2 < 4096 {
                    // Previous string plus the first byte of this one is contiguous in the output.
                    tab.push((s, l + 1));
                    if tab.len() + clear + 2 == 1 << size && size < 12 {
                        size += 1;
                    }
                }
            }
            prev = Some((st, out.len() - st));
        }
    }
    out
}

fn decode_dib(d: &[u8], data: Option<usize>, ico: bool) -> Option<Bitmap> {
    let hs = le32(d, 0)? as usize;
    let (w, h) = (le32(d, 4)?, le32(d, 8)? as i32);
    let down = h < 0;
    let h = if ico { h.unsigned_abs() / 2 } else { h.unsigned_abs() };
    sane(w, h)?;
    let bits = le16(d, 14)? as usize;
    let nc = le32(d, 32).unwrap_or(0) as usize;
    let nc = if bits <= 8 && nc == 0 { 1 << bits } else { nc };
    let pal = d.get(hs..)?;
    let start = data.unwrap_or(hs + nc * 4);
    let (w, h) = (w as usize, h as usize);
    let stride = (w * bits).div_ceil(32) * 4;
    let mask_stride = w.div_ceil(32) * 4;
    let mut out = Bitmap::new(w as i32, h as i32);
    let mut any_a = false;
    for y in 0..h {
        let row = d.get(start + y * stride..start + (y + 1) * stride)?;
        let mask = if ico && bits < 32 { d.get(start + h * stride + y * mask_stride..) } else { None };
        let oy = if down { y } else { h - 1 - y };
        for x in 0..w {
            let (r, g, b, mut a) = match bits {
                32 => (row[x * 4 + 2], row[x * 4 + 1], row[x * 4], row[x * 4 + 3]),
                24 => (row[x * 3 + 2], row[x * 3 + 1], row[x * 3], 255),
                1 | 4 | 8 => {
                    let i = (row[x * bits / 8] >> (8 - bits - (x * bits) % 8)) as usize & ((1 << bits) - 1);
                    let c = pal.get(i * 4..i * 4 + 4)?;
                    (c[2], c[1], c[0], 255)
                }
                _ => return None,
            };
            if mask.is_some_and(|m| m.get(x / 8).is_some_and(|b| b & (0x80 >> (x % 8)) != 0)) {
                a = 0;
            }
            any_a |= a != 0;
            out.px[oy * w + x] = px(r, g, b, a);
        }
    }
    if !any_a && bits == 32 {
        // Many writers leave the alpha byte zero.
        for y in 0..h {
            for x in 0..w {
                let p = &d[start + y * stride + x * 4..];
                out.px[(if down { y } else { h - 1 - y }) * w + x] = px(p[2], p[1], p[0], 255);
            }
        }
    }
    Some(out)
}

/// Area-averaging downscale / bilinear upscale.
pub fn resize(b: &Bitmap, w: i32, h: i32) -> Bitmap {
    let (w, h) = (w.max(1), h.max(1));
    if (w, h) == (b.w, b.h) {
        return b.clone();
    }
    let mut out = Bitmap { solid: b.solid, ..Bitmap::new(w, h) };
    resize_part(b, &mut out, &IRect { x0: 0, y0: 0, x1: b.w, y1: b.h });
    out
}
/// Makes those pixels of the resized picture `out` again to which `part` of the original contributes.
pub fn resize_part(b: &Bitmap, out: &mut Bitmap, part: &IRect) {
    // Separable weights per destination pixel.
    let weights = |src: i32, dst: i32| -> Vec<(i32, Vec<f32>)> {
        let r = src as f32 / dst as f32;
        (0..dst)
            .map(|i| {
                let c = (i as f32 + 0.5) * r - 0.5;
                let rad = r.max(1.);
                let (a, z) = (((c - rad).ceil() as i32).max(0), ((c + rad).floor() as i32).min(src - 1));
                let mut v: Vec<f32> = (a..=z).map(|k| (1. - (k as f32 - c).abs() / rad).max(0.)).collect();
                let s: f32 = v.iter().sum();
                if s <= 0. {
                    return (c.round().clamp(0., src as f32 - 1.) as i32, vec![1.]);
                }
                v.iter_mut().for_each(|x| *x /= s);
                (a, v)
            })
            .collect()
    };
    let hit = |v: &[(i32, Vec<f32>)], a: i32, z: i32| (v.partition_point(|w| w.0 + w.1.len() as i32 <= a), v.partition_point(|w| w.0 < z));
    let wx = weights(b.w, out.w);
    let wy = weights(b.h, out.h);
    let ((x0, x1), (top, end)) = (hit(&wx, part.x0, part.x1), hit(&wy, part.y0, part.y1));
    if x0 >= x1 {
        return;
    }
    let wx = &wx[x0..x1];
    // Rows are produced in order, so only the source rows in use need to be kept.
    let mut rows: std::collections::VecDeque<(i32, Vec<[f32; 4]>)> = Default::default();
    let (mut spare, mut sums) = (vec![], vec![[0.; 4]; wx.len()]);
    for (y, (y0, vy)) in wy.iter().enumerate().take(end).skip(top) {
        while let Some(r) = rows.pop_front_if(|r| r.0 < *y0) {
            spare.push(r.1);
        }
        for sy in *y0..*y0 + vy.len() as i32 {
            if rows.back().is_none_or(|r| r.0 < sy) {
                let mut row = spare.pop().unwrap_or_else(|| vec![[0.; 4]; wx.len()]);
                row::gather(&mut row, &b.px[(sy * b.w) as usize..((sy + 1) * b.w) as usize], wx);
                rows.push_back((sy, row));
            }
        }
        sums.fill([0.5; 4]);
        for (r, f) in rows.iter().filter(|r| r.0 >= *y0).zip(vy) {
            row::add_times(&mut sums, &r.1, *f);
        }
        row::pack(&mut out.px[y * out.w as usize..][x0..x1], &sums);
    }
}

pub fn crc(b: &[u8]) -> u32 {
    let mut c = !0u32;
    for &x in b {
        c ^= x as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// Decodes a picture of any supported kind into a small square PNG (for tab icons).
pub fn icon_png(b: &[u8], size: i32) -> Option<Vec<u8>> {
    let bm = if is_svg(b) { crate::svg::SvgImage::parse(b)?.plain().render(size, size, &mut Default::default()) } else { decode(b)? };
    let k = size as f32 / bm.w.max(bm.h).max(1) as f32;
    let bm = if k < 1. { resize(&bm, ((bm.w as f32 * k) as i32).max(1), ((bm.h as f32 * k) as i32).max(1)) } else { bm };
    Some(encode_png(&bm))
}

/// Encodes an opaque-or-not bitmap as PNG (screenshots, canvas.toDataURL).
pub fn encode_png(b: &Bitmap) -> Vec<u8> {
    let mut raw = Vec::with_capacity((b.w as usize * 4 + 1) * b.h as usize);
    for y in 0..b.h as usize {
        raw.push(0);
        for &p in &b.px[y * b.w as usize..(y + 1) * b.w as usize] {
            let a = p >> 24;
            let u = |s: u32| if a == 0 { 0 } else { ((p >> s & 255) * 255 / a).min(255) as u8 };
            raw.extend([u(16), u(8), u(0), a as u8]);
        }
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |t: &[u8], d: &[u8]| {
        out.extend((d.len() as u32).to_be_bytes());
        let st = out.len();
        out.extend(t);
        out.extend(d);
        let c = crc(&out[st..]);
        out.extend(c.to_be_bytes());
    };
    let mut ih = vec![];
    ih.extend((b.w as u32).to_be_bytes());
    ih.extend((b.h as u32).to_be_bytes());
    ih.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ih);
    chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Those of extensions are read in the process of the window, which must not end because of one.
    #[test]
    fn icons_can_be_as_deep_as_they_like() {
        let svg = |t: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">{t}</svg>"#);
        let l = [
            svg(&"<g opacity='.9'>".repeat(100_000)),
            svg(&("<g>".repeat(100_000) + "<rect width='9' height='9'/>" + &"</g>".repeat(100_000))),
            svg("<g id='a'><use href='#b'/><use href='#b'/></g><g id='b'><use href='#a'/><use href='#a'/></g><use href='#a'/>"),
            svg("<mask id='m'><rect width='9' height='9' mask='url(#m)'/></mask><pattern id='p' width='1' height='1'><rect width='9' height='9' fill='url(#p)'/></pattern><rect width='9' height='9' mask='url(#m)' fill='url(#p)'/>"),
            svg(&format!("<style>{} rect{{fill:red}}</style><rect width='9' height='9'/>", ":not(".repeat(50_000))),
            svg(&format!("<rect width='9' height='9' style='width:{}1px'/>", "calc(".repeat(50_000))),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e30" height="1e30"><rect width="1e30" height="1e30"/></svg>"#.to_string(),
        ];
        // As much room as the main thread has on Windows.
        std::thread::Builder::new().stack_size(1 << 20).spawn(move || l.iter().for_each(|t| drop(icon_png(t.as_bytes(), 48)))).unwrap().join().unwrap();
    }

    #[test]
    fn png_round_trip() {
        let mut b = Bitmap::new(5, 3);
        for (i, p) in b.px.iter_mut().enumerate() {
            *p = 0xff000000 | (i as u32 * 0x112233) & 0xffffff;
        }
        let e = encode_png(&b);
        assert_eq!(dimensions(&e), Some((5, 3)));
        assert_eq!(decode(&e).unwrap().px, b.px);
    }
    #[test]
    fn gif_first_frame() {
        // 1×1 transparent and a 10×10 red/white/blue sample from the GIF specification walkthrough.
        let g = crate::net::base64_decode(b"R0lGODlhCgAKAJEAAP///wAA//8AAP///yH5BAAAAAAALAAAAAAKAAoAAAIWjC2Zhyoc3DOgAnXslfqo3mCMBJFMAQA7");
        let b = decode(&g).unwrap();
        assert_eq!((b.w, b.h), (10, 10));
        assert_eq!((b.px[0], b.px[9]), (0xff0000ff, 0xffff0000));
    }
    #[test]
    fn photos_are_turned() {
        let tag = [b"\xff\xd8\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".as_slice(), b"\xff\xda"].concat();
        assert_eq!(turned(&tag), 6);
        assert!((0..tag.len()).all(|n| matches!(turned(&tag[..n]), 1 | 6)));
        let b = Bitmap { w: 2, h: 1, px: vec![1, 2].into(), solid: true };
        let all: Vec<_> = (1..9).map(|o| turn(b.clone(), o)).map(|b| (b.w, b.px[0])).collect();
        assert_eq!(all, [(2, 1), (2, 2), (2, 2), (2, 1), (1, 1), (1, 1), (1, 2), (1, 2)]);
    }
    #[test]
    fn broken_files() {
        // Lengths that point outside, and bit depths that do not exist.
        assert!(decode(b"BM\0\0\0\0\0\0\0\0\x01\0\0\0\x28\0\0\0").is_none());
        let mut p = encode_png(&Bitmap::new(5, 3));
        p[24] = 3;
        assert!(decode(&p).is_none());
    }
    #[test]
    fn resize_keeps_flat_color() {
        let b = Bitmap { w: 37, h: 23, px: vec![0xff336699; 37 * 23].into(), solid: false };
        assert!(resize(&b, 10, 7).px.iter().all(|p| *p == 0xff336699));
        assert!(resize(&b, 80, 61).px.iter().all(|p| *p == 0xff336699));
    }
}
