//! How sound and pictures are put into packets: G.711 (RFC 3551), VP8 (RFC 7741), VP9 (RFC 9628) and AV1 (the
//! specification of the Alliance for Open Media).

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Opus,
    Ulaw,
    Alaw,
    Vp8,
    Vp9,
    Av1,
}
impl Kind {
    pub fn named(s: &str) -> Option<Kind> {
        Some(match s.to_ascii_lowercase().as_str() {
            "opus" => Kind::Opus,
            "pcmu" => Kind::Ulaw,
            "pcma" => Kind::Alaw,
            "vp8" => Kind::Vp8,
            "vp9" => Kind::Vp9,
            "av1" => Kind::Av1,
            _ => return None,
        })
    }
    pub fn video(self) -> bool {
        matches!(self, Kind::Vp8 | Kind::Vp9 | Kind::Av1)
    }
    /// So many steps of a time stamp are a second.
    pub fn clock(self) -> u32 {
        match self {
            Kind::Opus => 48_000,
            Kind::Ulaw | Kind::Alaw => 8000,
            _ => 90_000,
        }
    }
}

// ---------------------------------------------------------------- sound

pub fn from_ulaw(b: u8) -> f32 {
    let b = !b;
    let v = (((b & 15) as i32) << 3 | 0x84) << (b >> 4 & 7);
    let v = v - 0x84;
    (if b & 128 != 0 { -v } else { v }) as f32 / 32768.
}
pub fn to_ulaw(v: f32) -> u8 {
    let v = (v * 32768.).clamp(-32635., 32635.) as i32;
    let m = v.abs() + 0x84;
    let e = (31 - (m as u32).leading_zeros()).saturating_sub(7).min(7);
    !(((v < 0) as u8) << 7 | (e as u8) << 4 | (m >> (e + 3) & 15) as u8)
}
pub fn from_alaw(b: u8) -> f32 {
    let b = b ^ 0x55;
    let (e, m) = (b >> 4 & 7, ((b & 15) as i32) << 4 | 8);
    let v = if e == 0 { m } else { (m | 0x100) << (e - 1) };
    (if b & 128 != 0 { v } else { -v }) as f32 / 32768.
}
pub fn to_alaw(v: f32) -> u8 {
    let v = (v * 32768.).clamp(-32768., 32767.) as i32;
    let (sign, m) = if v >= 0 { (0x80, v) } else { (0, -v - 1) };
    let m = m.min(32767) >> 4;
    let e = (32 - (m as u32).leading_zeros()).saturating_sub(4).min(7);
    let low = if e < 2 { m & 15 } else { m >> (e - 1) & 15 };
    (sign | (e as u8) << 4 | low as u8) ^ 0x55
}

/// Makes 8000 samples a second out of others.
pub struct Down {
    hz: u32,
    /// What comes next, in input samples times 8000, counted from the start of `buf`.
    at: u64,
    buf: Vec<f32>,
    /// How far to each side a sample reaches, and the weights for each place between two samples.
    reach: usize,
    step: u64,
    taps: Vec<Vec<f32>>,
}
pub const OUT: u32 = 8000;
impl Down {
    pub fn new(hz: u32) -> Down {
        let hz = hz.clamp(1000, 384_000);
        let gcd = (1..).scan((hz, OUT), |s, _| {
            *s = (s.1, s.0 % s.1.max(1));
            Some(*s)
        }).find(|s| s.1 == 0).unwrap().0;
        // Nothing above what the result can hold may stay, or it would come back as something else.
        let cut = 0.45 * (OUT as f64 / hz as f64).min(1.);
        let reach = (6. / cut).ceil() as usize;
        let one = |phase: u32| {
            let off = (phase * gcd) as f64 / OUT as f64;
            let l: Vec<f64> = (0..2 * reach).map(|i| {
                let x = i as f64 - reach as f64 + 1. - off;
                let t = std::f64::consts::PI * x;
                let sinc = if x.abs() < 1e-9 { 2. * cut } else { (2. * cut * t).sin() / t };
                sinc * (0.5 + 0.5 * (t / reach as f64).cos()).max(0.)
            }).collect();
            let sum: f64 = l.iter().sum();
            l.iter().map(|v| (v / sum) as f32).collect()
        };
        Down { hz, at: reach as u64 * OUT as u64, buf: vec![0.; reach], reach, step: gcd as u64, taps: (0..OUT / gcd).map(one).collect() }
    }
    pub fn of(&self, hz: u32) -> bool {
        self.hz == hz.clamp(1000, 384_000)
    }
    pub fn run(&mut self, l: &[[f32; 2]], out: &mut impl Extend<f32>) {
        self.buf.extend(l.iter().map(|s| (s[0] + s[1]) * 0.5));
        loop {
            let i = (self.at / OUT as u64) as usize;
            if i + self.reach >= self.buf.len() {
                break;
            }
            let t = &self.taps[(self.at % OUT as u64 / self.step) as usize];
            let x = &self.buf[i + 1 - self.reach..];
            out.extend([t.iter().zip(x).map(|(a, b)| a * b).sum::<f32>()]);
            self.at += self.hz as u64;
        }
        let done = ((self.at / OUT as u64) as usize + 1).saturating_sub(self.reach).min(self.buf.len());
        self.buf.drain(..done);
        self.at -= done as u64 * OUT as u64;
    }
}

