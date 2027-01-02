//! WebM, read as it arrives.
use super::*;

const MAX_PART: u64 = 32 << 20;
const DAMAGED: &str = "The data is damaged.";

const HEADER: u64 = 0x1a45_dfa3;
const SEGMENT: u64 = 0x1853_8067;
const SEEK_HEAD: u64 = 0x114d_9b74;
const INFO: u64 = 0x1549_a966;
const TRACKS: u64 = 0x1654_ae6b;
const CUES: u64 = 0x1c53_bb6b;
const CLUSTER: u64 = 0x1f43_b675;

/// The number that starts every element: its first byte tells how many follow.
fn id(r: &mut Bytes) -> Option<u64> {
    let n = r.0.first()?.leading_zeros() as usize;
    if n > 3 { None } else { r.num(n + 1) }
}
/// A length; `u64::MAX` if it is not known.
fn size(r: &mut Bytes) -> Option<u64> {
    let n = r.0.first()?.leading_zeros() as usize;
    if n > 7 {
        return None;
    }
    let max = (1u64 << (7 * (n + 1))) - 1;
    let v = r.num(n + 1)? & max;
    Some(if v == max { u64::MAX } else { v })
}
/// The elements in `b`.
fn parts(b: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut r = Bytes(b);
    std::iter::from_fn(move || {
        let i = id(&mut r)?;
        let n = size(&mut r)?.min(r.0.len() as u64) as usize;
        Some((i, r.take(n)?))
    })
}
fn uint(b: &[u8]) -> u64 {
    Bytes(b).num(b.len().min(8)).unwrap_or(0)
}
fn float(b: &[u8]) -> f64 {
    match b.len() {
        4 => f32::from_bits(uint(b) as u32) as f64,
        8 => f64::from_bits(uint(b)),
        _ => 0.,
    }
}

struct Entry {
    track: Arc<Track>,
    /// Usual length of a frame, if the file says so.
    each: Us,
    /// What decoders throw away at the start.
    delay: Us,
    /// Its pictures come with others that say how much of them is seen.
    veiled: bool,
    /// The last frame; how long it lasts shows once the next one is there.
    held: Option<Packet>,
    last: Us,
}

#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    base: u64,
    at: u64,
    /// Nanoseconds per unit.
    unit: u64,
    dur: Option<f64>,
    tracks: Vec<Entry>,
    /// Start of the cluster, and where it ends if that is known.
    time: i64,
    end: Option<u64>,
    /// Where the segment's contents start, which all positions count from.
    pub origin: u64,
    /// Times and positions to go on from, and where a list of them is.
    pub cues: Vec<(Us, u64)>,
    pub cues_at: Option<u64>,
}

impl Parser {
    pub fn restart(&mut self, at: u64) {
        self.buf = vec![];
        self.end = None;
        self.tracks.iter_mut().for_each(|t| t.held = None);
        (self.base, self.at) = (at, at);
    }
    pub fn started(&self) -> bool {
        !self.tracks.is_empty()
    }
    /// Bytes it has not been able to use yet.
    pub fn waiting(&self) -> usize {
        self.buf.len()
    }

    pub fn push(&mut self, b: &[u8], out: &mut Vec<Found>) -> Result<(), String> {
        self.buf.extend_from_slice(b);
        loop {
            if self.end.is_some_and(|e| self.at >= e) {
                self.finish(out);
                self.end = None;
            }
            let Some(i) = self.at.checked_sub(self.base).filter(|i| *i < self.buf.len() as u64) else { break };
            let all = std::mem::take(&mut self.buf);
            let r = self.element(&all[i as usize..], out);
            self.buf = all;
            match r? {
                Some(n) => self.at = self.at.checked_add(n).ok_or(DAMAGED)?,
                None => break,
            }
        }
        let n = self.at.saturating_sub(self.base).min(self.buf.len() as u64);
        self.buf.drain(..n as usize);
        self.base += n;
        if self.buf.is_empty() {
            self.buf = vec![];
        }
        Ok(())
    }

