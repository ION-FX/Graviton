//! What pages and service workers say to the hub, and what it says to them. In the process of a tab that goes over its line,
//! otherwise from function to function. What scripts want is JSON, which the hub looks through like everything else that
//! comes from a page.
use crate::apart::wire::{choices, names, records, Wire};
use crate::json::Json;
use crate::net::url::Url;
use crate::net::Response;

/// What somebody is that can have a service worker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Page,
    Frame,
    Worker,
}

pub enum Say {
    /// A document or worker is there. `id` is its number in the process, `from` that of the document that has made it if
    /// it has no address of its own. `bare`: the user has asked for it without any service worker.
    Client { id: u32, url: Url, kind: Kind, from: u32, bare: bool },
    /// Whether it can be seen, and has the focus.
    State { id: u32, visible: bool, focused: bool },
    Gone(u32),
    /// What a script wants. Bytes come along if it sends something, and the tickets of the ends of channels in it.
    Ask { id: u32, what: String, ports: Vec<f64> },
    /// What a worker answers to the request `ev`: the head of the answer, with one of `SORT`. The body follows.
    Answer { run: u32, ev: u32, res: Reply },
    Part { run: u32, ev: u32, last: bool },
    /// Something said to the end of a channel in another process, see `page/ports.rs`. The bytes come along.
    Port { key: u32, ports: Vec<f64> },
    /// What comes from there with the one key goes on with the other.
    PortJoin(u32, u32),
    PortEnd(u32),
    /// A notice for a registration, as JSON, with its picture as `page/wish.rs` has it. The bytes of its `data` come along.
    Note { id: u32, what: String, icon: Vec<u8> },
}
/// The answer of a worker.
pub enum Reply {
    /// It does not care: the request goes to the server.
    Pass,
    Fail(String),
    With(Response),
}
pub enum Tell {
    /// Who controls the document or worker from now on, as JSON, or nothing.
    Seat { id: u32, held: String },
    /// Something for its scripts.
    News { id: u32, what: String },
    /// A worker begins. Its scripts come along.
    Run(Box<Run>),
    /// It ends.
    Stop(u32),
    /// The end of a channel with this ticket is in another process now, which this is the key for.
    PortFar { ticket: f64, key: u32 },
    /// One comes from another process.
    PortNew { ticket: f64, key: u32 },
    /// Something has been said there. The bytes come along.
    Port(u32),
    PortEnd(u32),
}
/// All that a worker has to know.
#[derive(Clone)]
pub struct Run {
    /// Its number, which no document has.
    pub no: u32,
    pub url: Url,
    pub module: bool,
    /// What its scripts get to see of the registration and of itself, as JSON.
    pub about: String,
}

names! {
    Kind: Page Frame Worker;
}
records! {
    Run { no, url, module, about }
}
choices!(Reply { 0 Pass, 1 Fail(a), 2 With(a) });
choices!(Say { 1 Client { id, url, kind, from, bare }, 2 State { id, visible, focused }, 3 Gone(a), 4 Ask { id, what, ports }, 5 Answer { run, ev, res }, 6 Part { run, ev, last }, 7 Port { key, ports }, 8 PortJoin(a, b), 9 PortEnd(a), 10 Note { id, what, icon } });
choices!(Tell { 1 Seat { id, held }, 2 News { id, what }, 3 Run(a), 4 Stop(a), 5 PortFar { ticket, key }, 6 PortNew { ticket, key }, 7 Port(a), 8 PortEnd(a) });

/// Whose answer it is, see `Times::sw`.
pub const SORT: [&str; 6] = ["", "default", "basic", "cors", "opaque", "opaqueredirect"];
/// Those that a page may not look into.
pub const OPAQUE: u8 = 4;
/// What a script has made itself. Nobody has sent it from anywhere.
pub const OWN: u8 = 1;

/// What a request is to the service worker of who asks, which nobody else gets to know.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct By {
    /// The document or worker that asks. For a page, a frame or the script of a worker it is the one that comes of it.
    pub client: u32,
    /// For those the one that wants it, or 0.
    pub from: u32,
    /// It is for a new document or worker, so its address says who controls it.
    pub new: bool,
    /// Only the service worker is asked, and nobody if there is none or if it does not care.
    pub only: bool,
    /// It is a part of the service worker `client` itself.
    pub part: bool,
    /// In the words of the Fetch standard: what it is for, and how it is asked for.
    pub dest: String,
    pub mode: String,
    pub credentials: String,
    pub cache: String,
    pub redirect: String,
    pub referrer: String,
    pub integrity: String,
    pub keep: bool,
    /// The user has asked for the page again, or has gone back to it.
    pub reload: bool,
    pub history: bool,
    /// The process that it comes from. No process can say that.
    pub peer: u32,
}
impl Wire for By {
    fn put(&self, o: &mut Vec<u8>) {
        let By { client, from, new, only, part, dest, mode, credentials, cache, redirect, referrer, integrity, keep, reload, history, peer: _ } = self;
        ([client, from].map(|n| n.put(o)), [new, only, part, keep, reload, history].map(|b| b.put(o)));
        let _ = [dest, mode, credentials, cache, redirect, referrer, integrity].map(|s| s.put(o));
    }
    fn get(i: &mut &[u8]) -> Option<By> {
        let (client, from, new, only, part, keep, reload, history) = (Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?);
        let (dest, mode, credentials, cache, redirect, referrer, integrity) = (Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?, Wire::get(i)?);
        Some(By { client, from, new, only, part, dest, mode, credentials, cache, redirect, referrer, integrity, keep, reload, history, peer: 0 })
    }
}

/// Scripts with their addresses, for the disk.
pub fn pack(l: &[(String, std::sync::Arc<Response>)]) -> Vec<u8> {
    let mut o = vec![];
    (l.len() as u32).put(&mut o);
    for (u, r) in l {
        (u.put(&mut o), whole(r).put(&mut o));
    }
    o
}
pub fn unpack(mut b: &[u8]) -> Option<Vec<(String, std::sync::Arc<Response>)>> {
    let mut l = vec![];
    for _ in 0..u32::get(&mut b)? {
        let (u, r) = (String::get(&mut b)?, Vec::<u8>::get(&mut b)?);
        l.push((u, std::sync::Arc::new(unwhole(&r)?)));
    }
    b.is_empty().then_some(l)
}
/// An answer with its body.
pub fn whole(r: &Response) -> Vec<u8> {
    let mut o = vec![];
    r.put(&mut o);
    o.extend_from_slice(&r.body);
    o
}
pub fn unwhole(mut b: &[u8]) -> Option<Response> {
    let r = Response::get(&mut b)?;
    Some(Response { body: std::sync::Arc::new(b.to_vec()), ..r })
}
/// Numbers in JSON that are to be those of something.
pub fn number(j: &Json, k: &str) -> u32 {
    let n = j.n(k);
    if n >= 0. && n <= u32::MAX as f64 { n as u32 } else { 0 }
}
