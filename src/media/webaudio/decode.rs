//! Turns the bytes of a sound file into sound (`decodeAudioData`).
use super::super::av::{self, Decoder, Step};
use super::super::buffer::Buffer;
use super::super::file::{File, Into as FileInto, Next};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Decoded {
    rate: u32,
    chans: Vec<Vec<f32>>,
}

fn clean(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// RIFF/WAVE little-endian PCM 8/16/24/32 bit and IEEE float 32/64 bit (also WAVE_FORMAT_EXTENSIBLE).
fn parse_wav(b: &[u8]) -> Option<Decoded> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let u32le = |o: usize| b.get(o..o + 4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    let mut i = 12usize;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let sz = u32le(i + 4)? as usize;
        let body = i + 8;
        let end = body.saturating_add(sz).min(b.len());
        if id == b"fmt " && fmt.is_none() {
            if sz < 16 || end - body < 16 {
                return None;
            }
            let mut kind = u16::from_le_bytes([b[body], b[body + 1]]);
            let ch = u16::from_le_bytes([b[body + 2], b[body + 3]]);
            let rate = u32::from_le_bytes([b[body + 4], b[body + 5], b[body + 6], b[body + 7]]);
            let bits = u16::from_le_bytes([b[body + 14], b[body + 15]]);
            if kind == 0xfffe {
                // WAVE_FORMAT_EXTENSIBLE: first two bytes of SubFormat GUID.
                if sz < 40 || end - body < 40 {
                    return None;
                }
                kind = u16::from_le_bytes([b[body + 24], b[body + 25]]);
            }
            fmt = Some((kind, ch, rate, bits));
        } else if id == b"data" && data.is_none() {
            data = Some(&b[body..end]);
        }
        i = body.saturating_add(sz).saturating_add(sz & 1);
    }
    let (kind, ch, rate, bits) = fmt?;
    let data = data?;
    if !(1..=32).contains(&ch) || !(1000..=384_000).contains(&rate) {
        return None;
    }
    let bps = (bits as usize) / 8;
    let frame = ch as usize * bps;
    if bps == 0 || frame == 0 {
        return None;
    }
    let ok = match (kind, bits) {
        (1, 8 | 16 | 24 | 32) => true,
        (3, 32 | 64) => true,
        _ => false,
    };
    if !ok {
        return None;
    }
    let n = data.len() / frame;
    if n == 0 || n > (1 << 27) / ch as usize {
        return None;
    }
    let chn = ch as usize;
    let mut chans = vec![Vec::with_capacity(n); chn];
    for f in data[..n * frame].chunks_exact(frame) {
        for (c, out) in chans.iter_mut().enumerate() {
            let s = &f[c * bps..(c + 1) * bps];
            let v = match (kind, bits) {
                (1, 8) => (s[0] as f32 - 128.) / 128.,
                (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.,
                (1, 24) => ((s[2] as i8 as i32) << 16 | (s[1] as i32) << 8 | s[0] as i32) as f32 / 8388608.,
                (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2147483648.,
                (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                (3, 64) => f64::from_le_bytes(s.try_into().unwrap()) as f32,
                _ => 0.,
            };
            out.push(clean(v));
        }
    }
    Some(Decoded { rate, chans })
}

/// So many samples are the most that become a buffer, in all channels.
const MOST: u64 = 1 << 28;

/// Linear resampling of planar channels from `rate` to `out_rate`. A small file at a low rate must not become
/// more than there is room for.
fn resample(d: Decoded, out_rate: u32) -> Result<Decoded, ()> {
    if d.rate == out_rate || out_rate == 0 {
        return Ok(d);
    }
    let n = d.chans.first().map_or(0, |c| c.len());
    if n == 0 {
        return Ok(Decoded { rate: out_rate, chans: d.chans });
    }
    let out_len = ((n as u64 * out_rate as u64 + d.rate as u64 / 2) / d.rate as u64).max(1) as usize;
    if out_len as u64 * d.chans.len() as u64 > MOST {
        return Err(());
    }
    let ratio = d.rate as f64 / out_rate as f64;
    let chans = d.chans.iter().map(|src| {
        let mut dst = Vec::with_capacity(out_len);
        for j in 0..out_len {
            let p = j as f64 * ratio;
            let i0 = (p.floor() as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let f = (p - p.floor()).clamp(0.0, 1.0) as f32;
            dst.push(src[i0] * (1. - f) + src[i1] * f);
        }
        dst
    }).collect();
    Ok(Decoded { rate: out_rate, chans })
}

/// Decoding through Graviton's existing demuxers and FFmpeg decoders (MP3, MP4/AAC, WebM, ...).
/// Returns planar channels at their natural decoded sample rate.
fn via_decoder(b: &[u8]) -> Result<Decoded, ()> {
    if b.is_empty() || !av::any() {
        return Err(());
    }
    let (mut file, mut video, mut audio, mut tracks, mut dur) = (File::default(), Buffer::default(), Buffer::default(), vec![], None);
    file.total = Some(b.len() as u64);
    for _ in 0..40_000 {
        match file.next() {
            Next::Done => {
                let mut to = FileInto { video: &mut video, audio: &mut audio, tracks: &mut tracks, dur: &mut dur };
                file.finish(&mut to);
                break;
            }
            Next::Get(a, c) => {
                if a >= b.len() as u64 || c <= a {
                    let mut to = FileInto { video: &mut video, audio: &mut audio, tracks: &mut tracks, dur: &mut dur };
                    file.finish(&mut to);
                    break;
                }
                let part = b[a as usize..c.min(b.len() as u64) as usize].to_vec();
                let mut to = FileInto { video: &mut video, audio: &mut audio, tracks: &mut tracks, dur: &mut dur };
                file.got(a, Arc::new(part), 0, &mut to).map_err(|_| ())?;
            }
        }
    }
    let Some(track) = tracks.iter().find(|t| !t.codec.video() && av::plays(t.codec)).cloned() else { return Err(()) };
    let mut packets = Vec::new();
    if let Some((mut k, _)) = audio.first() {
        for _ in 0..1_000_000 {
            if let Some(p) = audio.get(&k) {
                if p.track.id == track.id && av::plays(p.track.codec) {
                    packets.push(p);
                }
            }
            match audio.after(&k) {
                Some((nk, _)) => k = nk,
                None => break,
            }
        }
    }
    if packets.is_empty() {
        return Err(());
    }
    let mut dec = Decoder::new(&track, 1).map_err(|_| ())?;
    let mut raw: Vec<[f32; 2]> = Vec::new();
    let mut rate = track.rate.max(1000);
    let mut broken = 0u32;
    let mut drain = |dec: &mut Decoder, raw: &mut Vec<[f32; 2]>| -> bool {
        for _ in 0..8192 {
            match dec.take() {
                Step::Frame(f) => {
                    if let Some(r) = dec.samples(&f, raw) {
                        rate = r.clamp(1000, 384_000);
                    }
                    if raw.len() > 384_000 * 600 {
                        return false;
                    }
                }
                Step::More | Step::End => break,
                Step::Failed => {
                    broken += 1;
                    break;
                }
            }
        }
        broken < 200
    };
    for p in &packets {
        dec.send(Some(p));
        if !drain(&mut dec, &mut raw) {
            break;
        }
    }
    dec.send(None);
    drain(&mut dec, &mut raw);
    if raw.len() < 8 {
        return Err(());
    }
    let mono = raw.iter().all(|p| p[0] == p[1]);
    let chans = if mono {
        vec![raw.iter().map(|p| clean(p[0])).collect()]
    } else {
        vec![raw.iter().map(|p| clean(p[0])).collect(), raw.iter().map(|p| clean(p[1])).collect()]
    };
    Ok(Decoded { rate, chans })
}

fn decode_to_rate(b: &[u8], want_rate: u32) -> Result<Decoded, ()> {
    let want = if (3000..=768_000).contains(&want_rate) { want_rate } else { 48_000 };
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE") {
        return resample(parse_wav(b).ok_or(())?, want);
    }
    resample(via_decoder(b)?, want)
}

/// Packs decode output as `[status, channels, length, rate]` (u32 LE) + planar f32 samples.
fn pack_decoded(r: Result<Decoded, ()>) -> Vec<u8> {
    match r {
        Ok(d) if !d.chans.is_empty() && !d.chans[0].is_empty() => {
            let (channels, len, rate) = (d.chans.len() as u32, d.chans[0].len() as u32, d.rate);
            let mut v = Vec::with_capacity(16 + 4 * len as usize * channels as usize);
            for x in [1u32, channels, len, rate] { v.extend_from_slice(&x.to_le_bytes()); }
            for c in &d.chans {
                for &s in c { v.extend_from_slice(&s.to_le_bytes()); }
            }
            v
        }
        _ => vec![0; 16],
    }
}

/// What has been decoded, by who asked for it: the thread, its host there and the number that the page
/// chose, since every page counts from one. With it the time, the number of the request, and the
/// result once it is there.
type DecodedFor = HashMap<(std::thread::ThreadId, usize, u32), (Instant, u64, Option<Vec<u8>>)>;
fn dec_results() -> &'static Mutex<DecodedFor> {
    static M: OnceLock<Mutex<DecodedFor>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}
static DEC_NO: AtomicU64 = AtomicU64::new(1);

/// Decodes for one host. Only that host gets the result, on the thread that asked, and only while it
/// still waits for it: another page must not get it by asking under the same number.
pub fn decode_start(host: usize, id: u32, data: Vec<u8>, out_rate: u32, tell: impl FnOnce() + Send + 'static) {
    let key = (std::thread::current().id(), host, id);
    let no = DEC_NO.fetch_add(1, Relaxed);
    dec_results().lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Instant::now(), no, None));
    crate::pool::run(move || {
        let work = std::panic::catch_unwind(|| decode_to_rate(&data, out_rate)).unwrap_or(Err(()));
        let packed = pack_decoded(work);
        let mut m = dec_results().lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        m.retain(|_, (t, _, r)| r.is_none() || now.duration_since(*t) < Duration::from_secs(120));
        // Nobody waits if the host has gone, or has asked anew under this number.
        if let Some(e) = m.get_mut(&key).filter(|e| e.1 == no) {
            *e = (now, no, Some(packed));
            drop(m);
            tell();
        }
    });
}