// ---------------------------------------------------------------- pictures

/// What a packet has of a picture.
struct Bit<'a> {
    /// It is the first one of a picture, which may be one that needs none before it.
    first: bool,
    key: bool,
    data: &'a [u8],
}
fn vp8(p: &[u8]) -> Option<Bit<'_>> {
    let mut r = p.iter();
    let a = *r.next()?;
    if a & 0x80 != 0 {
        let x = *r.next()?;
        if x & 0x80 != 0 && r.next()? & 0x80 != 0 {
            r.next()?;
        }
        for has in [x & 0x40 != 0, x & 0x30 != 0] {
            if has {
                r.next()?;
            }
        }
    }
    let data = r.as_slice();
    let first = a & 0x10 != 0 && a & 7 == 0;
    Some(Bit { first, key: first && data.first()? & 1 == 0, data })
}
fn vp9(p: &[u8]) -> Option<Bit<'_>> {
    let mut r = p.iter();
    let a = *r.next()?;
    let has = |m: u8| a & m != 0;
    if has(0x80) && r.next()? & 0x80 != 0 {
        r.next()?;
    }
    let mut layer = 0;
    if has(0x20) {
        layer = r.next()? >> 1 & 7;
        if !has(0x10) {
            r.next()?;
        }
    }
    if has(0x10) && has(0x40) {
        for _ in 0..3 {
            if r.next()? & 1 == 0 {
                break;
            }
        }
    }
    if has(0x02) {
        let s = *r.next()?;
        if s & 0x10 != 0 {
            r.nth((s >> 5) as usize * 4 + 3)?;
        }
        if s & 8 != 0 {
            for _ in 0..*r.next()? {
                match r.next()? >> 2 & 3 {
                    0 => {}
                    n => _ = r.nth(n as usize - 1)?,
                }
            }
        }
    }
    let first = has(8) && layer == 0;
    // Finer layers cannot be told apart by the decoder, so only the lowest is seen.
    Some(Bit { first, key: first && !has(0x40), data: if layer == 0 { r.as_slice() } else { &[] } })
}
fn av1(p: &[u8]) -> Option<Bit<'_>> {
    let a = *p.first()?;
    Some(Bit { first: a & 0x80 == 0, key: a & 0x88 == 8, data: p })
}
fn bit(k: Kind, p: &[u8]) -> Option<Bit<'_>> {
    match k {
        Kind::Vp8 => vp8(p),
        Kind::Vp9 => vp9(p),
        _ => av1(p),
    }
}
/// Whether a picture begins with this packet, and whether that needs none before it.
pub fn begins(k: Kind, p: &[u8]) -> (bool, bool) {
    bit(k, p).map_or((false, false), |b| (b.first, b.key))
}

