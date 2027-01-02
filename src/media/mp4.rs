//! MP4: whole files through their index, and fragments as they arrive.
use super::*;
use std::collections::VecDeque;

/// Larger descriptions are taken for damage.
const MAX_BOX: u64 = 64 << 20;
/// No file is larger than this.
const MAX_AT: u64 = 1 << 56;

/// A track as the `moov` box describes it.
struct Trak {
    track: Arc<Track>,
    scale: u32,
    /// Added to every time: edits and delays at the start.
    shift: Us,
    /// Defaults for fragments: duration, size, flags.
    defaults: (u32, u32, u32),
    index: Vec<Sample>,
    /// End of the last sample, in units of the track.
    end: u64,
}

/// One sample in a file with an index. Kept small: a film has hundreds of thousands.
#[derive(Clone, Copy, Debug)]
struct Sample {
    at: u64,
    dts: u64,
    /// The highest bit marks samples that need no others.
    size: u32,
    shift: i32,
}
const KEY: u32 = 1 << 31;

/// The boxes in `b` with their types.
pub(super) fn boxes(b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut r = Bytes(b);
    std::iter::from_fn(move || {
        let n = r.u32()? as u64;
        let ty = r.take(4)?;
        let len = match n {
            0 => r.0.len() as u64,
            1 => r.num(8)?.checked_sub(16)?,
            n => n.checked_sub(8)?,
        };
        // What is cut off at the end still counts as far as it goes.
        let len = (len.min(r.0.len() as u64)) as usize;
        Some((ty, r.take(len)?))
    })
}
fn find<'a>(b: &'a [u8], ty: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(b).find(|x| x.0 == ty).map(|x| x.1)
}

/// Contents of `esds`: object type and decoder setup.
fn esds(b: &[u8]) -> Option<(u8, Vec<u8>)> {
    fn tag<'a>(r: &mut Bytes<'a>) -> Option<(u8, Bytes<'a>)> {
        let t = r.u8()?;
        let mut n = 0usize;
        for _ in 0..4 {
            let b = r.u8()?;
            n = n << 7 | (b & 127) as usize;
            if b < 128 {
                break;
            }
        }
        Some((t, Bytes(r.take(n.min(r.0.len()))?)))
    }
    let mut r = Bytes(b.get(4..)?);
    let (3, mut es) = tag(&mut r)? else { return None };
    es.u16()?;
    let f = es.u8()?;
    if f & 0x80 != 0 {
        es.u16()?;
    }
    if f & 0x40 != 0 {
        let n = es.u8()? as usize;
        es.take(n)?;
    }
    if f & 0x20 != 0 {
        es.u16()?;
    }
    let (4, mut dc) = tag(&mut es)? else { return None };
    let ty = dc.u8()?;
    dc.take(12)?;
    let info = match tag(&mut dc) {
        Some((5, i)) => i.0.to_vec(),
        _ => vec![],
    };
    Some((ty, info))
}

/// Rate and channels from an AAC setup; the boxes around it are often wrong.
fn aac_format(b: &[u8]) -> Option<(u32, u32)> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    if b.is_empty() {
        return None;
    }
    let v = Bytes(b.get(..b.len().min(8))?).num(b.len().min(8))? << (64 - 8 * b.len().min(8));
    let mut at = 0;
    let mut bits = |n: u32| {
        let r = v << at >> (64 - n);
        at += n;
        r as u32
    };
    if bits(5) == 31 {
        bits(6);
    }
    let rate = match bits(4) {
        15 => bits(24),
        i => *RATES.get(i as usize)?,
    };
    let ch = match bits(4) {
        7 => 8,
        c => c,
    };
    Some((rate, ch))
}

/// The header that Opus decoders want, from a `dOps` box.
fn opus_head(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = Bytes(b);
    r.u8()?;
    let ch = r.u8()?;
    let (skip, rate, gain) = (r.u16()?, r.u32()?, r.u16()?);
    let mut h = b"OpusHead\x01".to_vec();
    h.push(ch);
    h.extend(skip.to_le_bytes());
    h.extend(rate.to_le_bytes());
    h.extend(gain.to_le_bytes());
    h.extend(r.0);
    Some(h)
}

