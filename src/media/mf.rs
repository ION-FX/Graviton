//! Decoding with what Windows brings along: the decoders of Media Foundation. Nothing has to be
//! installed for them, and Windows comes with the licences that H.264 and AAC need. The libraries
//! are loaded when they are first needed, as the editions of Windows with an "N" are without them.
use super::av::{functions, Dl, Layout};
use super::*;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

type P = *mut c_void;
type Hr = i32;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Guid(u32, u16, u16, [u8; 8]);
/// Formats have their number in front of an ending that is always the same.
const fn kind(n: u32) -> Guid {
    Guid(n, 0, 0x10, [0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71])
}
const fn letters(b: &[u8; 4]) -> Guid {
    kind(u32::from_le_bytes(*b))
}
const VIDEO: Guid = letters(b"vids");
const AUDIO: Guid = letters(b"auds");
const NV12: Guid = letters(b"NV12");
/// Like `NV12` with two bytes for each sample, of which the upper ten bits count.
const P010: Guid = letters(b"P010");
const FLOAT: Guid = kind(3);
const PCM: Guid = kind(1);
const VORBIS: Guid = Guid(0x8d2f_d10b, 0x5841, 0x4a6b, [0x89, 0x05, 0x58, 0x8f, 0xec, 0x1a, 0xde, 0xd9]);
const VIDEO_DECODERS: Guid = Guid(0xd6c0_2d4b, 0x6833, 0x45b4, [0x97, 0x1a, 0x05, 0xa4, 0xb0, 0x4b, 0xab, 0x91]);
const AUDIO_DECODERS: Guid = Guid(0x9ea7_3fb4, 0xef7a, 0x4559, [0x8d, 0x5d, 0x71, 0x9d, 0x8f, 0x04, 0x26, 0xc7]);
const TRANSFORM: Guid = Guid(0xbf94_c121, 0x5b05, 0x4e6f, [0x80, 0x00, 0xba, 0x59, 0x89, 0x61, 0x41, 0x4d]);

// What a media type can say.
const MAJOR: Guid = Guid(0x48eb_a18e, 0xf8c9, 0x4687, [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f]);
const SUBTYPE: Guid = Guid(0xf7e3_4c9a, 0x42e8, 0x4714, [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5]);
const SIZE: Guid = Guid(0x1652_c33d, 0xd6b2, 0x4012, [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d]);
const INTERLACE: Guid = Guid(0xe272_4bb8, 0xe676, 0x4806, [0xb4, 0xb2, 0xa8, 0xd6, 0xef, 0xb4, 0x4c, 0xcd]);
const STRIDE: Guid = Guid(0x644b_4e48, 0x1e02, 0x4516, [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6]);
const APERTURE: Guid = Guid(0xd738_8766, 0x18fe, 0x48c6, [0xa1, 0x77, 0xee, 0x89, 0x48, 0x67, 0xc8, 0xc4]);
const MATRIX: Guid = Guid(0x3e23_d450, 0x2c75, 0x4d25, [0xa0, 0x0e, 0xb9, 0x16, 0x70, 0xd1, 0x23, 0x27]);
const RANGE: Guid = Guid(0xc21b_8ee5, 0xb956, 0x4071, [0x8d, 0xaf, 0x32, 0x5e, 0xdf, 0x5c, 0xab, 0x11]);
const CHANNELS: Guid = Guid(0x37e4_8bf5, 0x645e, 0x4c5b, [0x89, 0xde, 0xad, 0xa9, 0xe2, 0x9b, 0x69, 0x6a]);
const RATE: Guid = Guid(0x5fae_eae7, 0x0290, 0x4c31, [0x9e, 0x8a, 0xc5, 0x34, 0xf6, 0x8d, 0x9d, 0xba]);
const BITS: Guid = Guid(0xf2de_b57f, 0x40fa, 0x4764, [0xaa, 0x33, 0xed, 0x4f, 0x2d, 0x1f, 0xf6, 0x69]);
const BLOCK: Guid = Guid(0x322d_e230, 0x9eeb, 0x43bd, [0xab, 0x7a, 0xff, 0x41, 0x22, 0x51, 0x54, 0x1d]);
const PER_SECOND: Guid = Guid(0x1aab_75c8, 0xcfef, 0x451c, [0xab, 0x95, 0xac, 0x03, 0x4b, 0x8e, 0x17, 0x31]);
const SETUP: Guid = Guid(0xb6bc_765f, 0x4c3b, 0x40a4, [0xbd, 0x51, 0x25, 0x35, 0xb6, 0x6f, 0xe0, 0x9d]);
const FLAC_SETUP: Guid = Guid(0x3ead_b782, 0x73df, 0x4c6c, [0xbf, 0x3a, 0xe3, 0x19, 0x77, 0x95, 0x44, 0x35]);
const FLAC_LONGEST: Guid = Guid(0x8b81_adae, 0x4b5a, 0x4d40, [0x80, 0x22, 0xf3, 0x8d, 0x09, 0xca, 0x3c, 0x5c]);
/// Settings of a decoder: whether pictures come out as soon as they can, and how many threads work.
const AT_ONCE: Guid = Guid(0x9c27_891a, 0xed7a, 0x40e1, [0x88, 0xe8, 0xb2, 0x27, 0x27, 0xa0, 0x24, 0xee]);
const THREADS: Guid = Guid(0x9561_c3e8, 0xea9e, 0x4435, [0x9b, 0x1e, 0xa9, 0x3e, 0x69, 0x18, 0x94, 0xd8]);
/// 1 in samples with which decoding can begin.
const CLEAN: Guid = Guid(0x9cda_01b5, 0x9ba6, 0x42a0, [0xba, 0x1f, 0xcf, 0x4d, 0xc9, 0xad, 0x39, 0x56]);

