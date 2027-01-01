//! The desktop's own dialog for choosing files, through `org.freedesktop.portal.FileChooser`, and its notices, through
//! `org.freedesktop.Notifications`: a client for D-Bus that knows just enough for that. Only the helper uses it.
use crate::apart::line;
use crate::net::url::percent_decode;
use std::ffi::OsString;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const AT: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
/// So long may the desktop take to start the portal, and to say that the dialog is coming.
const PATIENCE: Duration = Duration::from_secs(10);
/// Messages are not longer than this.
const MOST: usize = 16 << 20;

/// What to ask for.
pub struct Ask<'a> {
    /// The window that the dialog belongs to, like `x11:1a2b`.
    pub window: &'a str,
    pub title: &'a str,
    pub many: bool,
    pub folder: bool,
    /// The first of the filters, with a name; empty for all files.
    pub filter: Option<(String, Vec<String>)>,
    pub start: Option<&'a Path>,
}

extern "C" {
    fn getuid() -> u32;
}

/// Writes the values of a message.
#[derive(Default)]
struct Out(Vec<u8>);
impl Out {
    fn pad(&mut self, n: usize) {
        self.0.resize(self.0.len().next_multiple_of(n), 0);
    }
    fn u32(&mut self, n: u32) {
        self.pad(4);
        self.0.extend(n.to_le_bytes());
    }
    fn str(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend(s.as_bytes());
        self.0.push(0);
    }
    fn sig(&mut self, s: &str) {
        self.0.push(s.len() as u8);
        self.0.extend(s.as_bytes());
        self.0.push(0);
    }
    /// An array whose elements start at multiples of `n`.
    fn arr(&mut self, n: usize, f: impl FnOnce(&mut Out)) {
        self.u32(0);
        let len = self.0.len();
        self.pad(n);
        let from = self.0.len();
        f(self);
        let n = (self.0.len() - from) as u32;
        self.0[len - 4..len].copy_from_slice(&n.to_le_bytes());
    }
    /// An entry of `a{sv}`.
    fn entry(&mut self, k: &str, sig: &str, f: impl FnOnce(&mut Out)) {
        self.pad(8);
        self.str(k);
        self.sig(sig);
        f(self);
    }
}

/// A value of a message, as far as anybody here wants to know.
#[derive(Debug, PartialEq)]
enum Val {
    Num(u64),
    Str(String),
    /// An array, a structure, or an entry of a dictionary.
    All(Vec<Val>),
}
impl Val {
    fn str(&self) -> &str {
        if let Val::Str(s) = self { s } else { "" }
    }
    fn all(&self) -> &[Val] {
        if let Val::All(l) = self { l } else { &[] }
    }
    /// What an `a{sv}` has under this name.
    fn get(&self, k: &str) -> Option<&Val> {
        self.all().iter().find(|e| e.all().first().is_some_and(|n| n.str() == k))?.all().get(1)
    }
}

