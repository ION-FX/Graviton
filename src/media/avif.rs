//! Still pictures in AVIF: pictures of the video format AV1 in the boxes of an MP4. They may consist of tiles, and
//! another picture may say how much of each pixel one sees.

use super::av::{self, Decoder, Step};
use super::mp4::boxes;
use super::yuv::Work;
use super::{Bytes, Codec, Packet, Track};
use crate::gfx::Bitmap;
use std::sync::Arc;

/// So many tiles at most, and entries in each of the lists.
const MANY: usize = 4096;

#[derive(Default)]
struct Item {
    id: u32,
    kind: [u8; 4],
    /// Where its bytes are, and whether that counts from the box for small things.
    at: Vec<(usize, usize)>,
    inside: bool,
    /// Which of the properties are its own.
    own: Vec<usize>,
}
#[derive(Default)]
struct File<'a> {
    b: &'a [u8],
    main: u32,
    items: Vec<Item>,
    props: Vec<(&'a [u8], &'a [u8])>,
    /// What kind of link goes from one item to which others.
    links: Vec<(&'a [u8], u32, Vec<u32>)>,
    small: &'a [u8],
}

/// Whether the file says that it is one of these.
pub fn is(b: &[u8]) -> bool {
    b.get(4..8) == Some(b"ftyp") && boxes(b).next().is_some_and(|(_, f)| f.chunks_exact(4).enumerate().any(|(i, k)| i != 1 && matches!(k, b"avif" | b"avis")))
}

/// The version of a box, and what comes after that and the flags.
fn versioned(b: &[u8]) -> Option<(u8, u32, Bytes<'_>)> {
    let mut r = Bytes(b);
    let v = r.u32()?;
    Some(((v >> 24) as u8, v & 0xff_ffff, r))
}

