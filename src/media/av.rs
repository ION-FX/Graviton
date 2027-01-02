//! Decoding with the FFmpeg libraries of the system (versions 4 to 9), which are loaded when they
//! are first needed. Only the parts of their structures that all of these versions agree on are
//! touched; everything else goes through functions and named options.
//!
//! What they cannot do, or all of it if they are missing, is left to others. On Windows these are its
//! own decoders, see `mf`. After that comes a small FFmpeg that Graviton's packages have with them,
//! with nothing but what may be given away without paying for patents: see tools/build-media.sh.
#[cfg(windows)]
use super::mf;
use super::*;
use std::ffi::{c_char, c_int, c_void, CStr};
#[cfg(unix)]
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;

#[cfg(unix)]
extern "C" {
    fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}
/// A library that stays loaded.
pub struct Dl(*mut c_void);
#[cfg(unix)]
impl Dl {
    pub fn open(name: &str) -> Option<Dl> {
        Dl::load(CString::new(name).ok()?)
    }
    /// The one in this file, and no other.
    fn file(at: &Path) -> Option<Dl> {
        use std::os::unix::ffi::OsStrExt;
        Dl::load(CString::new(at.as_os_str().as_bytes()).ok().filter(|_| at.is_absolute())?)
    }
    fn load(n: CString) -> Option<Dl> {
        const NOW: c_int = 2;
        // SAFETY: loading runs the initialisers of a library that the system's owner installed.
        let p = unsafe { dlopen(n.as_ptr(), NOW) };
        (!p.is_null()).then_some(Dl(p))
    }
    pub fn get(&self, name: &CStr) -> *mut c_void {
        // SAFETY: the handle is valid for good.
        unsafe { dlsym(self.0, name.as_ptr()) }
    }
}
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(lib: *mut c_void, name: *const u8) -> *mut c_void;
}
#[cfg(windows)]
impl Dl {
    pub fn open(name: &str) -> Option<Dl> {
        use std::os::windows::ffi::OsStrExt;
        // With a full path, altered search order also looks beside the DLL for the libraries it needs.
        if let Some(full) = std::env::current_exe().ok().and_then(|exe| {
            let p = exe.parent()?.join(name);
            p.is_file().then_some(p)
        }) {
            let w: Vec<u16> = full.as_os_str().encode_wide().chain(Some(0)).collect();
            const ALTERED_SEARCH: u32 = 0x0000_0008;
            // SAFETY: NUL-terminated wide path; Windows owns the loaded module from then on.
            let p = unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), ALTERED_SEARCH) };
            if !p.is_null() {
                return Some(Dl(p));
            }
        }
        // Bare names search the folder of graviton.exe, the system folders and PATH.
        let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        // SAFETY: NUL-terminated wide name; Windows owns the loaded module from then on.
        let p = unsafe { LoadLibraryW(w.as_ptr()) };
        (!p.is_null()).then_some(Dl(p))
    }
    /// The one in this file, and no other. What it needs itself comes from Windows.
    fn file(at: &Path) -> Option<Dl> {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = at.as_os_str().encode_wide().chain(Some(0)).collect();
        const SYSTEM_ONLY: u32 = 0x800;
        // SAFETY: NUL-terminated wide path; Windows owns the loaded module from then on.
        let p = if at.is_absolute() { unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), SYSTEM_ONLY) } } else { null_mut() };
        (!p.is_null()).then_some(Dl(p))
    }
    /// A library that is a part of Windows, looked for nowhere else.
    pub fn system(name: &str) -> Option<Dl> {
        let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        const SYSTEM_ONLY: u32 = 0x800;
        // SAFETY: NUL-terminated wide name; Windows owns the loaded module from then on.
        let p = unsafe { LoadLibraryExW(w.as_ptr(), null_mut(), SYSTEM_ONLY) };
        (!p.is_null()).then_some(Dl(p))
    }
    pub fn get(&self, name: &CStr) -> *mut c_void {
        // SAFETY: the handle is valid for good; the symbol name ends in NUL.
        unsafe { GetProcAddress(self.0, name.as_ptr() as *const u8) }
    }
}

/// Functions of a library as a structure; `load` fails if one is missing.
macro_rules! functions {
    ($name:ident { $($f:ident: fn($($a:ty),*) $(-> $r:ty)?;)* }) => {
        #[allow(non_snake_case)]
        pub struct $name { $(pub $f: unsafe extern "C" fn($($a),*) $(-> $r)?),* }
        impl $name {
            pub fn load(from: &[crate::media::av::Dl]) -> Option<$name> {
                Some($name { $($f: {
                    let name = std::ffi::CStr::from_bytes_with_nul(concat!(stringify!($f), "\0").as_bytes()).ok()?;
                    let p = from.iter().map(|l| l.get(name)).find(|p| !p.is_null())?;
                    // SAFETY: the signatures are those of the library's public interface.
                    unsafe { std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "C" fn($($a),*) $(-> $r)?>(p) }
                }),* })
            }
        }
    };
}
pub(crate) use functions;

