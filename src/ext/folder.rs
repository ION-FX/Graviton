//! The files of an extension: reads the folder that somebody works in, and keeps a copy of it. What runs
//! is always the copy, so nothing changes while it runs.
use super::locale::{self, Texts};
use super::manifest::{self, Manifest};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Paths inside of the folder, with `/` in between, and what is in the files.
pub type Files = Vec<(String, Vec<u8>)>;
/// More than that is no extension, but a wrong folder.
const MOST: usize = 10_000;
const SIZE: u64 = 256 << 20;

/// Goes through a folder. Links are left out: they could lead anywhere. So is what begins with a dot, like `.git`.
fn walk(top: &Path, f: &mut dyn FnMut(String, &Path, &std::fs::Metadata) -> Result<(), String>) -> Result<(), String> {
    let mut left = vec![(top.to_path_buf(), String::new())];
    while let Some((dir, before)) = left.pop() {
        let l = std::fs::read_dir(&dir).map_err(|e| format!("The folder {} cannot be read: {e}", dir.display()))?;
        for e in l {
            let e = e.map_err(|e| format!("The folder {} cannot be read: {e}", dir.display()))?;
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(kind) = e.file_type() else { continue };
            if name.starts_with('.') || kind.is_symlink() {
                continue;
            }
            let path = format!("{before}{name}");
            if kind.is_dir() {
                left.push((e.path(), format!("{path}/")));
            } else if kind.is_file() {
                let m = e.metadata().map_err(|e| format!("{path} cannot be read: {e}"))?;
                f(path, &e.path(), &m)?;
            }
        }
    }
    Ok(())
}

/// The files in a .zip. What wrote it may have put them all into one folder, as GitHub does; that is left out.
pub fn unzip(b: &[u8]) -> Result<Files, String> {
    const BROKEN: &str = "This is no .zip file that Graviton can read";
    if b.starts_with(b"Cr24") {
        return Err("This is a .crx file. Graviton takes extensions as a folder or a .zip file, as many makers offer them themselves".into());
    }
    let two = |at: usize| b.get(at..at + 2).map(|x| x[0] as usize | (x[1] as usize) << 8);
    let four = |at: usize| two(at).zip(two(at + 2)).map(|(a, b)| a | b << 16);
    // The list of all files is at the end, and behind it only a comment.
    let last = b.len().checked_sub(22).ok_or(BROKEN)?;
    let end = (last.saturating_sub(0xffff)..=last).rev().find(|&i| b[i..].starts_with(b"PK\x05\x06")).ok_or(BROKEN)?;
    let (count, mut at) = two(end + 10).zip(four(end + 16)).ok_or(BROKEN)?;
    let (mut l, mut size) = (Files::new(), 0u64);
    for _ in 0..count {
        let part = |o, n: usize| b.get(at + o..at + o + n);
        if part(0, 4) != Some(b"PK\x01\x02") {
            return Err(BROKEN.into());
        }
        let [flags, how, name, more, note] = [8, 10, 28, 30, 32].map(|o| two(at + o).unwrap_or(0));
        let [crc, packed, whole, system, from] = [16, 20, 24, 38, 42].map(|o| four(at + o).unwrap_or(0));
        let path = String::from_utf8_lossy(part(46, name).ok_or(BROKEN)?).replace('\\', "/");
        at += 46 + name + more + note;
        // Links, and what is left out of folders as well.
        if path.ends_with('/') || system >> 28 == 0o12 || path.split('/').any(|p| p.starts_with('.') || p == "__MACOSX") {
            continue;
        }
        size += whole as u64;
        if l.len() >= MOST || size > SIZE {
            return Err(format!("There are more than {MOST} files or {} MB in this file. That is too much for an extension", SIZE >> 20));
        }
        if flags & 1 != 0 {
            return Err("This .zip file is locked with a password".into());
        }
        let start = from + 30 + two(from + 26).zip(two(from + 28)).map(|(a, b)| a + b).ok_or(BROKEN)?;
        let data = b.get(start..start + packed).filter(|_| b[from..].starts_with(b"PK\x03\x04")).ok_or(BROKEN)?;
        let data = match how {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, whole).map_err(|_| format!("{path} in the .zip file is broken"))?,
            _ => return Err(format!("{path} is packed in a way that Graviton does not know")),
        };
        if data.len() != whole || crate::gfx::image::crc(&data) as usize != crc {
            return Err(format!("{path} in the .zip file is broken"));
        }
        l.push((path, data));
    }
    let top = l.iter().map(|f| &f.0[..]).filter(|p| *p == "manifest.json" || p.ends_with("/manifest.json")).min_by_key(|p| (p.matches('/').count(), p.len()));
    let top = top.ok_or("There is no manifest.json in this .zip file. It may have the source of an extension that has to be built first")?;
    let top = top[..top.len() - "manifest.json".len()].to_string();
    let mut l: Files = l.into_iter().filter_map(|(p, b)| Some((p.strip_prefix(&top)?.to_string(), b))).collect();
    l.sort();
    if l.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err("The .zip file has two files with the same name".into());
    }
    Ok(l)
}

