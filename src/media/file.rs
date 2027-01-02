//! Plain files: finds out what they are, and asks for the bytes that playing needs next.
use super::buffer::Buffer;
use super::*;

/// How much is asked for at once.
const PIECE: u64 = 1 << 20;
const FIRST: u64 = 256 << 10;
/// Later than any time.
pub const END: Us = i64::MAX / 4;

enum Stage {
    /// Looking at the start, or at the part of an MP4 file at this position.
    Look(u64),
    /// The first frame of an MP3 file behind a long tag.
    Tag(u64),
    /// The description of an MP4 file: where, and how long.
    Moov(u64, u64),
    Index(mp4::Index, mp4::Place),
    Mp4(mp4::Parser),
    WebM(webm::Parser),
    /// The list of places in a WebM file, before going on at a time.
    Cues(webm::Parser, Us),
    Frames(Frames),
}

pub struct File {
    stage: Stage,
    pub total: Option<u64>,
    /// Next byte for formats that are read in order.
    at: u64,
    /// Where reading in order can start again.
    home: u64,
    /// The latest piece, which often has the next one in it.
    last: (u64, Arc<Vec<u8>>, usize),
    pub done: bool,
}

/// What to do next.
pub enum Next {
    /// Fetch from here to there.
    Get(u64, u64),
    Done,
}

/// Where a file's contents end up.
pub struct Into<'a> {
    pub video: &'a mut Buffer,
    pub audio: &'a mut Buffer,
    pub tracks: &'a mut Vec<Arc<Track>>,
    pub dur: &'a mut Option<Us>,
}
impl Into<'_> {
    pub fn take(&mut self, l: Vec<Found>) {
        (self.video.file, self.audio.file) = (true, true);
        for f in l {
            match f {
                Found::Init(t, d) => {
                    *self.tracks = t;
                    *self.dur = d.or(*self.dur);
                }
                Found::Packet(p) => if p.track.codec.video() { &mut *self.video } else { &mut *self.audio }.add(p, (-SEC, i64::MAX / 2)),
            }
        }
    }
}

impl Default for File {
    fn default() -> File {
        File { stage: Stage::Look(0), total: None, at: 0, home: 0, last: Default::default(), done: false }
    }
}

impl File {
    pub fn next(&self) -> Next {
        if self.done {
            return Next::Done;
        }
        let end = self.total.unwrap_or(u64::MAX);
        let (a, b) = match &self.stage {
            Stage::Look(at) | Stage::Tag(at) => (*at, at + FIRST),
            Stage::Moov(at, n) => (*at, at + n),
            Stage::Index(i, p) => match i.wanted(p, PIECE) {
                Some(r) => r,
                None => return Next::Done,
            },
            Stage::Cues(p, _) => (p.cues_at.unwrap_or(0), p.cues_at.unwrap_or(0) + PIECE),
            _ => (self.at, self.at + if self.at == 0 { FIRST } else { PIECE }),
        };
        if a >= end { Next::Done } else { Next::Get(a, b.min(end)) }
    }

    /// Up to where it has been read since the last jump, for pictures and for sound.
    pub fn passed(&self, video: &Buffer, audio: &Buffer) -> [Us; 2] {
        match &self.stage {
            _ if self.done => [END; 2],
            Stage::Index(i, p) => i.passed(p),
            // Others keep what belongs together closer than this. In fragments, one can come long before the other.
            s => [video.at().max(audio.at()).map_or(-END, |t| t - if matches!(s, Stage::WebM(_)) { 5 } else { 12 } * SEC); 2],
        }
    }

    /// The bytes from `a` to `b` if the latest piece has them.
    pub fn have(&self, a: u64, b: u64) -> Option<(u64, Arc<Vec<u8>>, usize)> {
        let (at, d, skip) = &self.last;
        let len = (d.len() - skip) as u64;
        (a >= *at && b <= at + len && len > 0).then(|| (a, d.clone(), skip + (a - at) as usize))
    }

