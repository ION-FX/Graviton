//! What goes to servers and what pages have in a `Blob`: bytes, and files that the user has given to a
//! page. Those stay on the disk, whatever their size; only what is needed next is read.
use std::fs::File;
use std::io::{self, Error};
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[cfg(windows)]
use std::time::UNIX_EPOCH;

/// Seconds and nanoseconds since 1970 when a file was last changed.
#[cfg(unix)]
fn mtime(m: &std::fs::Metadata) -> (i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (m.mtime(), m.mtime_nsec())
}
#[cfg(windows)]
fn mtime(m: &std::fs::Metadata) -> (i64, i64) {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos() as i64))
}

/// Reads exactly `b` starting at `at`, without moving the file's own position.
#[cfg(unix)]
fn read_at_exact(f: &File, b: &mut [u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, b, at)
}
#[cfg(windows)]
fn read_at_exact(f: &File, mut b: &mut [u8], mut at: u64) -> io::Result<()> {
    while !b.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_read(f, b, at)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        b = &mut b[n..];
        at += n as u64;
    }
    Ok(())
}

/// Whether it is on a disk, and reading waits until there is something. The library ends the whole program if it
/// does not, and the process of a tab could send such a file.
#[cfg(windows)]
fn can_be_read(f: &File) -> bool {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetFileType(h: *mut c_void) -> u32;
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationFile(h: *mut c_void, status: *mut [usize; 2], to: *mut c_void, n: u32, what: u32) -> i32;
    }
    const DISK: u32 = 1;
    const MODE: u32 = 16;
    const WAITS: u32 = 0x10 | 0x20;
    let mut mode = 0u32;
    // SAFETY: only asks, and there is room for the answer. It may be something else than a file.
    unsafe { GetFileType(f.as_raw_handle()) == DISK && NtQueryInformationFile(f.as_raw_handle(), &mut [0; 2], (&mut mode as *mut u32).cast(), 4, MODE) >= 0 && mode & WAITS != 0 }
}

/// What is read at once.
pub const PIECE: usize = 64 << 10;
/// The most that is put into memory as a whole.
pub const WHOLE: u64 = 512 << 20;
/// How many files the user can give at once, and how many a page may have.
pub const MOST: usize = 4000;
/// How many parts a body can have.
pub const PARTS: usize = 100_000;

/// The numbers of the files that there are. They are drawn by lot: script knows its files by them, and must
/// not be able to tell which ones others have.
static NUMBERS: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// A file that is open for reading. Nobody who has it learns where it is.
#[derive(Debug)]
pub struct Given {
    /// Its number in this process, which no other one has as long as it is there. Never 0.
    pub no: u32,
    file: File,
    pub size: u64,
    /// When it was changed last.
    time: (i64, i64),
    /// For counting how many there are.
    _one: Option<Arc<()>>,
}
impl Given {
    pub fn new(file: File, one: Option<Arc<()>>) -> io::Result<Arc<Given>> {
        #[cfg(windows)]
        if !can_be_read(&file) {
            return Err(Error::other("not a file"));
        }
        let m = file.metadata()?;
        if !m.is_file() {
            return Err(Error::other("not a file"));
        }
        let no = loop {
            // Not the highest bit: script has such a number as a whole one, like those that were counted before.
            let n = crate::crypto::random(4).iter().fold(0u32, |n, b| n << 8 | *b as u32) >> 1;
            if n != 0 && NUMBERS.lock().unwrap().insert(n) {
                break n;
            }
        };
        Ok(Arc::new(Given { no, file, size: m.len(), time: mtime(&m), _one: one }))
    }
    /// Milliseconds since 1970.
    pub fn date(&self) -> i64 {
        self.time.0.saturating_mul(1000).saturating_add(self.time.1 / 1_000_000)
    }
    /// Fills `b` with what is there from `at` on. A file that has changed is not what the user has given.
    pub fn read(&self, b: &mut [u8], at: u64) -> io::Result<()> {
        let m = self.file.metadata()?;
        if (m.len(), mtime(&m)) != (self.size, self.time) {
            return Err(Error::other("the file has changed"));
        }
        read_at_exact(&self.file, b, at)
    }
    /// The same open file for another process.
    pub fn copy(&self) -> Option<OwnedFd> {
        self.file.try_clone().ok().map(Into::into)
    }
}
impl Drop for Given {
    fn drop(&mut self) {
        let _ = NUMBERS.lock().map(|mut l| l.remove(&self.no));
    }
}