/// Reads values, going by their signature.
struct In<'a> {
    b: &'a [u8],
    at: usize,
    big: bool,
}
impl In<'_> {
    fn take(&mut self, n: usize, align: usize) -> Option<&[u8]> {
        let from = self.at.next_multiple_of(align);
        let r = self.b.get(from..from.checked_add(n)?)?;
        self.at = from + n;
        Some(r)
    }
    fn num(&mut self, n: usize) -> Option<u64> {
        let big = self.big;
        let b = self.take(n, n)?.iter().map(|b| *b as u64);
        Some(if big { b.fold(0, |a, b| a << 8 | b) } else { b.rev().fold(0, |a, b| a << 8 | b) })
    }
    fn str(&mut self, n: usize) -> Option<Val> {
        let s = String::from_utf8_lossy(self.take(n, 1)?).into_owned();
        self.take(1, 1)?;
        Some(Val::Str(s))
    }
    /// The next value of the signature `s`, which gets shorter by it.
    fn val(&mut self, s: &mut &[u8], deep: u32) -> Option<Val> {
        let (c, rest) = s.split_first().filter(|_| deep < 32)?;
        *s = rest;
        Some(match c {
            b'y' => Val::Num(self.num(1)?),
            b'n' | b'q' => Val::Num(self.num(2)?),
            b'b' | b'i' | b'u' | b'h' => Val::Num(self.num(4)?),
            b'x' | b't' | b'd' => Val::Num(self.num(8)?),
            b's' | b'o' => {
                let n = self.num(4)?;
                self.str(n as usize)?
            }
            b'g' => {
                let n = self.num(1)?;
                self.str(n as usize)?
            }
            b'v' => {
                let n = self.num(1)?;
                let g = self.str(n as usize)?;
                self.val(&mut g.str().as_bytes(), deep + 1)?
            }
            b'a' => {
                let n = self.num(4)? as usize;
                let align = match rest.first()? {
                    b'y' | b'g' | b'v' => 1,
                    b'n' | b'q' => 2,
                    b'x' | b't' | b'd' | b'(' | b'{' => 8,
                    _ => 4,
                };
                self.take(0, align)?;
                let end = self.at.checked_add(n).filter(|e| *e <= self.b.len())?;
                let mut l = vec![];
                while self.at < end {
                    let (mut one, from) = (rest, self.at);
                    l.push(self.val(&mut one, deep + 1)?);
                    // `()` takes no room, and would go on for ever.
                    (self.at > from).then_some(())?;
                }
                skip(s, deep + 1)?;
                Val::All(l)
            }
            b'(' | b'{' => {
                self.take(0, 8)?;
                let mut l = vec![];
                while !matches!(s.first()?, b')' | b'}') {
                    l.push(self.val(s, deep + 1)?);
                }
                *s = &s[1..];
                Val::All(l)
            }
            _ => return None,
        })
    }
}
/// Goes past one type of a signature.
fn skip(s: &mut &[u8], deep: u32) -> Option<()> {
    let (c, rest) = s.split_first().filter(|_| deep < 32)?;
    *s = rest;
    match c {
        b'a' => skip(s, deep + 1),
        b'(' | b'{' => {
            while !matches!(s.first()?, b')' | b'}') {
                skip(s, deep + 1)?;
            }
            *s = &s[1..];
            Some(())
        }
        _ => Some(()),
    }
}

/// A message that has come, with its kind (2 is an answer, 3 an error, 4 a signal).
struct Msg {
    kind: u8,
    /// Its fields by their numbers: 1 path, 3 member, 4 name of the error, 5 what it answers, 8 signature.
    head: Val,
    body: Vec<Val>,
}
impl Msg {
    fn field(&self, n: u64) -> Option<&Val> {
        self.head.all().iter().find(|e| e.all().first() == Some(&Val::Num(n)))?.all().get(1)
    }
}

struct Bus {
    s: UnixStream,
    serial: u32,
    b: Vec<u8>,
    /// Ends everything when nobody is there any more.
    boss: RawFd,
}

fn bad(t: &str) -> Error {
    Error::other(t.to_string())
}

