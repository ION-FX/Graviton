//! The two ends of a `MessageChannel`, once they are in different pages, frames or workers.
use super::host::Host;
use super::js::{self, call};
use super::{worker, worlds, Msg};
use rquickjs::{Ctx, Value};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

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

/// The ends that a document has, and in which of its worlds.
#[derive(Default)]
pub struct Mine(RefCell<HashMap<u32, u32>>);
impl Drop for Mine {
    fn drop(&mut self) {
        ends(|e| self.0.borrow().keys().for_each(|i| drop(e.remove(i))));
    }
}

/// A number that nobody can guess, for what is on its way to another document: only the message that brings it
/// there says it. 52 bits, which script keeps as they are, and never 0.
pub fn ticket() -> f64 {
    (crate::crypto::random(8).iter().fold(0u64, |a, b| a << 8 | *b as u64) >> 12) as f64 + 1.
}

// The numbers of the ends are easy to guess, and script can be made to ask about any number. So a world of a document
// can do something only with the ends that it has: those that it has made or got, until it gives them away.
fn has(cx: &Ctx, h: &Host, id: u32) -> bool {
    h.ports.0.borrow().get(&id) == Some(&worlds::number(cx))
}

/// Numbers for the two ends of a channel: this one and the next. Whoever asks has both.
pub fn pair(cx: &Ctx, h: &Host) -> u32 {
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
    h.ports.0.borrow_mut().extend([n, n + 1].map(|i| (i, worlds::number(cx))));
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
/// That for an end which this world of the document has made.
pub fn take(cx: &Ctx, h: &Host, id: u32) {
    if has(cx, h, id) {
        ends(|e| e.get_mut(&id).map(|p| home(h, id, p)));
    }
}
/// That for an end which came with a message, by the ticket in it. Returns the number of the end, or 0.
pub fn claim(cx: &Ctx, h: &Host, t: f64) -> u32 {
    ends(|e| {
        let Some((&id, p)) = e.iter_mut().find(|(_, p)| p.ticket != 0. && p.ticket == t) else { return 0 };
        p.ticket = 0.;
        home(h, id, p);
        h.ports.0.borrow_mut().insert(id, worlds::number(cx));
        id
    })
}
/// The end is on its way to somebody else, who takes it by the ticket that this returns: 0 if there is none.
pub fn give(cx: &Ctx, h: &Host, id: u32) -> f64 {
    if !has(cx, h, id) {
        return 0.;
    }
    h.ports.0.borrow_mut().remove(&id);
    let t = ticket();
    ends(|e| e.get_mut(&id).map_or(0., |p| {
        p.home = None;
        p.ticket = t;
        t
    }))
}
pub fn close(cx: &Ctx, h: &Host, id: u32) {
    if has(cx, h, id) {
        h.ports.0.borrow_mut().remove(&id);
        ends(|e| e.remove(&id));
    }
}
/// Sends something to an end, from whoever has the other one. `back`: it had been read at this end,
/// which the sender has itself, and is older than all that waits.
pub fn post(h: &Host, id: u32, v: &Value, back: bool) -> rquickjs::Result<()> {
    if !has(v.ctx(), h, if back { id } else { id ^ 1 }) {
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
    let Some(w) = h.ports.0.borrow().get(&id).copied() else { return };
    let cx = &h.worlds.at(cx, w);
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

/// Those of a document, and a bit for each of its worlds that wants to hear.
#[derive(Default)]
pub struct Ears(RefCell<HashMap<u32, u64>>);
impl Drop for Ears {
    fn drop(&mut self) {
        let mine = self.0.get_mut();
        if !mine.is_empty() {
            ears(|l| l.retain(|e| !mine.contains_key(&e.id)));
        }
    }
}

pub fn hear(cx: &Ctx, h: &Host, of: String) {
    let (d, mut mine, bit) = (h.doc.borrow(), h.ears.0.borrow_mut(), 1u64 << worlds::number(cx));
    ears(|l| {
        let known = l.iter().find(|e| e.of == of && mine.contains_key(&e.id)).map(|e| e.id);
        let id = known.unwrap_or_else(|| {
            // Not a number that another one has, see `pair`: it would count as this document's, too.
            let id = loop {
                let id = NEXT.fetch_add(2, Ordering::Relaxed);
                if !l.iter().any(|e| e.id == id) {
                    break id;
                }
            };
            l.push(Ear { id, of, tx: d.tx.clone(), gen: d.gen });
            id
        });
        *mine.entry(id).or_default() |= bit;
    })
}
pub fn deaf(cx: &Ctx, h: &Host, of: &str) {
    let mut mine = h.ears.0.borrow_mut();
    ears(|l| {
        let Some(i) = l.iter().position(|e| e.of == of && mine.contains_key(&e.id)) else { return };
        let id = l[i].id;
        let left = mine[&id] & !(1 << worlds::number(cx));
        if left != 0 {
            mine.insert(id, left);
        } else {
            mine.remove(&id);
            l.swap_remove(i);
        }
    })
}
/// The worlds of this document that want to hear of something, but for one.
fn hearers(h: &Host, of: &str, but: Option<u32>) -> Vec<u32> {
    let mine = h.ears.0.borrow();
    let all = ears(|l| l.iter().find(|e| e.of == of && mine.contains_key(&e.id)).map_or(0, |e| mine[&e.id]));
    (0..u64::BITS).filter(|w| all >> w & 1 != 0 && Some(*w) != but).collect()
}
pub fn heard(of: &str) -> bool {
    ears(|l| l.iter().any(|e| e.of == of))
}
/// Lets all of them know, except for the one that does it.
pub fn tell(of: &str, by: Option<&Host>, m: impl Fn(u32) -> Msg) {
    let mine = by.map(|h| h.ears.0.borrow());
    ears(|l| {
        for e in l.iter().filter(|e| e.of == of && mine.as_ref().is_none_or(|m| !m.contains_key(&e.id))) {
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

/// Says something in a `BroadcastChannel`: to other documents, and to the other worlds of this one.
pub fn cast(cx: &Ctx, h: &Host, name: &str, v: &Value) -> rquickjs::Result<()> {
    let data = Arc::new(worker::pack(v)?);
    if h.origin() == "null" {
        return Ok(());
    }
    let (o, _) = js::store(h, 1);
    let (of, me) = (channel_of(&o, name), worlds::number(cx));
    tell(&of, Some(h), |gen| Msg::Cast { gen, name: name.into(), data: data.clone(), by: None });
    if !hearers(h, &of, Some(me)).is_empty() {
        let d = h.doc.borrow();
        let _ = d.tx.send(Msg::Cast { gen: d.gen, name: name.into(), data: data.clone(), by: Some(me) });
    }
    crate::apart::inside::me().inspect(|t| t.cast(&o, name, data));
    Ok(())
}
/// Something has been said in one. `by`: the world of this document that did, which knows already.
pub fn said(cx: &Ctx, h: &Host, name: &str, data: &[u8], by: Option<u32>) {
    let of = channel_of(&js::store(h, 1).0, name);
    for w in hearers(h, &of, by) {
        let cx = &h.worlds.at(cx, w);
        h.arm();
        if let Ok(v) = worker::unpack(cx, data) {
            call::<_, ()>(cx, h, "cast", (name, v));
        }
    }
}
