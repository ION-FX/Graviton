#![cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
//! Tabs in processes of their own. The browser itself has the window, the network with the cookies,
//! what pages have stored, and the sound; the process of a tab has a web page and nothing else, not even
//! the right to open a file or a connection (`lock::tab`, or `cage.rs` on Windows). It asks the browser
//! for all of that, on a line that belongs to it.
//!
//! Such a process belongs to one website. It is the browser that notes which one, from the first page
//! that it hands over, and from then on nothing of any other site that needs its cookies goes
//! there: a link to another site is opened by a new process (`Out::Beyond`). So a page that manages to
//! take over its process gets what its own site has given the browser, and no more. Frames from
//! other sites are still in the process of the page around them, with cookies that are kept apart
//! for that page.
//!
//! `outside.rs` is the browser's end of the line and `inside.rs` the tab's.
#[cfg(windows)]
pub mod cage;
pub mod inside;
pub mod line;
pub mod outside;
#[cfg(windows)]
mod pipe;
pub mod shared;
pub mod wire;

use crate::gfx::IRect;
use crate::given::{self, Body, Given};
use crate::page::drag::{Drag, Step};
use crate::net::cookies::Reach;
use crate::net::url::Url;
use crate::net::ws::Ev;
use crate::net::{Request, Response};
use crate::page::host::Nav;
use crate::page::storage::Map;
use crate::page::{Cmd, Look, Out};
use std::collections::{HashMap, HashSet};
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(windows)]
use std::os::windows::io::OwnedHandle as OwnedFd;
use std::sync::{Arc, Mutex, OnceLock};
use crate::serve::talk::{Say, Tell};
use std::time::Instant;
use wire::{choices, records, Wire};

/// An instant that all processes know, if this is called before there is more than one.
pub fn start() -> Instant {
    *START.get_or_init(Instant::now)
}
static START: OnceLock<Instant> = OnceLock::new();
/// This process has not been there then, but has been told.
#[cfg(windows)]
fn started(t: Instant) {
    let _ = START.set(t);
}

/// What all tabs have in common and would otherwise do again and again. On Linux they are copies of a process
/// that has done it. On Windows they get it as memory that they share: this, and then the scripts, each with
/// some room behind it, see `room`.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Kit {
    /// See `net::cache::build`.
    pub build: String,
    /// See `gfx::font`.
    pub fonts: String,
    /// The bytecode of the browser's own scripts: what they are called, and how long they are.
    pub code: Vec<(String, usize)>,
}
/// The script engine reads numbers in there where they are.
#[cfg(windows)]
fn room(n: usize) -> usize {
    n.next_multiple_of(16)
}

/// The answer to a request for a page that another process gets instead.
pub const ELSEWHERE: &str = "elsewhere";
/// The same if it is not a page: the browser saves it.
pub const SAVED: &str = "saved";

/// A page of another site: where it is, and who sent the user there.
pub struct Beyond {
    pub nav: Nav,
    pub from: Option<Url>,
}

/// What the user has set and tabs need to know.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub blocks: bool,
    pub hides: bool,
    /// Sites without the ad blocker.
    pub spared: Vec<String>,
    pub avoid_av1: bool,
    /// Whether there are extensions, so that they have to be asked for.
    pub exts: bool,
    /// What the user reads.
    pub langs: Vec<String>,
}
pub struct Start {
    pub size: (f32, f32, f32),
    pub look: Look,
    pub visible: bool,
    pub screen: (f32, f32),
    pub outer: (f32, f32),
    pub headless: bool,
    /// How many places there are in the history before those of this process, and after them.
    pub around: (usize, usize),
    /// What the new-tab page shows, if that is what it is for.
    pub home: Option<String>,
}
/// A part of a picture. `no` is that of the shared memory, or 0 if the pixels come with the message.
pub struct Part {
    pub at: (i32, i32),
    pub size: (i32, i32),
    pub no: u32,
}