impl Bus {
    fn open(boss: RawFd) -> Result<Bus> {
        let own = std::env::var("XDG_RUNTIME_DIR").map(|d| format!("unix:path={d}/bus"));
        let l = std::env::var("DBUS_SESSION_BUS_ADDRESS").or(own).map_err(|_| bad("no session bus"))?;
        let s = l.split(';').filter_map(|a| a.strip_prefix("unix:")).flat_map(|a| a.split(',')).filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            let v = percent_decode(v);
            match k {
                "path" => UnixStream::connect(PathBuf::from(OsString::from_vec(v))).ok(),
                "abstract" => UnixStream::connect_addr(&SocketAddr::from_abstract_name(v).ok()?).ok(),
                _ => None,
            }
        }).next().ok_or_else(|| bad("no session bus"))?;
        Bus::over(s, boss)
    }
    fn over(mut s: UnixStream, boss: RawFd) -> Result<Bus> {
        // SAFETY: only returns a number.
        let who: String = unsafe { getuid() }.to_string().bytes().map(|b| format!("{b:02x}")).collect();
        s.set_read_timeout(Some(PATIENCE))?;
        s.set_write_timeout(Some(PATIENCE))?;
        s.write_all(format!("\0AUTH EXTERNAL {who}\r\n").as_bytes())?;
        let mut t = vec![];
        while !t.ends_with(b"\r\n") && t.len() < 1000 {
            let mut b = [0];
            s.read_exact(&mut b)?;
            t.push(b[0]);
        }
        if !t.starts_with(b"OK") {
            return Err(bad("the session bus does not want us"));
        }
        s.write_all(b"BEGIN\r\n")?;
        Ok(Bus { s, serial: 0, b: vec![], boss })
    }
    fn send(&mut self, (to, path, face, member): (&str, &str, &str, &str), sig: &str, body: Out) -> Result<u32> {
        self.serial += 1;
        let mut o = Out(vec![b'l', 1, 0, 1]);
        o.u32(body.0.len() as u32);
        o.u32(self.serial);
        o.arr(8, |o| {
            for (n, g, v) in [(1, "o", path), (2, "s", face), (3, "s", member), (6, "s", to), (8, "g", sig)] {
                o.pad(8);
                o.0.push(n);
                o.sig(g);
                if g == "g" { o.sig(v) } else { o.str(v) }
            }
        });
        o.pad(8);
        o.0.extend(body.0);
        self.s.write_all(&o.0)?;
        Ok(self.serial)
    }
    /// The next message; an error of the kind `TimedOut` if there is none until then.
    fn next(&mut self, until: Option<Instant>) -> Result<Msg> {
        loop {
            if let Some(m) = self.whole()? {
                return Ok(m);
            }
            let ms = match until.map(|u| u.saturating_duration_since(Instant::now())) {
                Some(d) if d.is_zero() => return Err(ErrorKind::TimedOut.into()),
                d => d.map_or(-1, |d| d.as_millis() as i32 + 1),
            };
            let mut l = [self.s.as_raw_fd(), self.boss].map(|fd| line::Poll { fd, want: line::IN, is: 0 });
            line::wait(&mut l, ms);
            // Whoever asked says nothing more, so this can only be the end.
            if l[1].is != 0 {
                return Err(ErrorKind::Interrupted.into());
            }
            if l[0].is != 0 {
                let mut b = [0; 8192];
                let n = self.s.read(&mut b)?;
                if n == 0 || self.b.len() > MOST {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                self.b.extend(&b[..n]);
            }
        }
    }
    /// The first message of those bytes that are here, if all of it is.
    fn whole(&mut self) -> Result<Option<Msg>> {
        if self.b.len() < 16 {
            return Ok(None);
        }
        let big = self.b[0] == b'B';
        let n = |i: usize| In { b: &self.b, at: i, big }.num(4).unwrap_or(0) as usize;
        let head = 16 + n(12);
        let all = head.next_multiple_of(8) + n(4);
        if n(12) > MOST || n(4) > MOST {
            return Err(bad("a message of the session bus is too long"));
        }
        if self.b.len() < all {
            return Ok(None);
        }
        let b: Vec<u8> = self.b.drain(..all).collect();
        let head_val = In { b: &b[..head], at: 12, big }.val(&mut &b"a(yv)"[..], 0).ok_or_else(|| bad("a message of the session bus makes no sense"))?;
        let mut m = Msg { kind: b[1], head: head_val, body: vec![] };
        let sig = m.field(8).map_or(String::new(), |s| s.str().into());
        let (mut s, mut i) = (sig.as_bytes(), In { b: &b[head.next_multiple_of(8)..], at: 0, big });
        while !s.is_empty() {
            m.body.push(i.val(&mut s, 0).ok_or_else(|| bad("a message of the session bus makes no sense"))?);
        }
        Ok(Some(m))
    }
    /// The answer to a call. Signals that come before it are left out, but for those that `f` takes.
    fn answer(&mut self, no: u32, until: Instant, mut f: impl FnMut(Msg)) -> Result<Vec<Val>> {
        loop {
            let m = self.next(Some(until))?;
            match m.kind {
                2 | 3 if m.field(5) == Some(&Val::Num(no as u64)) => {
                    return if m.kind == 2 { Ok(m.body) } else { Err(bad(m.body.first().or(m.field(4)).map_or("", |v| v.str()))) };
                }
                4 => f(m),
                _ => {}
            }
        }
    }
}