functions!(Api {
    MFStartup: fn(u32, u32) -> Hr;
    MFTEnumEx: fn(Guid, u32, *const [Guid; 2], *const [Guid; 2], *mut *mut P, *mut u32) -> Hr;
    MFCreateMediaType: fn(*mut P) -> Hr;
    MFCreateSample: fn(*mut P) -> Hr;
    MFCreateAlignedMemoryBuffer: fn(u32, u32, *mut P) -> Hr;
});
#[link(name = "ole32")]
extern "system" {
    fn CoIncrementMTAUsage(cookie: *mut P) -> Hr;
    fn CoTaskMemFree(p: P);
}

/// A counted reference to an object of Windows.
struct Com(P);
// SAFETY: all objects here live in the apartment that all threads share.
unsafe impl Send for Com {}
/// Calls the function at this place in an object's table. The numbers and types are those of the
/// headers of Windows, which never change them.
macro_rules! call {
    ($o:expr, $n:literal $(, $v:expr => $t:ty)*) => {{
        let p: P = $o.0;
        let f: unsafe extern "system" fn(P $(, $t)*) -> Hr = std::mem::transmute(*(*p.cast::<*const P>()).add($n));
        f(p $(, $v)*)
    }};
}
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: never null, and this reference is given back once.
        unsafe { call!(self, 2) };
    }
}
/// The functions that media types and samples share for what they say about themselves.
impl Com {
    /// What `f` puts there, if it worked.
    fn made(f: impl FnOnce(*mut P) -> Hr) -> Option<Com> {
        let mut p = null_mut();
        let r = f(&mut p);
        (!p.is_null()).then(|| Com(p)).filter(|_| r >= 0)
    }
    fn num(&self, k: &Guid) -> Option<u32> {
        let mut v = 0u32;
        // SAFETY: writes one number.
        (unsafe { call!(self, 7, k => *const Guid, &mut v => *mut u32) } >= 0).then_some(v)
    }
    fn two(&self, k: &Guid) -> Option<(u32, u32)> {
        let mut v = 0u64;
        // SAFETY: writes one number.
        (unsafe { call!(self, 8, k => *const Guid, &mut v => *mut u64) } >= 0).then_some(((v >> 32) as u32, v as u32))
    }
    fn id(&self, k: &Guid) -> Option<Guid> {
        let mut v = kind(0);
        // SAFETY: writes one identifier.
        (unsafe { call!(self, 10, k => *const Guid, &mut v => *mut Guid) } >= 0).then_some(v)
    }
    fn bytes<const N: usize>(&self, k: &Guid) -> Option<[u8; N]> {
        let (mut v, mut n) = ([0; N], 0u32);
        // SAFETY: writes no more than the size it is told.
        (unsafe { call!(self, 15, k => *const Guid, v.as_mut_ptr() => *mut u8, N as u32 => u32, &mut n => *mut u32) } >= 0 && n as usize == N).then_some(v)
    }
    fn set(&self, k: &Guid, v: u32) {
        // SAFETY: only reads the key.
        unsafe { call!(self, 21, k => *const Guid, v => u32) };
    }
    fn set_two(&self, k: &Guid, a: u32, b: u32) {
        // SAFETY: only reads the key.
        unsafe { call!(self, 22, k => *const Guid, (a as u64) << 32 | b as u64 => u64) };
    }
    fn set_id(&self, k: &Guid, v: &Guid) {
        // SAFETY: only reads both.
        unsafe { call!(self, 24, k => *const Guid, v => *const Guid) };
    }
    fn set_bytes(&self, k: &Guid, v: &[u8]) {
        // SAFETY: copies as many bytes as there are.
        unsafe { call!(self, 26, k => *const Guid, v.as_ptr() => *const u8, v.len() as u32 => u32) };
    }
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        crate::util::timed("loading Media Foundation", || {
            let f = Api::load(&[Dl::system("mfplat.dll")?])?;
            // SAFETY: both are for the whole time that the program runs. The first makes COM work
            // on all threads that have not chosen something else; the second is asked for the
            // version of Windows 7 and later, without the network.
            (unsafe { CoIncrementMTAUsage(&mut null_mut()) >= 0 && (f.MFStartup)(0x20070, 1) >= 0 }).then_some(f)
        })
    })
    .as_ref()
}