/// The first entry of `stsd` that can be played.
fn entry(id: u32, stsd: &[u8]) -> Option<Track> {
    boxes(stsd.get(8..)?).find_map(|(ty, b)| {
        let mut t = Track { id, codec: Codec::Aac, extra: vec![], size: (0, 0), pixel: (1, 1), turn: 0, rate: 0, channels: 0 };
        let (setup, inner): (&[u8], &[u8]) = match ty {
            b"avc1" | b"avc3" => (b"avcC", b.get(78..)?),
            b"vp08" | b"vp09" => (b"vpcC", b.get(78..)?),
            b"av01" => (b"av1C", b.get(78..)?),
            b"mp4a" | b"Opus" | b"fLaC" | b".mp3" => {
                let mut r = Bytes(b.get(8..)?);
                let version = r.u16()?;
                r.take(6)?;
                t.channels = r.u16()? as u32;
                r.take(6)?;
                t.rate = r.u32()? >> 16;
                let more = match version {
                    1 => 16,
                    2 => 36,
                    _ => 0,
                };
                (match ty {
                    b"Opus" => b"dOps",
                    b"fLaC" => b"dfLa",
                    _ => b"esds",
                }, r.0.get(more..)?)
            }
            _ => return None,
        };
        let video = matches!(setup, b"avcC" | b"vpcC" | b"av1C");
        if b.len() > 78 && video {
            let mut r = Bytes(&b[24..28]);
            t.size = (r.u16()? as u32, r.u16()? as u32);
        }
        let c = boxes(inner).find(|x| x.0 == setup).map(|x| x.1);
        if let Some([a, b]) = find(inner, b"pasp").filter(|_| video).and_then(|b| b.first_chunk::<8>()).map(|b| [0, 4].map(|i| Bytes(&b[i..]).u32().unwrap_or(1))) {
            t.pixel = (a, b);
        }
        (t.codec, t.extra) = match ty {
            b"avc1" | b"avc3" => (Codec::H264, c?.to_vec()),
            b"vp08" => (Codec::Vp8, vec![]),
            b"vp09" => (Codec::Vp9, vec![]),
            b"av01" => (Codec::Av1, c.unwrap_or(&[]).to_vec()),
            b"Opus" => (Codec::Opus, opus_head(c?)?),
            // Version and flags, then the metadata blocks; the decoder wants the first one bare.
            b"fLaC" => (Codec::Flac, c?.get(8..42)?.to_vec()),
            b".mp3" => (Codec::Mp3, vec![]),
            _ => {
                // QuickTime files keep it one level deeper.
                let c = c.or_else(|| find(find(inner, b"wave")?, b"esds"))?;
                match esds(c)? {
                    (0x40 | 0x66..=0x68, e) => {
                        if let Some((r, c)) = aac_format(&e) {
                            t.rate = r;
                            t.channels = if c == 0 { t.channels } else { c };
                        }
                        (Codec::Aac, e)
                    }
                    (0x69 | 0x6b, _) => (Codec::Mp3, vec![]),
                    _ => return None,
                }
            }
        };
        Some(t)
    })
}

/// Reads a table of `n` rows of numbers `w` bytes wide each.
fn rows<const N: usize>(b: &[u8], w: [usize; N]) -> Option<(u32, impl Iterator<Item = [u64; N]> + '_)> {
    let mut r = Bytes(b.get(4..)?);
    let n = r.u32()?;
    let each: usize = w.iter().sum();
    let n = n.min((r.0.len() / each.max(1)) as u32);
    Some((n, r.0.chunks_exact(each).take(n as usize).map(move |c| {
        let mut r = Bytes(c);
        w.map(|w| r.num(w).unwrap_or(0))
    })))
}