/// Shows what the browser wants shown, and tells it what the user does with that, until the line to it closes.
pub fn notices(s: UnixStream) -> Result<()> {
    s.set_read_timeout(Some(PATIENCE))?;
    let bus = Bus::open(s.as_raw_fd())?;
    notices_over(bus, s)
}
fn notices_over(mut bus: Bus, mut s: UnixStream) -> Result<()> {
    const TO: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    let me = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");
    let until = || Instant::now() + PATIENCE;
    let no = bus.send((me.0, me.1, me.2, "Hello"), "", Out::default())?;
    // What the browser says in the meantime waits for its turn.
    bus.boss = -1;
    bus.answer(no, until(), |_| {})?;
    let mut o = Out::default();
    o.str(&format!("type='signal',sender='{TO}',interface='{TO}'"));
    bus.send((me.0, me.1, me.2, "AddMatch"), "s", o)?;
    let no = bus.send((TO, PATH, TO, "GetCapabilities"), "", Out::default())?;
    let can = bus.answer(no, until(), |_| {})?;
    let marks = can.first().is_some_and(|l| l.all().iter().any(|v| v.str() == "body-markup"));
    // What the service calls them, and what the browser does.
    let mut there: Vec<(u64, u16)> = vec![];
    let mut early: Vec<Msg> = vec![];
    // If this does not arrive, the browser is gone. The next look at the line says so, and then all of them are taken away.
    let mut tell = { let mut s = s.try_clone()?; move |no: u16, what: u8| drop(s.write_all(&[no as u8, (no >> 8) as u8, what])) };
    loop {
        for m in early.drain(..) {
            let id = m.body.first().and_then(|v| if let Val::Num(n) = v { Some(*n) } else { None });
            let Some(i) = there.iter().position(|t| Some(t.0) == id) else { continue };
            match m.field(3).map_or("", |v| v.str()) {
                "ActionInvoked" => tell(there[i].1, 1),
                "NotificationClosed" => tell(there.swap_remove(i).1, 2),
                _ => {}
            }
        }
        bus.boss = s.as_raw_fd();
        match bus.next(None) {
            Ok(m) => {
                early.extend((m.kind == 4).then_some(m));
                continue;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => bus.boss = -1,
            Err(e) => return Err(e),
        }
        // The browser says something, or is not there any more.
        let next = super::notice::desk::next(&mut s);
        let (no, card) = match next {
            Ok(n) => n,
            Err(_) => {
                for (id, _) in there {
                    let mut o = Out::default();
                    o.u32(id as u32);
                    bus.send((TO, PATH, TO, "CloseNotification"), "u", o)?;
                }
                return Ok(());
            }
        };
        let Some((from, n)) = card else {
            if let Some(i) = there.iter().position(|t| t.1 == no) {
                let mut o = Out::default();
                o.u32(there.swap_remove(i).0 as u32);
                bus.send((TO, PATH, TO, "CloseNotification"), "u", o)?;
            }
            continue;
        };
        let body = format!("{from}{}{}", if n.body.is_empty() { "" } else { "\n" }, n.body);
        let body = if marks { body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") } else { body };
        let mut o = Out::default();
        o.str("Graviton");
        o.u32(0);
        o.str("graviton");
        o.str(&n.title);
        o.str(&body);
        o.arr(4, |o| ["default", "Open"].into_iter().for_each(|t| o.str(t)));
        o.arr(8, |o| {
            o.entry("desktop-entry", "s", |o| o.str("graviton"));
            if n.silent {
                o.entry("suppress-sound", "b", |o| o.u32(1));
            }
            let side = crate::page::wish::SIDE as u32;
            if n.icon.len() as u32 == side * side * 4 {
                o.entry("image-data", "(iiibiiay)", |o| {
                    o.pad(8);
                    [side, side, side * 4, 1, 8, 4].into_iter().for_each(|v| o.u32(v));
                    o.arr(1, |o| o.0.extend(&n.icon));
                });
            }
        });
        o.u32(if n.stays { 0 } else { u32::MAX });
        let q = bus.send((TO, PATH, TO, "Notify"), "susssasa{sv}i", o)?;
        match bus.answer(q, until(), |m| early.push(m)).ok().and_then(|b| if let Some(Val::Num(id)) = b.first() { Some(*id) } else { None }) {
            Some(id) => {
                there.push((id, no));
                tell(no, 0);
            }
            None => tell(no, 3),
        }
    }
}

/// Shows the dialog and waits for the user: `Ok(None)` if they do not want to. An error means that this
/// desktop has no such dialog, or, with `Interrupted`, that nobody wants to know any more: `boss` is the
/// line to whoever asked, which closes then.
pub fn choose(a: &Ask, boss: RawFd) -> Result<Option<Vec<PathBuf>>> {
    let mut bus = Bus::open(boss)?;
    let until = Instant::now() + PATIENCE;
    let me = ("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus");
    let no = bus.send((me.0, me.1, me.2, "Hello"), "", Out::default())?;
    let name = bus.answer(no, until, |_| {})?.first().map_or(String::new(), |v| v.str().into());
    // The place where the answer will be is known before: so nothing can be missed.
    let token = format!("graviton{}", std::process::id());
    let at = format!("{AT}/request/{}/{token}", name.trim_start_matches(':').replace('.', "_"));
    let mut o = Out::default();
    o.str(&format!("type='signal',sender='{PORTAL}',interface='{REQUEST}',member='Response'"));
    bus.send((me.0, me.1, me.2, "AddMatch"), "s", o)?;
    let mut o = Out::default();
    o.str(a.window);
    o.str(a.title);
    o.arr(8, |o| {
        o.entry("handle_token", "s", |o| o.str(&token));
        o.entry("modal", "b", |o| o.u32(1));
        o.entry("multiple", "b", |o| o.u32(a.many as u32));
        o.entry("directory", "b", |o| o.u32(a.folder as u32));
        if let Some(d) = a.start {
            o.entry("current_folder", "ay", |o| o.arr(1, |o| {
                o.0.extend(d.as_os_str().as_encoded_bytes());
                o.0.push(0);
            }));
        }
        if let Some((name, l)) = &a.filter {
            let all = [(name.as_str(), &l[..]), ("All files", &["*".to_string()][..])];
            o.entry("filters", "a(sa(us))", |o| o.arr(8, |o| {
                for (name, l) in all {
                    o.pad(8);
                    o.str(name);
                    o.arr(8, |o| l.iter().for_each(|p| {
                        o.pad(8);
                        // 0 is a pattern for names, 1 a type.
                        o.u32(p.contains('/') as u32);
                        o.str(p);
                    }));
                }
            }));
        }
    });
    let no = bus.send((PORTAL, AT, "org.freedesktop.portal.FileChooser", "OpenFile"), "ssa{sv}", o)?;
    let mut early = vec![];
    let asked = Instant::now();
    let handle = bus.answer(no, until, |m| early.push(m))?.first().map_or(String::new(), |v| v.str().into());
    let mine = |m: &Msg| m.kind == 4 && m.field(3).is_some_and(|v| v.str() == "Response") && m.field(1).is_some_and(|p| p.str() == at || p.str() == handle);
    let r = loop {
        let m = if early.is_empty() { bus.next(None)? } else { early.remove(0) };
        if mine(&m) {
            break m;
        }
    };
    match r.body.first() {
        Some(Val::Num(0)) => {}
        // It ended before anybody can have seen it: there is a portal, but nothing that shows the dialog.
        Some(Val::Num(2)) if asked.elapsed() < Duration::from_millis(700) => return Err(bad("the dialog did not open")),
        _ => return Ok(None),
    }
    let l = r.body.get(1).and_then(|v| v.get("uris")).map_or(&[][..], |v| v.all());
    let path = |v: &Val| Some(PathBuf::from(OsString::from_vec(percent_decode(v.str().strip_prefix("file://")?))));
    Ok(Some(l.iter().filter_map(path).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The browser on one side and the service on the other, with everything that the helper says to it.
    #[test]
    fn notices_reach_the_desktop() {
        use super::super::notice::Deed;
        use crate::apart::wire::Wire;
        use crate::page::wish::{Notice, SIDE};
        let ((mut desk, bus), (mut browser, helper)) = (UnixStream::pair().unwrap(), UnixStream::pair().unwrap());
        desk.set_read_timeout(Some(PATIENCE)).unwrap();
        browser.set_read_timeout(Some(PATIENCE)).unwrap();
        let t = std::thread::spawn(move || notices_over(Bus::over(bus, helper.as_raw_fd()).unwrap(), helper));
        // The words before the first message.
        let mut words = vec![];
        while !words.ends_with(b"\r\n") {
            let mut b = [0];
            desk.read_exact(&mut b).unwrap();
            words.push(b[0]);
        }
        assert!(words.starts_with(b"\0AUTH EXTERNAL "));
        desk.write_all(b"OK 1234\r\n").unwrap();
        let mut b = [0; 7];
        desk.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"BEGIN\r\n");
        let mut d = Bus { s: desk, serial: 0, b: vec![], boss: -1 };
        // The next call with this name, and its number, which is behind the length of the body.
        let call = |d: &mut Bus, name: &str| loop {
            while d.b.len() < 16 {
                let mut b = [0; 4096];
                let n = d.s.read(&mut b).unwrap();
                assert!(n > 0, "no {name}: the other side has ended");
                d.b.extend(&b[..n]);
            }
            let no = u32::from_le_bytes(d.b[8..12].try_into().unwrap());
            let m = d.next(Some(Instant::now() + PATIENCE)).unwrap();
            if m.field(3).unwrap().str() == name {
                break (no, m);
            }
        };
        // An answer to it, or a signal.
        let say = |d: &mut Bus, to: Option<u32>, name: &str, sig: &str, body: Out| {
            d.serial += 1;
            let mut o = Out(vec![b'l', if to.is_some() { 2 } else { 4 }, 0, 1]);
            o.u32(body.0.len() as u32);
            o.u32(d.serial);
            o.arr(8, |o| {
                o.pad(8);
                if let Some(n) = to {
                    o.0.push(5);
                    o.sig("u");
                    o.u32(n);
                } else {
                    o.0.push(3);
                    o.sig("s");
                    o.str(name);
                }
                o.pad(8);
                o.0.push(8);
                o.sig("g");
                o.sig(sig);
            });
            o.pad(8);
            o.0.extend(body.0);
            d.s.write_all(&o.0).unwrap();
        };
        let text = |t: &str| { let mut o = Out::default(); o.str(t); o };
        let (no, _) = call(&mut d, "Hello");
        say(&mut d, Some(no), "", "s", text(":1.1"));
        let (no, _) = call(&mut d, "GetCapabilities");
        let mut o = Out::default();
        o.arr(4, |o| o.str("body-markup"));
        say(&mut d, Some(no), "", "as", o);
        let mut show = |no: u16, n: Option<Notice>| {
            let mut b = vec![];
            if let Some(n) = n {
                "a.example".to_string().put(&mut b);
                n.put(&mut b);
            }
            browser.write_all(&(b.len() as u32).to_le_bytes()).unwrap();
            browser.write_all(&no.to_le_bytes()).unwrap();
            browser.write_all(&b).unwrap();
        };
        show(300, Some(Notice { title: "<b>Hi".into(), body: "1 < 2".into(), icon: vec![9; SIDE * SIDE * 4], silent: true, ..Default::default() }));
        let (no, m) = call(&mut d, "Notify");
        let b = &m.body;
        assert_eq!([b[0].str(), b[3].str(), b[4].str()], ["Graviton", "<b>Hi", "a.example\n1 &lt; 2"]);
        assert_eq!((b[6].get("suppress-sound"), &b[6].get("image-data").unwrap().all()[..6]), (Some(&Val::Num(1)), &[96, 96, 384, 1, 8, 4].map(Val::Num)[..]));
        // Somebody clicks before the answer is there.
        let id = |n: u32| { let mut o = Out::default(); o.u32(n); o };
        let mut o = id(77);
        o.str("default");
        say(&mut d, None, "ActionInvoked", "us", o);
        say(&mut d, Some(no), "", "u", id(77));
        let mut said = [0; 6];
        let mut r = browser.try_clone().unwrap();
        r.read_exact(&mut said).unwrap();
        assert_eq!(said, [44, 1, Deed::Shown as u8, 44, 1, Deed::Clicked as u8]);
        // The service or the user takes it away, or the page.
        let mut o = id(77);
        o.u32(2);
        say(&mut d, None, "NotificationClosed", "uu", o);
        r.read_exact(&mut said[..3]).unwrap();
        assert_eq!(said[..3], [44, 1, Deed::Closed as u8]);
        let mut show = |no: u16, n: Option<Notice>| {
            let mut b = vec![];
            if let Some(n) = n {
                String::new().put(&mut b);
                n.put(&mut b);
            }
            r.write_all(&[&(b.len() as u32).to_le_bytes()[..], &no.to_le_bytes(), &b].concat()).unwrap();
        };
        show(2, Some(Notice::default()));
        let (no, _) = call(&mut d, "Notify");
        say(&mut d, Some(no), "", "u", id(78));
        show(2, None);
        assert_eq!(call(&mut d, "CloseNotification").1.body, [Val::Num(78)]);
        show(3, Some(Notice::default()));
        let (no, _) = call(&mut d, "Notify");
        // The browser ends before the service has said how it calls this one, which has to go away too.
        drop((r, browser));
        say(&mut d, Some(no), "", "u", id(79));
        assert_eq!(call(&mut d, "CloseNotification").1.body, [Val::Num(79)]);
        t.join().unwrap().unwrap();
    }

    #[test]
    fn values() {
        let mut o = Out::default();
        o.str("a");
        o.arr(8, |o| {
            o.entry("many", "b", |o| o.u32(1));
            o.entry("list", "a(sa(us))", |o| o.arr(8, |o| {
                o.pad(8);
                o.str("Pictures");
                o.arr(8, |o| {
                    o.pad(8);
                    o.u32(0);
                    o.str("*.png");
                });
            }));
            o.entry("none", "as", |o| o.arr(4, |_| {}));
        });
        o.u32(7);
        let mut s = &b"sa{sv}u"[..];
        let mut i = In { b: &o.0, at: 0, big: false };
        assert_eq!(i.val(&mut s, 0).unwrap().str(), "a");
        let d = i.val(&mut s, 0).unwrap();
        assert_eq!((d.get("many"), d.get("none")), (Some(&Val::Num(1)), Some(&Val::All(vec![]))));
        let l = d.get("list").unwrap().all()[0].all();
        assert_eq!((l[0].str(), &l[1].all()[0]), ("Pictures", &Val::All(vec![Val::Num(0), Val::Str("*.png".into())])));
        assert_eq!((i.val(&mut s, 0), s.len(), i.at), (Some(Val::Num(7)), 0, o.0.len()));
        // Nonsense ends, too.
        for (b, s) in [(&[255; 40][..], "as"), (&[0; 40][..], "a"), (&[1; 40][..], "v"), (&[0; 8][..], "((("), (&[1; 40][..], "a()")] {
            assert!(In { b, at: 0, big: false }.val(&mut s.as_bytes(), 0).is_none(), "{s}");
        }
        let deep = "a".repeat(100) + "y";
        assert!(In { b: &[0; 8], at: 0, big: true }.val(&mut deep.as_bytes(), 0).is_none());
    }
}