fn format(c: Codec) -> Option<Guid> {
    Some(match c {
        Codec::H264 => letters(b"H264"),
        Codec::Vp8 => letters(b"VP80"),
        Codec::Vp9 => letters(b"VP90"),
        Codec::Av1 => letters(b"AV01"),
        Codec::Aac => kind(0x1610),
        Codec::Opus => kind(0x704f),
        Codec::Mp3 => kind(0x55),
        Codec::Flac => kind(0xf1ac),
        Codec::Vorbis => VORBIS,
        Codec::Pcm(_) | Codec::Float => return None,
    })
}
/// What can make the decoder that Windows likes best.
fn maker(c: Codec) -> Option<Com> {
    /// Those that answer at once, the best one first.
    const FLAGS: u32 = 1 | 0x40;
    let (f, of) = (api()?, format(c)?);
    let (major, class) = if c.video() { (VIDEO, VIDEO_DECODERS) } else { (AUDIO, AUDIO_DECODERS) };
    let (mut l, mut n) = (null_mut::<P>(), 0);
    // SAFETY: on success there is a list of `n` references, which are ours, as is the list.
    unsafe {
        if (f.MFTEnumEx)(class, FLAGS, &[major, of], null(), &mut l, &mut n) < 0 || l.is_null() {
            return None;
        }
        let all: Vec<Com> = (0..n as usize).map(|i| Com(*l.add(i))).collect();
        CoTaskMemFree(l.cast());
        all.into_iter().next()
    }
}
/// Whether Windows can decode this. The answer costs some time only once.
pub fn plays(c: Codec) -> bool {
    static KNOWN: Mutex<Vec<(Codec, bool)>> = Mutex::new(vec![]);
    let mut l = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(k) = l.iter().find(|k| k.0 == c) {
        return k.1;
    }
    let r = maker(c).is_some();
    l.push((c, r));
    r
}
/// Whether there is anything of use at all.
pub fn any() -> bool {
    plays(Codec::H264) || plays(Codec::Vp9)
}

#[repr(C)]
struct Out {
    stream: u32,
    sample: P,
    status: u32,
    events: P,
}
/// How the decoder hands out what it has made.
#[derive(Clone, Copy)]
enum Shape {
    Film {
        size: (u32, u32),
        /// First column and row that are meant to be seen.
        from: (usize, usize),
        /// Bytes in a row, and rows before the colours begin.
        line: usize,
        rows: usize,
        deep: bool,
        hd: Option<bool>,
        full: bool,
    },
    /// Numbers of this many bits; 0 if they are ones with a point.
    Sound { channels: usize, rate: u32, bits: u32 },
}
/// Memory of pictures that are not needed any more. Getting it anew every time costs more than
/// filling it.
type Spare = Arc<Mutex<Vec<Vec<u8>>>>;

/// A decoded picture, or a piece of sound.
pub enum Frame {
    Film(Film),
    Sound { pts: Us, channels: usize, rate: u32, samples: Vec<f32> },
}
/// A picture with its brightness first and both colours side by side after it.
pub struct Film {
    pts: Us,
    pub size: (u32, u32),
    line: usize,
    data: Vec<u8>,
    spare: Spare,
    pub hd: Option<bool>,
    pub layout: Layout,
}
impl Drop for Film {
    fn drop(&mut self) {
        let mut l = self.spare.lock().unwrap_or_else(|e| e.into_inner());
        if l.len() < 3 {
            l.push(std::mem::take(&mut self.data));
        }
    }
}
impl Film {
    /// Row `y` of the brightness (0) or of the colours.
    pub fn row(&self, plane: usize, y: u32) -> &[u8] {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let (y, n) = if plane == 0 { ((y as usize).min(h - 1), w) } else { (h + (y as usize).min((h - 1) / 2), self.line) };
        &self.data[y * self.line..][..n]
    }
}
impl Frame {
    pub fn pts(&self) -> Us {
        match self {
            Frame::Film(f) => f.pts,
            Frame::Sound { pts, .. } => *pts,
        }
    }
    pub fn size(&self) -> (u32, u32) {
        match self {
            Frame::Film(f) => f.size,
            Frame::Sound { .. } => (0, 0),
        }
    }
}

pub enum Step {
    More,
    End,
    Frame(Frame),
    Failed,
}