fn index(stbl: &[u8]) -> Option<(Vec<Sample>, u64)> {
    let mut sz = Bytes(find(stbl, b"stsz")?.get(4..)?);
    let (all, n) = (sz.u32()?, sz.u32()?);
    if n == 0 {
        return None;
    }
    // Every sample takes some bytes in one of the tables, so that a wild count cannot use up memory.
    let n = if all == 0 { n.min((sz.0.len() / 4) as u32) } else { n.min(20_000_000) } as usize;
    let mut out = Vec::with_capacity(n);
    let mut size = || if all != 0 { Some(all) } else { sz.u32() };
    let chunks: Vec<u64> = match find(stbl, b"stco") {
        Some(b) => rows(b, [4])?.1.map(|r| r[0]).collect(),
        None => rows(find(stbl, b"co64")?, [8])?.1.map(|r| r[0]).collect(),
    };
    let per: Vec<[u64; 3]> = rows(find(stbl, b"stsc")?, [4, 4, 4])?.1.collect();
    let mut p = 0;
    'all: for (i, c) in chunks.iter().enumerate() {
        while per.get(p + 1).is_some_and(|n| n[0] <= i as u64 + 1) {
            p += 1;
        }
        let mut at = (*c).min(MAX_AT);
        for _ in 0..per.get(p)?[1] {
            if out.len() == n {
                break 'all;
            }
            let Some(s) = size() else { break 'all };
            out.push(Sample { at, dts: 0, size: s.min(KEY - 1), shift: 0 });
            at = at.saturating_add(s as u64);
        }
    }
    let (mut i, mut t) = (0, 0u64);
    for [n, d] in rows(find(stbl, b"stts")?, [4, 4])?.1 {
        for s in out.iter_mut().skip(i).take(n as usize) {
            s.dts = t;
            t = t.saturating_add(d);
        }
        i = i.saturating_add(n as usize);
    }
    if let Some(b) = find(stbl, b"ctts") {
        let mut i = 0;
        for [n, d] in rows(b, [4, 4])?.1 {
            out.iter_mut().skip(i).take(n as usize).for_each(|s| s.shift = d as u32 as i32);
            i = i.saturating_add(n as usize);
        }
    }
    match find(stbl, b"stss") {
        Some(b) => {
            for [k] in rows(b, [4])?.1 {
                if let Some(s) = (k as usize).checked_sub(1).and_then(|k| out.get_mut(k)) {
                    s.size |= KEY;
                }
            }
        }
        None => out.iter_mut().for_each(|s| s.size |= KEY),
    }
    Some((out, t))
}

/// Tracks and duration from a `moov` box.
fn moov(b: &[u8]) -> Result<(Vec<Trak>, Option<Us>), String> {
    let time = |b: &[u8]| -> Option<(u32, u64)> {
        let mut r = Bytes(b);
        let v = r.u32()? >> 24;
        r.take(if v == 1 { 16 } else { 8 })?;
        Some((r.u32()?, r.num(if v == 1 { 8 } else { 4 })?))
    };
    let mvhd = find(b, b"mvhd").and_then(time);
    let mvex = find(b, b"mvex");
    let mut dur = mvhd.filter(|m| m.1 != 0 && m.1 != u32::MAX as u64 && m.1 != u64::MAX).map(|m| us(m.1.min(i64::MAX as u64) as i64, m.0));
    if let Some((r, m)) = mvex.and_then(|x| find(x, b"mehd")).zip(mvhd) {
        let mut r = Bytes(r);
        let v = r.u32().unwrap_or(0) >> 24;
        dur = r.num(if v == 1 { 8 } else { 4 }).filter(|d| *d > 0).map(|d| us(d.min(i64::MAX as u64) as i64, m.0)).or(dur);
    }
    let mut locked = false;
    let trak = |t: &[u8]| -> Option<Trak> {
        let tk = find(t, b"tkhd")?;
        let v = *tk.first()?;
        let id = Bytes(tk.get(if v == 1 { 20 } else { 12 }..)?).u32()?;
        let md = find(t, b"mdia")?;
        let (scale, _) = time(find(md, b"mdhd")?)?;
        let stbl = find(find(md, b"minf")?, b"stbl")?;
        let mut track = entry(id, find(stbl, b"stsd")?)?;
        if track.codec.video() {
            // A matrix, and the size to show it at if it was not turned.
            let m = tk.len().checked_sub(44).and_then(|i| tk.get(i..))?;
            let at = |i: usize| Bytes(&m[i..]).u32().unwrap_or(0) as i32;
            track.turn = match [0, 4, 12, 16].map(|i| at(i).signum()) {
                [0, 1, -1, 0] => 1,
                [-1, 0, 0, -1] => 2,
                [0, -1, 1, 0] => 3,
                _ => 0,
            };
            let (w, h) = (at(36) as u32 >> 16, at(40) as u32 >> 16);
            if track.size.0.min(track.size.1) == 0 && w <= 16384 && h <= 16384 {
                track.size = (w, h);
            }
        }
        let mut shift = 0;
        if let Some(e) = find(t, b"edts").and_then(|e| find(e, b"elst")) {
            let wide = e.first() == Some(&1);
            let (a, b) = if wide { (8, 8) } else { (4, 4) };
            for [len, at, _] in rows(e, [a, b, 4])?.1.take(4) {
                let at = if wide { at as i64 } else { at as u32 as i32 as i64 };
                if at == -1 {
                    shift += us(len as i64, mvhd?.0);
                } else {
                    shift -= us(at, scale);
                    break;
                }
            }
        }
        let trex = mvex.into_iter().flat_map(boxes).filter(|x| x.0 == b"trex").find_map(|(_, b)| {
            let mut r = Bytes(b.get(4..)?);
            (r.u32()? == id).then_some(())?;
            r.u32()?;
            Some((r.u32()?, r.u32()?, r.u32()?))
        });
        let (index, end) = index(stbl).unwrap_or_default();
        Some(Trak { track: Arc::new(track), scale, shift, defaults: trex.unwrap_or_default(), index, end })
    };
    let mut l: Vec<Trak> = vec![];
    for (_, t) in boxes(b).filter(|x| x.0 == b"trak") {
        let sample = find(t, b"mdia").and_then(|m| find(m, b"minf")).and_then(|m| find(m, b"stbl")).and_then(|m| find(m, b"stsd"));
        locked |= sample.is_some_and(|s| s.get(8..).is_some_and(|s| boxes(s).any(|x| matches!(x.0, b"encv" | b"enca"))));
        // One picture and one sound are enough.
        if let Some(t) = trak(t).filter(|t| l.iter().all(|o| o.track.codec.video() != t.track.codec.video())) {
            l.push(t);
        }
    }
    match l.is_empty() {
        true if locked => Err("The video is encrypted, which Graviton does not support.".into()),
        true => Err("The file has no video or sound in a known format.".into()),
        false => Ok((l, dur)),
    }
}