type P = *mut c_void;
functions!(Api {
    avcodec_descriptor_get_by_name: fn(*const c_char) -> *const c_int;
    avcodec_find_decoder: fn(c_int) -> P;
    avcodec_find_decoder_by_name: fn(*const c_char) -> P;
    avcodec_alloc_context3: fn(P) -> P;
    avcodec_free_context: fn(*mut P);
    avcodec_parameters_alloc: fn() -> *mut Parameters;
    avcodec_parameters_free: fn(*mut *mut Parameters);
    avcodec_parameters_to_context: fn(P, *const Parameters) -> c_int;
    avcodec_open2: fn(P, P, *mut P) -> c_int;
    avcodec_send_packet: fn(P, *const PacketHead) -> c_int;
    avcodec_receive_frame: fn(P, *mut FrameHead) -> c_int;
    avcodec_flush_buffers: fn(P);
    av_packet_alloc: fn() -> *mut PacketHead;
    av_packet_free: fn(*mut *mut PacketHead);
    av_packet_unref: fn(*mut PacketHead);
    av_new_packet: fn(*mut PacketHead, c_int) -> c_int;
    av_frame_alloc: fn() -> *mut FrameHead;
    av_frame_free: fn(*mut *mut FrameHead);
    av_mallocz: fn(usize) -> P;
    av_opt_set_int: fn(P, *const c_char, i64, c_int) -> c_int;
    av_opt_set: fn(P, *const c_char, *const c_char, c_int) -> c_int;
    av_opt_get_int: fn(P, *const c_char, c_int, *mut i64) -> c_int;
    av_get_pix_fmt: fn(*const c_char) -> c_int;
    av_log_set_level: fn(c_int);
});

/// Start of `AVCodecParameters`.
#[repr(C)]
pub struct Parameters {
    kind: c_int,
    codec: c_int,
    tag: u32,
    extra: *mut u8,
    extra_len: c_int,
}
/// Start of `AVPacket`.
#[repr(C)]
pub struct PacketHead {
    buf: P,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
    stream: c_int,
    flags: c_int,
}
/// Start of `AVFrame`. Up to version 7 there is one more field before the picture type, but
/// alignment puts the time in the same place without it.
#[repr(C)]
pub struct FrameHead {
    data: [*mut u8; 8],
    line: [c_int; 8],
    more: *mut *mut u8,
    w: c_int,
    h: c_int,
    samples: c_int,
    format: c_int,
    _kind: [c_int; 4],
    pts: i64,
}

pub struct Lib {
    f: Api,
    /// Pixel formats and how to read them; their numbers differ between versions.
    formats: Vec<(c_int, Layout)>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// How much smaller the colour planes are, as shifts.
    pub sub: (u32, u32),
    /// Two bytes per sample, of which this many bits count.
    pub bits: u8,
    /// Both colours in one plane.
    pub mixed: bool,
    /// Nothing but brightness.
    pub grey: bool,
    pub full: bool,
}

#[cfg(unix)]
const NAMES: [(&str, &str, &str); 6] = [("libavcodec.so.63", "libavutil.so.61", "9"), ("libavcodec.so.62", "libavutil.so.60", "8"), ("libavcodec.so.61", "libavutil.so.59", "7"), ("libavcodec.so.60", "libavutil.so.58", "6"), ("libavcodec.so.59", "libavutil.so.57", "5"), ("libavcodec.so.58", "libavutil.so.56", "4")];
#[cfg(windows)]
const NAMES: [(&str, &str, &str); 6] = [("avcodec-63.dll", "avutil-61.dll", "9"), ("avcodec-62.dll", "avutil-60.dll", "8"), ("avcodec-61.dll", "avutil-59.dll", "7"), ("avcodec-60.dll", "avutil-58.dll", "6"), ("avcodec-59.dll", "avutil-57.dll", "5"), ("avcodec-58.dll", "avutil-56.dll", "4")];

/// The major version in the file name of an avcodec library on Linux or Windows.
fn avcodec_major(f: &str) -> Option<u32> {
    let rest = f.strip_prefix("libavcodec.so.").or_else(|| f.strip_prefix("avcodec-"))?;
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// Whether there is an FFmpeg in this folder.
#[cfg(windows)]
pub fn is_in(dir: &Path) -> bool {
    NAMES.iter().any(|n| dir.join(n.0).is_file())
}

/// The number in the name of a library that is newer than all those known here.
fn newer(files: impl Iterator<Item = String>) -> Option<u32> {
    let known = avcodec_major(NAMES[0].0)?;
    files.filter_map(|f| avcodec_major(&f)).filter(|n| *n > known).max()
}
#[cfg(unix)]
fn too_new() -> Option<u32> {
    let dirs = ["/usr/lib", "/usr/lib64", "/usr/local/lib", &format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH)];
    newer(dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()))
}
#[cfg(windows)]
fn too_new() -> Option<u32> {
    let mut dirs = vec![];
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
        dirs.push(d);
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    newer(dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()))
}