    /// Takes the bytes at `at`, which are those in `d` from `skip` on.
    pub fn got(&mut self, at: u64, d: Arc<Vec<u8>>, skip: usize, to: &mut Into) -> Result<(), String> {
        self.last = (at, d.clone(), skip);
        let b = &d[skip.min(d.len())..];
        if b.is_empty() {
            return Err("The server sent nothing.".into());
        }
        let mut out = vec![];
        match &mut self.stage {
            Stage::Look(0) | Stage::Tag(_) => return self.look(at, b, to),
            Stage::Look(_) => return self.walk(at, b, to),
            Stage::Moov(..) => return self.moov(at, b, to),
            Stage::Index(i, p) => {
                let l = i.cut(p, at, b);
                if l.is_empty() {
                    return Err("The file is shorter than it says.".into());
                }
                out.extend(l.into_iter().map(Found::Packet));
            }
            Stage::Mp4(p) => {
                p.push(b, &mut out)?;
                self.at = at + b.len() as u64;
            }
            Stage::WebM(p) => {
                p.push(b, &mut out)?;
                self.at = at + b.len() as u64;
                if p.waiting() > 64 << 20 {
                    return Err("The file is damaged.".into());
                }
            }
            Stage::Cues(p, t) => {
                let t = *t;
                p.restart(at);
                // Whatever comes after the list does not matter here.
                let _ = p.push(b, &mut vec![]);
                let mut p = std::mem::take(p);
                p.cues_at = None;
                self.stage = Stage::WebM(p);
                self.seek(t, to);
                return Ok(());
            }
            Stage::Frames(f) => {
                f.push(at, b, &mut out);
                self.at = at + b.len() as u64;
            }
        }
        to.take(out);
        Ok(())
    }

    /// No byte is left.
    pub fn finish(&mut self, to: &mut Into) {
        let mut out = vec![];
        if let Stage::WebM(p) = &mut self.stage {
            p.finish(&mut out);
        }
        if let Stage::Frames(f) = &mut self.stage {
            f.finish(&mut out);
        }
        to.take(out);
        self.done = true;
    }

    fn look(&mut self, from: u64, b: &[u8], to: &mut Into) -> Result<(), String> {
        let ty = b.get(4..8).unwrap_or(b"");
        // Pictures in the tags can be larger than the first piece.
        if from == 0 && b.starts_with(b"ID3") && tag(b) + 4 > b.len() && self.total.is_none_or(|t| t > tag(b) as u64) {
            self.stage = Stage::Tag(tag(b) as u64);
            return Ok(());
        }
        if matches!(ty, b"ftyp" | b"moov" | b"styp" | b"mdat" | b"free" | b"wide" | b"skip") {
            return self.walk(0, b, to);
        }
        self.stage = if b.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
            Stage::WebM(Default::default())
        } else if let Some(f) = Frames::new(b, from, self.total) {
            to.take(vec![Found::Init(vec![f.track.clone()], f.dur)]);
            self.home = f.start;
            Stage::Frames(f)
        } else {
            return Err("The file is in a format that Graviton does not know.".into());
        };
        let (at, d, skip) = self.last.clone();
        self.got(at, d, skip, to)
    }

    /// Goes through the parts of an MP4 file until its description.
    fn walk(&mut self, from: u64, b: &[u8], to: &mut Into) -> Result<(), String> {
        let mut at = from;
        loop {
            let mut r = Bytes(b.get((at - from) as usize..).unwrap_or(&[]));
            let (Some(n), Some(ty)) = (r.u32(), r.take(4)) else {
                self.stage = Stage::Look(at.max(1));
                return if self.total.is_some_and(|t| at >= t) || at == from { Err("The file has no description of its contents.".into()) } else { Ok(()) };
            };
            let n = if n == 1 { r.num(8).unwrap_or(0) } else { n as u64 };
            if ty == b"moov" && (8..=64 << 20).contains(&n) {
                self.stage = Stage::Moov(at, n);
                return match b.get((at - from) as usize..).and_then(|b| b.get(..n as usize)) {
                    Some(m) => self.moov(at, m, to),
                    None => Ok(()),
                };
            }
            if n < 8 {
                return Err("The file is damaged.".into());
            }
            at = at.checked_add(n).ok_or("The file is damaged.")?;
        }
    }

    fn moov(&mut self, at: u64, b: &[u8], to: &mut Into) -> Result<(), String> {
        let n = Bytes(b).u32().unwrap_or(0) as usize;
        let head = if n == 1 { 16 } else { 8 };
        let body = b.get(head..).ok_or("The file is damaged.")?;
        match mp4::Index::new(body)? {
            Some(i) => {
                to.take(vec![Found::Init(i.tracks(), Some(i.dur))]);
                let p = i.seek(0);
                self.stage = Stage::Index(i, p);
            }
            None => {
                let mut p = mp4::Parser::default();
                p.restart(at);
                let mut out = vec![];
                p.push(b, &mut out)?;
                to.take(out);
                self.at = at + b.len() as u64;
                self.home = self.at;
                self.stage = Stage::Mp4(p);
            }
        }
        Ok(())
    }

    /// Goes on so that `t` comes next. False if it is not known yet how.
    pub fn seek(&mut self, t: Us, to: &mut Into) {
        self.done = false;
        to.video.cut();
        to.audio.cut();
        match &mut self.stage {
            Stage::Index(i, p) => *p = i.seek(t),
            Stage::WebM(p) if p.started() => {
                if p.cues.is_empty() && p.cues_at.is_some() && t > 0 {
                    self.stage = Stage::Cues(std::mem::take(p), t);
                    return;
                }
                let at = p.cues.iter().take_while(|c| c.0 <= t).last().or(p.cues.first()).map_or(p.origin, |c| c.1);
                // Without a list there is only the way through the whole file.
                if !p.cues.is_empty() || to.video.end().max(to.audio.end()) > t {
                    p.restart(at);
                    self.at = at;
                }
            }
            Stage::Mp4(p) => {
                if to.video.end().max(to.audio.end()) > t {
                    p.restart(self.home);
                    self.at = self.home;
                }
            }
            Stage::Frames(f) => self.at = f.seek(t),
            _ => {}
        }
    }
}