/// Files on their way from one thread to another, for instance to a worker, each with the time and with how
/// many wrong numbers had been asked for by then; and how many there have been at all. Nobody says when they
/// have arrived.
struct Way(Vec<(Instant, u64, Arc<Given>)>, u64);
static WAY: Mutex<Way> = Mutex::new(Way(vec![], 0));
/// After so many wrong numbers a file is on its way no more: somebody tries them out. Nothing else asks for
/// a number that no file has, but a message from another process with files in it.
const GUESSES: u64 = 256;
impl Way {
    fn put(&mut self, g: &Arc<Given>) {
        let wrong = self.1;
        self.0.retain(|w| on_way(w, wrong) && !Arc::ptr_eq(&w.2, g));
        if self.0.len() >= MOST {
            self.0.remove(0);
        }
        self.0.push((Instant::now(), wrong, g.clone()));
    }
    /// Only what is on its way: a number alone, which script can make up, is no right to a file that the user
    /// has given to another page.
    fn get(&mut self, no: u32) -> Option<Arc<Given>> {
        let wrong = self.1;
        let g = self.0.iter().find(|w| w.2.no == no && on_way(w, wrong)).map(|w| w.2.clone());
        // 0 is what script has for a file that it did not get.
        self.1 += (g.is_none() && no != 0) as u64;
        g
    }
}
fn on_way(w: &(Instant, u64, Arc<Given>), wrong: u64) -> bool {
    w.0.elapsed() < Duration::from_secs(600) && wrong - w.1 < GUESSES
}
pub fn put(g: &Arc<Given>) {
    WAY.lock().unwrap().put(g)
}
pub fn get(no: u32) -> Option<Arc<Given>> {
    WAY.lock().unwrap().get(no)
}

#[derive(Clone, Debug)]
pub enum Part {
    Bytes(Arc<Vec<u8>>),
    /// `n` bytes from `at` on.
    File { file: Arc<Given>, at: u64, n: u64 },
    /// The same with the number that the file has in another process, which has sent it before this.
    Sent { no: u32, at: u64, n: u64 },
}
impl Part {
    fn len(&self) -> u64 {
        match self {
            Part::Bytes(b) => b.len() as u64,
            Part::File { n, .. } | Part::Sent { n, .. } => *n,
        }
    }
}
/// The parts and how long they are together.
#[derive(Clone, Debug, Default)]
pub struct Body(Option<Arc<(Vec<Part>, u64)>>);

impl From<Vec<u8>> for Body {
    fn from(b: Vec<u8>) -> Body {
        Body(if b.is_empty() { None } else { let n = b.len() as u64; Some(Arc::new((vec![Part::Bytes(Arc::new(b))], n))) })
    }
}
impl Body {
    /// `None` if a file is not as long as somebody says, or if there are too many parts.
    pub fn new(l: Vec<Part>) -> Option<Body> {
        let mut all = 0u64;
        (l.len() <= PARTS).then_some(())?;
        for p in &l {
            if let Part::File { file, at, n } = p {
                at.checked_add(*n).filter(|e| *e <= file.size)?;
            }
            all = all.checked_add(p.len()).filter(|n| *n < 1 << 53)?;
        }
        Some(Body(if all == 0 { None } else { Some(Arc::new((l, all))) }))
    }
    pub fn parts(&self) -> &[Part] {
        self.0.as_ref().map_or(&[], |b| &b.0)
    }
    pub fn len(&self) -> u64 {
        self.0.as_ref().map_or(0, |b| b.1)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }
    pub fn clear(&mut self) {
        self.0 = None;
    }
    pub fn files(&self) -> impl Iterator<Item = &Arc<Given>> {
        self.parts().iter().filter_map(|p| if let Part::File { file, .. } = p { Some(file) } else { None })
    }
    pub fn on_disk(&self) -> bool {
        self.parts().iter().any(|p| !matches!(p, Part::Bytes(_)))
    }