pub struct Decoder {
    t: Com,
    codec: Codec,
    shape: Option<Shape>,
    /// Where the decoder puts what it has made, unless it brings its own.
    place: Option<(Com, Com)>,
    spare: Spare,
    /// The headers of H.264 as they go in front of a picture, and how many bytes say how long a
    /// part is; 0 if they are apart already.
    heads: Vec<u8>,
    long: usize,
    /// Packets since the beginning or the last jump.
    sent: u32,
    ending: bool,
    failed: bool,
    /// Times of the last two packets.
    times: [Us; 2],
    /// The first packet after a jump gave nothing yet, so all pieces come one packet late.
    late: bool,
    /// How far the decoder's times are ahead because of that. Not all of them count it.
    ahead: Us,
    /// What the packets of VP9 say about colours, as the decoder keeps that to itself.
    colours: Option<(Option<bool>, bool)>,
    pub hurry: bool,
}

impl Decoder {
    pub fn new(track: &Track, threads: i64) -> Result<Decoder, String> {
        const NOT: &str = "The decoder of Windows could not be started.";
        let (f, of) = api().zip(format(track.codec)).ok_or(NOT)?;
        let m = maker(track.codec).ok_or(NOT)?;
        // SAFETY: gives a reference to an object with the functions of a transform.
        let t = Com::made(|p| unsafe { call!(m, 33, &TRANSFORM => *const Guid, p => *mut P) }).ok_or(NOT)?;
        // SAFETY: gives a new, empty type.
        let k = Com::made(|p| unsafe { (f.MFCreateMediaType)(p) }).ok_or(NOT)?;
        k.set_id(&MAJOR, if track.codec.video() { &VIDEO } else { &AUDIO });
        k.set_id(&SUBTYPE, &of);
        let (mut heads, mut long) = (vec![], 0);
        if track.codec.video() {
            if track.size.0 > 0 && track.size.1 > 0 {
                k.set_two(&SIZE, track.size.0, track.size.1);
            }
            // Rows of both kinds can only come in old formats; 2 means that there are none.
            k.set(&INTERLACE, if track.codec == Codec::H264 { 7 } else { 2 });
            if track.codec == Codec::H264 && track.extra.first() == Some(&1) {
                (heads, long) = parts(&track.extra).ok_or("The video's description is damaged.")?;
            }
        } else {
            k.set(&RATE, track.rate);
            k.set(&CHANNELS, track.channels);
            k.set(&PER_SECOND, 16_000);
            let mut bits = if matches!(track.codec, Codec::Aac | Codec::Mp3) { 16 } else { 32 };
            if let (Codec::Flac, Some(s)) = (track.codec, track.extra.first_chunk::<34>()) {
                // Rate, channels and bits are 20, 3 and 5 bits long; the longest block comes earlier.
                bits = ((s[12] as u32 & 1) << 4 | s[13] as u32 >> 4) + 1;
                k.set(&FLAC_LONGEST, u16::from_be_bytes([s[2], s[3]]) as u32);
                k.set_bytes(&FLAC_SETUP, &[&[0x80, 0, 0, 34][..], s].concat());
            } else if let Some(s) = setup(track) {
                k.set_bytes(&SETUP, &s);
            }
            k.set(&BITS, bits);
            k.set(&BLOCK, if track.codec == Codec::Flac { track.channels * bits.div_ceil(8) } else { 1 });
        }
        // With one thread, whoever asks wants each picture at once.
        if track.codec == Codec::H264 || track.codec.video() && threads == 1 {
            // SAFETY: gives the decoder's own settings.
            if let Some(a) = Com::made(|p| unsafe { call!(t, 8, p => *mut P) }) {
                a.set(&AT_ONCE, 1);
                a.set(&THREADS, threads.clamp(1, 16) as u32);
            }
        }
        // SAFETY: the decoder keeps its own reference to the type.
        unsafe {
            if call!(t, 15, 0 => u32, k.0 => P, 0 => u32) < 0 {
                return Err("The decoder of Windows does not take this format.".into());
            }
            for begins in [0x1000_0000, 0x1000_0003] {
                call!(t, 23, begins => u32, 0 => usize);
            }
        }
        let mut d = Decoder { t, codec: track.codec, shape: None, place: None, spare: Spare::default(), heads, long, sent: 0, ending: false, failed: false, times: [0; 2], late: false, ahead: 0, colours: None, hurry: false };
        // Some want to know this before the first packet, others can only say it after that.
        d.agree();
        Ok(d)
    }