/// Sound that is a row of frames without a container, or a WAV file.
pub struct Frames {
    track: Arc<Track>,
    start: u64,
    dur: Option<Us>,
    /// Bytes per second.
    speed: f64,
    /// Bytes per packet for plain samples.
    fixed: Option<usize>,
    /// Where they end. Other things may follow.
    end: u64,
    rest: Vec<u8>,
    pts: Us,
}

/// Length in bytes, samples and rate of an MPEG audio frame.
fn mp3_frame(b: &[u8]) -> Option<(usize, u32, u32, u32)> {
    let h = Bytes(b).u32()?;
    let (version, layer, rate, freq) = (h >> 19 & 3, h >> 17 & 3, (h >> 12 & 15) as usize, h >> 10 & 3);
    if h >> 21 != 0x7ff || version == 1 || layer != 1 || rate == 0 || rate == 15 || freq == 3 {
        return None;
    }
    let one = version == 3;
    let k = if one { [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320] } else { [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160] }[rate];
    let hz = [44100, 48000, 32000][freq as usize] >> if one { 0 } else if version == 2 { 1 } else { 2 };
    let n = if one { 1152 } else { 576 };
    Some(((n / 8 * k * 1000 / hz + (h >> 9 & 1)) as usize, n, hz, if h >> 6 & 3 == 3 { 1 } else { 2 }))
}

/// Length of the ID3 tag at the start of a file.
fn tag(b: &[u8]) -> usize {
    10 + b.get(6..10).unwrap_or(b"").iter().fold(0, |v, b| v << 7 | (b & 127) as usize)
}