    /// Puts the files in that another process has sent.
    pub fn filled(&self, find: impl Fn(u32) -> Option<Arc<Given>>) -> Option<Body> {
        if !self.on_disk() {
            return Some(self.clone());
        }
        let l = self.parts().iter().map(|p| match p {
            Part::Sent { no, at, n } => find(*no).map(|file| Part::File { file, at: *at, n: *n }),
            p => Some(p.clone()),
        });
        Body::new(l.collect::<Option<_>>()?)
    }

    /// Adds up to `most` bytes from `at` on to `to`; less only at the end.
    pub fn read(&self, at: u64, most: usize, to: &mut Vec<u8>) -> io::Result<()> {
        let (mut skip, mut left) = (at, most as u64);
        for p in self.parts() {
            let n = p.len();
            if skip >= n {
                skip -= n;
                continue;
            }
            let k = left.min(n - skip) as usize;
            match p {
                Part::Bytes(b) => to.extend_from_slice(&b[skip as usize..][..k]),
                Part::File { file, at, .. } => {
                    let old = to.len();
                    to.resize(old + k, 0);
                    file.read(&mut to[old..], at + skip)?;
                }
                Part::Sent { .. } => return Err(Error::other("the file is missing")),
            }
            (skip, left) = (0, left - k as u64);
            if left == 0 {
                break;
            }
        }
        Ok(())
    }
    pub fn whole(&self) -> io::Result<Arc<Vec<u8>>> {
        match self.parts() {
            [Part::Bytes(b)] => Ok(b.clone()),
            _ if self.len() > WHOLE => Err(Error::other("too large")),
            _ => {
                let mut b = Vec::with_capacity(self.len() as usize);
                self.read(0, self.len() as usize, &mut b)?;
                Ok(Arc::new(b))
            }
        }
    }
}

/// A file that the user has chosen, as a tab hears of it.
#[derive(Clone, Debug)]
pub struct Picked {
    pub name: String,
    /// Where it is inside of the folder that was chosen, with the name of that.
    pub path: String,
    /// Milliseconds since 1970.
    pub date: i64,
    pub body: Body,
}
impl Picked {
    pub fn new(name: String, path: String, file: Arc<Given>) -> Picked {
        let (date, n) = (file.date(), file.size);
        Picked { name, path, date, body: Body::new(vec![Part::File { file, at: 0, n }]).unwrap_or_default() }
    }
}