/// Everything in the folder of an extension, or in its .zip file.
pub fn read(top: &Path) -> Result<Files, String> {
    if top.is_file() {
        let fail = |e: std::io::Error| format!("The file cannot be read: {e}");
        if top.metadata().map_err(fail)?.len() > SIZE {
            return Err(format!("The file has more than {} MB. That is too much for an extension", SIZE >> 20));
        }
        return unzip(&std::fs::read(top).map_err(fail)?);
    }
    if !top.join("manifest.json").is_file() {
        return Err("There is no manifest.json in this folder. Choose the folder that has it".into());
    }
    let (mut l, mut size) = (Files::new(), 0);
    walk(top, &mut |path, p, m| {
        size += m.len();
        if l.len() >= MOST || size > SIZE {
            return Err(format!("There are more than {MOST} files or {} MB in this folder. That is too much for an extension", SIZE >> 20));
        }
        l.push((path.clone(), std::fs::read(p).map_err(|e| format!("{path} cannot be read: {e}"))?));
        Ok(())
    })?;
    l.sort();
    Ok(l)
}
/// The files on their way from one process to another: each name and each contents behind its length.
pub fn pack(l: &Files) -> Vec<u8> {
    let mut o = Vec::with_capacity(l.iter().map(|f| f.0.len() + f.1.len() + 16).sum());
    for b in l.iter().flat_map(|(n, b)| [n.as_bytes(), b]) {
        o.extend((b.len() as u64).to_le_bytes());
        o.extend(b);
    }
    o
}
pub fn unpack(mut b: &[u8]) -> Option<Files> {
    let mut next = || {
        let (n, rest) = b.split_first_chunk()?;
        let (x, rest) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*n)).ok()?)?;
        b = rest;
        Some(x)
    };
    let mut l = vec![];
    while let Some(n) = next() {
        l.push((String::from_utf8(n.to_vec()).ok()?, next()?.to_vec()));
    }
    b.is_empty().then_some(l)
}
/// The same for the same files.
pub fn sum(l: &Files) -> String {
    let mut h = ring::digest::Context::new(&ring::digest::SHA256);
    for b in l.iter().flat_map(|(n, b)| [n.as_bytes(), b]) {
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    }
    h.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
/// A number that is another one once something in the folder has changed, or the .zip file.
pub fn stamp(top: &Path) -> u64 {
    let (mut all, mut n) = (0u64, 0);
    let mut note = |path: String, _: &Path, m: &std::fs::Metadata| {
        let mut h = DefaultHasher::new();
        let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
        (path, t, m.len()).hash(&mut h);
        // The order in which a folder has its files says nothing.
        all = all.wrapping_add(h.finish());
        n += 1;
        if n > MOST { Err(String::new()) } else { Ok(()) }
    };
    let r = match top.metadata() {
        Ok(m) if m.is_file() => note(String::new(), top, &m),
        _ => walk(top, &mut note),
    };
    if r.is_err() { 0 } else { all.max(1) }
}

pub fn get<'a>(l: &'a Files, path: &str) -> Option<&'a [u8]> {
    l.iter().find(|f| f.0 == path).map(|f| &f.1[..])
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b)).into_owned()
}