struct Piece {
    at: u64,
    size: u32,
    trak: usize,
    pts: Us,
    dts: Us,
    dur: Us,
    key: bool,
}

/// Reads fragmented files piece by piece.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
    /// Position of `buf` in the stream.
    base: u64,
    /// Where the next box starts.
    at: u64,
    traks: Vec<Trak>,
    /// Samples whose data has not come yet.
    due: VecDeque<Piece>,
    /// Times where fragments without one of their own go on.
    next: Vec<u64>,
}
/// Whatever may be at the top of a file. Anything else is no MP4 at all.
const KNOWN: [&[u8]; 19] = [b"ftyp", b"styp", b"moov", b"moof", b"mdat", b"sidx", b"ssix", b"free", b"skip", b"wide", b"emsg", b"prft", b"mfra", b"meta", b"uuid", b"pdin", b"udta", b"bloc", b"pnot"];

impl Parser {
    /// Goes on at another position of the same file.
    pub fn restart(&mut self, at: u64) {
        self.buf = vec![];
        self.due.clear();
        (self.base, self.at) = (at, at);
    }
    pub fn push(&mut self, b: &[u8], out: &mut Vec<Found>) -> Result<(), String> {
        self.buf.extend_from_slice(b);
        loop {
            self.emit(out);
            let have = self.base + self.buf.len() as u64;
            if self.at >= have {
                break;
            }
            let mut r = Bytes(&self.buf[(self.at - self.base) as usize..]);
            let all = r.0;
            let (Some(n), Some(ty)) = (r.u32(), r.take(4)) else { break };
            let (head, len) = match n {
                0 => return Err("A part without a length.".into()),
                1 => match r.num(8) {
                    Some(n) => (16, n),
                    None => break,
                },
                n => (8, n as u64),
            };
            if len < head || !KNOWN.contains(&ty) {
                return Err("The data is damaged.".into());
            }
            if matches!(ty, b"moov" | b"moof") {
                if len > MAX_BOX {
                    return Err("The data is damaged.".into());
                }
                if (all.len() as u64) < len {
                    break;
                }
                let body = &all[head as usize..len as usize];
                if ty == b"moov" {
                    let (l, dur) = moov(body)?;
                    out.push(Found::Init(l.iter().map(|t| t.track.clone()).collect(), dur));
                    (self.next, self.traks) = (vec![0; l.len()], l);
                    self.due.clear();
                } else {
                    let due = moof(&self.traks, &mut self.next, self.at, body).ok_or("The data is damaged.")?;
                    self.due.extend(due);
                }
            }
            self.at = self.at.checked_add(len).ok_or("The data is damaged.")?;
        }
        // Forget what has been dealt with.
        let keep = self.due.iter().map(|p| p.at).min().map_or(self.at, |a| a.min(self.at));
        let n = keep.saturating_sub(self.base).min(self.buf.len() as u64);
        self.buf.drain(..n as usize);
        self.base += n;
        if self.buf.is_empty() {
            self.buf = vec![];
        }
        // What announces more than that is never going to be complete.
        if self.buf.len() as u64 > MAX_BOX {
            return Err("The data is damaged.".into());
        }
        Ok(())
    }