    /// The same as for the other kind of decoder.
    pub fn send(&mut self, p: Option<&Packet>) -> bool {
        const FULL: Hr = 0xc00d_36b5_u32 as Hr;
        let Some(p) = p else {
            self.ending = true;
            self.times[0] = self.times[1];
            // SAFETY: only a message.
            unsafe {
                call!(self.t, 23, 0x1000_0002 => u32, 0 => usize);
                call!(self.t, 23, 1 => u32, 0 => usize);
            }
            return true;
        };
        if p.data.is_empty() || p.data.len() > 1 << 28 {
            return true;
        }
        let room;
        let mut data = &p.data[..];
        if self.codec == Codec::H264 {
            let (b, needed) = apart(data, self.long, if self.sent == 0 || p.key { &self.heads } else { &[] });
            if self.hurry && !needed {
                return true;
            }
            room = b;
            data = &room;
        } else if self.codec == Codec::Vp9 {
            self.colours = vp9_colours(data).or(self.colours);
        }
        let Some((s, _)) = sample(data.len(), Some(data)) else {
            self.failed = true;
            return true;
        };
        if p.key {
            s.set(&CLEAN, 1);
        }
        // SAFETY: the decoder keeps its own reference to the sample. Times are in 100 ns.
        let r = unsafe {
            call!(s, 36, p.pts.saturating_mul(10) => i64);
            if p.dur > 0 {
                call!(s, 38, p.dur.saturating_mul(10) => i64);
            }
            call!(self.t, 24, 0 => u32, s.0 => P, 0 => u32)
        };
        if r == FULL {
            return false;
        }
        self.times = [if self.sent == 0 { p.pts } else { self.times[1] }, p.pts];
        self.sent = self.sent.saturating_add(1);
        self.failed |= r < 0;
        true
    }

    pub fn take(&mut self) -> Step {
        const MORE: Hr = 0xc00d_6d72_u32 as Hr;
        const CHANGED: Hr = 0xc00d_6d61_u32 as Hr;
        const NO_TYPE: Hr = 0xc00d_6d60_u32 as Hr;
        if std::mem::take(&mut self.failed) {
            return Step::Failed;
        }
        // It may have to say several times what comes now.
        for _ in 0..8 {
            if self.shape.is_none() && !self.agree() {
                return Step::Failed;
            }
            let mut o = Out { stream: 0, sample: self.place.as_ref().map_or(null_mut(), |p| p.0.0), status: 0, events: null_mut() };
            // SAFETY: there is one place for one stream, as large as the decoder wants it. What
            // it leaves there of its own is ours.
            let r = unsafe {
                if let Some((s, b)) = &self.place {
                    call!(s, 20);
                    call!(b, 6, 0 => u32);
                }
                let mut status = 0;
                call!(self.t, 25, 0 => u32, 1 => u32, &mut o => *mut Out, &mut status => *mut u32)
            };
            drop((!o.events.is_null()).then(|| Com(o.events)));
            let own = (self.place.is_none() && !o.sample.is_null()).then(|| Com(o.sample));
            match r {
                0.. => {
                    let Some(s) = own.as_ref().or(self.place.as_ref().map(|p| &p.0)) else { return Step::Failed };
                    match read(s, self.shape.unwrap(), &self.spare) {
                        Some(mut f) => {
                            match &mut f {
                                Frame::Film(f) => {
                                    if let Some((hd, full)) = self.colours {
                                        (f.hd, f.layout.full) = (hd, full);
                                    }
                                }
                                Frame::Sound { pts, .. } => {
                                    if std::mem::take(&mut self.late) && *pts >= self.times[1] {
                                        self.ahead = *pts - self.times[0];
                                    }
                                    *pts -= self.ahead;
                                }
                            }
                            return Step::Frame(f);
                        }
                        None => return Step::Failed,
                    }
                }
                MORE => {
                    // With Vorbis the first packet has nothing of its own to give.
                    self.late |= self.sent == 1 && self.codec != Codec::Vorbis;
                    return if self.ending { Step::End } else { Step::More };
                }
                CHANGED | NO_TYPE => self.shape = None,
                _ => return Step::Failed,
            }
        }
        Step::Failed
    }

    /// Settles in which form the decoder hands out what it makes, and gets room for it.
    fn agree(&mut self) -> bool {
        let video = self.codec.video();
        let mut best: Option<(u32, Com)> = None;
        for i in 0..64 {
            // SAFETY: gives a type, or nothing after the last one.
            let Some(k) = Com::made(|p| unsafe { call!(self.t, 14, 0 => u32, i => u32, p => *mut P) }) else { break };
            let rank = match k.id(&SUBTYPE) {
                Some(NV12) if video => 0,
                Some(P010) if video => 1,
                Some(FLOAT) if !video => 0,
                Some(PCM) if !video => match k.num(&BITS) {
                    Some(32) => 1,
                    Some(24) => 2,
                    Some(16) => 3,
                    _ => continue,
                },
                _ => continue,
            };
            if best.as_ref().is_none_or(|b| rank < b.0) {
                best = Some((rank, k));
            }
        }
        let Some((rank, k)) = best else { return false };
        // SAFETY: the decoder keeps its own reference to the type.
        if unsafe { call!(self.t, 16, 0 => u32, k.0 => P, 0 => u32) } < 0 {
            return false;
        }
        self.shape = shape(&k, video, rank > 0);
        let mut info = [0u32; 3];
        // SAFETY: writes three numbers: flags, size and alignment.
        if unsafe { call!(self.t, 7, 0 => u32, info.as_mut_ptr() => *mut u32) } < 0 {
            self.shape = None;
        }
        self.place = None;
        const BRINGS: u32 = 0x100;
        if info[0] & BRINGS == 0 {
            // Decoders for sound do not always say how much they need.
            self.place = sample((info[1] as usize).max(if video { 0 } else { 1 << 18 }), None);
            if self.place.is_none() {
                self.shape = None;
            }
        }
        self.shape.is_some()
    }

