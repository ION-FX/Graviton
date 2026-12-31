//! Texts that pages have read aloud (`speechSynthesis`). There is one voice for the whole browser, and what is to be said
//! stands in line for it. Windows speaks with the voices that are installed there (SAPI), Linux through Speech
//! Dispatcher, which only the helper can reach.
use super::*;
use crate::page::wish::{Speech, Wish};
use std::collections::VecDeque;

/// So many texts of a tab can stand in line.
const MOST: usize = 20;
/// So many voices a page hears of.
const VOICES: usize = 500;
/// How often to look for what has been said.
const TICK: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Voice {
    pub name: String,
    pub lang: String,
    /// The one that speaks if nothing says who should.
    pub usual: bool,
}
/// What is asked of the one who speaks.
pub enum Order {
    /// Read this with the voice of this number. It is told by its own number from then on.
    Say(u32, usize, Box<Speech>),
    Stop,
    Hold(bool),
}
#[derive(Debug, PartialEq)]
pub enum Said {
    /// Always the first.
    Voices(Vec<Voice>),
    Began(u32),
    /// A sentence, or else a word: where it begins in the text and how long it is, in UTF-16.
    Part(u32, bool, u32, u32),
    /// Whether all of it has been said.
    Ended(u32, bool),
}

/// The voice for this text: the one that it asks for, or one for its language.
fn pick(l: &[Voice], s: &Speech) -> Option<usize> {
    if s.voice > 0 {
        return Some(s.voice as usize - 1).filter(|i| *i < l.len());
    }
    let main = |l: &str| l.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    let usual = l.iter().position(|v| v.usual).or(Some(0).filter(|_| !l.is_empty()))?;
    if s.lang.is_empty() || l[usual].lang.eq_ignore_ascii_case(&s.lang) {
        return Some(usual);
    }
    let same = l.iter().position(|v| v.lang.eq_ignore_ascii_case(&s.lang));
    same.or_else(|| Some(usual).filter(|u| main(&l[*u].lang) == main(&s.lang))).or_else(|| l.iter().position(|v| main(&v.lang) == main(&s.lang))).or(Some(usual))
}