/// What kind of file it is, going by its name. Empty if that is not known.
pub fn mime(name: &str) -> &'static str {
    let Some((_, end)) = name.rsplit_once('.').map(|(a, b)| (a, b.to_ascii_lowercase())) else { return "" };
    KINDS.iter().find(|m| m.1.split(' ').any(|e| e == end)).map_or("", |m| m.0)
}
/// The ends of the names of such files: `kind` is like `image/png` or `image/*`.
#[cfg(any(target_os = "linux", windows, test))]
pub fn endings(kind: &str) -> Vec<&'static str> {
    let k = kind.to_ascii_lowercase();
    KINDS.iter().filter(|m| k.strip_suffix('*').map_or(m.0 == k || k == "image/jpg" && m.0 == "image/jpeg", |k| m.0.starts_with(k))).flat_map(|m| m.1.split(' ')).collect()
}
const KINDS: &[(&str, &str)] = &[
    ("image/png", "png"), ("image/jpeg", "jpg jpeg jfif pjpeg pjp"), ("image/gif", "gif"), ("image/webp", "webp"), ("image/avif", "avif"), ("image/svg+xml", "svg svgz"), ("image/bmp", "bmp"), ("image/x-icon", "ico"), ("image/tiff", "tif tiff"),
    ("image/heic", "heic"), ("image/heif", "heif"), ("image/apng", "apng"), ("image/jxl", "jxl"), ("image/vnd.adobe.photoshop", "psd"),
    ("video/mp4", "mp4 m4v"), ("video/webm", "webm"), ("video/ogg", "ogv ogm"), ("video/quicktime", "mov"), ("video/x-matroska", "mkv"), ("video/x-msvideo", "avi"), ("video/mpeg", "mpg mpeg"), ("video/3gpp", "3gp"), ("video/x-ms-wmv", "wmv"),
    ("audio/mpeg", "mp3"), ("audio/wav", "wav"), ("audio/ogg", "ogg oga opus"), ("audio/flac", "flac"), ("audio/x-m4a", "m4a"), ("audio/aac", "aac"), ("audio/webm", "weba"), ("audio/midi", "mid midi"),
    ("application/pdf", "pdf"), ("text/plain", "txt text log"), ("text/csv", "csv"), ("text/html", "html htm shtml"), ("text/css", "css"), ("text/javascript", "js mjs"), ("application/json", "json"), ("text/xml", "xml"), ("text/markdown", "md markdown"),
    ("text/calendar", "ics"), ("text/vcard", "vcf"), ("application/rtf", "rtf"), ("application/zip", "zip"), ("application/gzip", "gz tgz"), ("application/x-tar", "tar"), ("application/x-7z-compressed", "7z"), ("application/x-rar-compressed", "rar"),
    ("application/x-bzip2", "bz2"), ("application/x-xz", "xz"), ("application/zstd", "zst"), ("application/java-archive", "jar"), ("application/vnd.android.package-archive", "apk"), ("application/wasm", "wasm"), ("application/epub+zip", "epub"),
    ("application/msword", "doc"), ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx"), ("application/vnd.ms-excel", "xls"), ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx"),
    ("application/vnd.ms-powerpoint", "ppt"), ("application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx"), ("application/vnd.oasis.opendocument.text", "odt"), ("application/vnd.oasis.opendocument.spreadsheet", "ods"),
    ("application/vnd.oasis.opendocument.presentation", "odp"), ("font/ttf", "ttf"), ("font/otf", "otf"), ("font/woff", "woff"), ("font/woff2", "woff2"), ("application/x-sh", "sh"), ("application/x-bittorrent", "torrent"), ("application/octet-stream", "bin exe"),
];
/// Whether a file is one of those that an input takes: `accept` is a list like `image/*,.pdf`.
pub fn accepts(accept: &str, name: &str) -> bool {
    let (name, kind) = (name.to_lowercase(), mime(name));
    let mut l = accept.split(',').map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).peekable();
    l.peek().is_none() || l.any(|a| match a.strip_suffix("/*") {
        _ if a == "*/*" || a == "*" => true,
        Some(k) => kind.strip_prefix(k).is_some_and(|r| r.starts_with('/')),
        None => a.starts_with('.') && name.ends_with(&a) || a == kind || a == "image/jpg" && kind == "image/jpeg",
    })
}

