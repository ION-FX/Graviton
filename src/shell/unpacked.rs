//! The folders that people build extensions in. Where the browser is locked in it cannot read them, so the helper
//! (`helper.rs`) does: only folders that the user has chosen in a dialog, or has named when starting Graviton. Which
//! ones were chosen is in a list next to the profile, where a browser that is locked in cannot write.
use super::helper::{self, HelperStream};
use crate::ext::folder;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long to wait before looking into the folders again: while somebody works on them, and when nothing has
/// happened for long.
const SOON: Duration = Duration::from_millis(400);
const LATE: Duration = Duration::from_secs(10);

/// A small extension to begin with. It shows each part once.
const EXAMPLE: [(&str, &[u8]); 9] = [
    ("manifest.json", include_bytes!("../../examples/extension/manifest.json")),
    ("background.js", include_bytes!("../../examples/extension/background.js")),
    ("content.js", include_bytes!("../../examples/extension/content.js")),
    ("content.css", include_bytes!("../../examples/extension/content.css")),
    ("popup.html", include_bytes!("../../examples/extension/popup.html")),
    ("popup.js", include_bytes!("../../examples/extension/popup.js")),
    ("options.html", include_bytes!("../../examples/extension/options.html")),
    ("options.js", include_bytes!("../../examples/extension/options.js")),
    ("icon.png", include_bytes!("../../examples/extension/icon.png")),
];

/// How a folder is called everywhere. Windows begins the real names of folders with something that nobody writes.
pub fn name(p: &Path) -> String {
    let t = p.to_string_lossy();
    match t.strip_prefix(r"\\?\") {
        Some(r) if r.as_bytes().get(1) == Some(&b':') => r.into(),
        _ => t.into(),
    }
}

fn place(own: &Path) -> PathBuf {
    helper::programs(own).join("extensions.txt")
}
fn chosen(own: &Path) -> Vec<String> {
    std::fs::read_to_string(place(own)).unwrap_or_default().lines().map(String::from).collect()
}
fn write(own: &Path, l: &[String]) -> Result<(), String> {
    std::fs::write(place(own), l.join("\n")).map_err(|e| format!("The choice could not be stored: {e}"))
}

/// The user has chosen the folder or the .zip file of an extension, or a folder where the example is wanted. Returns
/// what the extension is in.
pub fn choose(own: &Path, p: &Path, what: &str) -> Result<String, String> {
    let p = if what == "example" { make(p)? } else { p.into() };
    let n = name(&p);
    if !p.is_absolute() || p.to_str().is_none() || n.contains(['\n', '\r', '\0']) {
        return Err("Graviton cannot use a folder with such a name".into());
    }
    let mut l = chosen(own);
    if !l.contains(&n) {
        l.push(n.clone());
        write(own, &l)?;
    }
    Ok(n)
}
/// Puts the example into a new folder.
fn make(to: &Path) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("The example could not be made in {}: {e}", name(to));
    for i in 1..1000 {
        let p = to.join(if i == 1 { "my-extension".into() } else { format!("my-extension-{i}") });
        match std::fs::create_dir(&p) {
            Ok(()) => {
                EXAMPLE.iter().try_for_each(|(n, b)| std::fs::write(p.join(n), b)).map_err(fail)?;
                return Ok(p);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(fail(e)),
        }
    }
    Err("There are too many examples in this folder".into())
}

/// Does what the browser wants with such folders: `y` and what it gets, or `n` and why not. `given` are those from
/// the command line.
pub fn serve(own: &Path, given: &[PathBuf], words: &[&str], mut s: HelperStream) {
    let l = chosen(own);
    let known = |p: &str| l.iter().any(|k| k == p) || given.iter().any(|g| name(g) == p);
    let may = |p| if known(p) { Ok(Path::new(p)) } else { Err("Graviton has not been told to use this folder. Choose it again".to_string()) };
    let r = match words {
        ["read", p] => may(p).and_then(folder::read).map(|l| folder::pack(&l)),
        ["show", p] => may(p).map(|p| {
            helper::show(if p.is_file() { p.parent().unwrap_or(p) } else { p });
            vec![]
        }),
        ["forget", p] => write(own, &l.iter().filter(|k| k != p).cloned().collect::<Vec<_>>()).map(|_| vec![]),
        ["watch", of @ ..] => return watch(&of.iter().filter_map(|p| may(p).ok()).collect::<Vec<_>>(), s),
        _ => Err("unknown".into()),
    };
    let _ = s.write_all(&r.map_or_else(|e| [b"n", e.as_bytes()].concat(), |b| [&b"y"[..], &b].concat()));
}
/// Names each folder in which something has changed, once it stays as it is, on a line of its own. Each of them is
/// named at the beginning, too: something may have changed while nobody has looked. Ends with the line.
fn watch(l: &[&Path], mut s: HelperStream) {
    let mut was = vec![(0, 0); l.len()];
    let mut busy = Instant::now();
    loop {
        let t = Instant::now();
        for (p, (seen, told)) in l.iter().zip(&mut was) {
            let n = folder::stamp(p);
            if std::mem::replace(seen, n) != n {
                busy = Instant::now();
            } else if n != 0 && n != *told {
                *told = n;
                if s.write_all(format!("{}\n", p.display()).as_bytes()).is_err() {
                    return;
                }
            }
        }
        // Large folders are not looked at all the time.
        let wait = (busy.elapsed() / 60).clamp(SOON, LATE).max(t.elapsed() * 30);
        let _ = s.set_read_timeout(Some(wait));
        match s.read(&mut [0]) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            _ => return,
        }
    }
}