struct Turn {
    tab: u32,
    ticket: u32,
    no: u32,
    held: bool,
    /// It has begun.
    on: bool,
    what: Box<Speech>,
}
/// Something for the page of this tab, with its ticket.
pub type Word = (u32, u32, String);
/// The line. The first one is being said, unless `free`.
#[derive(Default)]
pub struct Talk {
    to: Option<Sender<Order>>,
    voices: Option<Vec<Voice>>,
    /// Who waits for the voices.
    asked: Vec<(u32, u32)>,
    line: VecDeque<Turn>,
    busy: bool,
    next: u32,
}
impl Talk {
    /// Whether this tab can be heard speaking.
    pub fn heard(&self, tab: u32) -> bool {
        self.busy && self.line.front().is_some_and(|t| t.tab == tab && t.on && !t.held)
    }
    /// `start` gets the one who speaks, and `used` says whether the user has done anything in that page.
    pub fn wish(&mut self, (tab, ticket): (u32, u32), what: Wish, used: bool, start: impl FnOnce() -> Option<Sender<Order>>) -> Vec<Word> {
        let say = |t: &str| vec![(tab, ticket, t.to_string())];
        if matches!(what, Wish::Voices | Wish::Say(_)) && self.to.is_none() {
            self.to = start();
            if self.to.is_none() {
                return say(if matches!(what, Wish::Voices) { "voices" } else { "failed" });
            }
        }
        match what {
            Wish::Voices => match &self.voices {
                Some(l) => vec![(tab, ticket, told(l))],
                None => {
                    self.asked.truncate(1000);
                    self.asked.push((tab, ticket));
                    vec![]
                }
            },
            Wish::Say(_) if !used => say("refused"),
            Wish::Say(what) => {
                if self.line.iter().filter(|t| t.tab == tab).count() >= MOST {
                    return say("failed");
                }
                self.next = self.next.wrapping_add(1);
                self.line.push_back(Turn { tab, ticket, no: self.next, held: false, on: false, what });
                self.go()
            }
            Wish::Hold(held) => {
                let Some(i) = self.line.iter().position(|t| (t.tab, t.ticket) == (tab, ticket)) else { return vec![] };
                if std::mem::replace(&mut self.line[i].held, held) == held {
                    return vec![];
                }
                if i == 0 && self.busy {
                    self.order(Order::Hold(held));
                }
                let mut l = say(if held { "paused" } else { "resumed" });
                l.extend(self.go());
                l
            }
            Wish::End => {
                let Some(i) = self.line.iter().position(|t| (t.tab, t.ticket) == (tab, ticket)) else { return vec![] };
                let mut l = say("closed");
                self.drop_turn(i);
                l.extend(self.go());
                l
            }
            _ => vec![],
        }
    }
    /// The page of this tab is not there any more.
    pub fn gone(&mut self, tab: u32) -> Vec<Word> {
        self.asked.retain(|a| a.0 != tab);
        while let Some(i) = self.line.iter().position(|t| t.tab == tab) {
            self.drop_turn(i);
        }
        self.go()
    }
    pub fn said(&mut self, s: Said) -> Vec<Word> {
        let now = |l: &VecDeque<Turn>, no: u32| l.front().filter(|t| t.no == no).map(|t| (t.tab, t.ticket));
        match s {
            Said::Voices(mut l) => {
                l.truncate(VOICES);
                l.iter_mut().for_each(|v| [&mut v.name, &mut v.lang].into_iter().for_each(|t| t.retain(|c| !c.is_control())));
                let t = told(&l);
                self.voices = Some(l);
                let mut l: Vec<Word> = self.asked.drain(..).map(|(a, b)| (a, b, t.clone())).collect();
                l.extend(self.go());
                l
            }
            Said::Began(no) => now(&self.line, no).map(|(a, b)| {
                self.line[0].on = true;
                (a, b, "began".into())
            }).into_iter().collect(),
            Said::Part(no, whole, at, len) => now(&self.line, no).map(|(a, b)| (a, b, format!("{} {at} {len}", if whole { "sentence" } else { "word" }))).into_iter().collect(),
            Said::Ended(no, ok) => {
                let Some((a, b)) = now(&self.line, no) else { return vec![] };
                self.line.pop_front();
                self.busy = false;
                let mut l = vec![(a, b, if ok { "ended" } else { "failed" }.to_string())];
                l.extend(self.go());
                l
            }
        }
    }
    fn order(&mut self, o: Order) {
        if self.to.as_ref().is_some_and(|t| t.send(o).is_err()) {
            self.to = None;
        }
    }
    fn drop_turn(&mut self, i: usize) {
        self.line.remove(i);
        if i == 0 && self.busy {
            self.busy = false;
            self.order(Order::Stop);
        }
    }
    /// Lets the next one speak, if nobody does. One that is held does not keep the others from it.
    fn go(&mut self) -> Vec<Word> {
        let mut out = vec![];
        let Some(l) = &self.voices else { return out };
        if self.busy && self.line[0].held {
            if self.line.iter().any(|t| t.tab != self.line[0].tab && !t.held) {
                out.push((self.line[0].tab, self.line[0].ticket, "lost".into()));
                self.line.pop_front();
                self.busy = false;
                self.order(Order::Stop);
                out.extend(self.go());
                return out;
            }
        }
        if self.busy {
            return out;
        }
        while let Some(i) = self.line.iter().position(|t| !t.held) {
            let Some(t) = self.line.remove(i) else { break };
            let Some(v) = pick(l, &t.what) else {
                out.push((t.tab, t.ticket, "failed".into()));
                continue;
            };
            let (no, what) = (t.no, t.what.clone());
            self.line.push_front(t);
            self.busy = true;
            self.order(Order::Say(no, v, what));
            if self.to.is_none() {
                // The one who speaks has ended. The next text gets another one.
                self.busy = false;
                self.voices = None;
                out.extend(self.line.drain(..).map(|t| (t.tab, t.ticket, "failed".to_string())));
            }
            break;
        }
        out
    }
}
/// The voices as a page gets them: a line for each.
fn told(l: &[Voice]) -> String {
    l.iter().fold("voices".to_string(), |s, v| s + &format!("\n{}\t{}\t{}", v.name, v.lang, v.usual as u8))
}

/// Starts the one who speaks, in a thread of its own. `quiet`: nobody hears it, it prints what it says.
pub fn start(quiet: bool, say: impl Fn(Said) + Send + 'static) -> Option<Sender<Order>> {
    let (tx, rx) = channel();
    let f = move || {
        if quiet {
            return hushed(rx, &say);
        }
        #[cfg(windows)]
        sapi::run(rx, &say);
        #[cfg(target_os = "linux")]
        dispatcher::run(rx, &say);
    };
    if !quiet && !cfg!(any(windows, target_os = "linux")) {
        return None;
    }
    std::thread::Builder::new().name("voice".into()).stack_size(512 << 10).spawn(f).ok().map(|_| tx)
}

/// For tests: two voices that print what they say, a word in every tick.
fn hushed(rx: Receiver<Order>, say: &dyn Fn(Said)) {
    let voice = |n: &str, l: &str, usual| Voice { name: n.into(), lang: l.into(), usual };
    say(Said::Voices(vec![voice("Test One", "en-US", true), voice("Test Two", "sv-SE", false)]));
    let (mut now, mut held): (Option<(u32, VecDeque<(u32, u32)>)>, bool) = (None, false);
    loop {
        match if now.is_some() { rx.recv_timeout(TICK) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } {
            Ok(Order::Say(no, v, s)) => {
                println!("voice {}: {} | {} {} {} | {}", v + 1, s.lang, s.rate, s.pitch, s.volume, s.text.replace('\n', " "));
                let mut at = 0;
                let l = s.text.split(' ').map(|w| {
                    let n = w.encode_utf16().count() as u32;
                    at += n + 1;
                    (at - n - 1, n)
                });
                (now, held) = (Some((no, l.filter(|w| w.1 > 0).collect())), false);
                say(Said::Began(no));
            }
            Ok(Order::Stop) => now = None,
            Ok(Order::Hold(h)) => held = h,
            Err(RecvTimeoutError::Disconnected) => return,
            Err(_) if held => {}
            Err(_) => match now.as_mut().map(|(no, l)| (*no, l.pop_front())) {
                Some((no, Some((at, n)))) => say(Said::Part(no, false, at, n)),
                Some((no, None)) => {
                    now = None;
                    say(Said::Ended(no, true));
                }
                None => {}
            },
        }
    }
}