    /// Deals with what starts here and returns how far to go on. `None` if more has to come first.
    fn element(&mut self, b: &[u8], out: &mut Vec<Found>) -> Result<Option<u64>, String> {
        let mut r = Bytes(b);
        if b[0].leading_zeros() > 3 {
            return Err(DAMAGED.into());
        }
        let (Some(i), Some(_)) = (id(&mut r), r.0.first()) else { return Ok(None) };
        if r.0[0] == 0 {
            return Err(DAMAGED.into());
        }
        let Some(n) = size(&mut r) else { return Ok(None) };
        let head = (b.len() - r.0.len()) as u64;
        match i {
            SEGMENT => {
                self.origin = self.at + head;
                return Ok(Some(head));
            }
            CLUSTER => {
                self.finish(out);
                self.end = (n != u64::MAX).then(|| (self.at + head).saturating_add(n));
                return Ok(Some(head));
            }
            _ => {}
        }
        if n == u64::MAX {
            return Err(DAMAGED.into());
        }
        let known = matches!(i, HEADER | SEEK_HEAD | INFO | TRACKS | CUES | 0xe7 | 0xa3 | 0xa0);
        if known {
            if n > MAX_PART {
                return Err(DAMAGED.into());
            }
            let Some(b) = r.take(n as usize) else { return Ok(None) };
            match i {
                HEADER => (self.unit, self.dur) = (1_000_000, None),
                INFO => {
                    for (i, b) in parts(b) {
                        match i {
                            0x2a_d7b1 => self.unit = uint(b).clamp(1, SEC as u64 * 1000),
                            0x4489 => self.dur = Some(float(b)).filter(|d| d.is_finite() && *d > 0.),
                            _ => {}
                        }
                    }
                }
                SEEK_HEAD => {
                    for (_, b) in parts(b).filter(|p| p.0 == 0x4dbb) {
                        let get = |k| parts(b).find(|p| p.0 == k).map(|p| uint(p.1));
                        if get(0x53ab) == Some(CUES) {
                            self.cues_at = get(0x53ac).and_then(|p| p.checked_add(self.origin));
                        }
                    }
                }
                TRACKS => self.tracks(b, out)?,
                CUES => {
                    for (_, b) in parts(b).filter(|p| p.0 == 0xbb) {
                        let t = parts(b).find(|p| p.0 == 0xb3).map(|p| uint(p.1));
                        let at = parts(b).find(|p| p.0 == 0xb7).and_then(|p| parts(p.1).find(|p| p.0 == 0xf1)).map(|p| uint(p.1));
                        if let (Some(t), Some(at)) = (t, at.and_then(|a| a.checked_add(self.origin))) {
                            self.cues.push((self.us(t as i64), at));
                        }
                    }
                    self.cues.sort_unstable();
                    self.cues.dedup();
                }
                0xe7 => self.time = uint(b).min(i64::MAX as u64 / 4) as i64,
                0xa3 => self.block(b, None, None, None, out).ok_or(DAMAGED)?,
                _ => {
                    let get = |k| parts(b).find(|p| p.0 == k).map(|p| p.1);
                    if let Some(k) = get(0xa1) {
                        let more = |b| parts(b).filter(|p| p.0 == 0xa6).find(|p| parts(p.1).find(|p| p.0 == 0xee).is_none_or(|p| uint(p.1) == 1));
                        let veil = get(0x75a1).and_then(more).and_then(|p| parts(p.1).find(|p| p.0 == 0xa5)).map(|p| p.1);
                        self.block(k, Some(get(0xfb).is_none()), get(0x9b).map(uint), veil, out).ok_or(DAMAGED)?;
                    }
                }
            }
        }
        Ok(Some(head.checked_add(n).ok_or(DAMAGED)?))
    }

    fn us(&self, t: i64) -> Us {
        (t as i128 * self.unit as i128 / 1000).clamp(-(1 << 60), 1 << 60) as i64
    }

    fn tracks(&mut self, b: &[u8], out: &mut Vec<Found>) -> Result<(), String> {
        self.tracks.clear();
        let mut locked = false;
        for (_, b) in parts(b).filter(|p| p.0 == 0xae) {
            let get = |k| parts(b).find(|p| p.0 == k).map(|p| p.1);
            locked |= get(0x6d80).is_some_and(|e| parts(e).any(|p| p.0 == 0x6240 && parts(p.1).any(|p| p.0 == 0x5035)));
            if locked {
                continue;
            }
            let codec = match get(0x86).unwrap_or(b"") {
                b"V_VP8" => Codec::Vp8,
                b"V_VP9" => Codec::Vp9,
                b"V_AV1" => Codec::Av1,
                b"V_MPEG4/ISO/AVC" => Codec::H264,
                b"A_OPUS" => Codec::Opus,
                b"A_VORBIS" => Codec::Vorbis,
                b"A_AAC" => Codec::Aac,
                _ => continue,
            };
            if self.tracks.iter().any(|t| t.track.codec.video() == codec.video()) {
                continue;
            }
            let of = |a, k, d| get(a).and_then(|b| parts(b).find(|p| p.0 == k)).map_or(d, |p| uint(p.1).min(16384) as u32);
            let size = (of(0xe0, 0xb0, 0), of(0xe0, 0xba, 0));
            // Sizes to show it at, which matter as far as they have another shape.
            let show = (of(0xe0, 0x54b0, size.0), of(0xe0, 0x54ba, size.1));
            let pixel = if of(0xe0, 0x54b2, 0) < 4 && show.0.min(show.1) > 0 { (show.0 * size.1, show.1 * size.0) } else { (1, 1) };
            let rate = get(0xe1).and_then(|b| parts(b).find(|p| p.0 == 0xb5)).map_or(8000., |p| float(p.1));
            let track = Track {
                id: get(0xd7).map_or(0, uint) as u32,
                codec,
                extra: get(0x63a2).unwrap_or(&[]).to_vec(),
                size,
                pixel,
                turn: 0,
                rate: if codec == Codec::Opus { 48000 } else { rate.clamp(1000., 384_000.) as u32 },
                channels: of(0xe1, 0x9f, 1),
            };
            let ns = |k| get(k).map_or(0, |b| (uint(b) / 1000).min(SEC as u64) as i64);
            self.tracks.push(Entry { track: Arc::new(track), each: ns(0x23_e383), delay: ns(0x56aa), veiled: codec.video() && of(0xe0, 0x53c0, 0) == 1, held: None, last: 0 });
        }
        if self.tracks.is_empty() {
            return Err(if locked { "The video is encrypted, which Graviton does not support." } else { "The file has no video or sound in a known format." }.into());
        }
        let dur = self.dur.map(|d| (d * self.unit as f64 / 1000.) as i64);
        out.push(Found::Init(self.tracks.iter().map(|t| t.track.clone()).collect(), dur));
        Ok(())
    }