impl Frames {
    /// `b` are the bytes from `from` on.
    fn new(b: &[u8], from: u64, total: Option<u64>) -> Option<Frames> {
        if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE") {
            let (mut i, mut f) = (12usize, None);
            loop {
                let id = b.get(i..i + 4)?;
                let n = u32::from_le_bytes(b.get(i + 4..i + 8)?.try_into().ok()?) as usize;
                if id == b"data" {
                    let (ch, rate, bits, codec): (u32, u32, u32, Codec) = f?;
                    let each = (ch * bits / 8) as u64;
                    let len = total.map_or(n as u64, |t| t.saturating_sub(i as u64 + 8).min(n as u64));
                    let track = Track { id: 1, codec, extra: vec![], size: (0, 0), pixel: (1, 1), turn: 0, rate, channels: ch };
                    return Some(Frames { track: Arc::new(track), start: i as u64 + 8, dur: Some(us((len / each) as i64, rate)), speed: (each * rate as u64) as f64, fixed: Some((each * (rate as u64 / 50)) as usize), end: (i as u64 + 8).saturating_add(len), rest: vec![], pts: 0 });
                }
                if id == b"fmt " {
                    let g = |a: usize, n: usize| Some(b.get(i + 8 + a..i + 8 + a + n)?.iter().rev().fold(0u32, |v, b| v << 8 | *b as u32));
                    // The long form says further back what it is. Taken for something else it would be a terrible noise.
                    let kind = if g(0, 2)? == 0xfffe { g(24, 2)? } else { g(0, 2)? };
                    let codec = match (kind, g(14, 2)?) {
                        (1, b @ (8 | 16 | 24 | 32)) => Codec::Pcm(b as u8),
                        (3, 32) => Codec::Float,
                        _ => return None,
                    };
                    f = ((1..=8).contains(&g(2, 2)?) && (1000..=384_000).contains(&g(4, 4)?)).then_some((g(2, 2)?, g(4, 4)?, g(14, 2)?, codec));
                }
                i = i.checked_add(8 + n + (n & 1))?;
            }
        }
        let mut at = if b.starts_with(b"ID3") { tag(b) } else { 0 };
        let s = b.get(at..)?;
        let (n, samples, rate, channels) = (0..s.len().min(8192)).find_map(|i| {
            let f = mp3_frame(&s[i..])?;
            (s.len() < i + f.0 + 4 || mp3_frame(&s[i + f.0..]).is_some()).then(|| {
                at += i;
                f
            })
        })?;
        // The first frame alone says little if their sizes differ.
        let (mut i, mut count) = (at, 0.);
        while let Some(f) = b.get(i..).and_then(mp3_frame) {
            (i, count) = (i + f.0, count + 1.);
        }
        let mut speed = (i - at) as f64 / f64::max(count, 1.) * rate as f64 / samples as f64;
        let start = from + at as u64;
        let len = total.map(|t| t.saturating_sub(start));
        let mut dur = len.map(|l| (l as f64 / speed * 1e6) as i64);
        // The first frame often says how many there are.
        let head = b.get(at..(at + n).min(b.len())).unwrap_or(&[]);
        if let Some(x) = head.windows(4).position(|w| w == b"Xing" || w == b"Info") {
            let mut r = Bytes(&head[x + 4..]);
            if let (Some(f), Some(n)) = (r.u32(), r.u32()) {
                if f & 1 != 0 && n > 0 {
                    let d = us(n as i64 * samples as i64, rate);
                    dur = Some(d);
                    speed = len.map_or(speed, |l| l as f64 * 1e6 / d as f64);
                }
            }
        }
        let track = Track { id: 1, codec: Codec::Mp3, extra: vec![], size: (0, 0), pixel: (1, 1), turn: 0, rate, channels };
        Some(Frames { track: Arc::new(track), start, dur, speed, fixed: None, end: u64::MAX, rest: vec![], pts: 0 })
    }

    fn seek(&mut self, t: Us) -> u64 {
        self.rest.clear();
        let mut n = (t.max(0) as f64 / 1e6 * self.speed) as u64;
        if let Some(f) = self.fixed {
            n -= n % f as u64;
        }
        self.pts = (n as f64 / self.speed * 1e6) as i64;
        self.start + n
    }

    fn push(&mut self, at: u64, b: &[u8], out: &mut Vec<Found>) {
        let part = |t: u64| t.saturating_sub(at).min(b.len() as u64) as usize;
        self.rest.extend_from_slice(&b[part(self.start)..part(self.end).max(part(self.start))]);
        let mut i = 0;
        loop {
            let left = &self.rest[i..];
            let (n, dur) = match self.fixed {
                Some(n) => (n, us(1, 50)),
                None => {
                    if left.len() < 4 {
                        break;
                    }
                    match mp3_frame(left) {
                        Some((n, s, r, _)) => (n, us(s as i64, r)),
                        None => {
                            i += 1;
                            continue;
                        }
                    }
                }
            };
            if left.len() < n {
                break;
            }
            out.push(Found::Packet(Packet { track: self.track.clone(), pts: self.pts, dts: self.pts, dur, key: true, data: left[..n].into(), veil: None }));
            self.pts += dur;
            i += n;
        }
        self.rest.drain(..i);
    }
    /// The last plain samples do not fill a packet.
    fn finish(&mut self, out: &mut Vec<Found>) {
        let mut b = std::mem::take(&mut self.rest);
        let each = (self.speed / self.track.rate.max(1) as f64) as usize;
        b.truncate(b.len() / each.max(1) * each);
        if self.fixed.is_some() && !b.is_empty() {
            let dur = (b.len() as f64 * 1e6 / self.speed) as i64;
            out.push(Found::Packet(Packet { track: self.track.clone(), pts: self.pts, dts: self.pts, dur, key: true, data: b.into(), veil: None }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_samples_to_the_last() {
        // 25 ms at 8 kHz with two bytes each, and a title behind them.
        let le = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let b = [&b"RIFF\0\0\0\0WAVEfmt "[..], &le(&[16, 1 | 1 << 16, 8000, 16000, 2 | 16 << 16]), b"data", &le(&[400]), &[1; 400], b"LISTtitle"].concat();
        let mut f = Frames::new(&b, 0, Some(b.len() as u64)).unwrap();
        for step in [7, 1000] {
            let mut out = vec![];
            f.seek(0);
            b.chunks(step).enumerate().for_each(|(i, c)| f.push((i * step) as u64, c, &mut out));
            f.finish(&mut out);
            let l: Vec<_> = out.iter().map(|p| if let Found::Packet(p) = p { (p.pts, p.dur, p.data.iter().map(|b| *b as usize).sum()) } else { (0, 0, 0) }).collect();
            assert_eq!(l, [(0, 20_000, 320), (20_000, 5000, 80)]);
        }
    }
    #[test]
    fn mp3_frames() {
        // 128 kbit/s, 44.1 kHz, stereo.
        assert_eq!(mp3_frame(&[0xff, 0xfb, 0x90, 0]), Some((417, 1152, 44100, 2)));
        assert_eq!((mp3_frame(&[0xff, 0xfb, 0xf0, 0]), mp3_frame(b"abcd"), mp3_frame(&[0xff])), (None, None, None));
        let one = [&[0xff, 0xfb, 0x90, 0][..], &[0; 413]].concat();
        let b = [b"ID3\x04\0\0\0\0\0\x05hello".to_vec(), one.repeat(20)].concat();
        let mut f = Frames::new(&b, 0, Some(b.len() as u64)).unwrap();
        assert_eq!((f.start, f.track.codec), (15, Codec::Mp3));
        let mut out = vec![];
        b.chunks(100).enumerate().for_each(|(i, c)| f.push(i as u64 * 100, c, &mut out));
        assert_eq!(out.len(), 20);
        assert!(f.dur.is_some_and(|d| (d - 522_449).abs() < 2_000), "{:?}", f.dur);
        // Behind a picture of 300 KB.
        let b = [&b"ID3\x04\0\0\0\x12\x27\x60"[..], &[0; 300_000], &one.repeat(20)].concat();
        let (mut f, mut v, mut a, mut t, mut d) = (File { total: Some(b.len() as u64), ..File::default() }, Buffer::default(), Buffer::default(), vec![], None);
        loop {
            let mut to = Into { video: &mut v, audio: &mut a, tracks: &mut t, dur: &mut d };
            match f.next() {
                Next::Get(x, y) => f.got(x, Arc::new(b[x as usize..y as usize].to_vec()), 0, &mut to).unwrap(),
                Next::Done => break,
            }
        }
        assert!(d.is_some_and(|d| (d - 522_449).abs() < 2_000) && a.end() > 500_000, "{d:?}");
    }
    #[test]
    fn numbers_with_a_point_are_no_whole_ones() {
        let le = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let file = |tag: u32, kind: u32, bits: u32| {
            let each = bits / 8;
            let f = le(&[40, tag | 1 << 16, 8000, 8000 * each, each | bits << 16, 22 | bits << 16, 4, kind, 0x0010_0000, 0xaa00_0080, 0x719b_3800]);
            Frames::new(&[&b"RIFF\0\0\0\0WAVEfmt "[..], &f, b"data", &le(&[4]), &[0; 4]].concat(), 0, None).map(|f| f.track.codec)
        };
        assert_eq!([file(1, 0, 16), file(0xfffe, 1, 32), file(3, 0, 32), file(0xfffe, 3, 32), file(3, 0, 64), file(6, 0, 8)], [Some(Codec::Pcm(16)), Some(Codec::Pcm(32)), Some(Codec::Float), Some(Codec::Float), None, None]);
    }
}