impl<'a> File<'a> {
    fn read(b: &'a [u8]) -> Option<File<'a>> {
        let meta = boxes(b).find(|x| x.0 == b"meta")?.1.get(4..)?;
        let mut f = File { b, ..File::default() };
        for (ty, b) in boxes(meta) {
            match ty {
                b"pitm" => {
                    let (v, _, mut r) = versioned(b)?;
                    f.main = if v == 0 { r.u16()? as u32 } else { r.u32()? };
                }
                b"iinf" => f.kinds(b)?,
                b"iloc" => f.places(b)?,
                b"iref" => {
                    let (v, _, r) = versioned(b)?;
                    for (ty, b) in boxes(r.0).take(MANY) {
                        let mut r = Bytes(b);
                        let id = |r: &mut Bytes| if v == 0 { r.u16().map(|i| i as u32) } else { r.u32() };
                        let from = id(&mut r)?;
                        let n = r.u16()? as usize;
                        f.links.push((ty, from, (0..n.min(MANY)).map_while(|_| id(&mut r)).collect()));
                    }
                }
                b"iprp" => {
                    f.props = boxes(b).find(|x| x.0 == b"ipco").map(|x| boxes(x.1).take(MANY).collect())?;
                    for (_, b) in boxes(b).filter(|x| x.0 == b"ipma") {
                        f.owners(b)?;
                    }
                }
                b"idat" => f.small = b,
                _ => {}
            }
        }
        Some(f)
    }
    fn item(&mut self, id: u32) -> Option<&mut Item> {
        if let Some(i) = self.items.iter().position(|i| i.id == id) {
            return self.items.get_mut(i);
        }
        if self.items.len() >= MANY {
            return None;
        }
        self.items.push(Item { id, ..Item::default() });
        self.items.last_mut()
    }
    fn kinds(&mut self, b: &[u8]) -> Option<()> {
        let (v, _, mut r) = versioned(b)?;
        r.take(if v == 0 { 2 } else { 4 })?;
        for (_, b) in boxes(r.0).filter(|x| x.0 == b"infe").take(MANY) {
            let (v, _, mut r) = versioned(b)?;
            let id = match v {
                2 => r.u16()? as u32,
                3 => r.u32()?,
                _ => continue,
            };
            r.take(2)?;
            self.item(id)?.kind = r.take(4)?.try_into().ok()?;
        }
        Some(())
    }
    fn places(&mut self, b: &[u8]) -> Option<()> {
        let (v, _, mut r) = versioned(b)?;
        let (a, z) = (r.u8()?, r.u8()?);
        let (off, len, base, index) = ((a >> 4) as usize, (a & 15) as usize, (z >> 4) as usize, if v > 0 { (z & 15) as usize } else { 0 });
        let n = if v < 2 { r.u16()? as u32 } else { r.u32()? };
        for _ in 0..n.min(MANY as u32) {
            let id = if v < 2 { r.u16()? as u32 } else { r.u32()? };
            let way = if v > 0 { r.u16()? & 15 } else { 0 };
            r.take(2)?;
            let from = r.num(base)?;
            let parts = r.u16()? as usize;
            // Something that takes no room in the file can be there only once.
            if parts > 1 && off + len == 0 {
                return None;
            }
            let mut at = vec![];
            for _ in 0..parts.min(MANY) {
                r.take(index)?;
                let (o, l) = (r.num(off)?, r.num(len)?);
                at.push((usize::try_from(from.checked_add(o)?).ok()?, usize::try_from(l).ok()?));
            }
            let i = self.item(id)?;
            (i.at, i.inside) = (at, way == 1);
        }
        Some(())
    }
    fn owners(&mut self, b: &[u8]) -> Option<()> {
        let (v, flags, mut r) = versioned(b)?;
        let n = r.u32()?;
        for _ in 0..n.min(MANY as u32) {
            let id = if v < 1 { r.u16()? as u32 } else { r.u32()? };
            let k = r.u8()?;
            let mut own = vec![];
            for _ in 0..k {
                own.push(if flags & 1 != 0 { r.u16()? & 0x7fff } else { r.u8()? as u16 & 0x7f } as usize);
            }
            self.item(id)?.own = own;
        }
        Some(())
    }

    fn of(&self, id: u32) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }
    fn prop(&self, i: &Item, ty: &[u8; 4]) -> Option<&'a [u8]> {
        i.own.iter().filter_map(|&k| self.props.get(k.checked_sub(1)?)).find(|p| p.0 == ty).map(|p| p.1)
    }
    fn size(&self, i: &Item) -> Option<(u32, u32)> {
        let mut r = versioned(self.prop(i, b"ispe")?)?.2;
        Some((r.u32()?, r.u32()?))
    }
    /// How many quarters it is turned to the left, and how it is turned over after that.
    fn turn(&self, i: &Item) -> (u8, Option<u8>) {
        let first = |ty| self.prop(i, ty).and_then(|b| b.first().copied());
        (first(b"irot").unwrap_or(0) & 3, first(b"imir").map(|m| m & 1))
    }
    fn bytes(&self, i: &Item) -> Option<Vec<u8>> {
        let from = if i.inside { self.small } else { self.b };
        let mut out = vec![];
        for &(at, n) in &i.at {
            let part = from.get(at..)?;
            let part = if n == 0 { part } else { part.get(..n)? };
            if out.len() + part.len() > self.b.len() {
                return None;
            }
            out.extend_from_slice(part);
        }
        Some(out)
    }

    /// The picture of an item, with all of it seen.
    fn picture(&self, i: &Item) -> Option<Bitmap> {
        match &i.kind {
            b"av01" => {
                let t = Arc::new(Track { id: 1, codec: Codec::Av1, extra: self.prop(i, b"av1C")?.to_vec(), size: self.size(i)?, pixel: (1, 1), turn: 0, rate: 0, channels: 0 });
                let mut d = Decoder::still(&t)?;
                // Which colours the numbers stand for.
                d.told = self.prop(i, b"colr").filter(|c| c.starts_with(b"nclx")).and_then(|c| {
                    let m = u16::from_be_bytes(c.get(8..10)?.try_into().ok()?);
                    (m != 2).then_some((matches!(m, 1 | 9), c.get(10)? >> 7 != 0))
                });
                d.send(Some(&Packet { track: t.clone(), pts: 0, dts: 0, dur: 0, key: true, data: self.bytes(i)?.into(), veil: None }));
                d.send(None);
                let Step::Frame(raw) = d.take() else { return None };
                let p = d.picture(raw)?;
                let (w, h) = p.raw.size();
                sane(w, h)?;
                let mut to = Bitmap::new(w as i32, h as i32);
                Work::default().draw(&p, w as i32, h as i32, &mut to);
                Some(to)
            }
            b"grid" => {
                let b = self.bytes(i)?;
                let mut r = Bytes(&b);
                r.u8()?;
                let wide = r.u8()? & 1 != 0;
                let (rows, cols) = (r.u8()? as usize + 1, r.u8()? as usize + 1);
                let mut side = || if wide { r.u32() } else { r.u16().map(|v| v as u32) };
                let (w, h) = (side()?, side()?);
                sane(w, h)?;
                let parts = &self.links.iter().find(|l| l.0 == b"dimg" && l.1 == i.id)?.2;
                if parts.len() != rows * cols {
                    return None;
                }
                let mut to = Bitmap::new(w as i32, h as i32);
                let (w, h) = (w as usize, h as usize);
                let mut size = (0, 0);
                for (k, id) in parts.iter().enumerate() {
                    let i = self.of(*id).filter(|i| &i.kind == b"av01")?;
                    let t = self.picture(i)?;
                    let (tw, th) = (t.w as usize, t.h as usize);
                    // All of them are of one size, and together they cover everything.
                    if k == 0 {
                        size = (tw, th);
                    }
                    // None lies outside, which also keeps small pictures from having thousands of large ones.
                    if size != (tw, th) || tw * cols < w || th * rows < h || tw * (cols - 1) >= w || th * (rows - 1) >= h {
                        return None;
                    }
                    let (x, y) = (k % cols * tw, k / cols * th);
                    for l in 0..th.min(h.saturating_sub(y)) {
                        let n = tw.min(w.saturating_sub(x));
                        if n > 0 {
                            to.px[(y + l) * w + x..][..n].copy_from_slice(&t.px[l * tw..][..n]);
                        }
                    }
                }
                to.solid = true;
                Some(to)
            }
            _ => None,
        }
    }
}
fn sane(w: u32, h: u32) -> Option<()> {
    (w > 0 && h > 0 && w <= 16384 && h <= 16384 && w as u64 * h as u64 <= 100_000_000).then_some(())
}