/// The same with the command for this system, as far as it is known.
#[cfg(windows)]
pub fn missing() -> String {
    MISSING.into()
}
/// The same with the command for this system, as far as it is known.
#[cfg(unix)]
pub fn missing() -> String {
    if let Some(n) = too_new() {
        return format!("This video cannot be played: the FFmpeg on this computer (libavcodec {n}) is newer than this version of Graviton knows. A newer Graviton is needed.");
    }
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let how = install(&os);
    if how.is_empty() { MISSING.into() } else { format!("To play this, Graviton needs FFmpeg. Install it with: {how} \u{2013} then start Graviton again.") }
}
#[cfg(any(unix, test))]
fn install(os: &str) -> &'static str {
    let ids: Vec<&str> = os.lines().filter_map(|l| l.strip_prefix("ID=").or(l.strip_prefix("ID_LIKE="))).flat_map(|l| l.trim_matches('"').split(' ')).collect();
    let is = |n: &str| ids.iter().any(|i| i.starts_with(n));
    if is("debian") || is("ubuntu") {
        "sudo apt install ffmpeg"
    } else if is("arch") {
        "sudo pacman -S ffmpeg"
    } else if is("fedora") {
        "sudo dnf install ffmpeg-free"
    } else if is("opensuse") || is("suse") {
        "sudo zypper install ffmpeg"
    } else {
        ""
    }
}

/// Which FFmpeg is used, or why there is none.
#[cfg(unix)]
pub fn state() -> String {
    let own = if ours().is_some() { "Graviton's own free decoders" } else { "" };
    let and = |t: String| if own.is_empty() { t } else { format!("{own}; {t}") };
    if lib().is_some() {
        // The first one that opens is the one in use.
        return and(NAMES.iter().find(|n| Dl::open(n.0).is_some()).map_or("FFmpeg".into(), |n| format!("FFmpeg {} ({})", n.2, n.0)));
    }
    let mut why = vec![];
    for (c, u, version) in NAMES {
        for n in [c, u] {
            if Dl::open(n).is_none() {
                // SAFETY: the text stays valid until the next call of these functions.
                let e = unsafe { let e = dlerror(); if e.is_null() { continue } else { CStr::from_ptr(e).to_string_lossy().into_owned() } };
                // The library itself being absent is the normal case.
                if !(e.starts_with(n) && e.contains("No such file")) {
                    why.push(e);
                }
            } else {
                why.push(format!("{n} of FFmpeg {version} is there"));
            }
        }
    }
    if let Some(n) = too_new() {
        why.push(format!("libavcodec.so.{n} is newer than this version of Graviton knows"));
    }
    and(if why.is_empty() { "no FFmpeg libraries (libavcodec.so.58 to 63) are installed".into() } else { format!("FFmpeg cannot be used: {}", why.join("; ")) })
}

#[cfg(windows)]
pub fn state() -> String {
    let own = format!("{}{}", if mf::any() { "the decoders of Windows" } else { "no decoders in Windows" }, if ours().is_some() { ", Graviton's own free decoders" } else { "" });
    if lib().is_some() {
        return NAMES.iter().find(|n| Dl::open(n.0).is_some()).map_or("FFmpeg".into(), |n| format!("FFmpeg {} ({}), {own}", n.2, n.0));
    }
    // The browser only tells a tab about folders with an FFmpeg in them.
    if crate::apart::cage::inside() && std::env::var_os("PATH").is_some() {
        return format!("{own}; the FFmpeg on this computer is not used, as tabs that are locked in cannot open it");
    }
    let mut why = vec![];
    for (c, u, version) in NAMES {
        let (a, b) = (Dl::open(c).is_some(), Dl::open(u).is_some());
        if a || b {
            why.push(format!("{c} {} and {u} {} (FFmpeg {version})", if a { "is there" } else { "is missing" }, if b { "is there" } else { "is missing" }));
        }
    }
    if let Some(n) = too_new() {
        why.push(format!("avcodec-{n}.dll is newer than this version of Graviton knows"));
    }
    if why.is_empty() { own } else { format!("{own}; FFmpeg cannot be used: {}", why.join("; ")) }
}

/// The FFmpeg of the system.
pub fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| crate::util::timed("loading FFmpeg", || NAMES.iter().find_map(|(c, u, version)| Lib::load(&[Dl::open(c)?, Dl::open(u)?], &format!("{c} of FFmpeg {version}"))))).as_ref()
}

static AT: OnceLock<Option<PathBuf>> = OnceLock::new();
/// A tab hears from the browser where it can open it.
#[cfg(windows)]
pub fn ours_is(at: Option<PathBuf>) {
    let _ = AT.set(at);
}
/// Where the file with the free decoders is, if Graviton came with it: next to the program, or in the
/// folder for libraries that belongs to the one with the program. Asked before the lock closes, as
/// that has to leave it open.
pub fn ours_at() -> Option<&'static Path> {
    AT.get_or_init(|| ours_of(std::env::current_exe().ok()?.parent()?)).as_deref()
}
pub fn ours_of(dir: &Path) -> Option<PathBuf> {
    // Windows has no such folder, and what is in one of that name there has nothing to do with Graviton.
    let far = dir.parent().filter(|_| cfg!(unix)).map(|d| d.join("lib/graviton").join(OURS));
    [Some(dir.join(OURS)), far].into_iter().flatten().find(|p| p.is_file())
}
pub const OURS: &str = if cfg!(windows) { "graviton-media.dll" } else { "graviton-media.so" };
fn ours() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| crate::util::timed("loading the free decoders", || Lib::load(&[Dl::file(ours_at()?)?], "Graviton's own free decoders"))).as_ref()
}