    pub fn flush(&mut self) {
        // SAFETY: only a message.
        unsafe { call!(self.t, 23, 0 => u32, 0 => usize) };
        (self.sent, self.ending, self.failed, self.late, self.ahead) = (0, false, false, false, 0);
    }
}

/// A sample with a buffer of this size in it, which is filled if there is something for it.
fn sample(n: usize, from: Option<&[u8]>) -> Option<(Com, Com)> {
    let f = api()?;
    let n = u32::try_from(n).ok().filter(|n| *n <= 1 << 30)?.max(1);
    // SAFETY: both functions give new objects; the buffer has at least `n` bytes, for which it is
    // locked, and the sample keeps its own reference to it.
    unsafe {
        let s = Com::made(|p| (f.MFCreateSample)(p))?;
        let b = Com::made(|p| (f.MFCreateAlignedMemoryBuffer)(n, 63, p))?;
        if let Some(d) = from {
            let mut to = null_mut::<u8>();
            if call!(b, 3, &mut to => *mut *mut u8, null_mut() => *mut u32, null_mut() => *mut u32) < 0 {
                return None;
            }
            to.copy_from_nonoverlapping(d.as_ptr(), d.len().min(n as usize));
            call!(b, 4);
            call!(b, 6, d.len() as u32 => u32);
        }
        (call!(s, 42, b.0 => P) >= 0).then_some((s, b))
    }
}

fn shape(k: &Com, video: bool, second: bool) -> Option<Shape> {
    if !video {
        let (channels, rate) = (k.num(&CHANNELS)? as usize, k.num(&RATE)?);
        return ((1..=8).contains(&channels) && (1000..=384_000).contains(&rate)).then_some(Shape::Sound { channels, rate, bits: if second { k.num(&BITS)? } else { 0 } });
    }
    let (w, h) = k.two(&SIZE)?;
    if w < 1 || h < 1 || w > 16384 || h > 16384 {
        return None;
    }
    let line = k.num(&STRIDE).map(|l| l as i32).filter(|l| *l > 0).map_or(w as usize * if second { 2 } else { 1 }, |l| l as usize);
    // Only a part of what is stored may be meant to be seen: fractions and whole numbers of the
    // first column and row, then width and height.
    let (mut size, mut from) = ((w, h), (0, 0));
    if let Some(a) = k.bytes::<16>(&APERTURE) {
        let short = |i: usize| i16::from_le_bytes([a[i], a[i + 1]]).max(0) as u32;
        let long = |i: usize| i32::from_le_bytes(a[i..i + 4].try_into().unwrap()).max(0) as u32;
        // Colours are stored for two pixels at a time.
        let ((x, y), (sw, sh)) = ((short(2) & !1, short(6) & !1), (long(8), long(12)));
        if sw > 0 && sh > 0 && x + sw <= w && y + sh <= h {
            (size, from) = ((sw, sh), (x as usize, y as usize));
        }
    }
    let hd = match k.num(&MATRIX) {
        Some(1 | 4 | 5) => Some(true),
        Some(2 | 3) => Some(false),
        _ => None,
    };
    Some(Shape::Film { size, from, line, rows: h as usize, deep: second, hd, full: k.num(&RANGE) == Some(1) })
}

/// Copies what is in a sample.
fn read(s: &Com, shape: Shape, spare: &Spare) -> Option<Frame> {
    let mut time = 0i64;
    // SAFETY: the buffer is locked for as long as its bytes are read, of which there are `n`.
    unsafe {
        let pts = if call!(s, 35, &mut time => *mut i64) >= 0 { time.div_euclid(10) } else { i64::MIN };
        let b = Com::made(|p| call!(s, 41, p => *mut P))?;
        let (mut from, mut n) = (null_mut::<u8>(), 0u32);
        if call!(b, 3, &mut from => *mut *mut u8, null_mut() => *mut u32, &mut n => *mut u32) < 0 || from.is_null() {
            return None;
        }
        let f = copy(std::slice::from_raw_parts(from, n as usize), pts, shape, spare);
        call!(b, 4);
        f
    }
}
fn copy(d: &[u8], pts: Us, shape: Shape, spare: &Spare) -> Option<Frame> {
    match shape {
        Shape::Sound { channels, rate, bits } => {
            let samples = match bits {
                0 => d.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect(),
                16 => d.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as f32 / 32768.).collect(),
                24 => d.as_chunks::<3>().0.iter().map(|b| i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.).collect(),
                _ => d.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b) as f32 / 2147483648.).collect(),
            };
            Some(Frame::Sound { pts, channels, rate, samples })
        }
        Shape::Film { size, from: (x, y), line, rows, deep, hd, full } => {
            let (w, h) = (size.0 as usize, size.1 as usize);
            let to = w.next_multiple_of(2);
            let mut data = spare.lock().unwrap_or_else(|e| e.into_inner()).pop().unwrap_or_default();
            data.resize(to * (h + h.div_ceil(2)), 0);
            let (bright, colours) = data.split_at_mut(to * h);
            let each = if deep { 2 } else { 1 };
            for (o, at, n) in bright.chunks_exact_mut(to).zip(y..).map(|(o, y)| (o, y, w)).chain(colours.chunks_exact_mut(to).zip(rows + y / 2..).map(|(o, y)| (o, y, to))) {
                let s = d.get(at * line + x * each..)?;
                if deep {
                    // The upper half of a number is all that is shown.
                    let s = s.get(..n * 2)?;
                    o[..n].iter_mut().zip(s.as_chunks::<2>().0).for_each(|(o, s)| *o = s[1]);
                } else {
                    o[..n].copy_from_slice(s.get(..n)?);
                }
            }
            Some(Frame::Film(Film { pts, size, line: to, data, spare: spare.clone(), hd, layout: Layout { sub: (1, 1), bits: 8, mixed: true, grey: false, full } }))
        }
    }
}