// ---------------------------------------------------------------- the browser's side

/// The files in a folder. Waits for them.
pub fn read(p: &str) -> Result<folder::Files, String> {
    let fail = |e: std::io::Error| format!("The folder cannot be read: {e}");
    let mut b = vec![];
    helper::ask(&["extension", "read", p]).map_err(fail)?.read_to_end(&mut b).map_err(fail)?;
    match b.split_first() {
        Some((b'y', b)) => folder::unpack(b).ok_or("The folder cannot be read".into()),
        Some((_, e)) => Err(String::from_utf8_lossy(e).into_owned()),
        None => Err("The folder cannot be read".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ext::folder::tests::place as empty;
    use std::io::{BufRead, BufReader};

    fn ask(own: &Path, given: &[PathBuf], words: &[&str]) -> String {
        let (mut mine, yours) = helper::lines().unwrap();
        serve(own, given, words, yours);
        let mut b = vec![];
        mine.read_to_end(&mut b).unwrap();
        String::from_utf8_lossy(&b).into_owned()
    }

    #[test]
    fn only_chosen_folders() {
        let top = empty("unpacked");
        let own = top.join("profile");
        for d in ["profile", "profile-programs", "work", "other"] {
            std::fs::create_dir_all(top.join(d)).unwrap();
        }
        std::fs::write(top.join("other/manifest.json"), "{}").unwrap();
        // The example gets a folder of its own each time, and is an extension that Graviton takes.
        let a = choose(&own, &top.join("work"), "example").unwrap();
        let b = choose(&own, &top.join("work"), "example").unwrap();
        assert!(a.ends_with("my-extension") && b.ends_with("my-extension-2"));
        let l = folder::unpack(&{
            let (mut mine, yours) = helper::lines().unwrap();
            let (own, a) = (own.clone(), a.clone());
            let t = std::thread::spawn(move || serve(&own, &[], &["read", &a], yours));
            let mut b = vec![];
            mine.read_to_end(&mut b).unwrap();
            t.join().unwrap();
            assert_eq!(b.remove(0), b'y');
            b
        }).unwrap();
        assert_eq!(l.len(), EXAMPLE.len());
        let m = folder::check(&l, &"a".repeat(32)).unwrap();
        assert!(m.missing.is_empty() && !m.options.is_empty() && m.worker.is_some(), "{:?}", m.missing);
        // Others are not read, whatever is in them, before the user chooses them.
        let other = name(&top.join("other"));
        assert!(ask(&own, &[], &["read", &other]).starts_with("nGraviton has not been told"));
        assert!(ask(&own, &[], &["read", &format!("{a}/../../other")]).starts_with('n'));
        assert!(ask(&own, &[top.join("other")], &["read", &other]).starts_with('y'));
        choose(&own, &top.join("other"), "load").unwrap();
        assert!(ask(&own, &[], &["read", &other]).starts_with('y'));
        // And not any more once the extension is gone.
        assert_eq!(ask(&own, &[], &["forget", &other]), "y");
        assert!(ask(&own, &[], &["read", &other]).starts_with('n') && ask(&own, &[], &["read", &b]).starts_with('y'));
        // Changes are told once.
        let (mine, yours) = helper::lines().unwrap();
        let (own2, a2) = (own.clone(), a.clone());
        let t = std::thread::spawn(move || serve(&own2, &[], &["watch", &a2, &other], yours));
        let mut r = BufReader::new(mine.try_clone().unwrap());
        let mut line = || {
            let mut t = String::new();
            r.read_line(&mut t).unwrap();
            t
        };
        assert_eq!(line(), format!("{a}\n"));
        std::fs::write(Path::new(&a).join("more.js"), "1").unwrap();
        assert_eq!(line(), format!("{a}\n"));
        mine.shutdown(std::net::Shutdown::Both).unwrap();
        t.join().unwrap();
    }
    #[test]
    fn names_of_folders() {
        assert_eq!(name(Path::new(r"\\?\C:\a\b")), r"C:\a\b");
        assert_eq!(name(Path::new(r"\\?\UNC\there\b")), r"\\?\UNC\there\b");
        assert_eq!(name(Path::new("/a/b")), "/a/b");
    }
}