    fn emit(&mut self, out: &mut Vec<Found>) {
        while let Some(p) = self.due.front() {
            let Some(i) = p.at.checked_sub(self.base) else {
                // Its data has gone by.
                self.due.pop_front();
                continue;
            };
            let end = i + p.size as u64;
            if end > self.buf.len() as u64 {
                return;
            }
            let data = self.buf[i as usize..end as usize].into();
            out.push(Found::Packet(Packet { track: self.traks[p.trak].track.clone(), pts: p.pts, dts: p.dts, dur: p.dur, key: p.key, data, veil: None }));
            self.due.pop_front();
        }
    }
}

/// The samples that the fragment at `start` describes.
fn moof(traks: &[Trak], next: &mut [u64], start: u64, b: &[u8]) -> Option<Vec<Piece>> {
    let mut out = vec![];
    for (_, b) in boxes(b).filter(|x| x.0 == b"traf") {
        let mut r = Bytes(find(b, b"tfhd")?);
        let (f, id) = (r.u32()?, r.u32()?);
        let Some(k) = traks.iter().position(|t| t.track.id == id) else { continue };
        let t = &traks[k];
        let mut base = start;
        if f & 1 != 0 {
            base = r.num(8)?;
        }
        if f & 2 != 0 {
            r.u32()?;
        }
        let (mut dur, mut size, mut flags) = t.defaults;
        for (bit, v) in [(8, &mut dur), (16, &mut size), (32, &mut flags)] {
            if f & bit != 0 {
                *v = r.u32()?;
            }
        }
        if let Some(b) = find(b, b"tfdt") {
            let mut r = Bytes(b);
            let v = r.u32()? >> 24;
            next[k] = r.num(if v == 1 { 8 } else { 4 })?;
        }
        let mut at = base;
        for (_, b) in boxes(b).filter(|x| x.0 == b"trun") {
            let mut r = Bytes(b);
            let (f, n) = (r.u32()?, r.u32()?);
            if f & 1 != 0 {
                at = base.checked_add_signed(r.u32()? as i32 as i64)?;
            }
            let first = if f & 4 != 0 { Some(r.u32()?) } else { None };
            let each = [0x100, 0x200, 0x400, 0x800].iter().filter(|b| f & **b != 0).count() * 4;
            if each > 0 && r.0.len() / each < n as usize || n > 1 << 20 {
                return None;
            }
            for i in 0..n {
                if at > MAX_AT {
                    return None;
                }
                let (mut d, mut s, mut g, mut c) = (dur, size, first.filter(|_| i == 0).unwrap_or(flags), 0);
                for (bit, v) in [(0x100, &mut d), (0x200, &mut s), (0x400, &mut g), (0x800, &mut c)] {
                    if f & bit != 0 {
                        *v = r.u32()?;
                    }
                }
                let dts = next[k].min(i64::MAX as u64 / 2) as i64;
                let pts = dts + c as i32 as i64;
                out.push(Piece { at, size: s, trak: k, pts: us(pts, t.scale) + t.shift, dts: us(dts, t.scale) + t.shift, dur: us(dts + d as i64, t.scale) - us(dts, t.scale), key: g & 0x10000 == 0 || !t.track.codec.video() });
                at = at.checked_add(s as u64)?;
                next[k] = next[k].saturating_add(d as u64);
            }
        }
    }
    out.sort_by_key(|p| p.at);
    Some(out)
}