    fn block(&mut self, b: &[u8], key: Option<bool>, dur: Option<u64>, veil: Option<&[u8]>, out: &mut Vec<Found>) -> Option<()> {
        let mut r = Bytes(b);
        let n = size(&mut r)?;
        let (rel, flags) = (r.u16()? as i16, r.u8()?);
        let at = self.us(self.time + rel as i64);
        let dur = dur.map(|d| self.us(d.min(1 << 40) as i64));
        let Some(t) = self.tracks.iter_mut().find(|t| t.track.id as u64 == n) else { return Some(()) };
        let frames = laced(r, flags >> 1 & 3)?;
        let mut pts = at - t.delay;
        let veil = veil.filter(|_| t.veiled && frames.len() == 1);
        for f in frames {
            let known = if t.track.codec == Codec::Opus { opus_length(f) } else { dur };
            let p = Packet { track: t.track.clone(), pts, dts: pts, dur: 0, key: key.unwrap_or(flags & 0x80 != 0) || !t.track.codec.video(), data: f.into(), veil: veil.map(|v| v.into()) };
            if let Some(h) = t.held.take() {
                let d = p.pts - h.pts;
                t.last = if d > 0 && d < 10 * SEC { d } else { t.last };
                out.push(Found::Packet(Packet { dur: t.last.max(1), ..h }));
            }
            match known {
                Some(d) => {
                    out.push(Found::Packet(Packet { dur: d, ..p }));
                    pts += d;
                }
                None => {
                    pts += t.each;
                    t.held = Some(p);
                }
            }
        }
        Some(())
    }

    /// No frame follows for now: gives away the last ones.
    pub fn finish(&mut self, out: &mut Vec<Found>) {
        for t in &mut self.tracks {
            if let Some(h) = t.held.take() {
                let d = [t.each, t.last, 33_333].into_iter().find(|d| *d > 0).unwrap();
                out.push(Found::Packet(Packet { dur: d, ..h }));
            }
        }
    }
}

/// Several small frames can share a block.
fn laced(mut r: Bytes<'_>, how: u8) -> Option<Vec<&[u8]>> {
    if how == 0 {
        return Some(vec![r.0]);
    }
    let n = r.u8()? as usize + 1;
    let mut l: Vec<usize> = vec![];
    match how {
        1 => {
            for _ in 1..n {
                let mut v = 0;
                loop {
                    let b = r.u8()?;
                    v += b as usize;
                    if b < 255 {
                        break;
                    }
                }
                l.push(v);
            }
        }
        2 => l = vec![r.0.len() / n; n - 1],
        _ => {
            for i in 1..n {
                let k = r.0.first()?.leading_zeros() as usize;
                let v = size(&mut r)?;
                l.push(if i == 1 { v as usize } else { (l[i - 2] as i64).checked_add(v as i64 - ((1i64 << (7 * k + 6)) - 1))?.try_into().ok()? });
            }
        }
    }
    let mut v: Vec<&[u8]> = vec![];
    for n in l {
        v.push(r.take(n)?);
    }
    v.push(r.0);
    Some(v)
}

