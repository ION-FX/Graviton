//! Tabs in processes of their own. The browser itself has the window, the network with the cookies,
//! what pages have stored, and the sound; the process of a tab has a web page and nothing else, not even
//! the right to open a file or a connection (`lock::tab`). It asks the browser for all of that, on a
//! line that belongs to it.
//!
//! Such a process belongs to one website. It is the browser that notes which one, from the first page
//! that it hands over, and from then on nothing of any other site that needs its cookies goes
//! there: a link to another site is opened by a new process (`Out::Beyond`). So a page that manages to
//! take over its process gets what its own site has given the browser, and no more. Frames from
//! other sites are still in the process of the page around them, with cookies that are kept apart
//! for that page.
//!
//! `outside.rs` is the browser's end of the line and `inside.rs` the tab's.
pub mod inside;
pub mod line;
pub mod outside;
pub mod shared;
pub mod wire;

use crate::gfx::IRect;
use crate::net::cookies::Reach;
use crate::net::url::Url;
use crate::net::ws::Ev;
use crate::net::{Request, Response};
use crate::page::host::Nav;
use crate::page::storage::Map;
use crate::page::{Cmd, Look, Out};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Instant;
use wire::{choices, records, Wire};

/// An instant that all processes know, if this is called before there is more than one.
pub fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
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
    pub avoid_av1: bool,
}
pub struct Start {
    pub size: (f32, f32, f32),
    pub look: Look,
    pub visible: bool,
    pub screen: (f32, f32),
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
}

records! {
    Settings { blocks, hides, avoid_av1 }
    Start { size, look, visible, screen, headless, around, home }
    Part { at, size, no }
}
choices!(Sound { 1 Add, 2 Seam, 3 Play(a), 4 Pause { ask }, 5 End, 6 Cut, 7 Drop });
choices!(Up {
    1 Hello(a), 2 Out(a), 3 Frame { size, full, moved, parts, film }, 4 Memory(a), 5 Forget(a), 6 Fetch { id, req, flows, lasts }, 7 Cancel(a), 8 Warm { url, page }, 9 Cookies { ask, url, reach, part },
    10 Cookie { url, text, reach, part }, 11 Storage { ask, origin }, 12 Store { origin, key, value }, 13 Code { ask, key }, 14 Keep(a), 15 Trouble { ask, origin }, 16 File { ask, path },
    17 Socket { id, url, page, protocols }, 18 Say { id, text }, 19 Seen { id, n }, 20 Hang { id, code, reason }, 21 Unsent { ask, id }, 22 Drop(a), 23 Voice { ask, id, hz }, 24 Sound { id, what }, 25 Blocked, 26 Cast { origin, name },
});
choices!(Down {
    1 Start(a), 2 Settings(a), 3 Rules(a), 4 Clock, 5 Cmd(a), 6 Sessions(a), 7 End, 8 Answer { id, res }, 9 Head { id, res }, 10 Body(a), 11 Reply(a), 12 Storage { ask, origin, map },
    13 Stored { origin, key, value, mine }, 14 Done(a), 15 Socket { id, ev }, 16 Cast { origin, name },
});

/// Without what only makes sense in its own process.
impl Wire for Request {
    fn put(&self, o: &mut Vec<u8>) {
        let Request { url, method, headers, body, kind, initiator, cors, credentials, follow, kept, late, replace, cancel: _, pieces: _, bound: _, away: _ } = self;
        (url.put(o), method.put(o), headers.put(o), body.put(o), kind.put(o), initiator.put(o));
        ([cors, credentials, follow, late, replace].map(|b| b.put(o)), kept.put(o));
    }
    fn get(i: &mut &[u8]) -> Option<Request> {
        let mut r = Request::get(Wire::get(i)?, crate::net::Kind::Fetch, None);
        (r.method, r.headers, r.body, r.kind, r.initiator) = (Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?);
        (r.cors, r.credentials, r.follow, r.late, r.replace, r.kept) = (Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?);
        Some(r)
    }
}