/// The library for this. The system's comes first: its owner may have a better one, and takes care of
/// it. The same goes for Windows, whose decoders are meant if there is none here.
fn with(c: Codec) -> Option<&'static Lib> {
    let l = lib().filter(|l| l.plays(c));
    #[cfg(windows)]
    if l.is_none() && mf::plays(c) {
        return None;
    }
    l.or_else(|| ours().filter(|l| l.plays(c)))
}

impl Lib {
    fn load(from: &[Dl], what: &str) -> Option<Lib> {
        let f = Api::load(from)?;
        let mut formats = vec![];
        for (name, sub, bits, mixed, full) in [
            (c"yuv420p", (1, 1), 8, false, false),
            (c"yuvj420p", (1, 1), 8, false, true),
            (c"yuv422p", (1, 0), 8, false, false),
            (c"yuvj422p", (1, 0), 8, false, true),
            (c"yuv444p", (0, 0), 8, false, false),
            (c"yuvj444p", (0, 0), 8, false, true),
            (c"nv12", (1, 1), 8, true, false),
            (c"yuv420p10le", (1, 1), 10, false, false),
            (c"yuv422p10le", (1, 0), 10, false, false),
            (c"yuv444p10le", (0, 0), 10, false, false),
            (c"gray", (0, 0), 8, false, false),
            (c"gray10le", (0, 0), 10, false, false),
        ] {
            // SAFETY: only reads the name.
            let n = unsafe { (f.av_get_pix_fmt)(name.as_ptr()) };
            if n >= 0 {
                formats.push((n, Layout { sub, bits, mixed, grey: name.to_bytes().starts_with(b"gray"), full }));
            }
        }
        // Damaged streams are common and nobody reads the messages.
        unsafe { (f.av_log_set_level)(-8) };
        if crate::util::logs("media") {
            eprintln!("media: using {what}");
        }
        Some(Lib { f, formats })
    }
    fn decoder(&self, c: Codec) -> Option<(P, c_int)> {
        let name = match c {
            Codec::H264 => c"h264",
            Codec::Vp8 => c"vp8",
            Codec::Vp9 => c"vp9",
            Codec::Av1 => c"av1",
            Codec::Aac => c"aac",
            Codec::Opus => c"opus",
            Codec::Mp3 => c"mp3",
            Codec::Vorbis => c"vorbis",
            Codec::Flac => c"flac",
            Codec::Pcm(_) | Codec::Float => return None,
        };
        // SAFETY: a descriptor starts with the number of its codec.
        unsafe {
            let d = (self.f.avcodec_descriptor_get_by_name)(name.as_ptr());
            let id = d.as_ref().copied()?;
            // The library's own decoder for AV1 needs special hardware, and libaom is too slow.
            let p = if c == Codec::Av1 { (self.f.avcodec_find_decoder_by_name)(c"libdav1d".as_ptr()) } else { (self.f.avcodec_find_decoder)(id) };
            (!p.is_null()).then_some((p, id))
        }
    }
    pub fn plays(&self, c: Codec) -> bool {
        matches!(c, Codec::Pcm(_) | Codec::Float) || self.decoder(c).is_some()
    }
}

/// Whether this can be decoded here.
pub fn plays(c: Codec) -> bool {
    #[cfg(windows)]
    if mf::plays(c) {
        return true;
    }
    matches!(c, Codec::Pcm(_) | Codec::Float) || with(c).is_some()
}
/// Whether there are any decoders.
pub fn any() -> bool {
    #[cfg(windows)]
    if mf::any() {
        return true;
    }
    ours_at().is_some() || lib().is_some()
}
/// Why this cannot be played, for people.
pub fn why_not(c: Codec) -> String {
    if !any() {
        return MISSING.into();
    }
    let name = match c {
        Codec::H264 => "H.264",
        Codec::Aac => "AAC",
        _ => return format!("There is no decoder for {c:?} on this system."),
    };
    #[cfg(windows)]
    return format!("This edition of Windows has no decoder for {name}. The \u{201c}Media Feature Pack\u{201d} from Microsoft brings one: add it in the settings of Windows under Apps \u{2192} Optional features, and restart the computer.");
    #[cfg(unix)]
    return format!("Decoders for {name} need a licence and do not come with Graviton. {}", missing());
}