/// How large it is when it is shown, from what the file says about it.
pub fn size(b: &[u8]) -> Option<(u32, u32)> {
    let f = File::read(b)?;
    let i = f.of(f.main)?;
    let (w, h) = f.size(i)?;
    sane(w, h)?;
    Some(if f.turn(i).0 % 2 == 1 { (h, w) } else { (w, h) })
}

/// The picture, with its colours as they are or multiplied with how much one sees of them.
pub fn decode(b: &[u8], plain: bool) -> Option<Bitmap> {
    if !av::plays(Codec::Av1) {
        return None;
    }
    let f = File::read(b)?;
    let i = f.of(f.main)?;
    let mut p = f.picture(i)?;
    let veil = f.links.iter().filter(|l| l.0 == b"auxl" && l.2.contains(&f.main)).find_map(|l| {
        let i = f.of(l.1)?;
        let what = f.prop(i, b"auxC")?.get(4..)?;
        let what = what.split(|c| *c == 0).next()?;
        matches!(what, b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha" | b"urn:mpeg:hevc:2015:auxid:1").then_some(i)
    });
    if let Some(v) = veil.and_then(|i| f.picture(i)).filter(|v| (v.w, v.h) == (p.w, p.h)) {
        let done = f.links.iter().any(|l| l.0 == b"prem" && l.1 == f.main);
        for (o, a) in p.px.iter_mut().zip(v.px.iter()) {
            let a = a >> 8 & 255;
            let of = |c: u32| match (done, plain) {
                (false, false) => (c * a + 127) / 255,
                (true, true) if a > 0 => (c * 255 / a).min(255),
                (true, false) => c.min(a),
                _ => c,
            };
            *o = a << 24 | of(*o >> 16 & 255) << 16 | of(*o >> 8 & 255) << 8 | of(*o & 255);
        }
        p.solid = false;
    }
    let (turn, over) = f.turn(i);
    Some(placed(p, turn, over))
}
/// Turned to the left by quarters, and then turned over: 0 what is on top to the bottom, 1 left to right.
fn placed(p: Bitmap, turn: u8, over: Option<u8>) -> Bitmap {
    if turn == 0 && over.is_none() {
        return p;
    }
    let (pw, ph) = (p.w as usize, p.h as usize);
    let (w, h) = if turn % 2 == 1 { (ph, pw) } else { (pw, ph) };
    let mut to = Bitmap::new(w as i32, h as i32);
    for y in 0..h {
        for x in 0..w {
            let (x0, y0) = match over {
                Some(0) => (x, h - 1 - y),
                Some(_) => (w - 1 - x, y),
                None => (x, y),
            };
            let (a, b) = match turn {
                1 => (pw - 1 - y0, x0),
                2 => (pw - 1 - x0, ph - 1 - y0),
                3 => (y0, ph - 1 - x0),
                _ => (x0, y0),
            };
            to.px[y * w + x] = p.px[b * pw + a];
        }
    }
    to.solid = p.solid;
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Red, and less of it on the left: 32 by 16, in 515 bytes.
    const SEEN: &[u8] = include_bytes!("../../tests/media/seen.avif");

    #[test]
    fn what_a_file_says() {
        assert!(is(SEEN) && !is(b"\0\0\0\x18ftypmp42\0\0\0\0isomavif"[..20].as_ref()) && !is(b"") && !is(b"GIF89a"));
        assert_eq!(size(SEEN), Some((32, 16)));
        let f = File::read(SEEN).unwrap();
        assert_eq!((f.main, f.items.len(), f.links.len()), (1, 2, 1));
        assert!(f.items.iter().all(|i| &i.kind == b"av01" && f.bytes(i).is_some_and(|b| !b.is_empty())));
        // A file that lies or ends too early is no picture, and does no harm.
        for n in 0..SEEN.len() {
            let _ = (size(&SEEN[..n]), File::read(&SEEN[..n]).map(|f| f.items.iter().filter_map(|i| f.bytes(i)).count()));
        }
        for i in 0..300 {
            for v in [0, 1, 127, 255] {
                let mut b = SEEN.to_vec();
                b[i] = v;
                let _ = (size(&b), File::read(&b).map(|f| f.items.iter().filter_map(|i| f.bytes(i)).map(|b| b.len()).sum::<usize>()));
            }
        }
    }
    #[test]
    fn places_without_room() {
        // Sizes of nothing for where the parts are: 65535 of them would take no room at all.
        let list = |sizes: [u8; 2], parts: u16| [&[0, 0, 0, 0][..], &sizes, &[0, 1, 0, 7, 0, 0], &parts.to_be_bytes(), &[0; 64]].concat();
        let read = |b: &[u8]| {
            let mut f = File::read(SEEN).unwrap();
            f.places(b).map(|_| f.of(7).unwrap().at.len())
        };
        assert_eq!((read(&list([0, 0], 1)), read(&list([0, 0], 65535)), read(&list([0x44, 0], 3))), (Some(1), None, Some(3)));
    }
    #[test]
    fn what_it_shows() {
        // Not every system has a decoder, and that of Windows leaves out pictures without colours.
        let Some(p) = decode(SEEN, false).filter(|p| !p.solid) else { return };
        assert_eq!((p.w, p.h), (32, 16));
        let at = |x: usize| p.px[8 * 32 + x].to_be_bytes();
        let ([a0, ..], [a1, r1, g1, b1]) = (at(1), at(30));
        assert!(a0 < 24 && a1 > 220 && r1 > 210 && r1 <= a1 && g1 < 12 && b1 < 12, "{:?} {:?}", at(1), at(30));
    }
    #[test]
    fn turns() {
        // 1 2 3
        // 4 5 6
        let p = || Bitmap { w: 3, h: 2, px: vec![1, 2, 3, 4, 5, 6].into(), solid: true };
        let of = |t, o| { let b = placed(p(), t, o); (b.w, b.px.to_vec()) };
        assert_eq!(of(0, None), (3, vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(of(1, None), (2, vec![3, 6, 2, 5, 1, 4]));
        assert_eq!(of(2, None), (3, vec![6, 5, 4, 3, 2, 1]));
        assert_eq!(of(3, None), (2, vec![4, 1, 5, 2, 6, 3]));
        assert_eq!(of(0, Some(0)), (3, vec![4, 5, 6, 1, 2, 3]));
        assert_eq!(of(0, Some(1)), (3, vec![3, 2, 1, 6, 5, 4]));
    }
}