/// From a tab.
pub enum Up {
    Hello(u32),
    Out(Out),
    Frame { size: (i32, i32), full: bool, moved: Option<(IRect, (i32, i32))>, parts: Vec<Part>, film: Option<(i64, Instant)> },
    /// Shared memory with this number comes along, or is not used any more.
    Memory(u32),
    Forget(u32),
    /// `flows`: the body is wanted while it arrives; `lasts`: also when the page has gone.
    Fetch { id: u32, req: Box<Request>, flows: bool, lasts: bool },
    Cancel(u32),
    Warm { url: Url, page: Url },
    Cookies { ask: u32, url: Url, reach: Reach, part: String },
    Cookie { url: Url, text: String, reach: Reach, part: String },
    Storage { ask: u32, origin: String },
    /// Without a value it is removed, and without a key everything.
    Store { origin: String, key: Option<String>, value: Option<String> },
    Code { ask: u32, key: String },
    /// With the bytecode as its tail.
    Keep(String),
    Trouble { ask: u32, origin: String },
    File { ask: u32, path: String },
    /// The font with this number in the list that the tab has got.
    Font { ask: u32, no: u32 },
    /// Whether WebGL works in a process like this one.
    Draws(u32),
    Socket { id: u32, url: Url, page: Option<Url>, protocols: Vec<String> },
    /// With the message as its tail.
    Say { id: u32, text: bool },
    Seen { id: u32, n: usize },
    Hang { id: u32, code: Option<u16>, reason: String },
    Unsent { ask: u32, id: u32 },
    Drop(u32),
    Voice { ask: u32, id: u32, hz: u32 },
    Sound { id: u32, what: Sound },
    Blocked,
    /// Something for the `BroadcastChannel`s of other tabs, as its tail.
    Cast { origin: String, name: String },
    /// Somebody wants the databases of an origin; then what is to be done, as the tail (`idb::talk`); and that this is over.
    Bases { id: u32, origin: String },
    BasesDo(u32),
    BasesEnd(u32),
    /// The same for the files that pages make for themselves (`crate::opfs`), but each question has an answer.
    Own { id: u32, origin: String },
    OwnDo { ask: u32, id: u32 },
    OwnEnd(u32),
    /// Whether pages of this origin may show notices, as a number of `shell::notice::May`.
    May { ask: u32, origin: String },
    /// A file that the page has made is to be saved. It is the tail.
    Save(String),
    /// A file comes along that the next request with this number in its body sends.
    Lend(u32),
    /// Something about service workers, maybe with bytes as its tail.
    Serve(Say),
    /// A connection to another page (`crate::rtc`): there is one, something is to be done with it, a datagram as the tail, and its end.
    Way(u32),
    WayDo { id: u32, what: crate::rtc::ways::Do },
    WayData(u32),
    WayEnd(u32),
    /// What extensions put into a document. `blank`: it has no address of its own, and this is that of the page that has made it.
    Puts { ask: u32, url: Url, framed: bool, blank: bool },
}
pub enum Sound {
    /// Pairs of samples as the tail.
    Add,
    Seam,
    Play(f32),
    Pause { ask: u32 },
    End,
    Cut,
    Drop,
}
/// To a tab.
pub enum Down {
    Start(Box<Start>),
    Settings(Settings),
    /// Filter rules come along, as a file.
    Rules(u64),
    /// A page of memory that changes with the cookies comes along.
    Clock,
    Cmd(Cmd),
    /// The session storage of the site.
    Sessions(HashMap<String, Map>),
    /// It comes to an end now, whatever it is doing.
    End,
    /// With the body as its tail.
    Answer { id: u32, res: Result<Response, String> },
    Head { id: u32, res: Response },
    Body(u32),
    /// The answer to a question, as its tail.
    Reply(u32),
    Storage { ask: u32, origin: String, map: Map },
    /// `mine`: it was this tab that did it.
    Stored { origin: String, key: Option<String>, value: Option<String>, mine: bool },
    /// The window has got the picture in this memory.
    Done(u32),
    Socket { id: u32, ev: Ev },
    /// From a `BroadcastChannel` in another tab, with what it is as its tail.
    Cast { origin: String, name: String },
    /// What the databases say, as its tail.
    Bases(u32),
    /// A file comes along for what the next `Cmd` has under this number.
    Lend(u32),
    /// So much of the body of a request has gone out.
    Sent { id: u32, n: u64 },
    /// From service workers, or to one. Bytes may be its tail.
    Serve(Tell),
    /// What becomes of a connection to another page. A datagram may be its tail.
    Way { id: u32, what: crate::rtc::ways::Way },
    /// What all tabs have in common comes along, and the time zone that the user is in.
    Kit(String),
}

records! {
    Settings { blocks, hides, spared, avoid_av1, exts, langs }
    Start { size, look, visible, screen, outer, headless, around, home }
    Part { at, size, no }
    Kit { build, fonts, code }
}
choices!(Sound { 1 Add, 2 Seam, 3 Play(a), 4 Pause { ask }, 5 End, 6 Cut, 7 Drop });
choices!(Up {
    1 Hello(a), 2 Out(a), 3 Frame { size, full, moved, parts, film }, 4 Memory(a), 5 Forget(a), 6 Fetch { id, req, flows, lasts }, 7 Cancel(a), 8 Warm { url, page }, 9 Cookies { ask, url, reach, part },
    10 Cookie { url, text, reach, part }, 11 Storage { ask, origin }, 12 Store { origin, key, value }, 13 Code { ask, key }, 14 Keep(a), 15 Trouble { ask, origin }, 16 File { ask, path },
    17 Socket { id, url, page, protocols }, 18 Say { id, text }, 19 Seen { id, n }, 20 Hang { id, code, reason }, 21 Unsent { ask, id }, 22 Drop(a), 23 Voice { ask, id, hz }, 24 Sound { id, what }, 25 Blocked, 26 Cast { origin, name }, 27 Font { ask, no }, 28 Draws(a),
    65 Bases { id, origin }, 66 BasesDo(a), 67 BasesEnd(a), 29 Own { id, origin }, 30 OwnDo { ask, id }, 31 OwnEnd(a), 32 May { ask, origin },
    75 Save(a),
    55 Lend(a), 33 Serve(a), 34 Way(a), 35 WayDo { id, what }, 36 WayData(a), 37 WayEnd(a),
    85 Puts { ask, url, framed, blank },
});
choices!(Down {
    1 Start(a), 2 Settings(a), 3 Rules(a), 4 Clock, 5 Cmd(a), 6 Sessions(a), 7 End, 8 Answer { id, res }, 9 Head { id, res }, 10 Body(a), 11 Reply(a), 12 Storage { ask, origin, map },
    13 Stored { origin, key, value, mine }, 14 Done(a), 15 Socket { id, ev }, 16 Cast { origin, name },
    65 Bases(a),
    55 Lend(a), 56 Sent { id, n },
    17 Kit(a), 18 Serve(a), 19 Way { id, what },
});