/// Tells people what is missing.
#[cfg(unix)]
pub const MISSING: &str = "Graviton needs the FFmpeg libraries for this, which are not installed. Install the package \u{201c}ffmpeg\u{201d} (or \u{201c}libavcodec\u{201d}) and start Graviton again.";
#[cfg(windows)]
pub const MISSING: &str = "To play videos, this edition of Windows needs the \u{201c}Media Feature Pack\u{201d} from Microsoft. Add it in the settings of Windows under Apps \u{2192} Optional features, and restart the computer.";

pub struct Decoder {
    by: By,
    pub track: Arc<Track>,
    /// What the options say about colours, once the first frame is there.
    colours: Option<(bool, bool)>,
    /// What came with the pictures about that, which counts for more.
    pub told: Option<(bool, bool)>,
    /// Missing until a packet has a second picture.
    veil: Option<Box<Veil>>,
}
enum By {
    Lib(Context),
    #[cfg(windows)]
    Windows(mf::Decoder),
}
/// An open decoder of the library.
struct Context {
    lib: &'static Lib,
    cx: P,
    pkt: *mut PacketHead,
}
// SAFETY: a context may be used by one thread at a time, which `&mut` sees to.
unsafe impl Send for Context {}

/// A decoded frame.
pub enum Raw {
    Lib(Counted),
    #[cfg(windows)]
    Windows(mf::Frame),
}
impl Raw {
    pub fn pts(&self) -> Us {
        match self {
            Raw::Lib(f) => f.head().pts,
            #[cfg(windows)]
            Raw::Windows(f) => f.pts(),
        }
    }
    pub fn size(&self) -> (u32, u32) {
        match self {
            Raw::Lib(f) => (f.head().w.max(0) as u32, f.head().h.max(0) as u32),
            #[cfg(windows)]
            Raw::Windows(f) => f.size(),
        }
    }
}

/// A frame that belongs to the library.
pub struct Counted {
    lib: &'static Lib,
    p: *mut FrameHead,
}
// SAFETY: frames are counted references to buffers that nobody writes to any more.
unsafe impl Send for Counted {}
// SAFETY: a shared one can only be read.
unsafe impl Sync for Counted {}
impl Drop for Counted {
    fn drop(&mut self) {
        // SAFETY: allocated by `av_frame_alloc` and freed once.
        unsafe { (self.lib.f.av_frame_free)(&mut self.p) }
    }
}
impl Counted {
    fn new(lib: &'static Lib) -> Option<Counted> {
        // SAFETY: no conditions.
        let p = unsafe { (lib.f.av_frame_alloc)() };
        (!p.is_null()).then_some(Counted { lib, p })
    }
    fn head(&self) -> &FrameHead {
        // SAFETY: not null, and the structure starts like this in every supported version.
        unsafe { &*self.p }
    }
}

/// A picture and how to read its colours.
pub struct Picture {
    pub raw: Raw,
    pub layout: Layout,
    /// The matrix of high definition instead of the older one.
    pub hd: bool,
    /// Quarters to turn it clockwise, and its size after that.
    pub turn: u8,
    pub shown: (u32, u32),
    /// Another one of the same size, whose brightness says how much of this one is seen.
    pub veil: Option<Box<Picture>>,
}
impl Picture {
    /// Row `y` of plane `i`.
    pub fn row(&self, i: usize, y: u32) -> &[u8] {
        let f = match &self.raw {
            Raw::Lib(f) => f,
            #[cfg(windows)]
            Raw::Windows(mf::Frame::Film(f)) => return f.row(i, y),
            #[cfg(windows)]
            Raw::Windows(_) => return &[],
        };
        let (h, l) = (f.head(), &self.layout);
        let (w, k) = ((h.w as u32), if i == 0 { (0, 0) } else { l.sub });
        let y = y.min((h.h as u32 - 1) >> k.1) as isize;
        let n = ((w + (1 << k.0) - 1) >> k.0) as usize * if l.bits > 8 { 2 } else { 1 } * if l.mixed && i > 0 { 2 } else { 1 };
        // SAFETY: the library's planes have this many rows of `line` bytes each, which `picture` checked.
        unsafe { std::slice::from_raw_parts(h.data[i].offset(y * h.line[i] as isize), n) }
    }
}

pub enum Step {
    /// Nothing until more packets arrive.
    More,
    End,
    Frame(Raw),
    Failed,
}

/// What decodes the second pictures of a track, and those that wait for the first ones.
struct Veil {
    dec: Decoder,
    ready: std::collections::VecDeque<Raw>,
}
impl Veil {
    fn take(&mut self) {
        while let Step::Frame(raw) = self.dec.take() {
            self.ready.push_back(raw);
            if self.ready.len() > 32 {
                self.ready.pop_front();
            }
        }
    }
    /// The one for the picture of that time.
    fn of(&mut self, pts: Us) -> Option<Picture> {
        while self.ready.front().is_some_and(|r| r.pts() < pts) {
            self.ready.pop_front();
        }
        let r = self.ready.pop_front_if(|r| r.pts() == pts)?;
        self.dec.picture(r)
    }
}