impl Browser {
    fn tell(&mut self, l: Vec<Word>) {
        // The sign that a tab can be heard.
        self.tabs_dirty = true;
        for (tab, ticket, got) in l {
            self.wished(tab, ticket, &got);
        }
    }
    pub(super) fn wish_aloud(&mut self, id: u32, ticket: u32, what: Wish) {
        let used = self.get(id).is_some_and(|t| t.told.used().is_some());
        let (tx, quiet) = (self.tx.clone(), self.headless);
        let l = self.talk.wish((id, ticket), what, used, || start(quiet, move |s| drop(tx.send(Ev::Said(s)))));
        self.tell(l);
    }
    pub(super) fn heard_voice(&mut self, s: Said) {
        let l = self.talk.said(s);
        self.tell(l);
    }
    pub(super) fn end_aloud(&mut self, tab: u32) {
        let l = self.talk.gone(tab);
        self.tell(l);
    }
}

/// Windows' own voices.
#[cfg(windows)]
mod sapi {
    use super::super::choose::{call, made, wide, CoCreateInstance, CoTaskMemFree, Com, Guid, Hr, Room, P};
    use super::*;
    use std::ptr::{null, null_mut};

    const VOICE: Guid = Guid(0x9674_9377, 0x3391, 0x11d2, [0x9e, 0xe3, 0x00, 0xc0, 0x4f, 0x79, 0x73, 0x96]);
    const I_VOICE: Guid = Guid(0x6c44_df74, 0x72b9, 0x4992, [0xa1, 0xec, 0xef, 0x99, 0x6e, 0x04, 0x22, 0xd4]);
    const CATEGORY: Guid = Guid(0xa910_187f, 0x0c7a, 0x45ac, [0x92, 0xcc, 0x59, 0xed, 0xaf, 0xb7, 0x7b, 0x53]);
    const I_CATEGORY: Guid = Guid(0x2d3d_3845, 0x39af, 0x4850, [0xbb, 0xf9, 0x40, 0xb4, 0x97, 0x80, 0x01, 0x1d]);
    const IN_PROCESS: u32 = 1;
    /// Where the voices are. Those of the first are the newer ones, and mostly there twice.
    const PLACES: [&str; 2] = ["HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Speech_OneCore\\Voices", "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Speech\\Voices"];

    #[link(name = "kernel32")]
    extern "system" {
        fn LCIDToLocaleName(id: u32, name: *mut u16, n: i32, how: u32) -> i32;
    }
    /// `SPEVENT`
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Event {
        kind: u16,
        holds: u16,
        stream: u32,
        offset: u64,
        w: usize,
        l: isize,
    }
    const BEGIN: u16 = 1;
    const END: u16 = 2;
    const WORD: u16 = 5;
    const SENTENCE: u16 = 7;

