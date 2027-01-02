//! Video and sound: containers, buffers, decoding and playback. The decoders are those of the
//! system's FFmpeg or of Windows itself, loaded when a page first plays something; nothing here
//! runs before that.
pub mod av;
pub mod avif;
pub mod buffer;
pub mod file;
#[cfg(windows)]
mod mf;
pub mod mp4;
pub mod player;
pub mod sound;
pub mod webaudio;
pub mod webm;
pub mod yuv;

use std::sync::Arc;

/// Times are in microseconds.
pub type Us = i64;
pub const SEC: Us = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Vp8,
    Vp9,
    Av1,
    Aac,
    Opus,
    Mp3,
    Vorbis,
    Flac,
    /// Little-endian samples of this many bits.
    Pcm(u8),
    /// The same as numbers with a point, 32 bits each.
    Float,
}
impl Codec {
    pub fn video(self) -> bool {
        matches!(self, Codec::H264 | Codec::Vp8 | Codec::Vp9 | Codec::Av1)
    }
}

/// How the packets of a track have to be decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: u32,
    pub codec: Codec,
    /// Decoder setup in the form that FFmpeg expects.
    pub extra: Vec<u8>,
    /// Size of the pictures as they are stored.
    pub size: (u32, u32),
    /// Width and height of a pixel in relation to each other.
    pub pixel: (u32, u32),
    /// How many quarters to turn them clockwise. Phones store what the sensor sees.
    pub turn: u8,
    pub rate: u32,
    pub channels: u32,
}
impl Track {
    /// The size at which a stored picture is meant to be seen.
    pub fn shown(&self, (w, h): (u32, u32)) -> (u32, u32) {
        let (a, b) = (self.pixel.0.max(1) as u64, self.pixel.1.max(1) as u64);
        let k = |v: u32, a: u64, b: u64| ((v as u64 * a + b / 2) / b).min(16384) as u32;
        let (w, h) = if a > b { (k(w, a, b), h) } else { (w, k(h, b, a)) };
        if self.turn % 2 == 1 { (h, w) } else { (w, h) }
    }
}

/// An encoded frame.
pub struct Packet {
    pub track: Arc<Track>,
    pub pts: Us,
    pub dts: Us,
    pub dur: Us,
    pub key: bool,
    pub data: Box<[u8]>,
    /// A second picture, whose brightness says how much of the first one is seen. WebM has this.
    pub veil: Option<Box<[u8]>>,
}
impl Packet {
    /// The memory that it takes.
    pub fn size(&self) -> usize {
        self.data.len() + self.veil.as_ref().map_or(0, |v| v.len()) + 96
    }
}