/// How long an Opus packet lasts, which its first byte tells.
pub fn opus_length(b: &[u8]) -> Option<Us> {
    let t = *b.first()?;
    let each = match t >> 3 {
        c @ 0..=11 => [10_000, 20_000, 40_000, 60_000][c as usize & 3],
        c @ 12..=15 => [10_000, 20_000][c as usize & 1],
        c => [2_500, 5_000, 10_000, 20_000][c as usize & 3],
    };
    let n = match t & 3 {
        0 => 1,
        3 => (*b.get(1)? & 63) as i64,
        _ => 2,
    };
    Some((each * n).clamp(2_500, 120_000))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(id: u64, parts: &[&[u8]]) -> Vec<u8> {
        let b = parts.concat();
        let i = id.to_be_bytes();
        [&i[id.leading_zeros() as usize / 8..], &[0x40 | (b.len() >> 8) as u8, b.len() as u8], &b].concat()
    }
    fn file() -> Vec<u8> {
        let track = |n: u8, codec: &[u8], more: Vec<u8>| el(0xae, &[&el(0xd7, &[&[n]]), &el(0x86, &[codec]), &more]);
        let v = track(1, b"V_VP9", el(0xe0, &[&el(0xb0, &[&[5, 0]]), &el(0xba, &[&[2, 208]]), &el(0x53c0, &[&[1]])]));
        let a = track(2, b"A_OPUS", el(0xe1, &[&el(0x9f, &[&[2]])]));
        let info = el(INFO, &[&el(0x2a_d7b1, &[&[15, 66, 64]]), &el(0x4489, &[&5000f32.to_be_bytes()])]);
        let block = |n: u8, t: u8, f: u8, d: &[u8]| el(0xa3, &[&[0x80 | n, 0, t, f], d]);
        let cues = el(CUES, &[&el(0xbb, &[&el(0xb3, &[&[1, 0]]), &el(0xb7, &[&el(0xf7, &[&[1]]), &el(0xf1, &[&[77]])])])]);
        let one = el(CLUSTER, &[&el(0xe7, &[&[3, 232]]), &block(1, 0, 0x80, b"key"), &block(2, 0, 0x80, &[0xfc, 1]), &block(1, 40, 0, b"next")]);
        let more = el(0x75a1, &[&el(0xa6, &[&el(0xee, &[&[4]]), &el(0xa5, &[b"no"])]), &el(0xa6, &[&el(0xa5, &[b"veil"])])]);
        // Two frames of sound in one block, with a length for the first.
        let two = el(CLUSTER, &[&el(0xe7, &[&[4, 76]]), &block(2, 0, 0x82, &[1, 2, 0xfc, 1, 0xfc, 2, 3]), &el(0xa0, &[&el(0xa1, &[&[0x81, 0, 0, 0], b"last"]), &el(0x9b, &[&[50]]), &el(0xfb, &[&[1]]), &more])]);
        let all = [info, el(TRACKS, &[&v, &a]), cues, one, two].concat();
        [el(HEADER, &[&[]]), [&SEGMENT.to_be_bytes()[4..], &[0x01, 255, 255, 255, 255, 255, 255, 255]].concat(), all].concat()
    }
    fn read(b: &[u8], step: usize) -> Result<(Parser, Vec<Packet>), String> {
        let (mut p, mut out) = (Parser::default(), vec![]);
        b.chunks(step).try_for_each(|c| p.push(c, &mut out))?;
        p.finish(&mut out);
        Ok((p, out.into_iter().filter_map(|f| if let Found::Packet(p) = f { Some(p) } else { None }).collect()))
    }

    #[test]
    fn clusters() {
        let b = file();
        for step in [1, 13, b.len()] {
            let (p, l) = read(&b, step).unwrap();
            let of = |v: bool| l.iter().filter(|p| p.track.codec.video() == v).map(|p| (p.pts, p.dur, p.key, &p.data[..])).collect::<Vec<_>>();
            assert_eq!(of(true), [(SEC, 40_000, true, &b"key"[..]), (1_040_000, 40_000, false, b"next"), (1_100_000, 50_000, false, b"last")]);
            assert_eq!(of(false), [(SEC, 20_000, true, &[0xfc, 1][..]), (1_100_000, 20_000, true, &[0xfc, 1]), (1_120_000, 20_000, true, &[0xfc, 2, 3])]);
            assert_eq!(l.iter().filter_map(|p| Some((p.pts, p.veil.as_deref()?))).collect::<Vec<_>>(), [(1_100_000, &b"veil"[..])]);
            let v = l.iter().find(|p| p.track.codec.video()).unwrap();
            assert_eq!((v.track.size, p.cues.clone()), ((1280, 720), vec![(256_000, p.origin + 77)]));
        }
    }

    #[test]
    fn damage() {
        let b = file();
        for i in 0..b.len() {
            let _ = read(&b[..i], 40);
        }
        let mut r = 7u32;
        let mut next = || {
            r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            r >> 8
        };
        for _ in 0..20_000 {
            let mut b = b.clone();
            for _ in 0..1 + next() % 3 {
                let i = next() as usize % b.len();
                b[i] = [0, 1, 127, 128, 255, next() as u8][next() as usize % 6];
            }
            let _ = read(&b, 64);
        }
    }
}