/// The texts of the extension in the language of the browser, with `file` to read its files.
pub fn texts(default: &str, file: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Texts, String> {
    let (mut t, mut any) = (Texts::default(), false);
    // The better ones come last, and take the place of the others.
    for f in locale::folders(default) {
        let path = format!("_locales/{f}/messages.json");
        if let Some(b) = file(&path) {
            t.add(&text(&b)).map_err(|e| format!("{path}: {e}"))?;
            any = true;
        }
    }
    if any { Ok(t) } else { Err(format!("_locales/{default}/messages.json is missing, although \u{201c}default_locale\u{201d} names it")) }
}

/// Reads the manifest, and looks whether everything that it names is there.
pub fn check(l: &Files, id: &str) -> Result<Manifest, String> {
    let m = get(l, "manifest.json").ok_or("There is no manifest.json in this folder")?;
    let m = manifest(&text(m), id, |f| get(l, f).map(<[u8]>::to_vec))?;
    for (f, part) in m.files() {
        if get(l, &f).is_none() {
            return Err(format!("manifest.json: \u{201c}{part}\u{201d} names {f}, which is not there"));
        }
    }
    Ok(m)
}
pub fn manifest(t: &str, id: &str, file: impl Fn(&str) -> Option<Vec<u8>>) -> Result<Manifest, String> {
    Manifest::read(t, |default| texts(default, &file), id).map_err(|e| format!("manifest.json: {e}"))
}

/// The name that an extension has in addresses: 32 letters, like Chrome does it. It stays the same if there
/// is a `key` in the manifest, and otherwise as long as the folder is in the same place.
pub fn id(l: &Files, top: &str) -> String {
    let key = get(l, "manifest.json").and_then(|m| manifest::key(&text(m))).map(|k| crate::net::base64_decode(k.as_bytes())).filter(|k| !k.is_empty());
    let of = key.unwrap_or_else(|| top.as_bytes().to_vec());
    let d = ring::digest::digest(&ring::digest::SHA256, &of);
    d.as_ref()[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect()
}
/// Whether this can be the name of one. It becomes the name of a folder.
pub fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// Puts the files where the browser takes them from, in place of those that were there.
pub fn keep(dir: &Path, l: &Files) -> Result<(), String> {
    let (new, now) = (dir.join("new"), dir.join("files"));
    let fail = |e: std::io::Error| format!("The extension could not be stored: {e}");
    gone(&new).map_err(fail)?;
    for (path, b) in l {
        // They come from another process, or from a list that somebody may have changed.
        let Some(p) = manifest::path(path).filter(|p| p == path) else { return Err(format!("{path} is no name for a file")) };
        let p: PathBuf = new.join(p);
        std::fs::create_dir_all(p.parent().unwrap_or(&new)).map_err(fail)?;
        // On many systems `A.js` and `a.js` are the same, and some names have a second, short one. Nothing takes the place of
        // what has been looked at.
        let mut f = std::fs::File::options().write(true).create_new(true).open(&p).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { format!("{path} is there twice, with small and with capital letters") } else { fail(e) })?;
        f.write_all(b).map_err(fail)?;
    }
    gone(&now).map_err(fail)?;
    std::fs::rename(&new, &now).map_err(fail)
}
/// Removes a folder, if there is one.
pub fn gone(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// An empty folder for a test.
    pub fn place(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("graviton-ext-{name}-{}", std::process::id()));
        let _ = gone(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    fn put(top: &Path, path: &str, t: &str) {
        let p = top.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }

    /// A .zip with these files, every second one packed.
    fn zip(l: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut o, mut list) = (vec![], vec![]);
        for (i, (n, b)) in l.iter().enumerate() {
            let (how, data) = if i % 2 == 1 { (8u16, miniz_oxide::deflate::compress_to_vec(b, 6)) } else { (0, b.to_vec()) };
            let at = o.len() as u32;
            let mut about = [&0u16.to_le_bytes()[..], &how.to_le_bytes(), &[0; 4]].concat();
            about.extend([crate::gfx::image::crc(b), data.len() as u32, b.len() as u32].iter().flat_map(|n| n.to_le_bytes()));
            about.extend([n.len() as u16, 0].iter().flat_map(|n| n.to_le_bytes()));
            o.extend([b"PK\x03\x04\x14\0", &about[..], n.as_bytes(), &data].concat());
            list.extend([b"PK\x01\x02\x14\0\x14\0", &about[..], &[0; 10], &at.to_le_bytes(), n.as_bytes()].concat());
        }
        let n = (l.len() as u16).to_le_bytes();
        let end = [b"PK\x05\x06\0\0\0\0", &n[..], &n, &(list.len() as u32).to_le_bytes(), &(o.len() as u32).to_le_bytes(), &[2, 0], b"hi"].concat();
        [o, list, end].concat()
    }

    #[test]
    fn a_zip_file_is_like_a_folder() {
        let names = |l: &Files| l.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
        let long = "all the same ".repeat(500);
        let b = zip(&[("ext-1.2/", b""), ("ext-1.2/manifest.json", b"{}"), ("ext-1.2/js/a.js", b"1"), ("ext-1.2/b.js", long.as_bytes()), ("ext-1.2/.git/config", b"x"), ("ext-1.2/test/manifest.json", b"{}"), ("README", b"y")]);
        let l = unzip(&b).unwrap();
        assert_eq!(names(&l), ["b.js", "js/a.js", "manifest.json", "test/manifest.json"]);
        assert_eq!(get(&l, "b.js"), Some(long.as_bytes()));
        // It is read from the disk like a folder, and another file in its place is noticed.
        let top = place("zip");
        std::fs::write(top.join("a.zip"), &b).unwrap();
        assert_eq!(read(&top.join("a.zip")).unwrap(), l);
        let was = stamp(&top.join("a.zip"));
        std::fs::write(top.join("a.zip"), zip(&[("manifest.json", b"{}")])).unwrap();
        assert!(was != 0 && was != stamp(&top.join("a.zip")));
        // Nothing gets out of the folder that it is for, and nothing broken is taken.
        let out = unzip(&zip(&[("manifest.json", b"{}"), ("../../x.js", b"1")])).unwrap();
        assert!(keep(&top.join("kept"), &out).is_err() || names(&out) == ["manifest.json"]);
        assert!(!top.join("x.js").exists() && !top.join("kept/x.js").exists());
        for (b, why) in [(zip(&[("a.js", b"1")]), "no manifest.json"), (zip(&[("manifest.json", b"{}"), ("a", b"1"), ("a", b"2")]), "same name"), (b"Cr24\x03\0\0\0".to_vec(), ".crx"), (vec![], "no .zip")] {
            assert!(unzip(&b).unwrap_err().contains(why), "{why}");
        }
        // Whatever is wrong with it, there is an answer.
        for i in 0..b.len() {
            let mut x = b.clone();
            x[i] ^= 0xff;
            let _ = unzip(&x);
            let _ = unzip(&b[..i]);
        }
        let mut x = b.clone();
        let at = x.windows(3).position(|w| w == b"all").unwrap_or(60);
        x[at] ^= 1;
        assert!(unzip(&x).is_err() || at == 60);
        gone(&top).unwrap();
    }
    /// Windows takes these names for that of the manifest. What has been looked at has to be what is stored.
    #[test]
    fn nothing_takes_the_place_of_the_manifest() {
        let top = place("twice");
        let l = |n: &str| -> Files { vec![("manifest.json".into(), b"{}".to_vec()), (n.into(), b"[]".to_vec())] };
        for n in ["manifest.json.", "manifest.json ", "manifest.json. .", "a./b.js", "manifest.json::$DATA", "manifest.json"] {
            assert!(keep(&top, &l(n)).is_err(), "{n}");
        }
        for n in ["Manifest.json", "MANIFE~1.JSO"] {
            let kept = keep(&top, &l(n));
            assert!(kept.is_err() || std::fs::read(top.join("files/manifest.json")).unwrap() == b"{}", "{n}");
        }
        gone(&top).unwrap();
    }
    #[test]
    fn a_folder_is_read_and_kept() {
        let top = place("read");
        assert!(read(&top).unwrap_err().contains("manifest.json"));
        put(&top, "manifest.json", "\u{feff}{\"manifest_version\": 3, \"name\": \"__MSG_n__\", \"version\": \"1\", \"default_locale\": \"sv\", \"content_scripts\": [{\"matches\": [\"<all_urls>\"], \"js\": [\"js/a.js\"]}]}");
        put(&top, "_locales/sv/messages.json", r#"{"n": {"message": "Hej"}, "only": {"message": "x"}}"#);
        put(&top, ".git/config", "secret");
        let l = read(&top).unwrap();
        assert_eq!(l.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["_locales/sv/messages.json", "manifest.json"]);
        assert!(check(&l, "x").unwrap_err().contains("js/a.js"));
        let before = stamp(&top);
        assert!(before != 0 && before == stamp(&top));
        put(&top, "js/a.js", "1");
        put(&top, "_locales/en/messages.json", r#"{"n": {"message": "Hello"}}"#);
        assert!(stamp(&top) != before);
        let l = read(&top).unwrap();
        // The language of the browser is English.
        assert_eq!(check(&l, "x").unwrap().name, "Hello");

        let kept = place("kept");
        put(&kept, "files/old.js", "");
        keep(&kept, &l).unwrap();
        assert!(!kept.join("files/old.js").exists() && !kept.join("new").exists());
        assert_eq!(read(&kept.join("files")).unwrap(), l);
        assert!(keep(&kept, &vec![("../x".into(), vec![])]).is_err() && keep(&kept, &vec![("a/../../x".into(), vec![])]).is_err());
        assert!(!kept.join("../x").exists());
        let _ = (gone(&top), gone(&kept));
    }

    #[test]
    fn names_like_those_of_chrome() {
        let with = |t: &str| vec![("manifest.json".to_string(), t.as_bytes().to_vec())];
        // SHA-256 of "abc" begins with ba7816bf 8f01cfea 414140de 5dae2223.
        assert_eq!(id(&with(r#"{"key": "YWJj"}"#), "/a"), "lkhibglpipabmpokebebeanofnkocccd");
        assert_eq!(id(&with("{}"), "abc"), id(&with(r#"{"key": "YWJj"}"#), "/a"));
        assert!(id(&with("{}"), "/a") != id(&with("{}"), "/b"));
        assert!(is_id(&id(&with("{}"), "/a")) && !is_id("..") && !is_id("abc"));
    }
}