/// What a container has given away so far.
pub enum Found {
    /// Tracks and, if it is known, the duration.
    Init(Vec<Arc<Track>>, Option<Us>),
    Packet(Packet),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Container {
    Mp4,
    WebM,
    Mp3,
    Wav,
}

/// `video/mp4; codecs="avc1.4d401f, mp4a.40.2"` in parts; `None` if it is not one of ours.
pub struct Mime {
    pub of: Container,
    pub audio_only: bool,
    /// Codecs that are named; `Err` for those that are unknown here.
    pub codecs: Vec<Result<Codec, ()>>,
    pub size: (u32, u32),
    pub fps: f32,
    /// H.264 with ten bits per sample, which only FFmpeg decodes.
    pub high10: bool,
}

pub fn mime(s: &str) -> Option<Mime> {
    let mut parts = s.split(';');
    let ty = parts.next()?.trim().to_ascii_lowercase();
    let (of, audio_only) = match ty.as_str() {
        "video/mp4" | "video/x-m4v" => (Container::Mp4, false),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => (Container::Mp4, true),
        "video/webm" => (Container::WebM, false),
        "audio/webm" => (Container::WebM, true),
        "audio/mpeg" | "audio/mp3" => (Container::Mp3, true),
        "audio/wav" | "audio/wave" | "audio/x-wav" => (Container::Wav, true),
        _ => return None,
    };
    let mut m = Mime { of, audio_only, codecs: vec![], size: (0, 0), fps: 0., high10: false };
    let mut channels = 0;
    for p in parts {
        let Some((k, v)) = p.split_once('=') else { continue };
        let v = v.trim().trim_matches(['"', '\'']);
        match k.trim().to_ascii_lowercase().as_str() {
            "codecs" => {
                m.codecs = v.split(',').map(|c| codec(c.trim(), of).ok_or(())).collect();
                m.high10 = v.split(',').any(|c| c.trim().to_ascii_lowercase().get(..7).is_some_and(|c| matches!(c, "avc1.6e" | "avc3.6e")));
            }
            "width" => m.size.0 = v.parse().unwrap_or(0),
            "height" => m.size.1 = v.parse().unwrap_or(0),
            "framerate" => m.fps = v.split('/').next().and_then(|v| v.parse().ok()).unwrap_or(0.),
            "channels" => channels = v.parse().unwrap_or(0),
            // Brighter colours than screens usually have would come out wrong.
            "eotf" if v != "bt709" => return None,
            _ => {}
        }
    }
    // Pages ask for nonsense to find out whether the answer means anything.
    (m.size.0 <= 8192 && m.size.1 <= 8192 && m.fps <= 240. && channels <= 8).then_some(m)
}

/// Whether the transfer function in this part of a codec's name is one for ordinary screens.
fn plain(transfer: Option<&str>) -> bool {
    transfer.is_none_or(|t| !matches!(t, "16" | "18"))
}

fn codec(s: &str, of: Container) -> Option<Codec> {
    let l = s.to_ascii_lowercase();
    let mut dots = l.split('.');
    let mp4 = of == Container::Mp4;
    let num = |s: Option<&str>| s.and_then(|v| v.parse::<u32>().ok());
    Some(match dots.next()? {
        "avc1" | "avc3" if mp4 => {
            // The profiles that the decoder knows: baseline, main, high and high 10.
            let p = dots.next()?;
            if p.len() != 6 {
                return None;
            }
            matches!(u8::from_str_radix(p.get(..2)?, 16).ok()?, 66 | 77 | 88 | 100 | 110).then_some(Codec::H264)?
        }
        "vp8" if !mp4 => Codec::Vp8,
        "vp9" if !mp4 => Codec::Vp9,
        // Profile 0 with 8 bits and profile 2 with 10 bits per sample.
        "vp09" => {
            let p = num(dots.next())?;
            let bits = dots.nth(1).map_or(Some(8), |b| b.parse().ok())?;
            (matches!((p, bits), (0, 8) | (2, 10)) && plain(dots.nth(2))).then_some(Codec::Vp9)?
        }
        "av01" => {
            let p = num(dots.next())?;
            let bits = dots.nth(1).map_or(Some(8), |b| b.parse().ok())?;
            (p == 0 && matches!(bits, 8 | 10) && plain(dots.nth(3))).then_some(Codec::Av1)?
        }
        "mp4a" if mp4 => match (dots.next()?, num(dots.next())) {
            ("40", Some(2 | 5 | 29)) | ("66" | "67" | "68", _) => Codec::Aac,
            ("69" | "6b", _) | ("40", Some(34)) => Codec::Mp3,
            _ => return None,
        },
        "mp3" => Codec::Mp3,
        "opus" => Codec::Opus,
        "vorbis" if !mp4 => Codec::Vorbis,
        "flac" if mp4 => Codec::Flac,
        "1" if of == Container::Wav => Codec::Pcm(16),
        _ => return None,
    })
}

/// Big-endian numbers from untrusted bytes: `None` past the end.
#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);
impl<'a> Bytes<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    /// A number of up to eight bytes.
    pub fn num(&mut self, n: usize) -> Option<u64> {
        Some(self.take(n)?.iter().fold(0, |v, b| v << 8 | *b as u64))
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.num(1).map(|v| v as u8)
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.num(2).map(|v| v as u16)
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.num(4).map(|v| v as u32)
    }
}

/// `v` units of 1/`scale` seconds.
pub fn us(v: i64, scale: u32) -> Us {
    (v as i128 * SEC as i128 / scale.max(1) as i128).clamp(i64::MIN as i128 / 4, i64::MAX as i128 / 4) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn types() {
        let c = |s: &str| mime(s).map(|m| m.codecs);
        assert_eq!(c("video/mp4; codecs=\"avc1.4d401f, mp4a.40.2\""), Some(vec![Ok(Codec::H264), Ok(Codec::Aac)]));
        assert_eq!(c("video/webm;codecs=\"vp09.00.51.08.01.01.01.01.00\""), Some(vec![Ok(Codec::Vp9)]));
        assert_eq!(c("video/webm; codecs=vp9"), Some(vec![Ok(Codec::Vp9)]));
        assert_eq!(c("video/mp4; codecs=\"av01.0.05M.08\""), Some(vec![Ok(Codec::Av1)]));
        assert_eq!(c("audio/webm; codecs=\"opus\""), Some(vec![Ok(Codec::Opus)]));
        for bad in ["video/mp4; codecs=\"avc1.f4001f\"", "video/mp4; codecs=\"hvc1.1.6.L93.B0\"", "video/webm; codecs=\"avc1.42001e\"", "video/mp4; codecs=\"ac-3\"", "video/webm; codecs=\"vp09.03.51.12\"", "video/webm; codecs=\"vp09.02.51.10.01.09.16.09.00\"", "video/mp4; codecs=\"av01.0.05M.10.0.110.09.16.09.0\""] {
            assert_eq!(c(bad), Some(vec![Err(())]), "{bad}");
        }
        assert!(c("video/ogg").is_none() && c("application/x-mpegurl").is_none() && c("").is_none());
        assert_eq!(mime("video/mp4; width=1920; framerate=60; eotf=bt709").map(|m| (m.size.0, m.fps)), Some((1920, 60.)));
        for bad in ["width=99999", "framerate=9999", "channels=99", "eotf=catavision", "eotf=smpte2084"] {
            assert!(mime(&format!("video/webm; codecs=\"vp9\"; {bad}")).is_none(), "{bad}");
        }
    }
}