/// Who hears how much of a body the server has got.
#[derive(Clone)]
pub struct Gone(Arc<dyn Fn(u64) + Send + Sync>);
impl Gone {
    /// `f` hears of it now and then, and at the end. What is sent again does not count.
    pub fn new(all: u64, f: impl Fn(u64) + Send + Sync + 'static) -> Gone {
        let last = Mutex::new((Instant::now(), 0));
        Gone(Arc::new(move |n| {
            let mut l = last.lock().unwrap();
            if n > l.1 && (n == all || l.0.elapsed() >= Duration::from_millis(50)) {
                *l = (Instant::now(), n);
                f(n);
            }
        }))
    }
    pub fn tell(&self, n: u64) {
        (self.0)(n)
    }
}
impl std::fmt::Debug for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Gone")
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{Seek, Write};
    use std::sync::atomic::{AtomicU32, Ordering};
    /// A file that has no name any more.
    pub fn file(b: &[u8]) -> File {
        static NO: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("graviton-given-{}-{}", std::process::id(), NO.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&p, b).unwrap();
        let f = File::options().read(true).write(true).open(&p).unwrap();
        std::fs::remove_file(p).unwrap();
        f
    }
    #[test]
    fn parts_of_a_body() {
        let f = file(b"0123456789");
        let mut w = f.try_clone().unwrap();
        let g = Given::new(f, None).unwrap();
        let part = |at, n| Part::File { file: g.clone(), at, n };
        let bytes = |s: &str| Part::Bytes(Arc::new(s.into()));
        let b = Body::new(vec![bytes("ab"), part(2, 3), bytes(""), part(9, 1), bytes("c")]).unwrap();
        assert_eq!((b.len(), &b.whole().unwrap()[..]), (7, &b"ab2349c"[..]));
        for at in 0..9 {
            for n in 0..9 {
                let mut v = vec![];
                b.read(at, n, &mut v).unwrap();
                assert_eq!(v, b"ab2349c".iter().copied().skip(at as usize).take(n).collect::<Vec<_>>());
            }
        }
        // What somebody says about a file need not be true.
        for (at, n) in [(0, 11), (10, 1), (u64::MAX, 2), (2, u64::MAX)] {
            assert!(Body::new(vec![part(at, n)]).is_none());
            assert!(Body::new(vec![Part::Sent { no: 1, at, n }]).is_none_or(|b| b.filled(|_| Some(g.clone())).is_none()));
        }
        assert!(Body::new(vec![Part::Sent { no: 1, at: 0, n: 1 << 52 }, Part::Sent { no: 1, at: 0, n: 1 << 52 }]).is_none());
        assert!(Body::new(vec![Part::Sent { no: 1, at: 0, n: 1 }]).unwrap().filled(|_| None).is_none());
        assert!(Body::new(vec![]).unwrap().is_empty() && Body::from(vec![]).is_empty());
        // Another file by the same name would do no harm, but this one is not what it was.
        w.seek(io::SeekFrom::End(0)).unwrap();
        w.write_all(b"x").unwrap();
        assert!(b.whole().is_err());
        assert!(File::open("/").and_then(|f| Given::new(f, None)).is_err());
    }
    #[test]
    fn a_number_is_no_file() {
        let [a, b, c] = [b"a", b"b", b"c"].map(|t| Given::new(file(t), None).unwrap());
        assert!(a.no != 0 && a.no != b.no && a.no != c.no && b.no != c.no);
        // Nobody gets one that is not on its way to another thread, whatever number they say.
        let mut way = Way(vec![], 0);
        assert!(way.get(a.no).is_none() && way.get(0).is_none());
        way.put(&a);
        // Whoever hears the message that it is in gets it.
        assert!([0; 3].iter().all(|_| way.get(a.no).is_some_and(|g| Arc::ptr_eq(&g, &a))) && way.get(b.no).is_none());
        // Nor does anybody who tries one number after the other: then it is on its way no more.
        way.put(&b);
        assert!((1..GUESSES).all(|_| way.get(c.no).is_none()) && way.get(b.no).is_some());
        assert!(way.get(c.no).is_none() && way.get(b.no).is_none() && way.get(a.no).is_none());
        way.put(&b);
        assert!(way.get(b.no).is_some() && way.0.len() == 1);
        // When it is gone, another one can have its number.
        let no = a.no;
        assert!(NUMBERS.lock().unwrap().contains(&no));
        drop(a);
        assert!(!NUMBERS.lock().unwrap().contains(&no));
    }
}