/// What the decoders for sound want to know about a track, each in its own form.
fn setup(t: &Track) -> Option<Vec<u8>> {
    Some(match t.codec {
        // Whether the packets are bare (0) or have headers (1), and nothing about profiles.
        Codec::Aac => [&[t.extra.is_empty() as u8][..], &[0; 11], &t.extra].concat(),
        Codec::Mp3 => vec![1, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0],
        Codec::Vorbis => vorbis(t)?,
        _ => t.extra.clone(),
    })
}
/// The three headers of Vorbis in the form that Windows gives them.
fn vorbis(t: &Track) -> Option<Vec<u8>> {
    let mut r = Bytes(&t.extra);
    (r.u8()? == 2).then_some(())?;
    let mut long = || {
        let mut n = 0;
        loop {
            let v = r.u8()? as usize;
            n += v;
            if v < 255 {
                return Some(n);
            }
        }
    };
    let (a, b) = (long()?, long()?);
    let c = r.0.len().checked_sub(a.checked_add(b)?)?;
    let mut o = vec![];
    for v in [t.channels, t.rate, 32, a as u32, b as u32, c as u32] {
        o.extend(v.to_le_bytes());
    }
    o.extend(r.0);
    Some(o)
}

const MARK: [u8; 4] = [0, 0, 0, 1];
/// The headers in the description of an H.264 track, each behind a mark, and how many bytes in
/// front of the parts of a packet say how long they are.
fn parts(b: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut r = Bytes(b.get(4..)?);
    let long = (r.u8()? & 3) as usize + 1;
    let mut o = vec![];
    for few in [31, 255] {
        for _ in 0..r.u8()? & few {
            let n = r.u16()? as usize;
            o.extend(MARK);
            o.extend(r.take(n)?);
        }
    }
    Some((o, long))
}
/// What the first picture in a packet of VP9 says about its colours, if it is a key: whether they
/// are those of high definition, as far as that is known, and whether they use the full range.
fn vp9_colours(b: &[u8]) -> Option<(Option<bool>, bool)> {
    // What is missing at the end of a short one counts as nothing.
    let mut v = [0; 8];
    v.iter_mut().zip(b).for_each(|(v, b)| *v = *b);
    let (v, mut at) = (u64::from_be_bytes(v), 0);
    let mut bits = |n: u32| {
        at += n;
        v >> (64 - at) & ((1 << n) - 1)
    };
    // The profile's lower bit comes first. Shown again, a delta or without the mark: nothing new.
    let (mark, profile) = (bits(2), bits(1) | bits(1) << 1);
    if mark != 2 || profile == 3 || bits(2) != 0 {
        return None;
    }
    // Whether it is seen, and how it deals with losses. Then comes a mark again.
    bits(2);
    if bits(24) != 0x49_8342 {
        return None;
    }
    if profile == 2 {
        // Ten or twelve bits.
        bits(1);
    }
    let hd = match bits(3) {
        2 | 5 => Some(true),
        1 | 3 | 4 => Some(false),
        _ => None,
    };
    Some((hd, bits(1) == 1))
}
/// A packet of H.264 with marks instead of lengths between its parts and `heads` in front. Also
/// says whether other pictures may need this one.
fn apart(b: &[u8], long: usize, heads: &[u8]) -> (Vec<u8>, bool) {
    let mut o = Vec::with_capacity(heads.len() + b.len() + 64);
    o.extend(heads);
    if long == 0 {
        o.extend(b);
        return (o, true);
    }
    let (mut r, mut needed, mut any) = (Bytes(b), false, false);
    while let Some(n) = r.num(long) {
        // What is left of a damaged packet is still better than nothing.
        let p = r.take((n as usize).min(r.0.len())).unwrap_or(&[]);
        let Some(first) = p.first() else { continue };
        if matches!(first & 31, 1..=5) {
            any = true;
            needed |= first & 0x60 != 0;
        }
        o.extend(MARK);
        o.extend(p);
    }
    (o, needed || !any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h264_gets_marks() {
        // One header of each kind, and lengths of two bytes.
        let about = [1, 100, 0, 30, 0xfd, 0xe1, 0, 3, 0x67, 1, 2, 1, 0, 2, 0x68, 3];
        let (heads, long) = parts(&about).unwrap();
        assert_eq!((&heads[..], long), (&[0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 3][..], 2));
        assert!(parts(&about[..13]).is_none() && parts(&[1, 2]).is_none());
        // A picture that others need, and one that they do not.
        assert_eq!(apart(&[0, 2, 0x65, 9, 0, 1, 6], 2, &heads), ([&heads[..], &[0, 0, 0, 1, 0x65, 9, 0, 0, 0, 1, 6]].concat(), true));
        assert_eq!(apart(&[0, 2, 0x01, 9], 2, &[]), (vec![0, 0, 0, 1, 1, 9], false));
        // Shorter than it says, and with marks already.
        assert_eq!(apart(&[0, 200, 0x41, 9], 2, &[]), (vec![0, 0, 0, 1, 0x41, 9], true));
        assert_eq!(apart(&[0, 0, 1, 0x65], 0, &[7]), (vec![7, 0, 0, 1, 0x65], true));
    }

    #[test]
    fn vorbis_headers() {
        let t = |extra: Vec<u8>| Track { id: 1, codec: Codec::Vorbis, extra, size: (0, 0), pixel: (1, 1), turn: 0, rate: 44100, channels: 2 };
        let o = vorbis(&t([&[2, 2, 255, 1][..], &[7; 2], &[8; 256], &[9; 3]].concat())).unwrap();
        let n: Vec<u32> = o[..24].as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        assert_eq!((n, o.len()), (vec![2, 44100, 32, 2, 256, 3], 24 + 261));
        assert!(vorbis(&t(vec![2, 200, 3, 1])).is_none() && vorbis(&t(vec![])).is_none());
    }

    #[test]
    fn colours_in_vp9() {
        // Mark, profile 0, a key that is seen; then the mark, two for high definition and the full range.
        let head = |colours: u32| [&[0b1000_0010, 0x49, 0x83, 0x42][..], &[(colours << 4) as u8, 0, 0, 0]].concat();
        assert_eq!(vp9_colours(&head(0b0101)), Some((Some(true), true)));
        assert_eq!(vp9_colours(&head(0b0010)), Some((Some(false), false)));
        assert_eq!(vp9_colours(&head(0)), Some((None, false)));
        assert_eq!((vp9_colours(&[0b1000_0110, 0x49, 0x83, 0x42, 0]), vp9_colours(&[0x82]), vp9_colours(&[])), (None, None, None));
    }

    #[test]
    fn only_what_is_meant_to_be_seen() {
        // Rows of eight bytes, six of them stored; the picture is 3 x 2 from the third column and row on.
        let d: Vec<u8> = (0..72).collect();
        let s = |deep| Shape::Film { size: (3, 2), from: (2, 2), line: 8, rows: 6, deep, hd: None, full: false };
        let Some(Frame::Film(f)) = copy(&d, 5, s(false), &Spare::default()) else { panic!() };
        assert_eq!((f.row(0, 0), f.row(0, 1), f.row(1, 0)), (&[18, 19, 20][..], &[26, 27, 28][..], &[58, 59, 60, 61][..]));
        // Beyond the last row comes the last row again.
        assert_eq!((f.row(0, 9), f.row(1, 9)), (f.row(0, 1), f.row(1, 0)));
        let Some(Frame::Film(f)) = copy(&d, 5, s(true), &Spare::default()) else { panic!() };
        assert_eq!((f.row(0, 0), f.row(1, 0)), (&[21, 23, 25][..], &[61, 63, 65, 67][..]));
        assert!(copy(&d[..60], 5, s(false), &Spare::default()).is_none());
    }

    #[test]
    fn numbers_become_sound() {
        let of = |bits, d: &[u8]| match copy(d, 0, Shape::Sound { channels: 1, rate: 8000, bits }, &Spare::default()) {
            Some(Frame::Sound { samples, .. }) => samples,
            _ => panic!(),
        };
        assert_eq!((of(16, &[0, 0x40, 0, 0x80]), of(24, &[0, 0, 0x40, 0, 0, 0x80])), (vec![0.5, -1.], vec![0.5, -1.]));
        assert_eq!((of(32, &[0, 0, 0, 0x40]), of(0, &0.25f32.to_le_bytes())), (vec![0.5], vec![0.25]));
    }
}