impl Decoder {
    pub fn new(track: &Arc<Track>, threads: i64) -> Result<Decoder, String> {
        #[cfg(windows)]
        if with(track.codec).is_none() {
            return Ok(Decoder { by: By::Windows(mf::Decoder::new(track, threads)?), track: track.clone(), colours: None, told: None, veil: None });
        }
        Ok(Decoder { by: By::Lib(Context::new(track, threads)?), track: track.clone(), colours: None, told: None, veil: None })
    }

    /// For still pictures, where Graviton's own library comes first: the decoder of Windows cannot do all kinds.
    pub fn still(track: &Arc<Track>) -> Option<Decoder> {
        let l = ours().filter(|l| l.plays(track.codec)).or_else(|| lib().filter(|l| l.plays(track.codec)));
        match l {
            Some(l) => Some(Decoder { by: By::Lib(Context::of(l, track, 1).ok()?), track: track.clone(), colours: None, told: None, veil: None }),
            None => Decoder::new(track, 1).ok(),
        }
    }

    /// Hands over a packet, or with `None` says that no more will come. False if it has to be
    /// tried again after taking frames out.
    pub fn send(&mut self, p: Option<&Packet>) -> bool {
        let taken = match &mut self.by {
            By::Lib(d) => d.send(p),
            #[cfg(windows)]
            By::Windows(d) => d.send(p),
        };
        if taken {
            self.send_veil(p);
        }
        taken
    }
    fn send_veil(&mut self, p: Option<&Packet>) {
        if let (None, Some(_)) = (&self.veil, p.and_then(|p| p.veil.as_ref())) {
            // With one thread each picture comes out at once.
            self.veil = Decoder::new(&self.track, 1).ok().map(|dec| Box::new(Veil { dec, ready: Default::default() }));
        }
        let Some(v) = &mut self.veil else { return };
        let p = match p {
            None => None,
            Some(Packet { veil: None, .. }) => return,
            Some(p) => Some(Packet { track: p.track.clone(), data: p.veil.clone().unwrap(), veil: None, ..*p }),
        };
        if !v.dec.send(p.as_ref()) {
            v.take();
            v.dec.send(p.as_ref());
        }
        v.take();
    }
    pub fn take(&mut self) -> Step {
        match &mut self.by {
            By::Lib(d) => d.take(),
            #[cfg(windows)]
            By::Windows(d) => match d.take() {
                mf::Step::More => Step::More,
                mf::Step::End => Step::End,
                mf::Step::Frame(f) => Step::Frame(Raw::Windows(f)),
                mf::Step::Failed => Step::Failed,
            },
        }
    }
    /// Whether the last piece of sound only comes once it hears that nothing follows. FFmpeg gives each
    /// piece at once.
    pub fn keeps(&self) -> bool {
        !matches!(self.by, By::Lib(_))
    }
    /// Forgets everything, to go on somewhere else.
    pub fn flush(&mut self) {
        if let Some(v) = &mut self.veil {
            v.ready.clear();
            v.dec.flush();
        }
        match &mut self.by {
            By::Lib(d) => d.flush(),
            #[cfg(windows)]
            By::Windows(d) => d.flush(),
        }
    }
    /// Leaves out frames that no other depends on.
    pub fn hurry(&mut self, on: bool) {
        if let Some(v) = &mut self.veil {
            v.dec.hurry(on);
        }
        match &mut self.by {
            By::Lib(d) => d.hurry(on),
            #[cfg(windows)]
            By::Windows(d) => d.hurry = on,
        }
    }

    pub fn picture(&mut self, raw: Raw) -> Option<Picture> {
        let (w, h) = raw.size();
        let (mut layout, says) = match (&raw, &self.by) {
            (Raw::Lib(f), By::Lib(d)) => {
                let l = d.layout(f.head())?;
                let says = self.colours.unwrap_or_else(|| {
                    let hd = match d.option(c"colorspace") {
                        Some(1 | 9) => true,
                        Some(4..=6) => false,
                        _ => h >= 720,
                    };
                    (hd, d.option(c"color_range") == Some(2))
                });
                (l, says)
            }
            #[cfg(windows)]
            (Raw::Windows(mf::Frame::Film(f)), _) => (f.layout, (f.hd.unwrap_or(h >= 720), f.layout.full)),
            #[cfg(windows)]
            _ => return None,
        };
        self.colours = Some(says);
        let (hd, full) = self.told.unwrap_or(says);
        layout.full |= full;
        let shown = self.track.shown((w, h));
        let veil = self.veil.as_mut().and_then(|v| v.of(raw.pts())).filter(|v| v.raw.size() == (w, h)).map(Box::new);
        Some(Picture { raw, layout, hd, turn: self.track.turn, shown, veil })
    }

    /// The samples of a frame as pairs, and their rate.
    pub fn samples(&mut self, raw: &Raw, out: &mut Vec<[f32; 2]>) -> Option<u32> {
        match (raw, &self.by) {
            (Raw::Lib(f), By::Lib(d)) => d.samples(f.head(), &self.track, out),
            #[cfg(windows)]
            (Raw::Windows(mf::Frame::Sound { channels, rate, samples, .. }), _) => {
                pairs(*channels, samples.len() / channels, |c, i| samples[i * channels + c], out);
                Some(*rate)
            }
            #[cfg(windows)]
            _ => None,
        }
    }
}