/// The size of a picture that needs none before it, as some decoders have to know it before they begin.
pub fn size(k: Kind, d: &[u8]) -> Option<(u32, u32)> {
    let mut at = 0;
    let mut n = |d: &[u8], n: usize| {
        let r = (at..at + n).try_fold(0u32, |a, i| Some(a << 1 | (d.get(i / 8)? >> (7 - i % 8) & 1) as u32));
        at += n;
        r
    };
    match k {
        Kind::Vp8 => {
            let [_, _, _, 0x9d, 1, 0x2a, a, b, c, e, ..] = *d else { return None };
            Some((u16::from_le_bytes([a, b]) as u32 & 0x3fff, u16::from_le_bytes([c, e]) as u32 & 0x3fff))
        }
        Kind::Vp9 => {
            n(d, 2).filter(|m| *m == 2)?;
            let profile = n(d, 1)? | n(d, 1)? << 1;
            n(d, if profile == 3 { 1 } else { 0 })?;
            // Whether it is only shown again, and whether it needs others; whether it is shown, and may be damaged.
            n(d, 2).filter(|b| *b == 0)?;
            n(d, 2)?;
            n(d, 24).filter(|s| *s == 0x49_8342)?;
            n(d, (profile >= 2) as usize)?;
            let rgb = n(d, 3)? == 7;
            n(d, !rgb as usize + if profile & 1 == 0 { 0 } else if rgb { 1 } else { 3 })?;
            Some((n(d, 16)? + 1, n(d, 16)? + 1))
        }
        Kind::Av1 => {
            // The parts have their lengths by now. The first one that is there says what all of it is like.
            let mut l = d;
            let head = loop {
                let h = *l.split_off_first()?;
                l.split_off(..(h >> 2 & 1) as usize)?;
                let len = leb(&mut l)?;
                let part = l.split_off(..len)?;
                if h >> 3 & 15 == 1 {
                    break part;
                }
            };
            let d = head;
            n(d, 4)?;
            if n(d, 1)? == 1 {
                n(d, 5)?;
            } else {
                let mut model = None;
                if n(d, 1)? == 1 {
                    n(d, 64)?;
                    if n(d, 1)? == 1 {
                        let mut zeros = 0;
                        while n(d, 1)? == 0 {
                            zeros += 1;
                        }
                        n(d, zeros)?;
                    }
                    if n(d, 1)? == 1 {
                        model = Some(n(d, 5)? as usize + 1);
                        n(d, 42)?;
                    }
                }
                let late = n(d, 1)?;
                for _ in 0..n(d, 5)? + 1 {
                    n(d, 12)?;
                    if n(d, 5)? > 7 {
                        n(d, 1)?;
                    }
                    if let Some(m) = model {
                        if n(d, 1)? == 1 {
                            n(d, 2 * m + 1)?;
                        }
                    }
                    if late == 1 && n(d, 1)? == 1 {
                        n(d, 4)?;
                    }
                }
            }
            let (w, h) = (n(d, 4)? as usize + 1, n(d, 4)? as usize + 1);
            Some((n(d, w)? + 1, n(d, h)? + 1))
        }
        _ => None,
    }
}