pub fn decode_poll(host: usize, id: u32) -> Option<Vec<u8>> {
    let key = (std::thread::current().id(), host, id);
    let mut m = dec_results().lock().unwrap_or_else(|e| e.into_inner());
    if m.get(&key)?.2.is_none() {
        return None;
    }
    m.remove(&key)?.2
}

/// What is being decoded for a host is for nobody once it has gone.
pub fn forget(host: usize) {
    dec_results().lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| k.1 != host);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav16(ch: u16, rate: u32, frames: usize, sample: impl Fn(usize, usize) -> i16) -> Vec<u8> {
        let data_len = (frames * ch as usize * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&ch.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
        b.extend_from_slice(&(ch * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for f in 0..frames {
            for c in 0..ch as usize { b.extend_from_slice(&sample(f, c).to_le_bytes()); }
        }
        b
    }

    #[test]
    fn wav_parses_formats_and_chunks() {
        let b = wav16(2, 48_000, 4, |f, c| if c == 0 { (f as i16 - 2) * 10_000 } else { 0 });
        let d = parse_wav(&b).unwrap();
        assert_eq!((d.rate, d.chans.len(), d.chans[0].len()), (48_000, 2, 4));
        assert!((d.chans[0][0] + 20000.0 / 32768.0).abs() < 1e-6 && d.chans[1][0] == 0.0);

        // Extra odd-sized chunk before data plus 24-bit and extensible headers.
        let mut extra = b[..12].to_vec();
        extra.extend_from_slice(b"LIST\x05\0\0\0abcde\0");
        extra.extend_from_slice(&b[12..]);
        assert!(parse_wav(&extra).is_some(), "odd chunk padding skipped");
        assert!(parse_wav(b"not a wave file at all").is_none());
        assert!(parse_wav(&b[..30]).is_none());
    }

    #[test]
    fn wav_24_float_and_extensible() {
        // 24-bit mono with WAVE_FORMAT_EXTENSIBLE header (SubFormat = PCM GUID).
        let samples: [i32; 2] = [-8_388_608, 4_194_304];
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()[..3].to_vec()).collect();
        let mut c = Vec::new(); // 40-byte fmt body
        c.extend_from_slice(&0xfffeu16.to_le_bytes()); // format tag = EXTENSIBLE
        c.extend_from_slice(&1u16.to_le_bytes()); // channels
        c.extend_from_slice(&22050u32.to_le_bytes()); // sample rate
        c.extend_from_slice(&66150u32.to_le_bytes()); // byte rate
        c.extend_from_slice(&3u16.to_le_bytes()); // block align
        c.extend_from_slice(&24u16.to_le_bytes()); // bits per sample
        c.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        c.extend_from_slice(&24u16.to_le_bytes()); // valid bits
        c.extend_from_slice(&0u32.to_le_bytes()); // channel mask
        c.extend_from_slice(&[1, 0, 0, 0]); // SubFormat = PCM (1) GUID first 4 bytes
        c.extend_from_slice(&[0; 12]); // rest of GUID
        assert_eq!(c.len(), 40);
        let mut full = Vec::new();
        full.extend_from_slice(b"RIFF");
        full.extend_from_slice(&(4 + 8 + c.len() as u32 + 8 + data.len() as u32).to_le_bytes());
        full.extend_from_slice(b"WAVEfmt ");
        full.extend_from_slice(&(c.len() as u32).to_le_bytes());
        full.extend_from_slice(&c);
        full.extend_from_slice(b"data");
        full.extend_from_slice(&(data.len() as u32).to_le_bytes());
        full.extend_from_slice(&data);
        let d = parse_wav(&full).unwrap();
        assert_eq!((d.rate, d.chans.len(), d.chans[0].len()), (22050, 1, 2));
        assert!((d.chans[0][0] + 1.0).abs() < 1e-6 && (d.chans[0][1] - 0.5).abs() < 1e-6);

        // Float32 mono
        let mut fdata = Vec::new();
        for v in [0.25f32, -0.5, 0.75] { fdata.extend_from_slice(&v.to_le_bytes()); }
        let mut fb = Vec::new();
        fb.extend_from_slice(b"RIFF"); fb.extend_from_slice(&(36 + fdata.len() as u32).to_le_bytes()); fb.extend_from_slice(b"WAVEfmt ");
        fb.extend_from_slice(&16u32.to_le_bytes()); fb.extend_from_slice(&3u16.to_le_bytes()); fb.extend_from_slice(&1u16.to_le_bytes());
        fb.extend_from_slice(&48000u32.to_le_bytes()); fb.extend_from_slice(&(48000 * 4u32).to_le_bytes()); fb.extend_from_slice(&4u16.to_le_bytes()); fb.extend_from_slice(&32u16.to_le_bytes());
        fb.extend_from_slice(b"data"); fb.extend_from_slice(&(fdata.len() as u32).to_le_bytes()); fb.extend_from_slice(&fdata);
        let fd = parse_wav(&fb).unwrap();
        assert!((fd.chans[0][0] - 0.25).abs() < 1e-6 && (fd.chans[0][1] + 0.5).abs() < 1e-6);

        // Resampling 2x rate
        let r = resample(Decoded { rate: 24000, chans: vec![vec![0.0, 1.0, 0.0, 1.0]] }, 48000).unwrap();
        assert_eq!(r.chans[0].len(), 8);
        assert!(resample(Decoded { rate: 1000, chans: vec![vec![0.; 200_000]; 2] }, 768_000).is_err());
    }

    #[test]
    fn decode_wav_resample_and_pack() {
        let b = wav16(2, 24_000, 100, |_, c| if c == 0 { 1000 } else { -1000 });
        let d = decode_to_rate(&b, 48_000).unwrap();
        assert_eq!((d.rate, d.chans.len(), d.chans[0].len()), (48_000, 2, 200));
        assert!((d.chans[0][50] - 1000.0 / 32768.0).abs() < 1e-5 && (d.chans[1][50] + 1000.0 / 32768.0).abs() < 1e-5);
        let packed = pack_decoded(Ok(d));
        assert_eq!(u32::from_le_bytes([packed[0], packed[1], packed[2], packed[3]]), 1);
        assert_eq!(u32::from_le_bytes([packed[4], packed[5], packed[6], packed[7]]), 2);
        assert_eq!(u32::from_le_bytes([packed[8], packed[9], packed[10], packed[11]]), 200);
        assert_eq!(pack_decoded(Err(())).len(), 16);
    }

    /// Hosts that ask under the same number each get their own sound, and nobody gets that of another.
    #[test]
    fn decoded_for_the_host_that_asked() {
        let (a, b, c) = (usize::MAX - 1, usize::MAX - 2, usize::MAX - 3);
        let me = std::thread::current().id();
        for (host, frames) in [(a, 8), (b, 4), (c, 2)] {
            decode_start(host, 1, wav16(1, 48_000, frames, |_, _| 1000), 48_000, || {});
        }
        // This one goes away while it waits.
        forget(c);
        let there = |host: usize| dec_results().lock().unwrap().get(&(me, host, 1)).is_some_and(|e| e.2.is_some());
        for _ in 0..4000 {
            if there(a) && there(b) { break; }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(std::thread::spawn(move || decode_poll(a, 1)).join().unwrap().is_none());
        let frames = |host: usize| decode_poll(host, 1).map(|v| v[8]);
        assert_eq!((frames(a), frames(b), frames(c)), (Some(8), Some(4), None));
        assert_eq!(frames(a), None);
    }
}
