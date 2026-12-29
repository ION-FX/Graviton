//! The two ends of a `MessageChannel`, once they are in different pages, frames or workers.
use super::host::Host;
use super::js::call;
use super::{worker, Msg};
use rquickjs::{Ctx, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

/// Messages that may wait for somebody to take an end.
const MAX: usize = 1000;

#[derive(Default)]
struct End {
    /// The thread that has it, and the document there.
    home: Option<(Sender<Msg>, u32)>,
    /// What has not been read yet. It stays here until then, and goes along if the end moves on.
    waiting: VecDeque<Vec<u8>>,
    /// What it is taken by while it is on its way, see `give`. 0 if it is not.
    ticket: f64,
}
static ENDS: Mutex<Option<HashMap<u32, End>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(2);

fn ends<R>(f: impl FnOnce(&mut HashMap<u32, End>) -> R) -> R {
    f(ENDS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// The ends that a document has.
#[derive(Default)]
pub struct Mine(RefCell<HashSet<u32>>);
impl Drop for Mine {
    fn drop(&mut self) {
        ends(|e| self.0.borrow().iter().for_each(|i| drop(e.remove(i))));
    }
}

/// A number that nobody can guess, for what is on its way to another document: only the message that brings it
/// there says it. 52 bits, which script keeps as they are, and never 0.
pub fn ticket() -> f64 {
    (crate::crypto::random(8).iter().fold(0u64, |a, b| a << 8 | *b as u64) >> 12) as f64 + 1.
}

// The numbers of the ends are easy to guess, and script can be made to ask about any number. So a document can do
// something only with the ends that it has: those that it has made or got, until it gives them away.

/// Numbers for the two ends of a channel: this one and the next. The document has both.
pub fn pair(h: &Host) -> u32 {
    let n = ends(|e| loop {
        let n = NEXT.fetch_add(2, Ordering::Relaxed);
        // After very many of them the numbers come again: then none that an end still has, which would be lost to
        // whoever asks now, and not 0, which is no end for script.
        if n != 0 && !e.contains_key(&n) && !e.contains_key(&(n + 1)) {
            e.insert(n, End::default());
            e.insert(n + 1, End::default());
            break n;
        }
    });
    h.ports.0.borrow_mut().extend([n, n + 1]);
    n
}
/// From now on this document gets what arrives at an end.
fn home(h: &Host, id: u32, p: &mut End) {
    let d = h.doc.borrow();
    for _ in &p.waiting {
        let _ = d.tx.send(Msg::Port { gen: d.gen, id });
    }
    p.home = Some((d.tx.clone(), d.gen));
}
/// That for an end which the document has made.
pub fn take(h: &Host, id: u32) {
    if h.ports.0.borrow().contains(&id) {
        ends(|e| e.get_mut(&id).map(|p| home(h, id, p)));
    }
}
/// That for an end which came with a message, by the ticket in it. Returns the number of the end, or 0.
pub fn claim(h: &Host, t: f64) -> u32 {
    ends(|e| {
        let Some((&id, p)) = e.iter_mut().find(|(_, p)| p.ticket != 0. && p.ticket == t) else { return 0 };
        p.ticket = 0.;
        home(h, id, p);
        h.ports.0.borrow_mut().insert(id);
        id
    })
}
/// The end is on its way to somebody else, who takes it by the ticket that this returns: 0 if there is none.
pub fn give(h: &Host, id: u32) -> f64 {
    if !h.ports.0.borrow_mut().remove(&id) {
        return 0.;
    }
    let t = ticket();
    ends(|e| e.get_mut(&id).map_or(0., |p| {
        p.home = None;
        p.ticket = t;
        t
    }))
}
pub fn close(h: &Host, id: u32) {
    if h.ports.0.borrow_mut().remove(&id) {
        ends(|e| e.remove(&id));
    }
}
/// Sends something to an end, from the document that has the other one. `back`: it had been read at this end,
/// which that document has itself, and is older than all that waits.
pub fn post(h: &Host, id: u32, v: &Value, back: bool) -> rquickjs::Result<()> {
    if !h.ports.0.borrow().contains(&if back { id } else { id ^ 1 }) {
        return Ok(());
    }
    let data = worker::pack(v)?;
    ends(|e| {
        let Some(p) = e.get_mut(&id) else { return };
        if back {
            p.waiting.push_front(data);
        } else if p.home.is_some() || p.waiting.len() < MAX {
            p.waiting.push_back(data);
            p.home.iter().for_each(|(tx, gen)| drop(tx.send(Msg::Port { gen: *gen, id })));
        }
    });
    Ok(())
}
/// Something waits at an end, unless that has moved on.
pub fn came(cx: &Ctx, h: &Host, id: u32) {
    if !h.ports.0.borrow().contains(&id) {
        return;
    }
    let Some(data) = ends(|e| e.get_mut(&id)?.waiting.pop_front()) else { return };
    h.arm();
    if let Ok(v) = worker::unpack(cx, &data) {
        call::<_, ()>(cx, h, "port", (id, v));
    }
}

// ---------------------------------------------------------------- documents of one origin

/// A document that wants to hear of changes in a store, or what is said in a `BroadcastChannel`.
struct Ear {
    id: u32,
    of: String,
    tx: Sender<Msg>,
    gen: u32,
}
static EARS: Mutex<Vec<Ear>> = Mutex::new(vec![]);
fn ears<R>(f: impl FnOnce(&mut Vec<Ear>) -> R) -> R {
    f(&mut EARS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Those of a document.
#[derive(Default)]
pub struct Ears(RefCell<Vec<u32>>);
impl Drop for Ears {
    fn drop(&mut self) {
        let mine = self.0.get_mut();
        if !mine.is_empty() {
            ears(|l| l.retain(|e| !mine.contains(&e.id)));
        }
    }
}

pub fn hear(h: &Host, of: String) {
    let (d, mut mine) = (h.doc.borrow(), h.ears.0.borrow_mut());
    ears(|l| {
        if !l.iter().any(|e| e.of == of && mine.contains(&e.id)) {
            // Not a number that another one has, see `pair`: it would count as this document's, too.
            let id = loop {
                let id = NEXT.fetch_add(2, Ordering::Relaxed);
                if !l.iter().any(|e| e.id == id) {
                    break id;
                }
            };
            mine.push(id);
            l.push(Ear { id, of, tx: d.tx.clone(), gen: d.gen });
        }
    })
}
pub fn deaf(h: &Host, of: &str) {
    let mut mine = h.ears.0.borrow_mut();
    ears(|l| {
        if let Some(i) = l.iter().position(|e| e.of == of && mine.contains(&e.id)) {
            let id = l.swap_remove(i).id;
            mine.retain(|m| *m != id);
        }
    })
}
pub fn heard(of: &str) -> bool {
    ears(|l| l.iter().any(|e| e.of == of))
}
/// Lets all of them know, except for the one that does it.
pub fn tell(of: &str, by: Option<&Host>, m: impl Fn(u32) -> Msg) {
    let mine = by.map(|h| h.ears.0.borrow());
    ears(|l| {
        for e in l.iter().filter(|e| e.of == of && mine.as_ref().is_none_or(|m| !m.contains(&e.id))) {
            let _ = e.tx.send(m(e.gen));
        }
    })
}
/// What they say if it is about `localStorage`, and about a channel.
pub fn store_of(origin: &str) -> String {
    format!("={origin}")
}
pub fn channel_of(origin: &str, name: &str) -> String {
    format!("~{origin} {name}")
}
