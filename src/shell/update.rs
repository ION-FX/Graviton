//! New versions of Graviton, from its page on GitHub.
//!
//! The browser only says when. It has no say in what is fetched, from where, or where it goes: the helper
//! starts this program once more for that, outside of the lock and only for as long as it takes.
//!
//! A release has a list next to the program: which version it is, and the size and checksum of the file.
//! The list is signed with a key that is not on GitHub, and the other half of that key is in here. So
//! neither somebody on the way nor somebody who gets into the account can hand out a program of their
//! own. Only newer versions are taken, and only if they start on this computer.
use super::*;
use crate::net::Response;
use std::fs::File;
use std::io::{Error, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Stdio};

/// Where the releases are. Only `tools/release.sh` sets it: who builds Graviton from the source gets new versions
/// from there, too, and would not want to have the program replaced.
const FROM: Option<&str> = option_env!("GRAVITON_UPDATES");
/// The public half of the key for releases, as hexadecimal digits.
const KEY: &str = match option_env!("GRAVITON_UPDATES_KEY") {
    Some(k) => k,
    None => include_str!("release.pub"),
};
/// How often to look, in hours, and how many seconds after the start at the earliest.
const EVERY: f64 = 12.;
const AFTER: Duration = Duration::from_secs(30);
/// Lists and programs are not larger than this.
const LIST: usize = 1 << 16;
const PROGRAM: usize = 100 << 20;

type Res<T> = Result<T, String>;

// ---------------------------------------------------------------- the program that fetches it

/// What a list says.
#[derive(Debug, PartialEq)]
struct Offer {
    version: String,
    file: String,
    size: usize,
    sum: String,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim().as_bytes();
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    s.len().is_multiple_of(2).then(|| s.chunks(2).map(|p| Some(digit(p[0])? << 4 | digit(p[1])?)).collect())?
}
fn sum(b: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, b).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
fn numbers(v: &str) -> Option<[u32; 3]> {
    let l: Vec<u32> = v.split('.').map(|n| n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<_>>()?;
    l.try_into().ok()
}
fn newer(a: &str, than: &str) -> bool {
    matches!((numbers(a), numbers(than)), (Some(a), Some(b)) if a > b)
}

/// Reads a list. Nothing in it counts before the signature in its last line has been checked.
fn read(list: &[u8], key: &str) -> Res<Offer> {
    let bad = || "the list of the new version is not signed by Graviton's makers".to_string();
    let end = list.windows(11).rposition(|w| w == b"\nsignature ").ok_or_else(bad)? + 1;
    let sign = std::str::from_utf8(&list[end + 10..]).ok().and_then(unhex).ok_or_else(bad)?;
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, unhex(key).ok_or_else(bad)?).verify(&list[..end], &sign).map_err(|_| bad())?;
    let t = std::str::from_utf8(&list[..end]).map_err(|e| e.to_string())?;
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ')).unwrap_or_default().to_string();
    let o = Offer { version: get("graviton"), file: get("file"), size: get("size").parse().unwrap_or(0), sum: get("sha256") };
    // The file belongs to this kind of computer: a signed list for another one is of no use here.
    let fits = get("for") == format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH) && !o.file.contains('/') && numbers(&o.version).is_some();
    if fits { Ok(o) } else { Err("the list of the new version makes no sense".into()) }
}

/// The program out of a packed release.
fn unpack(b: &[u8]) -> Res<Vec<u8>> {
    let t = crate::net::gunzip(b)?;
    let (mut at, bad) = (0, || "the release cannot be unpacked".to_string());
    while let Some(head) = t.get(at..at + 512).filter(|h| h[0] != 0) {
        let text = |r: std::ops::Range<usize>| String::from_utf8_lossy(&head[r]).trim_matches(['\0', ' ']).to_string();
        let size = usize::from_str_radix(&text(124..136), 8).map_err(|_| bad())?;
        let body = t.get(at + 512..(at + 512).checked_add(size).ok_or_else(bad)?).ok_or_else(bad)?;
        if matches!(head[156], 0 | b'0') && text(0..100).rsplit('/').next() == Some("graviton") {
            return Ok(body.to_vec());
        }
        at += 512 + size.next_multiple_of(512);
    }
    Err(bad())
}