/// Files go by their numbers, and separately before this.
impl Wire for Body {
    fn put(&self, o: &mut Vec<u8>) {
        self.parts().len().put(o);
        for p in self.parts() {
            match p {
                given::Part::Bytes(b) => (0u8.put(o), b.put(o)).1,
                given::Part::File { file, at, n } => (1u8.put(o), (file.no, *at, *n).put(o)).1,
                given::Part::Sent { no, at, n } => (1u8.put(o), (*no, *at, *n).put(o)).1,
            }
        }
    }
    fn get(i: &mut &[u8]) -> Option<Body> {
        let mut l = vec![];
        // Each takes more room here than on the way.
        for _ in 0..Some(usize::get(i)?).filter(|n| *n <= given::PARTS)? {
            l.push(if u8::get(i)? == 0 {
                given::Part::Bytes(Arc::new(Wire::get(i)?))
            } else {
                let (no, at, n) = Wire::get(i)?;
                given::Part::Sent { no, at, n }
            });
        }
        Body::new(l)
    }
}

/// Everything in a command that can have files in it.
fn files_of(c: &mut Cmd, mut f: impl FnMut(&mut Body)) {
    match c {
        Cmd::Open(o) => o.nav.post.iter_mut().for_each(|p| f(&mut p.1)),
        Cmd::Chosen { files: Some(l), .. } | Cmd::PasteFiles { files: l, .. } | Cmd::Drag(Drag { step: Step::Drop(l), .. }) => Arc::make_mut(l).iter_mut().for_each(|p| f(&mut p.body)),
        _ => {}
    }
}

/// Files that have come over the line, by the numbers they have on the other side, until what they are for
/// is there, too.
#[derive(Default)]
pub struct Lent(Mutex<HashMap<u32, Arc<Given>>>);
impl Lent {
    /// How many can wait here.
    const MOST: usize = given::MOST;
    pub fn put(&self, no: u32, fd: Option<OwnedFd>, one: Option<Arc<()>>) {
        let Some(g) = fd.and_then(|f| Given::new(f.into(), one).ok()) else { return };
        let mut l = self.0.lock().unwrap();
        if l.len() < Lent::MOST {
            l.insert(no, g);
        }
    }
    /// A body with its files, which are not here any more after this.
    pub fn fill(&self, b: &Body) -> Option<Body> {
        if !b.on_disk() {
            return Some(b.clone());
        }
        let mut l = self.0.lock().unwrap();
        let r = b.filled(|no| l.get(&no).cloned());
        for p in b.parts() {
            if let given::Part::Sent { no, .. } = p {
                l.remove(no);
            }
        }
        r
    }
    /// Sends the files in `b` ahead, each once.
    pub fn send<'a>(b: impl IntoIterator<Item = &'a Body>, mut to: impl FnMut(u32, OwnedFd)) {
        let mut seen = HashSet::new();
        for g in b.into_iter().flat_map(Body::files).filter(|g| seen.insert(g.no)) {
            g.copy().into_iter().for_each(|fd| to(g.no, fd));
        }
    }
}

/// Without what only makes sense in its own process.
impl Wire for Request {
    fn put(&self, o: &mut Vec<u8>) {
        let Request { url, method, headers, body, kind, role, initiator, cors, credentials, follow, kept, late, replace, guard, gone: _, cancel: _, pieces: _, bound: _, away: _, asks: _, who: _, track: _, note: _, always: _, sums: _, by } = self;
        (url.put(o), method.put(o), headers.put(o), body.put(o), kind.put(o), role.put(o), initiator.put(o));
        ([cors, credentials, follow, late, replace].map(|b| b.put(o)), kept.put(o), guard.put(o), by.as_deref().cloned().put(o));
    }
    fn get(i: &mut &[u8]) -> Option<Request> {
        let mut r = Request::get(Wire::get(i)?, crate::net::Kind::Fetch, None);
        (r.method, r.headers, r.body, r.kind, r.role, r.initiator) = (Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?);
        (r.cors, r.credentials, r.follow, r.late, r.replace, r.kept, r.guard) = (Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?);
        r.by = Option::<crate::serve::talk::By>::get(i)?.map(Box::new);
        Some(r)
    }
}