/// The index of a file that is not in fragments.
pub struct Index {
    traks: Vec<Trak>,
    pub dur: Us,
}
/// Where to go on in every track.
pub type Place = Vec<usize>;

impl Index {
    /// `None` if the file is in fragments.
    pub fn new(b: &[u8]) -> Result<Option<Index>, String> {
        let (traks, dur) = moov(b)?;
        if traks.iter().all(|t| t.index.is_empty()) {
            return Ok(None);
        }
        let end = traks.iter().map(|t| us(t.end.min(i64::MAX as u64) as i64, t.scale) + t.shift).max().unwrap_or(0);
        Ok(Some(Index { traks, dur: dur.unwrap_or(end) }))
    }
    pub fn tracks(&self) -> Vec<Arc<Track>> {
        self.traks.iter().map(|t| t.track.clone()).collect()
    }
    fn time(&self, k: usize, i: usize) -> (Us, Us, Us) {
        let t = &self.traks[k];
        let s = &t.index[i];
        let end = t.index.get(i + 1).map_or(t.end, |n| n.dts);
        let at = |v: u64| us(v.min(i64::MAX as u64) as i64, t.scale) + t.shift;
        (at(s.dts) + us(s.shift as i64, t.scale), at(s.dts), at(end) - at(s.dts))
    }
    /// The places from which `t` can be shown.
    pub fn seek(&self, t: Us) -> Place {
        let start = |k: usize, t: Us| {
            let v = &self.traks[k].index;
            let mut i = v.partition_point(|s| us(s.dts.min(i64::MAX as u64) as i64, self.traks[k].scale) + self.traks[k].shift <= t).saturating_sub(1);
            while i > 0 && (v[i].size & KEY == 0 || self.time(k, i).0 > t) {
                i -= 1;
            }
            i
        };
        (0..self.traks.len()).map(|k| if self.traks[k].index.is_empty() { 0 } else { start(k, t) }).collect()
    }
    /// Up to which times everything lies before `p`, for pictures and for sound.
    pub fn passed(&self, p: &Place) -> [Us; 2] {
        [true, false].map(|v| {
            let k = self.traks.iter().position(|t| t.track.codec.video() == v);
            k.filter(|&k| p[k] < self.traks[k].index.len()).map_or(file::END, |k| self.time(k, p[k]).1)
        })
    }
    /// Bytes to ask for next, at most `max` unless one sample is larger. `None` at the end.
    pub fn wanted(&self, p: &Place, max: u64) -> Option<(u64, u64)> {
        // The track that is furthest behind goes first.
        let k = (0..self.traks.len()).filter(|&k| p[k] < self.traks[k].index.len()).min_by_key(|&k| self.time(k, p[k]).1)?;
        let v = &self.traks[k].index;
        let (at, mut end) = (v[p[k]].at, 0);
        for (k, t) in self.traks.iter().enumerate() {
            for s in t.index[p[k].min(t.index.len())..].iter().take_while(|s| s.at >= at && s.at < at + max) {
                let e = s.at + (s.size & !KEY) as u64;
                if e <= at + max || end == 0 {
                    end = end.max(e);
                }
            }
        }
        Some((at, end.max(at + 1)))
    }
    /// Cuts the packets that follow `p` out of the bytes at `at`.
    pub fn cut(&self, p: &mut Place, at: u64, b: &[u8]) -> Vec<Packet> {
        let mut out = vec![];
        for (k, t) in self.traks.iter().enumerate() {
            while let Some(s) = t.index.get(p[k]) {
                let n = (s.size & !KEY) as u64;
                let Some(i) = s.at.checked_sub(at).filter(|i| i + n <= b.len() as u64) else { break };
                let (pts, dts, dur) = self.time(k, p[k]);
                out.push(Packet { track: t.track.clone(), pts, dts, dur, key: s.size & KEY != 0, data: b[i as usize..(i + n) as usize].into(), veil: None });
                p[k] += 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bx(ty: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body = parts.concat();
        [&(body.len() as u32 + 8).to_be_bytes()[..], ty, &body].concat()
    }
    fn n(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_be_bytes()).collect()
    }
    /// A description with a video of 1000 units a second and a sound of 48000.
    fn moov_with(video: &[Vec<u8>], sound: &[Vec<u8>], more: &[u8]) -> Vec<u8> {
        let trak = |id: u32, scale: u32, sample: Vec<u8>, tables: &[Vec<u8>], size: (u32, u32)| {
            let tkhd = [n(&[0, 0, 0, id, 0, 0]), vec![0; 52], n(&[size.0 << 16, size.1 << 16])].concat();
            let stbl = bx(b"stbl", &[&bx(b"stsd", &[&n(&[0, 1]), &sample]), &tables.concat()]);
            bx(b"trak", &[&bx(b"tkhd", &[&tkhd]), &bx(b"mdia", &[&bx(b"mdhd", &[&n(&[0, 0, 0, scale, 0, 0])]), &bx(b"minf", &[&stbl])])])
        };
        let avc = bx(b"avc1", &[&[0; 24], &[5, 0, 2, 208], &[0; 50], &bx(b"avcC", &[&[1, 77, 64, 31, 255]])]);
        let esds = [&[0, 0, 0, 0, 3, 25, 0, 1, 0, 4, 17, 0x40, 0x15][..], &[0; 11], &[5, 2, 0x11, 0x90]].concat();
        let aac = bx(b"mp4a", &[&[0; 16], &[0, 2, 0, 16, 0, 0, 0, 0], &n(&[48000 << 16]), &bx(b"esds", &[&esds])]);
        bx(b"moov", &[&bx(b"mvhd", &[&n(&[0, 0, 0, 1000, 0])]), &trak(1, 1000, avc, video, (1280, 720)), &trak(2, 48000, aac, sound, (0, 0)), more])
    }
    /// Beginning and one fragment with two pictures and one frame of sound.
    fn pieces() -> Vec<u8> {
        let trex = |id| bx(b"trex", &[&n(&[0, id, 1, 40, 0, 0x10000])]);
        let init = [bx(b"ftyp", &[b"iso6"]), moov_with(&[], &[], &bx(b"mvex", &[&trex(1), &trex(2)]))].concat();
        let moof = |at: u32| {
            let traf = |id: u32, t: u32, run: Vec<u8>| bx(b"traf", &[&bx(b"tfhd", &[&n(&[0x20000, id])]), &bx(b"tfdt", &[&n(&[0, t])]), &bx(b"trun", &[&run])]);
            let v = traf(1, 2000, n(&[0xa05, 2, at, 0, 3, 40, 4, 0]));
            bx(b"moof", &[&v, &traf(2, 96000, n(&[0x301, 1, at + 7, 1024, 5]))])
        };
        let len = moof(0).len() as u32;
        [init, moof(len + 8), bx(b"mdat", &[b"aaabbbbccccc"])].concat()
    }
    fn read(b: &[u8], step: usize) -> Result<Vec<Packet>, String> {
        let (mut p, mut out) = (Parser::default(), vec![]);
        b.chunks(step).try_for_each(|c| p.push(c, &mut out))?;
        Ok(out.into_iter().filter_map(|f| if let Found::Packet(p) = f { Some(p) } else { None }).collect())
    }

    #[test]
    fn fragments() {
        let b = pieces();
        for step in [1, 7, 100, b.len()] {
            let l = read(&b, step).unwrap();
            let v: Vec<_> = l.iter().map(|p| (p.track.id, p.pts, p.dts, p.dur, p.key, &p.data[..])).collect();
            assert_eq!(v, [(1, 2_040_000, 2_000_000, 40_000, true, &b"aaa"[..]), (1, 2_040_000, 2_040_000, 40_000, false, b"bbbb"), (2, 2_000_000, 2_000_000, 21_333, true, b"ccccc")]);
        }
        let l = read(&b, 9).unwrap();
        assert_eq!((l[0].track.codec, l[0].track.size, l[0].track.extra.len()), (Codec::H264, (1280, 720), 5));
        assert_eq!((l[2].track.codec, l[2].track.rate, l[2].track.channels), (Codec::Aac, 48000, 2));
        assert!(read(b"MMMMMMMMMMMMMMMMMMMM", 20).is_err());
    }

    #[test]
    fn turned_and_wide_pictures() {
        let t = |turn, pixel| Track { id: 1, codec: Codec::H264, extra: vec![], size: (320, 240), pixel, turn, rate: 0, channels: 0 }.shown((320, 240));
        assert_eq!([t(0, (1, 1)), t(1, (1, 1)), t(2, (4, 3)), t(3, (1, 2)), t(0, (0, 0))], [(320, 240), (240, 320), (427, 240), (480, 320), (320, 240)]);
        // As phones write it when they are held upright.
        let mut b = moov_with(&[], &[], &[]);
        let i = b.windows(4).position(|w| w == b"tkhd").unwrap() + 4 + 24 + 52 - 36;
        b[i..i + 36].copy_from_slice(&n(&[0, 0x10000, 0, 0xffff_0000, 0, 0, 0, 0, 0x4000_0000]));
        assert_eq!(moov(&b[8..]).unwrap().0[0].track.turn, 1);
    }
    #[test]
    fn whole_file() {
        let table = |ty, v: &[u32]| bx(ty, &[&n(&[0]), &n(v)]);
        // Four pictures in two chunks, the third one needs no others.
        let video = [table(b"stsz", &[0, 4, 3, 4, 5, 6]), table(b"stco", &[2, 100, 200]), table(b"stsc", &[1, 1, 2, 1]), table(b"stts", &[1, 4, 500]), table(b"stss", &[2, 1, 3])];
        let sound = [table(b"stsz", &[10, 3]), table(b"stco", &[1, 150]), table(b"stsc", &[1, 1, 3, 1]), table(b"stts", &[1, 3, 24000])];
        let m = moov_with(&video, &sound, &[]);
        let i = Index::new(&m[8..]).unwrap().unwrap();
        assert_eq!((i.dur, i.tracks().len()), (2 * SEC, 2));
        assert_eq!((i.seek(0), i.seek(1_400_000), i.seek(9 * SEC)), (vec![0, 0], vec![2, 2], vec![2, 2]));
        let mut p = i.seek(0);
        let r = i.wanted(&p, 1000).unwrap();
        assert_eq!(r, (100, 211));
        let l = i.cut(&mut p, r.0, &vec![9; (r.1 - r.0) as usize]);
        assert_eq!((l.len(), i.wanted(&p, 1000)), (7, None));
        assert_eq!(l.iter().map(|p| (p.dts, p.data.len(), p.key)).take(4).collect::<Vec<_>>(), [(0, 3, true), (500_000, 4, false), (SEC, 5, true), (1_500_000, 6, false)]);
        // One large sample is asked for as a whole.
        assert_eq!(i.wanted(&vec![0, 0], 2), Some((100, 103)));
    }

    #[test]
    fn damage() {
        let table = |ty, v: &[u32]| bx(ty, &[&n(&[0]), &n(v)]);
        let m = moov_with(&[table(b"stsz", &[0, 4, 3, 4, 5, 6]), table(b"stco", &[2, 100, 200]), table(b"stsc", &[1, 1, 2, 1]), table(b"stts", &[1, 4, 500])], &[], &[]);
        let b = pieces();
        for i in 0..b.len() {
            let _ = read(&b[..i], 50);
        }
        // Nothing may panic, take forever or use up memory, whatever the bytes are.
        let mut r = 1u32;
        let mut next = || {
            r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            r >> 8
        };
        for _ in 0..20_000 {
            let (mut b, mut m) = (b.clone(), m.clone());
            for _ in 0..1 + next() % 3 {
                let v = [0, 1, 127, 128, 255, next() as u8][next() as usize % 6];
                let (i, k) = (next() as usize % b.len(), next() as usize % m.len());
                (b[i], m[k]) = (v, v);
            }
            let _ = read(&b, 64);
            if let Ok(Some(i)) = Index::new(&m[8..]) {
                let mut p = i.seek(next() as i64);
                if let Some(w) = i.wanted(&p, 1 << 20) {
                    i.cut(&mut p, w.0, &[0; 200]);
                }
            }
        }
    }
}