/// Puts `n` samples of `ch` channels, which `read` gives, on two loudspeakers.
fn pairs(ch: usize, n: usize, read: impl Fn(usize, usize) -> f32, out: &mut Vec<[f32; 2]>) {
    let clean = |v: f32| if v.is_finite() { v } else { 0. };
    out.reserve(n);
    out.extend((0..n).map(|i| match ch {
        1 => [clean(read(0, i)); 2],
        2 => [clean(read(0, i)), clean(read(1, i))],
        _ => {
            // Front, centre and surround on two loudspeakers.
            let c = read(2, i) * 0.707;
            let back = |s: usize| if ch >= 6 { read(4 + s, i) * 0.5 } else if ch >= 5 { read(3 + s, i) * 0.5 } else { 0. };
            [clean((read(0, i) + c + back(0)) * 0.6), clean((read(1, i) + c + back(1)) * 0.6)]
        }
    }));
}

impl Context {
    fn new(track: &Track, threads: i64) -> Result<Context, String> {
        Context::of(with(track.codec).ok_or_else(|| why_not(track.codec))?, track, threads)
    }
    fn of(lib: &'static Lib, track: &Track, threads: i64) -> Result<Context, String> {
        let (dec, id) = lib.decoder(track.codec).ok_or_else(|| why_not(track.codec))?;
        // SAFETY: the calls follow the library's documentation; what is allocated goes to `d`,
        // which frees it, or is freed right here.
        unsafe {
            let f = &lib.f;
            let d = Context { lib, cx: (f.avcodec_alloc_context3)(dec), pkt: (f.av_packet_alloc)() };
            let mut p = (f.avcodec_parameters_alloc)();
            if d.cx.is_null() || d.pkt.is_null() || p.is_null() {
                (f.avcodec_parameters_free)(&mut p);
                return Err("Out of memory.".into());
            }
            ((*p).kind, (*p).codec) = (!track.codec.video() as c_int, id);
            let n = track.extra.len();
            if n > 0 && n < 1 << 20 {
                // The library wants room behind it.
                let e = (f.av_mallocz)(n + 64).cast::<u8>();
                if !e.is_null() {
                    e.copy_from_nonoverlapping(track.extra.as_ptr(), n);
                    ((*p).extra, (*p).extra_len) = (e, n as c_int);
                }
            }
            let ok = (f.avcodec_parameters_to_context)(d.cx, p);
            (f.avcodec_parameters_free)(&mut p);
            let set = |k: &CStr, v: i64| {
                (f.av_opt_set_int)(d.cx, k.as_ptr(), v, 0);
            };
            set(c"threads", threads);
            if !track.codec.video() {
                set(c"ar", track.rate as i64);
                // One of these exists, depending on the version.
                set(c"ac", track.channels as i64);
                (f.av_opt_set)(d.cx, c"ch_layout".as_ptr(), if track.channels == 1 { c"mono" } else { c"stereo" }.as_ptr(), 0);
            }
            if ok < 0 || (f.avcodec_open2)(d.cx, dec, null_mut()) < 0 {
                return Err("The decoder could not be started.".into());
            }
            Ok(d)
        }
    }

    fn send(&mut self, p: Option<&Packet>) -> bool {
        const AGAIN: c_int = -11;
        let f = &self.lib.f;
        // SAFETY: the packet's buffer has the size that was asked for; the library copies or
        // counts what it keeps.
        unsafe {
            let Some(p) = p else {
                (f.avcodec_send_packet)(self.cx, null_mut());
                return true;
            };
            if p.data.is_empty() || p.data.len() > 1 << 28 || (f.av_new_packet)(self.pkt, p.data.len() as c_int) < 0 {
                return true;
            }
            let k = &mut *self.pkt;
            k.data.copy_from_nonoverlapping(p.data.as_ptr(), p.data.len());
            (k.pts, k.dts, k.flags) = (p.pts, p.dts, p.key as c_int);
            let r = (f.avcodec_send_packet)(self.cx, self.pkt);
            (f.av_packet_unref)(self.pkt);
            r != AGAIN
        }
    }

    fn take(&mut self) -> Step {
        const AGAIN: c_int = -11;
        const EOF: c_int = -0x2046_4f45;
        let Some(raw) = Counted::new(self.lib) else { return Step::Failed };
        // SAFETY: both are valid.
        match unsafe { (self.lib.f.avcodec_receive_frame)(self.cx, raw.p) } {
            0 => Step::Frame(Raw::Lib(raw)),
            AGAIN => Step::More,
            EOF => Step::End,
            _ => Step::Failed,
        }
    }

    fn flush(&mut self) {
        // SAFETY: the context is open.
        unsafe { (self.lib.f.avcodec_flush_buffers)(self.cx) }
    }
    fn hurry(&mut self, on: bool) {
        // SAFETY: only sets a field.
        unsafe { (self.lib.f.av_opt_set)(self.cx, c"skip_frame".as_ptr(), if on { c"noref" } else { c"default" }.as_ptr(), 0) };
    }
    fn option(&self, k: &CStr) -> Option<i64> {
        let mut v = 0;
        // SAFETY: writes one number.
        (unsafe { (self.lib.f.av_opt_get_int)(self.cx, k.as_ptr(), 0, &mut v) } >= 0).then_some(v)
    }

