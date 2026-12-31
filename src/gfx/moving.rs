//! Pictures that move: GIF, WebP and APNG. A plan says where the frames are in the file. A reel puts
//! them together one after the other and keeps only the last picture: all of them together can
//! take a hundred times the memory of the file.
use super::canvas::{Bitmap, IRect};
use super::image::{self, be32, chunks, le16, le32, px, sane, Kind};
use super::row;
use std::sync::Arc;
use std::time::Duration;

/// Larger ones stay still: every step needs all of the picture.
const LARGEST: u64 = 12 << 20;
/// So many frames are looked at. Nobody waits for the others.
const FRAMES: usize = 1 << 16;

/// What happens to the place of a frame before the next one comes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum After {
    Stay,
    Clear,
    /// What was there before comes back.
    Back,
}

#[derive(Clone, Copy, Debug)]
struct Step {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    /// Where it is in the file.
    at: u32,
    ms: u32,
    /// The colour of a GIF that is transparent, or 256.
    clear: u16,
    after: After,
    /// Shows what is below where it is transparent, and may be transparent.
    over: bool,
    /// Needs nothing of the frames before.
    key: bool,
}
impl Step {
    fn rect(&self) -> IRect {
        let (x, y) = (self.x as i32, self.y as i32);
        IRect { x0: x, y0: y, x1: x + self.w as i32, y1: y + self.h as i32 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Gif,
    WebP,
    Png,
}

pub struct Plan {
    data: Arc<Vec<u8>>,
    form: Form,
    w: i32,
    h: i32,
    steps: Vec<Step>,
    /// How often it runs; 0 is without end.
    pub plays: u32,
    /// Milliseconds of one run.
    pub total: u64,
}
impl Plan {
    /// Nothing if the picture does not move.
    pub fn new(data: &Arc<Vec<u8>>) -> Option<Plan> {
        let b = &data[..];
        let (form, w, h, mut steps, plays) = if b.starts_with(b"GIF8") {
            let (w, h, s, plays) = gif(b, FRAMES)?;
            (Form::Gif, w, h, s, plays)
        } else if b.starts_with(b"RIFF") {
            let (w, h, s, plays) = webp(b)?;
            (Form::WebP, w, h, s, plays)
        } else if b.starts_with(b"\x89PNG") {
            let (w, h, s, plays) = png(b)?;
            (Form::Png, w, h, s, plays)
        } else {
            return None;
        };
        if steps.len() < 2 || sane(w, h).is_none() || w as u64 * h as u64 > LARGEST || image::turned(b) != 1 {
            return None;
        }
        // Whether nothing is there before a frame.
        let mut blank = true;
        for s in &mut steps {
            let all = s.x == 0 && s.y == 0 && s.w as u32 >= w && s.h as u32 >= h;
            s.key = blank || all && !s.over;
            blank = match s.after {
                After::Stay => false,
                After::Clear => blank || all,
                After::Back => blank,
            };
            // Some ask for no time at all to be as fast as possible. No browser does that.
            if s.ms <= 10 {
                s.ms = 100;
            }
        }
        let total = steps.iter().map(|s| s.ms as u64).sum();
        Some(Plan { data: data.clone(), form, w: w as i32, h: h as i32, steps, plays, total })
    }
    pub fn len(&self) -> usize {
        self.steps.len()
    }
    pub fn time(&self, i: usize) -> Duration {
        Duration::from_millis(self.steps[i].ms as u64)
    }
    /// The last frame up to `i` that needs none of those before.
    pub fn key(&self, i: usize) -> usize {
        self.steps[..=i].iter().rposition(|s| s.key).unwrap_or(0)
    }
    /// How many pixels the frames `a` to `z` have.
    fn work(&self, a: usize, z: usize) -> usize {
        self.steps[a..=z].iter().map(|s| s.w as usize * s.h as usize).sum()
    }
    pub fn bytes(&self) -> usize {
        size_of_val(&self.steps[..])
    }

    fn draw(&self, s: &Step, to: &mut Bitmap) -> Option<()> {
        let d = &self.data[..];
        let (w, h) = (s.w as u32, s.h as u32);
        let f = match self.form {
            Form::Gif => return gif_draw(d, s, to),
            Form::WebP => {
                // Its parts make a file of their own.
                let len = le32(d, s.at as usize - 4)? as usize;
                let all = d.get(s.at as usize + 16..(s.at as usize).checked_add(len)?)?;
                let mut v = b"RIFF\0\0\0\0WEBP".to_vec();
                let mut parts = riff(all, 0).filter(|p| matches!(p.0, b"ALPH" | b"VP8 " | b"VP8L")).peekable();
                if parts.peek()?.0 == b"ALPH" {
                    v.extend(b"VP8X\x0a\0\0\0\x10\0\0\0");
                    v.extend(&(w - 1).to_le_bytes()[..3]);
                    v.extend(&(h - 1).to_le_bytes()[..3]);
                }
                for (name, d, _) in parts {
                    // What they say themselves may be much larger.
                    let size = match name {
                        b"VP8 " => (le16(d, 6)? & 0x3fff, le16(d, 8)? & 0x3fff),
                        b"VP8L" => le32(d, 1).map(|v| ((v & 0x3fff) + 1, (v >> 14 & 0x3fff) + 1))?,
                        _ => (w, h),
                    };
                    if size != (w, h) {
                        return None;
                    }
                    v.extend(name);
                    v.extend((d.len() as u32).to_le_bytes());
                    v.extend(d);
                    v.resize(v.len().next_multiple_of(2), 0);
                }
                let n = v.len() as u32 - 8;
                v[4..8].copy_from_slice(&n.to_le_bytes());
                image::decode_webp(&v)?
            }
            Form::Png => {
                let mut k = Kind::new(d)?;
                chunks(d, 33).take_while(|c| c.0 != b"IDAT").for_each(|(name, d, _)| k.part(name, d));
                let mut z = vec![];
                for (name, d, _) in chunks(d, s.at as usize).skip(1).take_while(|c| !matches!(c.0, b"fcTL" | b"IEND")) {
                    match name {
                        b"IDAT" => z.extend_from_slice(d),
                        // Parts of later pictures are numbered.
                        b"fdAT" => z.extend_from_slice(d.get(4..)?),
                        _ => {}
                    }
                }
                let mut f = image::png_pixels::<false>(&k, w, h, z)?;
                f.solid = k.opaque();
                f
            }
        };
        if (f.w, f.h) != (w as i32, h as i32) {
            return None;
        }
        let r = s.rect();
        for (y, from) in f.px.chunks_exact(f.w as usize).enumerate() {
            let to = &mut to.px[(r.y0 as usize + y) * self.w as usize + r.x0 as usize..][..f.w as usize];
            if s.over && !f.solid { row::blend(to, from) } else { to.copy_from_slice(from) }
        }
        if (r.w(), r.h()) == (self.w, self.h) {
            to.solid = f.solid || s.over && to.solid;
        } else if !s.over && !f.solid {
            to.solid = false;
        }
        Some(())
    }
}

/// Size, frames, and how often they run.
type Found = (u32, u32, Vec<Step>, u32);

/// Skips the pieces that the contents of a GIF are cut into. Nothing if the end is missing.
fn skip(b: &[u8], mut i: usize) -> Option<usize> {
    while let n @ 1.. = *b.get(i)? as usize {
        i += n + 1;
    }
    Some(i + 1)
}
fn table(flags: u8) -> usize {
    if flags & 0x80 != 0 { 3 << ((flags & 7) + 1) } else { 0 }
}
fn gif(b: &[u8], most: usize) -> Option<Found> {
    let (w, h) = (le16(b, 6)?, le16(b, 8)?);
    let (mut v, mut plays) = (vec![], 1);
    let (mut ms, mut clear, mut after) = (0, 256, After::Stay);
    let mut i = 13 + table(*b.get(10)?);
    while v.len() < most {
        let next = match b.get(i) {
            Some(0x21) => {
                match (b.get(i + 1), b.get(i + 2)) {
                    (Some(0xf9), Some(4..)) if b.len() > i + 6 => {
                        let f = b[i + 3];
                        ms = le16(b, i + 4)? * 10;
                        clear = if f & 1 != 0 { b[i + 6] as u16 } else { 256 };
                        after = match f >> 2 & 7 {
                            2 => After::Clear,
                            3 | 4 => After::Back,
                            _ => After::Stay,
                        };
                    }
                    (Some(0xff), Some(11)) if matches!(b.get(i + 3..i + 14), Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0")) && b[i + 14..].starts_with(&[3, 1]) => {
                        // The first run does not count.
                        plays = le16(b, i + 16).map_or(plays, |n| if n == 0 { 0 } else { n + 1 });
                    }
                    _ => {}
                }
                skip(b, i + 2)
            }
            Some(0x2c) if b.len() > i + 10 => {
                let n = |o: usize| le16(b, i + o).unwrap_or(0) as u16;
                let s = Step { x: n(1), y: n(3), w: n(5), h: n(7), at: i as u32, ms, clear, after, over: clear < 256, key: false };
                if sane(s.w as u32, s.h as u32).is_none() || !v.is_empty() && s.w as u64 * s.h as u64 > LARGEST {
                    break;
                }
                v.push(s);
                (ms, clear, after) = (0, 256, After::Stay);
                skip(b, i + 11 + table(b[i + 9]))
            }
            _ => break,
        };
        // A cut one ends with what there is of its last picture.
        let Some(n) = next else { break };
        i = n;
    }
    // For the first one there is always enough room.
    let f = v.first()?;
    let (w, h) = (w.max(f.x as u32 + f.w as u32), h.max(f.y as u32 + f.h as u32));
    Some((w, h, v, plays))
}
/// The size of a GIF.
pub fn gif_size(b: &[u8]) -> Option<(u32, u32)> {
    gif(b, 1).map(|g| (g.0, g.1))
}
fn gif_draw(b: &[u8], s: &Step, to: &mut Bitmap) -> Option<()> {
    let at = s.at as usize;
    let (f, all) = (*b.get(at + 9)?, *b.get(10)?);
    let (from, n) = if f & 0x80 != 0 { (at + 10, table(f)) } else { (13, table(all)) };
    let mut pal = [0; 256];
    for (p, c) in pal.iter_mut().zip(b.get(from..from + n)?.chunks_exact(3)) {
        *p = px(c[0], c[1], c[2], 255);
    }
    if let Some(p) = pal.get_mut(s.clear as usize) {
        *p = 0;
    }
    let mut i = at + 10 + table(f);
    let min = *b.get(i)? as u32;
    i += 1;
    let mut data = vec![];
    while let Some(&n) = b.get(i).filter(|n| **n != 0) {
        data.extend_from_slice(&b[i + 1..(i + 1 + n as usize).min(b.len())]);
        i += n as usize + 1;
    }
    let (w, h) = (s.w as usize, s.h as usize);
    let got = image::lzw(&data, min, w * h);
    let r = s.rect().and(&IRect { x0: 0, y0: 0, x1: to.w, y1: to.h }).or_empty();
    if r.is_empty() {
        return Some(());
    }
    let laced = f & 0x40 != 0;
    let lines = [(0, 8), (4, 8), (2, 4), (1, 2)].into_iter().flat_map(|(s, d)| (s..h).step_by(d));
    let mut lines = lines.take(if laced { h } else { 0 });
    for (k, from) in got.chunks(w).enumerate() {
        let y = r.y0 + if laced { lines.next()? } else { k } as i32;
        if y < r.y1 {
            let to = &mut to.px[(y * to.w + r.x0) as usize..][..r.w() as usize];
            for (t, c) in to.iter_mut().zip(from) {
                let p = pal[*c as usize];
                if p != 0 {
                    *t = p;
                }
            }
        }
    }
    let every = got.len() == w * h && s.clear == 256 && min <= 8 && 3 << min <= n;
    to.solid |= every && r.w() == to.w && r.h() == to.h;
    Some(())
}
/// What a GIF shows where nothing moves.
pub fn first_of_gif(b: &[u8]) -> Option<Bitmap> {
    let (w, h, v, _) = gif(b, 1)?;
    sane(w, h)?;
    let mut out = Bitmap::new(w as i32, h as i32);
    gif_draw(b, v.first()?, &mut out)?;
    Some(out)
}

/// Names, contents and places of the parts of a WebP file. The last one can be cut.
fn riff(b: &[u8], mut i: usize) -> impl Iterator<Item = (&[u8], &[u8], usize)> {
    std::iter::from_fn(move || {
        let end = (i + 8).checked_add(le32(b, i + 4)? as usize)?;
        let r = (&b[i..i + 4], b.get(i + 8..end)?, i);
        i = end.checked_next_multiple_of(2)?;
        Some(r)
    })
}
fn webp(b: &[u8]) -> Option<Found> {
    let u24 = |b: &[u8], o: usize| b[o] as u32 | (b[o + 1] as u32) << 8 | (b[o + 2] as u32) << 16;
    let head = b.get(12..30).filter(|h| h.starts_with(b"VP8X") && h[8] & 2 != 0)?;
    let (w, h) = (u24(head, 12) + 1, u24(head, 15) + 1);
    let (mut v, mut plays) = (vec![], 1);
    for (name, d, at) in riff(b, 12) {
        if name == b"ANIM" {
            plays = le16(d, 4)?;
        } else if name == b"ANMF" && d.len() > 24 && v.len() < FRAMES {
            let (x, y, fw, fh) = (u24(d, 0) * 2, u24(d, 3) * 2, u24(d, 6) + 1, u24(d, 9) + 1);
            if x + fw > w || y + fh > h || sane(w, h).is_none() {
                break;
            }
            let clear = !riff(d, 16).find(|p| matches!(p.0, b"ALPH" | b"VP8 " | b"VP8L")).is_some_and(|p| p.0 == b"VP8 ");
            let after = if d[15] & 1 != 0 { After::Clear } else { After::Stay };
            v.push(Step { x: x as u16, y: y as u16, w: fw as u16, h: fh as u16, at: at as u32 + 8, ms: u24(d, 12), clear: 256, after, over: d[15] & 2 == 0 && clear, key: false });
        }
    }
    Some((w, h, v, plays))
}

fn png(b: &[u8]) -> Option<Found> {
    let (w, h) = (be32(b, 16)?, be32(b, 20)?);
    let (mut v, mut plays, mut most) = (vec![], 0, 0);
    let mut k = Kind::new(b)?;
    for (name, d, at) in chunks(b, 33) {
        match name {
            b"acTL" => (most, plays) = ((be32(d, 0)? as usize).min(FRAMES), be32(d, 4)?),
            // What comes before is not for this browser.
            b"IDAT" if most == 0 => return None,
            b"fcTL" => {
                let (fw, fh, x, y) = (be32(d, 4)?, be32(d, 8)?, be32(d, 12)?, be32(d, 16)?);
                let inside = |at: u32, n: u32, all: u32| n > 0 && at.checked_add(n).is_some_and(|e| e <= all);
                if v.len() == most || d.len() < 26 || sane(w, h).is_none() || !inside(x, fw, w) || !inside(y, fh, h) {
                    break;
                }
                let of = |o: usize| (d[o] as u32) << 8 | d[o + 1] as u32;
                let after = [After::Stay, After::Clear, After::Back][d[24].min(2) as usize];
                let ms = of(20) * 1000 / if of(22) == 0 { 100 } else { of(22) };
                v.push(Step { x: x as u16, y: y as u16, w: fw as u16, h: fh as u16, at: at as u32, ms, clear: 256, after, over: d[25] == 1, key: false });
            }
            b"IEND" => break,
            _ => k.part(name, d),
        }
    }
    let clear = !k.opaque();
    v.iter_mut().for_each(|s| s.over &= clear);
    Some((w, h, v, plays))
}

/// Puts the frames together.
pub struct Reel {
    plan: Arc<Plan>,
    bm: Arc<Bitmap>,
    /// The frame that was put there last.
    at: Option<usize>,
    /// What was in its place, if that has to come back.
    under: Vec<u32>,
    /// The same picture in other sizes.
    small: Vec<Arc<Bitmap>>,
    /// Those that the page shows now and gives back next time, so that nothing new is needed.
    old: Vec<Arc<Bitmap>>,
}
/// Makes a picture one that can be changed. Those who show it keep it.
fn own<'a>(b: &'a mut Arc<Bitmap>, old: &mut Vec<Arc<Bitmap>>) -> &'a mut Bitmap {
    if Arc::get_mut(b).is_none() {
        let mut new = match old.iter_mut().position(|o| (o.w, o.h) == (b.w, b.h) && Arc::get_mut(o).is_some()) {
            Some(i) => old.swap_remove(i),
            None => Arc::new(Bitmap::new(b.w, b.h)),
        };
        let to = Arc::get_mut(&mut new).unwrap();
        to.px.copy_from_slice(&b.px);
        to.solid = b.solid;
        old.push(std::mem::replace(b, new));
    }
    Arc::get_mut(b).unwrap()
}
impl Reel {
    pub fn new(plan: &Arc<Plan>) -> Reel {
        Reel { plan: plan.clone(), bm: Arc::default(), at: None, under: vec![], small: vec![], old: vec![] }
    }
    fn first(&self, goal: usize) -> usize {
        let key = self.plan.key(goal);
        self.at.map(|a| a + 1).filter(|a| (key..=goal + 1).contains(a)).unwrap_or(key)
    }
    /// How many pixels have to be read to get to a frame.
    pub fn work(&self, goal: usize) -> usize {
        let a = self.first(goal);
        if a > goal { 0 } else { self.plan.work(a, goal) }
    }
    /// Goes to a frame and gives it in these sizes.
    pub fn show(&mut self, goal: usize, sizes: &[(i32, i32)]) -> Vec<Arc<Bitmap>> {
        let mut part = IRect::default();
        for i in self.first(goal)..=goal {
            part = part.or(&self.step(i));
        }
        let all = (self.bm.w, self.bm.h);
        let old = std::mem::take(&mut self.small);
        let v: Vec<_> = sizes.iter().map(|&(w, h)| {
            if (w, h) == all {
                return self.bm.clone();
            }
            let Some(mut b) = old.iter().find(|b| (b.w, b.h) == (w, h)).cloned() else { return Arc::new(image::resize(&self.bm, w, h)) };
            if !part.is_empty() {
                let b = own(&mut b, &mut self.old);
                b.solid = self.bm.solid;
                image::resize_part(&self.bm, b, &part);
            }
            b
        }).collect();
        self.small = v.iter().filter(|b| (b.w, b.h) != all).cloned().collect();
        self.old.retain(|o| Arc::strong_count(o) > 1);
        v
    }
    /// Adds the next frame. Returns where something may have changed.
    fn step(&mut self, i: usize) -> IRect {
        let (p, s) = (self.plan.clone(), self.plan.steps[i]);
        let all = IRect { x0: 0, y0: 0, x1: p.w, y1: p.h };
        let r = s.rect().and(&all).or_empty();
        let mut part = r;
        if s.key {
            part = all;
            if self.at.is_some() {
                let b = own(&mut self.bm, &mut self.old);
                b.px.fill(0);
                b.solid = false;
            } else {
                self.bm = Arc::new(Bitmap::new(p.w, p.h));
            }
        }
        let bm = own(&mut self.bm, &mut self.old);
        let line = |r: &IRect, y: i32| (y * p.w + r.x0) as usize..(y * p.w + r.x1) as usize;
        if let Some(last) = self.at.filter(|_| !s.key).map(|a| p.steps[a]) {
            let r = last.rect().and(&all).or_empty();
            match last.after {
                After::Stay => {}
                After::Clear => {
                    (r.y0..r.y1).for_each(|y| bm.px[line(&r, y)].fill(0));
                    bm.solid &= r.is_empty();
                }
                After::Back => {
                    let mut rows = self.under.chunks_exact(r.w().max(1) as usize);
                    (r.y0..r.y1).for_each(|y| if let Some(k) = rows.next() { bm.px[line(&r, y)].copy_from_slice(k) });
                }
            }
            if last.after != After::Stay {
                part = part.or(&r);
            }
        }
        self.under = vec![];
        let solid = bm.solid;
        if s.after == After::Back {
            (r.y0..r.y1).for_each(|y| self.under.extend_from_slice(&bm.px[line(&r, y)]));
        }
        // Of a broken frame, what is there.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.draw(&s, bm)));
        if s.after == After::Back {
            // It must not count as covered once this is gone again.
            bm.solid &= solid;
        }
        self.at = Some(i);
        part
    }
    pub fn bytes(&self) -> usize {
        self.under.len() * 4
    }
    /// What it holds on to, which others may show as well.
    pub fn pictures(&self) -> impl Iterator<Item = &Arc<Bitmap>> {
        std::iter::once(&self.bm).chain(&self.small).chain(&self.old)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// Offset and size, pixels, what happens afterwards, hundredths of a second. Colours: 0 is transparent, then red, green, blue.
    type Frame<'a> = ((u8, u8, u8, u8), &'a [u8], u8, u8);
    pub fn make_gif(w: u8, h: u8, plays: Option<u8>, frames: &[Frame]) -> Arc<Vec<u8>> {
        let mut v = [b"GIF89a".as_slice(), &[w, 0, h, 0, 0x81, 0, 0, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]].concat();
        if let Some(n) = plays {
            v.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01");
            v.extend([n, 0, 0]);
        }
        for ((x, y, w, h), px, after, cs) in frames {
            v.extend([0x21, 0xf9, 4, after << 2 | 1, *cs, 0, 0, 0, 0x2c, *x, 0, *y, 0, *w, 0, *h, 0, 0, 2]);
            // Codes of three bits, as nothing gets into the table between two clear ones.
            let (mut data, mut acc, mut n) = (vec![], 0u32, 0);
            for c in px.iter().flat_map(|p| [4, *p as u32]).chain([5]) {
                acc |= c << n;
                n += 3;
                while n >= 8 {
                    data.push(acc as u8);
                    (acc, n) = (acc >> 8, n - 8);
                }
            }
            data.push(acc as u8);
            v.push(data.len() as u8);
            v.extend(data);
            v.push(0);
        }
        v.push(0x3b);
        Arc::new(v)
    }
    fn letters(b: &Bitmap) -> String {
        b.px.iter().map(|p| match p { 0 => '.', 0xffff_0000 => 'r', 0xff00_ff00 => 'g', 0xff00_00ff => 'b', _ => '?' }).collect()
    }
    fn all(p: &Arc<Plan>) -> Vec<String> {
        let size = [(p.w, p.h)];
        let mut r = Reel::new(p);
        let v: Vec<String> = (0..p.len()).map(|i| letters(&r.show(i, &size)[0])).collect();
        // Every frame comes out the same if nothing was there before.
        assert!((0..p.len()).all(|i| letters(&Reel::new(p).show(i, &size)[0]) == v[i]));
        v
    }
    #[test]
    fn frames_of_a_gif() {
        let whole = (0, 0, 3, 1);
        let g = make_gif(3, 1, Some(2), &[(whole, &[1, 1, 1], 1, 0), ((1, 0, 1, 1), &[2], 3, 1), ((0, 0, 2, 1), &[3, 0], 2, 5), ((2, 0, 1, 1), &[3], 0, 20), (whole, &[0, 2, 0], 0, 20)]);
        let p = Arc::new(Plan::new(&g).unwrap());
        assert_eq!(all(&p), ["rrr", "rgr", "brr", "..b", ".gb"]);
        assert_eq!((p.plays, p.total), (3, 100 + 100 + 50 + 200 + 200));
        assert_eq!((0..5).map(|i| p.key(i)).collect::<Vec<_>>(), [0; 5]);
        assert_eq!(first_of_gif(&g).map(|b| letters(&b)).unwrap(), "rrr");
        // Once if nothing is said, and forever.
        let two = |n| Plan::new(&make_gif(1, 1, n, &[((0, 0, 1, 1), &[1], 2, 9), ((0, 0, 1, 1), &[2], 2, 9)])).unwrap();
        assert_eq!([two(None).plays, two(Some(0)).plays, two(None).key(1) as u32], [1, 0, 1]);
        assert!(Plan::new(&make_gif(1, 1, None, &[((0, 0, 1, 1), &[1], 2, 9)])).is_none());
        // The first frame gets the room it needs.
        assert_eq!(image::dimensions(&make_gif(1, 1, None, &[((1, 0, 2, 2), &[1; 4], 0, 0)])), Some((3, 2)));
        for n in 0..g.len() {
            if let Some(p) = Plan::new(&Arc::new(g[..n].to_vec())) {
                assert!(all(&Arc::new(p)).len() < 6);
            }
        }
    }
    #[test]
    fn frames_of_a_png() {
        let part = |name: &[u8], d: &[u8]| [&(d.len() as u32).to_be_bytes(), name, d, &[0; 4]].concat();
        let px = |v: &[u32]| miniz_oxide::deflate::compress_to_vec_zlib(&[&[0], &*v.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect::<Vec<u8>>()].concat(), 1);
        let turn = |x: u8, w: u8, after: u8, over: u8| part(b"fcTL", &[0, 0, 0, 0, 0, 0, 0, w, 0, 0, 0, 1, 0, 0, 0, x, 0, 0, 0, 0, 0, 1, 0, 0, after, over]);
        let (r, g, b) = (0xffff_0000, 0xff00_ff00, 0xff00_00ff);
        let more = |v: &[u32]| part(b"fdAT", &[&[0; 4], &px(v)[..]].concat());
        let v = Arc::new([
            b"\x89PNG\r\n\x1a\n".to_vec(), part(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]), part(b"acTL", &[0, 0, 0, 4, 0, 0, 0, 0]),
            turn(0, 2, 0, 0), part(b"IDAT", &px(&[r, r])), turn(1, 1, 2, 0), more(&[0]), turn(0, 2, 1, 1), more(&[0, g]), turn(1, 1, 0, 1), more(&[b]), part(b"IEND", &[]),
        ].concat());
        let p = Arc::new(Plan::new(&v).unwrap());
        assert_eq!(all(&p), ["rr", "r.", "rg", ".b"]);
        assert_eq!((p.plays, p.time(0)), (0, Duration::from_millis(100)));
        assert_eq!((0..4).map(|i| p.key(i)).collect::<Vec<_>>(), [0, 0, 0, 3]);
        assert!((0..v.len()).filter_map(|n| Plan::new(&Arc::new(v[..n].to_vec()))).all(|p| all(&Arc::new(p)).len() < 5));
    }
    /// Only what a frame has changed is resized again, which must not be seen.
    #[test]
    fn smaller_frames() {
        let px: Vec<u8> = (0..30 * 20).map(|i| (i * i % 7 % 3) as u8 + 1).collect();
        let g = make_gif_of(30, 20, &px, &[(5, 4), (22, 11), (0, 0), (17, 3)]);
        let p = Arc::new(Plan::new(&g).unwrap());
        let mut r = Reel::new(&p);
        for i in 0..p.len() {
            for (a, b) in r.show(i, &[(13, 9), (30, 20), (45, 31)]).iter().zip(Reel::new(&p).show(i, &[(13, 9), (30, 20), (45, 31)])) {
                assert!(a.px == b.px && a.solid == b.solid, "frame {i} at {}x{}", a.w, a.h);
            }
        }
    }
    fn make_gif_of(w: u8, h: u8, px: &[u8], at: &[(u8, u8)]) -> Arc<Vec<u8>> {
        // A piece holds 255 bytes, so rows come one by one.
        let rows: Vec<Frame> = px.chunks(w as usize).enumerate().map(|(y, r)| ((0, y as u8, w, 1), r, 0, 1)).collect();
        let spots = at.iter().map(|&(x, y)| ((x, y, 7, 5), &px[3..38], 0, 1));
        make_gif(w, h, None, &rows.into_iter().chain(spots).collect::<Vec<_>>())
    }
}