    /// A text that Windows has made, which is given back.
    unsafe fn text(f: impl FnOnce(*mut *mut u16) -> Hr) -> Option<String> {
        let mut p: *mut u16 = null_mut();
        if f(&mut p) < 0 || p.is_null() {
            return None;
        }
        let n = (0..).take_while(|i| *p.add(*i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        CoTaskMemFree(p.cast());
        Some(s)
    }
    fn locale(hex: &str) -> String {
        let mut b = [0; 85];
        let id = u32::from_str_radix(hex.split(';').next().unwrap_or(""), 16).unwrap_or(0);
        // SAFETY: it gets the size of the room that it writes to.
        let n = unsafe { LCIDToLocaleName(id, b.as_mut_ptr(), b.len() as i32, 0) };
        String::from_utf16_lossy(&b[..(n - 1).max(0) as usize])
    }
    /// The voices, and what Windows calls them.
    unsafe fn voices(v: &Com) -> Vec<(Voice, Com)> {
        let id = |t: &Com| text(|p| call!(t, 16, p => *mut *mut u16));
        let usual = made(|p| call!(v, 19, p => *mut P)).ok().and_then(|t| id(&t));
        let mut l: Vec<(Voice, Com)> = vec![];
        for place in PLACES {
            let Ok(c) = made(|p| CoCreateInstance(&CATEGORY, null_mut(), IN_PROCESS, &I_CATEGORY, p)) else { continue };
            if call!(c, 15, wide(place).as_ptr() => *const u16, 0 => i32) < 0 {
                continue;
            }
            let Ok(all) = made(|p| call!(c, 18, null() => *const u16, null() => *const u16, p => *mut P)) else { continue };
            while let Ok(t) = made(|p| call!(all, 3, 1 => u32, p => *mut P, null_mut() => *mut u32)) {
                let Some(name) = text(|p| call!(t, 6, null() => *const u16, p => *mut *mut u16)) else { continue };
                let lang = made(|p| call!(t, 9, wide("Attributes").as_ptr() => *const u16, p => *mut P)).ok().and_then(|a| text(|p| call!(a, 6, wide("Language").as_ptr() => *const u16, p => *mut *mut u16)));
                let usual = usual.is_some() && id(&t) == usual;
                let plain = name.replacen(" Desktop", "", 1);
                if let Some(o) = l.iter_mut().find(|o| o.0.name == plain) {
                    o.0.usual |= usual;
                    continue;
                }
                l.push((Voice { name, lang: locale(&lang.unwrap_or_default()), usual }, t));
                if l.len() == VOICES {
                    return l;
                }
            }
        }
        l
    }

    /// What Windows reads, and for each unit of that where it is in the text. `None` if that is the same.
    pub fn script(s: &Speech) -> (Vec<u16>, Option<Vec<u32>>) {
        // -10 to 10, which are some notes.
        let pitch = (s.pitch * 10. - 10.).round() as i32;
        if pitch == 0 {
            return (wide(&s.text), None);
        }
        let mut o: Vec<u16> = format!("<pitch absmiddle=\"{pitch}\"/>").encode_utf16().collect();
        let mut at = vec![0; o.len()];
        for (i, c) in s.text.encode_utf16().enumerate() {
            match u8::try_from(c) {
                Ok(b'&') => o.extend("&amp;".encode_utf16()),
                Ok(b'<') => o.extend("&lt;".encode_utf16()),
                Ok(b'>') => o.extend("&gt;".encode_utf16()),
                _ => o.push(c),
            }
            at.resize(o.len(), i as u32);
        }
        o.push(0);
        (o, Some(at))
    }

    struct Now {
        no: u32,
        stream: u32,
        at: Option<Vec<u32>>,
        /// UTF-16 units of the text.
        len: u32,
        begun: bool,
    }
    pub fn run(rx: Receiver<Order>, say: &dyn Fn(Said)) {
        // SAFETY: all objects stay in this thread, with the numbers and types of `sapi.h`, and what they are given to read
        // lives as long as the calls.
        let Some((_room, v, l)) = Room::shared().ok().and_then(|r| unsafe {
            let v = made(|p| CoCreateInstance(&VOICE, null_mut(), IN_PROCESS, &I_VOICE, p)).ok()?;
            // Which of the events there are, with the two bits that prove that somebody means it.
            let which = 1u64 << 30 | 1 << 33 | 1 << BEGIN | 1 << END | 1 << WORD | 1 << SENTENCE;
            call!(v, 10, which => u64, which => u64);
            let l = voices(&v);
            Some((r, v, l))
        }) else {
            say(Said::Voices(vec![]));
            return rx.into_iter().for_each(|o| if let Order::Say(no, ..) = o { say(Said::Ended(no, false)) });
        };
        say(Said::Voices(l.iter().map(|v| v.0.clone()).collect()));
        let (mut now, mut held): (Option<Now>, bool) = (None, false);
        const ASYNC: u32 = 1;
        const PURGE: u32 = 2;
        const XML: u32 = 8;
        const NOT_XML: u32 = 16;
        loop {
            let o = if now.is_some() { rx.recv_timeout(TICK) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            // Each hold needs an end.
            let mut hold = |h: bool| if std::mem::replace(&mut held, h) != h {
                // SAFETY: as above.
                unsafe { if h { call!(v, 16) } else { call!(v, 17) } };
            };
            match o {
                Ok(Order::Say(no, i, s)) => unsafe {
                    hold(false);
                    let (t, at) = script(&s);
                    let mut stream = 0;
                    if let Some(t) = l.get(i) {
                        call!(v, 18, t.1 .0 => P);
                    }
                    call!(v, 28, (10. * s.rate.ln() / 3f32.ln()).round().clamp(-10., 10.) as i32 => i32);
                    call!(v, 30, (s.volume * 100.).round() as u16 => u16);
                    let r = call!(v, 20, t.as_ptr() => *const u16, ASYNC | if at.is_some() { XML } else { NOT_XML } => u32, &mut stream => *mut u32);
                    if r < 0 {
                        say(Said::Ended(no, false));
                    } else {
                        now = Some(Now { no, stream, at, len: s.text.encode_utf16().count() as u32, begun: false });
                    }
                },
                Ok(Order::Stop) => {
                    now = None;
                    hold(false);
                    // SAFETY: as above.
                    unsafe { call!(v, 20, null() => *const u16, ASYNC | PURGE => u32, null_mut() => *mut u32) };
                }
                Ok(Order::Hold(h)) => hold(h),
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            loop {
                let (mut e, mut n) = (Event::default(), 0u32);
                // SAFETY: room for one, as it is told. None of these kinds holds anything that is to be given back.
                if unsafe { call!(v, 11, 1 => u32, &mut e => *mut Event, &mut n => *mut u32) } < 0 || n == 0 {
                    break;
                }
                let Some(t) = now.as_mut().filter(|t| t.stream == e.stream) else { continue };
                if !std::mem::replace(&mut t.begun, true) {
                    say(Said::Began(t.no));
                }
                match e.kind {
                    WORD | SENTENCE => {
                        let place = |i: usize| t.at.as_ref().map_or(i as u32, |m| m.get(i).copied().unwrap_or(t.len)).min(t.len);
                        // The place is one in what Windows has got, but the length is as it reads it.
                        let a = place(e.l.max(0) as usize);
                        let n = (t.len - a).min(e.w.min(1 << 20) as u32);
                        if n > 0 {
                            say(Said::Part(t.no, e.kind == SENTENCE, a, n));
                        }
                    }
                    END => {
                        say(Said::Ended(t.no, true));
                        now = None;
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Speech Dispatcher, and its protocol (SSIP): lines both ways, and answers begin with a number.
#[cfg(target_os = "linux")]
pub mod dispatcher {
    use super::*;
    use std::io::{Error, ErrorKind, Read, Result, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::TryRecvError;

    /// The line to it, which only the helper can open. It starts the service if that does not run yet.
    pub fn connect() -> Result<UnixStream> {
        let at = match std::env::var("SPEECHD_ADDRESS").ok().and_then(|a| a.strip_prefix("unix_socket:").map(PathBuf::from)) {
            Some(p) => p,
            None => PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or(ErrorKind::NotFound)?).join("speech-dispatcher/speechd.sock"),
        };
        UnixStream::connect(&at).or_else(|_| {
            use std::process::{Command, Stdio};
            Command::new("/usr/bin/speech-dispatcher").arg("--spawn").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
            UnixStream::connect(&at)
        })
    }
    /// The answer to a command, or a part of what happens to a text.
    pub struct Bus {
        s: UnixStream,
        b: Vec<u8>,
        news: VecDeque<String>,
    }
    impl Bus {
        pub fn new(s: UnixStream) -> Bus {
            Bus { s, b: vec![], news: VecDeque::new() }
        }
        /// The next line, if there is one before this time is over.
        fn line(&mut self, wait: Duration) -> Result<Option<String>> {
            let until = Instant::now() + wait;
            loop {
                if let Some(i) = self.b.iter().position(|c| *c == b'\n') {
                    let l = String::from_utf8_lossy(&self.b[..i]).trim_end_matches('\r').to_string();
                    self.b.drain(..=i);
                    return Ok(Some(l));
                }
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() || self.b.len() > 1 << 20 {
                    return if left.is_zero() { Ok(None) } else { Err(ErrorKind::InvalidData.into()) };
                }
                self.s.set_read_timeout(Some(left))?;
                let mut b = [0; 4096];
                match self.s.read(&mut b) {
                    Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                    Ok(n) => self.b.extend(&b[..n]),
                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        /// Sends lines and gives back what the answer says before its last line.
        pub fn ask(&mut self, t: &str) -> Result<Vec<String>> {
            self.s.write_all(format!("{t}\r\n").as_bytes())?;
            let mut l = vec![];
            while let Some(t) = self.line(Duration::from_secs(5))? {
                let (Some(code), Some(rest)) = (t.get(..3), t.get(4..)) else { return Err(ErrorKind::InvalidData.into()) };
                if code.starts_with('7') {
                    self.news.push_back(t);
                } else if t.as_bytes()[3] == b'-' {
                    l.push(rest.to_string());
                } else {
                    return if code.starts_with('2') { Ok(l) } else { Err(Error::other(t)) };
                }
            }
            Err(ErrorKind::TimedOut.into())
        }
        /// What has become of which text.
        pub fn news(&mut self, wait: Duration) -> Result<Option<(String, String)>> {
            let mut l: Vec<String> = vec![];
            loop {
                let Some(t) = self.news.pop_front().map_or_else(|| self.line(if l.is_empty() { wait } else { Duration::from_secs(5) }), |t| Ok(Some(t)))? else { return Ok(None) };
                match (t.as_bytes().get(3), t.get(4..)) {
                    (Some(b'-'), Some(r)) => l.push(r.into()),
                    (_, r) => return Ok(Some((l.into_iter().next().unwrap_or_default(), r.unwrap_or("").into()))),
                }
            }
        }
        pub fn voices(&mut self) -> Result<Vec<Voice>> {
            self.ask("SET SELF CLIENT_NAME user:graviton:page")?;
            self.ask("SET SELF NOTIFICATION ALL on")?;
            let l = self.ask("LIST SYNTHESIS_VOICES")?;
            let voice = |t: &String| {
                let mut p = t.split('\t');
                let (name, lang, more) = (p.next()?, p.next().unwrap_or(""), p.next().unwrap_or("none"));
                // The same voice with another colour, of which some have hundreds.
                (matches!(more, "none" | "" | "None") && !name.is_empty()).then(|| Voice { name: name.into(), lang: lang.replace('_', "-"), usual: false })
            };
            Ok(l.iter().filter_map(voice).take(VOICES).collect())
        }
        /// Begins to read this, and gives back what the text is called.
        pub fn say(&mut self, v: &Voice, s: &Speech) -> Result<String> {
            let part = |x: f32| (x.clamp(-1., 1.) * 100.).round() as i32;
            self.ask(&format!("SET SELF SYNTHESIS_VOICE {}", v.name))?;
            // Three times as fast or slow is as far as it goes.
            self.ask(&format!("SET SELF RATE {}", part(s.rate.ln() / 3f32.ln())))?;
            self.ask(&format!("SET SELF PITCH {}", part(s.pitch - 1.)))?;
            self.ask(&format!("SET SELF VOLUME {}", part(s.volume * 2. - 1.)))?;
            self.ask("SPEAK")?;
            // A line with nothing but a dot ends the text.
            let t: String = s.text.split(['\n', '\r']).map(|l| format!("{}{l}\r\n", if l.starts_with('.') { "." } else { "" })).collect();
            self.ask(&format!("{t}.")).map(|l| l.into_iter().next().unwrap_or_default())
        }
    }

    pub fn run(rx: Receiver<Order>, say: &dyn Fn(Said)) {
        let open = || -> Result<(Bus, Vec<Voice>)> {
            let mut b = Bus::new(helper::voice()?);
            let l = b.voices()?;
            Ok((b, l))
        };
        let Ok((mut bus, mut l)) = open() else {
            say(Said::Voices(vec![]));
            return rx.into_iter().for_each(|o| if let Order::Say(no, ..) = o { say(Said::Ended(no, false)) });
        };
        if let Some(v) = l.first_mut() {
            v.usual = true;
        }
        say(Said::Voices(l.clone()));
        if let Err(e) = serve(&mut bus, &l, &rx, say) {
            eprintln!("graviton: no voice any more: {e}");
        }
    }
    /// Until nobody wants anything any more. After an error the browser finds nobody there, and starts another one.
    pub fn serve(bus: &mut Bus, l: &[Voice], rx: &Receiver<Order>, say: &dyn Fn(Said)) -> Result<()> {
        let mut now: Option<(u32, String)> = None;
        loop {
            match if now.is_some() { rx.try_recv().map_err(|e| e == TryRecvError::Disconnected) } else { rx.recv().map_err(|_| true) } {
                Ok(Order::Say(no, i, s)) => match l.get(i).ok_or_else(|| ErrorKind::Other.into()).and_then(|v| bus.say(v, &s)) {
                    Ok(id) => now = Some((no, id)),
                    Err(e) => {
                        say(Said::Ended(no, false));
                        if e.kind() != ErrorKind::Other {
                            return Err(e);
                        }
                    }
                },
                Ok(Order::Stop) => {
                    now = None;
                    bus.ask("CANCEL SELF")?;
                }
                Ok(Order::Hold(h)) => drop(bus.ask(if h { "PAUSE SELF" } else { "RESUME SELF" })?),
                Err(true) => return Ok(()),
                Err(false) => {}
            }
            while let Some((id, what)) = bus.news(if now.is_some() { TICK } else { Duration::ZERO }).inspect_err(|_| if let Some((no, _)) = &now { say(Said::Ended(*no, false)) })? {
                let Some((no, _)) = now.as_ref().filter(|n| n.1 == id) else { continue };
                match what.as_str() {
                    "BEGIN" => say(Said::Began(*no)),
                    "END" | "CANCELED" => {
                        say(Said::Ended(*no, what == "END"));
                        now = None;
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(text: &str) -> Speech {
        Speech { text: text.into(), rate: 1., pitch: 1., volume: 0., ..Default::default() }
    }
    fn voices() -> Vec<Voice> {
        [("A", "en-US", false), ("B", "de-DE", true), ("C", "en-GB", false), ("D", "de-AT", false)].map(|(n, l, usual)| Voice { name: n.into(), lang: l.into(), usual }).to_vec()
    }

    #[test]
    fn who_reads_which_language() {
        let l = voices();
        let of = |lang: &str, voice| pick(&l, &Speech { lang: lang.into(), voice, ..speech("") });
        assert_eq!([of("", 0), of("en-gb", 0), of("en", 0), of("de", 0), of("de-AT", 0), of("sv", 0)], [Some(1), Some(2), Some(0), Some(1), Some(3), Some(1)]);
        assert_eq!([of("en", 4), of("en", 5), of("en", u32::MAX)], [Some(3), None, None]);
        assert_eq!(pick(&[], &speech("")), None);
    }

    /// The line without anybody who speaks: what the tabs hear, and what the one who speaks is told.
    #[test]
    fn one_at_a_time() {
        let (tx, rx) = channel();
        let mut t = Talk::default();
        let mut tx = Some(tx);
        let mut wish = |t: &mut Talk, tab, ticket, w: Wish| t.wish((tab, ticket), w, tab != 9, || tx.take()).into_iter().map(|(a, b, s)| format!("{a} {b} {s}")).collect::<Vec<_>>().join(", ");
        let words = |l: Vec<Word>| l.into_iter().map(|(a, b, s)| format!("{a} {b} {s}")).collect::<Vec<_>>().join(", ");
        let told = || rx.try_iter().map(|o| match o { Order::Say(n, v, s) => format!("{n}: {v} {}", s.text), Order::Stop => "stop".into(), Order::Hold(h) => format!("hold {h}") }).collect::<Vec<_>>().join(", ");
        let say = |s: &str| Wish::Say(Box::new(speech(s)));
        // Nobody knows the voices yet.
        assert_eq!(wish(&mut t, 1, 1, Wish::Voices) + &wish(&mut t, 1, 2, say("a")) + &told(), "");
        assert_eq!(wish(&mut t, 9, 1, say("a")), "9 1 refused");
        assert_eq!(words(t.said(Said::Voices(vec![Voice { name: "A\n\tB".into(), lang: "en".into(), usual: true }]))), "1 1 voices\nAB\ten\t1");
        assert_eq!((told().as_str(), t.heard(1)), ("1: 0 a", false));
        assert_eq!((words(t.said(Said::Began(1))), t.heard(1), t.heard(2)), ("1 2 began".into(), true, false));
        assert_eq!(words(t.said(Said::Part(1, false, 2, 3))) + &words(t.said(Said::Part(7, false, 2, 3))), "1 2 word 2 3");
        // The others wait, unless the first one does.
        assert_eq!(wish(&mut t, 2, 5, say("b")) + &wish(&mut t, 1, 3, say("c")) + &told(), "");
        assert_eq!(wish(&mut t, 2, 5, Wish::Hold(true)) + &wish(&mut t, 2, 5, Wish::Hold(true)) + &told(), "2 5 paused");
        assert_eq!((wish(&mut t, 1, 2, Wish::Hold(true)), told()), ("1 2 paused".into(), "hold true".into()));
        assert_eq!((wish(&mut t, 2, 5, Wish::Hold(false)), told()), ("2 5 resumed, 1 2 lost".into(), "stop, 2: 0 b".into()));
        assert_eq!((words(t.said(Said::Ended(1, true))), words(t.said(Said::Ended(2, true))), told()), (String::new(), "2 5 ended".into(), "3: 0 c".into()));
        // One tab does not get at those of another.
        assert_eq!(wish(&mut t, 2, 3, Wish::End) + &wish(&mut t, 2, 3, Wish::Hold(true)) + &told(), "");
        assert_eq!((wish(&mut t, 1, 3, Wish::End), told(), t.heard(1)), ("1 3 closed".into(), "stop".into(), false));
        // There is an end to what a tab can have, which goes with it.
        let l: Vec<String> = (0..MOST as u32 + 1).map(|i| wish(&mut t, 1, i, say("d"))).collect();
        assert_eq!((l.concat(), told()), (format!("1 {MOST} failed"), "4: 0 d".into()));
        assert_eq!(wish(&mut t, 2, 8, say("e")), "");
        assert_eq!((words(t.gone(1)), told(), t.line.len()), (String::new(), "stop, 24: 0 e".into(), 1));
        // The one who speaks has ended.
        drop(rx);
        assert_eq!(wish(&mut t, 2, 8, Wish::End), "2 8 closed");
        assert_eq!(wish(&mut t, 2, 9, say("f")), "2 9 failed");
    }

    #[test]
    fn only_what_can_be_said() {
        let s = Speech { text: format!("a\u{0}\r\nb{}", "🙂".repeat(20_000)), lang: "en-US\r\nQUIT".into(), voice: 1, rate: f32::NAN, pitch: 9., volume: -1. }.bound();
        assert!(s.text.starts_with("a  \nb🙂") && s.text.encode_utf16().count() <= crate::page::wish::LONGEST);
        assert_eq!((s.lang.as_str(), s.rate, s.pitch, s.volume), ("en-USQUIT", 1., 2., 0.));
    }

    #[cfg(windows)]
    #[test]
    fn windows_reads_no_markup_of_pages() {
        let (a, at) = sapi::script(&speech("<audio src='x'/>"));
        assert_eq!((String::from_utf16_lossy(&a), at), ("<audio src='x'/>\0".into(), None));
        let (a, at) = sapi::script(&Speech { pitch: 2., ..speech("a<b & c") });
        assert_eq!(String::from_utf16_lossy(&a), "<pitch absmiddle=\"10\"/>a&lt;b &amp; c\0");
        let at = at.unwrap();
        let place = |c: &str| at[String::from_utf16_lossy(&a).rfind(c).unwrap()];
        assert_eq!([place("a"), place("&lt"), place("b"), place("&amp"), place("c")], [0, 1, 2, 4, 6].map(|n| if n == 0 { place("a") } else { n }));
    }
    /// With the voices of this computer, if it has any and something to play them on. Nobody hears it.
    #[cfg(windows)]
    #[test]
    fn windows_speaks() {
        let (tx, rx) = channel();
        let to = start(false, move |s| drop(tx.send(s))).unwrap();
        let wait = || rx.recv_timeout(Duration::from_secs(20)).unwrap();
        let Said::Voices(l) = wait() else { panic!() };
        if l.is_empty() {
            return;
        }
        assert!(l.iter().all(|v| !v.name.is_empty() && v.lang.contains('-')) && l.iter().filter(|v| v.usual).count() == 1, "{l:?}");
        for (no, pitch) in [(1, 1.), (2, 1.5)] {
            to.send(Order::Say(no, 0, Box::new(Speech { rate: 3., pitch, ..speech("One <two>") }))).unwrap();
            let mut got = vec![];
            while !matches!(got.last(), Some(Said::Ended(..))) {
                got.push(wait());
            }
            if got == [Said::Ended(no, false)] {
                return;
            }
            assert_eq!((&got[0], got.last()), (&Said::Began(no), Some(&Said::Ended(no, true))));
            assert!(got.contains(&Said::Part(no, false, 0, 3)) && got.iter().any(|s| matches!(s, Said::Part(_, false, 4 | 5, 3))), "{got:?}");
        }
        // What is stopped says nothing any more.
        to.send(Order::Say(3, 0, Box::new(speech("One two three four five six seven eight nine ten")))).unwrap();
        assert_eq!(wait(), Said::Began(3));
        to.send(Order::Hold(true)).unwrap();
        to.send(Order::Stop).unwrap();
        to.send(Order::Say(4, 0, Box::new(speech("One")))).unwrap();
        let l: Vec<Said> = std::iter::from_fn(|| Some(wait())).skip_while(|s| *s != Said::Began(4)).take(4).collect();
        assert!(l.contains(&Said::Ended(4, true)), "{l:?}");
    }

    /// Speech Dispatcher's side of the talk, as its manual has it.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_speaks_through_the_dispatcher() {
        use std::io::{BufRead, BufReader, Write};
        let (mine, yours) = std::os::unix::net::UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || {
            let mut w = yours.try_clone().unwrap();
            let mut l = BufReader::new(yours).lines().map(|l| l.unwrap());
            let mut all = vec![];
            while let Some(c) = l.next() {
                let a = match c.as_str() {
                    "LIST SYNTHESIS_VOICES" => "249-Anna\tde_DE\tnone\r\n249-Anna\tde_DE\tdeep\r\n249-Bob\ten\tnone\r\n249 OK VOICE LIST SENT\r\n",
                    "SPEAK" => {
                        w.write_all(b"230 OK RECEIVING DATA\r\n").unwrap();
                        all.extend(l.by_ref().take_while(|t| t != "."));
                        // Something of another text comes in between.
                        "701-20\r\n701-1\r\n701 BEGIN\r\n225-21\r\n225 OK MESSAGE QUEUED\r\n701-21\r\n701-1\r\n701 BEGIN\r\n702-21\r\n702-1\r\n702 END\r\n"
                    }
                    "PAUSE SELF" => "300 ERR INTERNAL\r\n",
                    _ => "208 OK\r\n",
                };
                all.push(c);
                w.write_all(a.as_bytes()).unwrap();
            }
            all
        });
        let mut b = dispatcher::Bus::new(mine);
        let l = b.voices().unwrap();
        assert_eq!(l.iter().map(|v| (v.name.as_str(), v.lang.as_str())).collect::<Vec<_>>(), [("Anna", "de-DE"), ("Bob", "en")]);
        let (tx, rx) = channel();
        tx.send(Order::Say(5, 1, Box::new(Speech { rate: 9., ..speech("a\n.b\n.") }))).unwrap();
        let said = std::cell::RefCell::new(vec![]);
        let tx = std::cell::RefCell::new(Some(tx));
        let say = |s| {
            if matches!(s, Said::Ended(..)) {
                tx.borrow_mut().take();
            }
            said.borrow_mut().push(s);
        };
        dispatcher::serve(&mut b, &l, &rx, &say).unwrap();
        assert_eq!(said.take(), [Said::Began(5), Said::Ended(5, true)]);
        assert!(b.ask("PAUSE SELF").is_err());
        drop(b);
        let all = t.join().unwrap();
        assert_eq!(all[3..], ["SET SELF SYNTHESIS_VOICE Bob", "SET SELF RATE 100", "SET SELF PITCH 0", "SET SELF VOLUME -100", "a", "..b", "..", "SPEAK", "PAUSE SELF"]);
    }
}