    /// How to read a picture, if it is as it should be.
    fn layout(&self, h: &FrameHead) -> Option<Layout> {
        let layout = self.lib.formats.iter().find(|f| f.0 == h.format)?.1;
        let planes = if layout.grey { 1 } else if layout.mixed { 2 } else { 3 };
        // Half of an odd width is rounded up, as `Picture::row` reads it.
        let wide = |i: usize| {
            let k = if i == 0 { 0 } else { layout.sub.0 };
            (((h.w + (1 << k) - 1) >> k) * if layout.bits > 8 { 2 } else { 1 } * if layout.mixed && i > 0 { 2 } else { 1 }) as i64
        };
        if h.w < 1 || h.h < 1 || h.w > 16384 || h.h > 16384 || (0..planes).any(|i| h.data[i].is_null() || (h.line[i] as i64) < wide(i)) {
            return None;
        }
        Some(layout)
    }

    fn samples(&self, h: &FrameHead, track: &Track, out: &mut Vec<[f32; 2]>) -> Option<u32> {
        let n = usize::try_from(h.samples).ok().filter(|n| *n <= 1 << 20)?;
        let rate = self.option(c"ar").filter(|r| (1000..=384_000).contains(r)).map_or(track.rate, |r| r as u32);
        // Formats: 0–4 have the channels side by side, 5–9 one plane for each.
        let split = (5..10).contains(&h.format);
        let width = [1, 2, 4, 4, 8][usize::try_from(h.format).ok()? % 5];
        let ch = if split { h.data.iter().take_while(|p| !p.is_null()).count() } else { track.channels.clamp(1, 8) as usize };
        // A size below zero would be a huge one as a `usize`.
        if ch == 0 || h.format > 9 || h.data[0].is_null() || h.line[0] < 0 || (h.line[0] as usize) < n * width * if split { 1 } else { ch } {
            return None;
        }
        let read = |c: usize, i: usize| -> f32 {
            let (p, i) = if split { (h.data[c], i) } else { (h.data[0], i * ch + c) };
            // SAFETY: the size of the planes was checked above; all of them have the same.
            unsafe {
                match width {
                    1 => (*p.add(i) as f32 - 128.) / 128.,
                    2 => p.cast::<i16>().add(i).read_unaligned() as f32 / 32768.,
                    4 if h.format % 5 == 2 => p.cast::<i32>().add(i).read_unaligned() as f32 / 2147483648.,
                    4 => p.cast::<f32>().add(i).read_unaligned(),
                    _ => p.cast::<f64>().add(i).read_unaligned() as f32,
                }
            }
        };
        pairs(ch, n, read, out);
        Some(rate)
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: both were allocated by the library, or are null, which it accepts.
        unsafe {
            (self.lib.f.avcodec_free_context)(&mut self.cx);
            (self.lib.f.av_packet_free)(&mut self.pkt);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_the_command() {
        use super::install as i;
        assert_eq!(i("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n"), "sudo apt install ffmpeg");
        assert_eq!(i("ID=cachyos\nID_LIKE=arch\n"), "sudo pacman -S ffmpeg");
        assert_eq!(i("ID=nobara\nID_LIKE=\"rhel centos fedora\"\n"), "sudo dnf install ffmpeg-free");
        assert_eq!(i("ID=nixos\n"), "");
    }
    #[test]
    fn finds_what_came_with_it() {
        let d = std::env::temp_dir().join(format!("graviton-ours-{}", std::process::id()));
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::create_dir_all(d.join("lib/graviton")).unwrap();
        let (bin, far) = (d.join("bin"), d.join("lib/graviton").join(super::OURS));
        assert_eq!(super::ours_of(&bin), None);
        std::fs::write(&far, "").unwrap();
        assert_eq!(super::ours_of(&bin), Some(far).filter(|_| cfg!(unix)));
        std::fs::write(bin.join(super::OURS), "").unwrap();
        assert_eq!(super::ours_of(&bin), Some(bin.join(super::OURS)));
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn sees_newer_versions() {
        let l = |f: &[&str]| super::newer(f.iter().map(|f| f.to_string()));
        assert_eq!(l(&["libavcodec.so.62", "libavcodec.so.63", "libavcodec.so.63.24.100", "libavcodec.so", "libavutil.so.99"]), None);
        assert_eq!(l(&["libavcodec.so.9", "libavcodec.so.64.1.100", "libavcodec.so.65"]), Some(65));
        assert_eq!(l(&["avcodec-63.dll", "avcodec-62.dll", "avutil-60.dll", "avcodec.dll"]), None);
        assert_eq!(l(&["avcodec-62.dll", "avcodec-64.dll", "avcodec-65.dll"]), Some(65));
    }
}
