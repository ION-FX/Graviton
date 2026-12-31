//! What `performance` tells a page: when it and its files were there, and when something could be seen first.
use super::host::Host;
use super::Msg;
use crate::net::times::{Entry, Tally, PACKED, SPOKEN};
use rquickjs::convert::List;
use rquickjs::{Array, Ctx, IntoJs, Value};
use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

/// The clock of a document, which begins when somebody wanted it to be there.
pub struct Clock {
    zero: Cell<Instant>,
    wall: Cell<f64>,
    /// When there was the document itself, something at all, and something to read or a picture. 0 is not yet.
    pub begun: Cell<f64>,
    pub first: Cell<[f64; 2]>,
    /// Script wants to know when the next picture is there, and when the last one was.
    asked: Cell<bool>,
    last: Cell<f64>,
}
impl Clock {
    pub fn new(t: &Tally) -> Clock {
        Clock { zero: Cell::new(t.zero), wall: Cell::new(t.wall), begun: Cell::default(), first: Cell::default(), asked: Cell::default(), last: Cell::default() }
    }
    /// It is for another document from now on.
    pub fn turn(&self, t: &Tally) {
        (self.zero.set(t.zero), self.wall.set(t.wall));
        self.begun.set(self.now());
        self.first.set([0.; 2]);
    }
    pub fn now(&self) -> f64 {
        self.zero.get().elapsed().as_micros() as f64 / 1000.
    }
    pub fn zero(&self) -> Instant {
        self.zero.get()
    }
    /// What the clock on the wall said when this one began.
    pub fn wall(&self) -> f64 {
        self.wall.get()
    }
    /// Something new can be seen, or nothing has changed. Returns whether that is news for scripts.
    pub fn painted(&self, seen: (bool, bool)) -> bool {
        let (now, old) = (self.now(), self.first.get());
        let first = |old: f64, yes: bool| if old == 0. && yes { now } else { old };
        let new = [first(old[0], seen.0 || seen.1), first(old[1], seen.1)];
        self.first.set(new);
        self.last.set(now);
        self.asked.take() || new != old
    }
}

/// Words and numbers of something that was asked for, in the order that `timed` in `dom.js` knows.
fn told<'js>(cx: &Ctx<'js>, e: &Entry, zero: Instant, page: bool) -> rquickjs::Result<Array<'js>> {
    let (t, open) = (&e.t, e.t.open || page);
    let http = if open { SPOKEN.get(t.http as usize).copied().unwrap_or("") } else { "" };
    // How it was packed is for whoever may read it.
    let code = PACKED.get(t.code as usize).copied().filter(|_| !e.mime.is_empty()).unwrap_or("");
    // The size of the headers is nobody's business, so all of them count the same.
    let moved = match t.kept {
        1 => 0,
        2 => 300,
        _ if t.http == 0 => 0,
        _ => t.packed + 300,
    };
    let mut n = e.marks(zero, page).to_vec();
    n.extend(if open { [moved, t.packed, t.whole] } else { [0; 3] }.map(|n| n as f64));
    let hops = if page && !t.own { 0 } else { t.hops };
    n.extend([e.status as f64, (open && t.kept == 1) as u32 as f64, e.held as u32 as f64, hops as f64, e.worked(zero)]);
    let out = Array::new(cx.clone())?;
    [e.url.as_str(), e.by, http, &e.mime, code, &e.server].iter().enumerate().try_for_each(|(i, s)| out.set(i, *s))?;
    n.iter().enumerate().try_for_each(|(i, v)| out.set(i + 6, *v))?;
    Ok(out)
}
/// What has been asked for after the first `from`, and how much that is in all.
pub fn list<'js>(cx: &Ctx<'js>, h: &Host, from: u32) -> rquickjs::Result<Value<'js>> {
    let t = h.doc.borrow().tally.clone();
    let (l, n) = t.after(from as usize);
    let l = l.iter().map(|e| told(cx, e, h.clock.zero(), false)).collect::<rquickjs::Result<Vec<_>>>()?;
    List((n as u32, l)).into_js(cx)
}
/// The same for the document itself.
pub fn page<'js>(cx: &Ctx<'js>, h: &Host) -> rquickjs::Result<Option<Value<'js>>> {
    let e = h.doc.borrow().tally.page();
    e.map(|e| told(cx, &e, h.clock.zero(), true).map(Array::into_value)).transpose()
}
/// Has `timed` called as soon as more than `n` things have been asked for.
pub fn wake(h: &Host, n: u32) {
    let d = h.doc.borrow();
    let (tx, gen) = (d.tx.clone(), d.gen);
    let t: Arc<Tally> = d.tally.clone();
    drop(d);
    t.wake(n as usize, move || drop(tx.send(Msg::Timed { gen })));
}
/// Has `timed` called when what has changed by now can be seen. Says no if nothing has.
pub fn next_paint(h: &Host) -> bool {
    let d = h.doc.borrow();
    let due = d.visible && d.wants_frame();
    h.clock.asked.set(due || h.clock.asked.get());
    due
}
pub fn last_paint(h: &Host) -> f64 {
    h.clock.last.get()
}