/// Reads a number of which each byte has 7 bits.
fn leb(p: &mut &[u8]) -> Option<usize> {
    let mut v = 0;
    for i in 0..4 {
        let b = *p.split_off_first()?;
        v |= ((b & 127) as usize) << (7 * i);
        if b & 128 == 0 {
            return Some(v);
        }
    }
    None
}
fn put_leb(mut v: usize, o: &mut Vec<u8>) {
    while v > 127 {
        o.push(v as u8 | 128);
        v >>= 7;
    }
    o.push(v as u8);
}
/// Puts a picture together from all of its packets.
pub fn whole(k: Kind, l: &[&[u8]]) -> Option<(bool, Vec<u8>)> {
    let head = bit(k, l.first()?).filter(|b| b.first)?;
    let mut o = Vec::with_capacity(l.iter().map(|p| p.len()).sum::<usize>() + 16);
    if k != Kind::Av1 {
        for p in l {
            o.extend(bit(k, p)?.data);
        }
        return (!o.is_empty()).then_some((head.key, o));
    }
    // Its parts do not say how long they are, as the decoder wants to know.
    let mut parts: Vec<Vec<u8>> = vec![];
    let mut open = false;
    for p in l {
        let (&a, mut p) = p.split_first()?;
        let n = (a >> 4 & 3) as usize;
        if (a & 0x80 != 0) != open {
            return None;
        }
        let mut i = 0;
        while !p.is_empty() {
            i += 1;
            let len = if i == n { p.len() } else { leb(&mut p)? };
            let part = p.split_off(..len)?;
            if std::mem::take(&mut open) {
                parts.last_mut()?.extend(part);
            } else if parts.len() < 4096 {
                parts.push(part.to_vec());
            } else {
                return None;
            }
        }
        open = a & 0x40 != 0;
    }
    if open {
        return None;
    }
    // A mark for the start of a picture is not sent.
    o.extend([0x12, 0]);
    for p in parts {
        let Some(&h) = p.first() else { continue };
        if matches!(h >> 3 & 15, 2 | 8) {
            continue;
        }
        if h & 2 != 0 {
            o.extend(p);
            continue;
        }
        let n = 1 + (h >> 2 & 1) as usize;
        let rest = p.get(n..)?;
        o.push(h | 2);
        o.extend(&p[1..n]);
        put_leb(rest.len(), &mut o);
        o.extend(rest);
    }
    (o.len() > 2).then_some((head.key, o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_there_and_back() {
        for i in -100..=100 {
            let v = i as f32 / 100.;
            for (to, from) in [(to_ulaw as fn(f32) -> u8, from_ulaw as fn(u8) -> f32), (to_alaw, from_alaw)] {
                assert!((from(to(v)) - v).abs() < 0.004 + v.abs() * 0.04, "{v} {}", from(to(v)));
            }
        }
        // The bytes that everybody has for silence and for the loudest.
        assert_eq!((to_ulaw(0.), to_alaw(0.), to_ulaw(1.), to_alaw(1.), to_ulaw(-1.)), (0xff, 0xd5, 0x80, 0xaa, 0));
        for b in 0..=255 {
            assert_eq!(to_alaw(from_alaw(b)), b);
            assert!(to_ulaw(from_ulaw(b)) == b || b == 0x7f);
        }
    }
    /// A tone that fits stays as it is, one that does not is gone.
    #[test]
    fn fewer_samples() {
        for hz in [8000, 16_000, 44_100, 48_000, 96_000] {
            for (tone, want) in [(440., 0.5), (3000., 0.5), (6000., 0.)] {
                if tone * 2. > hz as f32 {
                    continue;
                }
                let l: Vec<[f32; 2]> = (0..hz).map(|i| [0.5 * (i as f32 * tone * std::f32::consts::TAU / hz as f32).sin(); 2]).collect();
                let (mut d, mut o) = (Down::new(hz), vec![]);
                l.chunks(441).for_each(|c| d.run(c, &mut o));
                assert!((7900..=8000).contains(&o.len()), "{hz}: {}", o.len());
                let top = o[1000..7000].iter().fold(0f32, |a, b| a.max(b.abs()));
                assert!(want == 0.5 && (0.42..0.52).contains(&top) || want == 0. && (top < 0.02 || hz == 8000), "{hz} {tone}: {top}");
            }
        }
    }
    #[test]
    fn pictures() {
        // VP8 with a number of two bytes, in two packets.
        let (a, b) = ([0x90, 0x80, 0x81, 2, 0, 1, 2], [0x80, 0x80, 0x81, 2, 3, 4]);
        assert_eq!((begins(Kind::Vp8, &a), begins(Kind::Vp8, &b)), ((true, true), (false, false)));
        assert_eq!(whole(Kind::Vp8, &[&a, &b]), Some((true, vec![0, 1, 2, 3, 4])));
        assert_eq!(whole(Kind::Vp8, &[&b]), None);
        assert_eq!(whole(Kind::Vp8, &[&[0x10, 1, 9]]), Some((false, vec![1, 9])));
        // VP9: a key picture with its sizes, then one that builds upon others; a finer layer is left out.
        let k = [0x8a | 0x20, 5, 0, 7, 0x18, 1, 0, 1, 0, 1, 0x04, 9, 0xaa, 0xbb];
        assert_eq!((begins(Kind::Vp9, &k), whole(Kind::Vp9, &[&k])), ((true, true), Some((true, vec![0xaa, 0xbb]))));
        assert_eq!(whole(Kind::Vp9, &[&[0xc8 | 0x10, 6, 3, 2, 1], &[0x84 | 0x20, 6, 2, 0, 9]]), Some((false, vec![1])));
        // AV1: a part that goes on in the next packet, and its length put in.
        let (a, b) = ([0x50 | 8, 0x0a << 0, 1, 2], [0x90, 3]);
        assert_eq!(whole(Kind::Av1, &[&a, &b]), Some((true, vec![0x12, 0, 0x0a, 1, 2, 3])));
        let two = [0x20, 2, 0x08, 7, 0x30, 8, 9];
        assert_eq!(whole(Kind::Av1, &[&two]), Some((false, vec![0x12, 0, 0x0a, 1, 7, 0x32, 2, 8, 9])));
        assert_eq!(whole(Kind::Av1, &[&a]), None);
        assert_eq!(whole(Kind::Av1, &[&b]), None);
    }
    /// The beginnings of pictures that libaom and libvpx have made.
    #[test]
    fn sizes() {
        assert_eq!(size(Kind::Vp8, &[0x10, 2, 0, 0x9d, 1, 0x2a, 0x80, 2, 0xe0, 1, 0]), Some((640, 480)));
        let one = [0x12, 0, 0x0a, 0x0a, 0, 0, 0, 0x24, 0xc4, 0xff, 0xdf, 0, 0x68, 2, 0x32, 1, 0];
        assert_eq!(size(Kind::Av1, &one), Some((640, 480)));
        let nine = [0x82, 0x49, 0x83, 0x42, 0x40, 0x27, 0xf0, 0x1d, 0xf6, 0];
        assert_eq!(size(Kind::Vp9, &nine), Some((640, 480)));
        assert_eq!((size(Kind::Vp9, &[0x86, 1, 2, 3, 4]), size(Kind::Av1, &one[..9]), size(Kind::Vp8, &one)), (None, None, None));
    }
    /// Whatever comes, it only leads to nothing.
    #[test]
    fn nonsense() {
        let mut x = 1u32;
        for _ in 0..20_000 {
            let l: Vec<Vec<u8>> = (0..3).map(|_| (0..{ x = x.wrapping_mul(1664525).wrapping_add(1013904223); x >> 27 }).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 24) as u8 }).collect()).collect();
            let r: Vec<&[u8]> = l.iter().map(|p| &p[..]).collect();
            for k in [Kind::Vp8, Kind::Vp9, Kind::Av1] {
                _ = (whole(k, &r), begins(k, r[0]), size(k, r[0]));
            }
        }
    }
}