fn fetch(u: &str, most: usize) -> Res<Response> {
    let r = net().fetch_blocking(Request::get(Url::parse(u).ok_or("unexpected address")?, Kind::Fetch, None))?;
    match r.status {
        200 if r.body.len() <= most => Ok(r),
        200 => Err("the server sent too much".into()),
        404 => Err("there is no release for this kind of computer yet".into()),
        n => Err(format!("the server answered with an error (HTTP {n})")),
    }
}

/// Which version a program is, if it runs at all.
fn version_of(p: &Path) -> Option<String> {
    let mut c = Command::new(p).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let end = Instant::now() + Duration::from_secs(10);
    let ok = loop {
        match c.try_wait().ok()? {
            Some(s) => break s.success(),
            None if Instant::now() > end => {
                let _ = c.kill();
                break c.wait().is_err();
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let mut t = String::new();
    c.stdout.take()?.take(100).read_to_string(&mut t).ok()?;
    t.trim().strip_prefix("Graviton ").filter(|_| ok).map(String::from)
}

/// A new file next to the program, or none if it is not the user's own: from a package, for example.
fn beside(exe: &Path) -> std::io::Result<(PathBuf, File)> {
    let p = exe.with_file_name(".graviton-update");
    let _ = std::fs::remove_file(&p);
    let f = File::options().write(true).create_new(true).mode(0o700).open(&p)?;
    Ok((p, f))
}

/// Puts another program in the place of this one, completely or not at all. Those that run keep what they have.
fn swap(exe: &Path, new: &[u8], version: &str) -> Res<()> {
    let (p, mut f) = beside(exe).map_err(|e| e.to_string())?;
    let mode = exe.metadata().map_or(0o755, |m| m.permissions().mode() & 0o777);
    let put = || -> Res<()> {
        f.write_all(new).and_then(|_| f.set_permissions(std::fs::Permissions::from_mode(mode))).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
        // A file that is open for writing cannot be started.
        drop(f);
        if version_of(&p).as_deref() != Some(version) {
            return Err("the new version does not start on this computer".into());
        }
        std::fs::rename(&p, exe).and_then(|_| File::open(exe.parent().unwrap_or(exe))?.sync_all()).map_err(|e| e.to_string())
    };
    let r = put();
    if r.is_err() {
        let _ = std::fs::remove_file(&p);
    }
    r
}

/// Looks for a new version, and with `get` puts it in the place of `exe`. Returns what has become of that, and the version.
fn update(from: &str, key: &str, exe: &Path, get: bool) -> Res<(&'static str, String)> {
    let own = env!("CARGO_PKG_VERSION");
    // Two at the same time would get in each other's way.
    let one = File::open(exe).map_err(|e| e.to_string())?;
    one.try_lock().map_err(|_| "another window is looking already")?;
    let o = read(&fetch(&format!("{from}/latest/download/update-{}-{}.txt", std::env::consts::OS, std::env::consts::ARCH), LIST)?.body, key)?;
    if !newer(&o.version, own) {
        return Ok(("none", own.into()));
    }
    // Another window may have done it already.
    if version_of(exe).is_some_and(|v| v == o.version || newer(&v, &o.version)) {
        return Ok(("ready", o.version));
    }
    match beside(exe) {
        Ok((p, _)) => drop(std::fs::remove_file(p)),
        Err(_) => return Ok(("elsewhere", o.version)),
    }
    if !get {
        return Ok(("there", o.version));
    }
    let r = fetch(&format!("{from}/download/v{}/{}", o.version, o.file), PROGRAM)?;
    if r.body.len() != o.size || sum(&r.body) != o.sum {
        return Err("the download is damaged, please try again".into());
    }
    swap(exe, &unpack(&r.body)?, &o.version)?;
    Ok(("ready", o.version))
}

pub fn update_and_exit(what: &str, exe: &str) -> ! {
    match FROM.ok_or("this Graviton was built from the source".into()).and_then(|f| update(f, KEY, Path::new(exe), what == "get")) {
        Ok((k, v)) => println!("{k} {v}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
    std::process::exit(0)
}

// ---------------------------------------------------------------- in the helper

/// Does what the browser asks for: to look, or to get what is there. The answer is one line.
pub fn serve(exe: &Path, what: &str) -> std::io::Result<String> {
    if !matches!(what, "look" | "get") || FROM.is_none() {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    let o = Command::new("/proc/self/exe").arg("--update").arg(what).arg(exe).stdin(Stdio::null()).output()?;
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).trim().to_string();
    if o.status.success() { Ok(text(o.stdout)) } else { Err(Error::other(text(o.stderr))) }
}
/// Starts the program anew, as it was started, but without the addresses.
pub fn start_again(exe: &Path) {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    let mut keep = vec![];
    for (i, x) in a.iter().enumerate() {
        if x == "--unlocked" {
            keep.push(x);
        } else if x == "--profile" || x == "--allow" {
            keep.extend(a[i..].iter().take(2));
        }
    }
    let _ = Command::new(exe).args(keep).stdin(Stdio::null()).spawn();
}

// ---------------------------------------------------------------- in the browser

#[derive(Default)]
pub struct Update {
    /// `look`, `get`: under way. Then what came out: `none`, `there`, `elsewhere`, `ready`, or `failed`.
    state: String,
    /// The version that this is about, or what went wrong.
    text: String,
    /// The next time to look, if that has not worked.
    again: Option<Instant>,
}
fn hours() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64() / 3600.)
}

impl Browser {
    pub(super) fn update_state(&self) -> Json {
        obj! {"own": FROM.is_some(), "state": self.update.state.as_str(), "text": self.update.text.as_str(), "version": env!("CARGO_PKG_VERSION")}
    }
    fn update_now(&mut self, state: &str, text: &str) {
        (self.update.state, self.update.text) = (state.into(), text.into());
        let v = self.update_state();
        self.emit("ui:update", v);
    }
    /// Now and then, if the user has not switched it off.
    pub(super) fn update_look(&mut self) {
        let u = &self.update;
        let due = (hours() - self.set.v.n("updateLooked")).abs() > EVERY && u.again.is_none_or(|t| Instant::now() > t);
        if FROM.is_some() && !self.headless && self.set.v.b("autoUpdate") && due && crate::apart::start().elapsed() > AFTER && matches!(u.state.as_str(), "" | "none" | "there" | "failed") {
            self.update_do("get");
        }
    }
    pub(super) fn update_do(&mut self, what: &str) {
        match what {
            "look" | "get" if FROM.is_some() && !matches!(self.update.state.as_str(), "look" | "get" | "ready") => {
                let (tx, w) = (self.tx.clone(), what.to_string());
                self.update_now(what, "");
                std::thread::spawn(move || {
                    let r = helper::ask(&["update", &w]).and_then(|mut s| {
                        let mut t = String::new();
                        s.read_to_string(&mut t).map(|_| t)
                    });
                    let r = r.map_err(|e| e.to_string()).and_then(|t| t.strip_prefix('y').map(String::from).ok_or(t.get(1..).filter(|t| !t.is_empty()).unwrap_or("no answer").into()));
                    let _ = tx.send(Ev::Update(r));
                });
            }
            "restart" if self.update.state == "ready" => {
                let _ = helper::ask(&["update", "restart"]);
                self.quit = true;
            }
            _ => {}
        }
    }
    pub(super) fn updated(&mut self, r: Res<String>) {
        match r {
            Ok(t) => {
                let (state, version) = t.split_once(' ').unwrap_or((&t, ""));
                self.set.set(&obj! {"updateLooked": hours()});
                self.update_now(state, version);
            }
            Err(e) => {
                self.update.again = Some(Instant::now() + Duration::from_secs(3600));
                self.update_now("failed", &e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn signed(key: &Ed25519KeyPair, t: &str) -> Vec<u8> {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        format!("{t}signature {}\n", hex(key.sign(t.as_bytes()).as_ref())).into_bytes()
    }
    fn list(v: &str, file: &[u8]) -> String {
        format!("graviton {v}\nfor {}-{}\nfile g.tar.gz\nsize {}\nsha256 {}\n", std::env::consts::OS, std::env::consts::ARCH, file.len(), sum(file))
    }
    /// A packed release with this program in it.
    fn release(program: &[u8]) -> Vec<u8> {
        let mut t = vec![];
        for (name, b) in [("graviton-9.9.9/LICENSE", &b"text"[..]), ("graviton-9.9.9/graviton", program)] {
            let mut h = [0; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[124..135].copy_from_slice(format!("{:011o}", b.len()).as_bytes());
            h[156] = b'0';
            t.extend(h);
            t.extend(b);
            t.resize(t.len().next_multiple_of(512), 0);
        }
        t.resize(t.len() + 1024, 0);
        crate::net::zip("gzip", true, &t).unwrap()
    }

    #[test]
    fn versions_and_lists() {
        assert!(newer("0.2.0", "0.1.9") && newer("0.10.0", "0.9.0") && newer("1.0.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0") && !newer("0.1.0", "0.2.0") && !newer("1.0", "0.1.0") && !newer("1.0.0-x", "0.1.0") && !newer("+1.0.0", "0.1.0"));
        let new = || Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref()).unwrap();
        let (key, other) = (new(), new());
        let public = |k: &Ed25519KeyPair| k.public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>();
        let good = signed(&key, &list("9.9.9", b"abc"));
        let o = read(&good, &public(&key)).unwrap();
        assert_eq!((o.version.as_str(), o.file.as_str(), o.size), ("9.9.9", "g.tar.gz", 3));
        // Another key, one letter changed anywhere, more text behind it, no signature.
        assert!(read(&good, &public(&other)).is_err() && read(&signed(&other, &list("9.9.9", b"abc")), &public(&key)).is_err());
        for i in 0..good.len() - 1 {
            let mut b = good.clone();
            b[i] ^= 1;
            assert!(read(&b, &public(&key)).is_err(), "{i}");
        }
        assert!(read(&[&good[..], b"graviton 9.9.10\n"].concat(), &public(&key)).is_err() && read(list("9.9.9", b"abc").as_bytes(), &public(&key)).is_err() && read(b"", &public(&key)).is_err());
        // Signed, but not for here.
        assert!(read(&signed(&key, "graviton 9.9.9\nfor moon-z80\nfile a\nsize 1\nsha256 0\n"), &public(&key)).is_err());
        assert!(read(&signed(&key, &list("9.9.9", b"abc").replace("g.tar.gz", "../g")), &public(&key)).is_err());
        assert_eq!(unhex(include_str!("release.pub")).unwrap().len(), 32);
    }

    #[test]
    fn a_new_program() {
        let d = std::env::temp_dir().join(format!("graviton-update-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("graviton");
        let is = |v: &str| format!("#!/bin/sh\necho Graviton {v}\n").into_bytes();
        std::fs::write(&exe, is("0.0.1")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o750)).unwrap();
        let new = unpack(&release(&is("9.9.9"))).unwrap();
        assert_eq!(new, is("9.9.9"));
        // One that says something else, or does not run, does not take the place of the old one.
        assert!(swap(&exe, &is("9.9.8"), "9.9.9").is_err() && swap(&exe, b"\x7fELF", "9.9.9").is_err());
        assert_eq!(version_of(&exe).as_deref(), Some("0.0.1"));
        swap(&exe, &new, "9.9.9").unwrap();
        assert_eq!((version_of(&exe).as_deref(), exe.metadata().unwrap().permissions().mode() & 0o777), (Some("9.9.9"), 0o750));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        for cut in [0, 1, 40, release(&new).len() / 2] {
            assert!(unpack(&release(&new)[..cut]).is_err(), "{cut}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
