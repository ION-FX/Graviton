//! What script needs of the files that the user gives to a page: it knows them by their numbers.
use super::host::Host;
use super::js::{call, Buf, Nul};
use super::worlds::Real;
use super::{Msg, Out};
use crate::given::{self, Body, Given, Part, Picked, WHOLE};
use rquickjs::{ArrayBuffer, Ctx, FromJs, IntoJs, Value};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum Ev {
    /// Bytes that script has asked for.
    Read(u32, Result<Vec<u8>, String>),
    /// So much of the body of a request has gone out.
    Sent(u32, u64),
}

/// The contents of a blob: a buffer, or a list of buffers and of `[file, from, length]`.
pub fn body<'js>(h: &Host, cx: &Ctx<'js>, v: Value<'js>) -> rquickjs::Result<Body> {
    let Some(l) = v.as_array().filter(|_| ArrayBuffer::from_value(v.clone()).is_none()) else { return Ok(Buf::from_js(cx, v)?.0.into()) };
    let mut parts = Vec::with_capacity(l.len());
    for p in l.iter::<Value>() {
        let p = p?;
        parts.push(if ArrayBuffer::from_value(p.clone()).is_some() {
            Part::Bytes(Arc::new(Buf::from_js(cx, p)?.0))
        } else {
            let v = Vec::<f64>::from_js(cx, p)?;
            let v = |i: usize| v.get(i).copied().unwrap_or(0.) as u64;
            let (no, at, n) = (v(0) as u32, v(1), v(2));
            match h.given.borrow().get(&no) {
                Some(f) => Part::File { file: f.0.clone(), at, n },
                // It fails when somebody reads it.
                None => Part::Sent { no, at, n },
            }
        });
    }
    Body::new(parts).ok_or(rquickjs::Error::new_from_js_message("Blob", "body", "It has too many parts."))
}

/// Script has got a file, and will say when it does not need it any more.
pub fn keep(h: &Host, g: Arc<Given>) -> u32 {
    let no = g.no;
    h.given.borrow_mut().entry(no).or_insert((g, 0)).1 += 1;
    no
}
pub fn drop(h: &Host, no: u32) {
    let mut l = h.given.borrow_mut();
    if let Some(f) = l.get_mut(&no) {
        f.1 -= 1;
        if f.1 == 0 {
            l.remove(&no);
        }
    }
}
/// It goes to another thread, which takes it there.
pub fn send(h: &Host, no: u32) {
    h.given.borrow().get(&no).iter().for_each(|f| given::put(&f.0));
}
pub fn take(h: &Host, no: u32) -> u32 {
    given::get(no).map_or(0, |g| keep(h, g))
}

pub fn read(h: &Host, id: u32, b: Body) {
    let (tx, gen) = {
        let d = h.doc.borrow();
        (d.tx.clone(), d.gen)
    };
    let large = b.len() > 8 << 20;
    let go = move || {
        let r = now(&b).ok_or("cannot be read".to_string());
        let _ = tx.send(Msg::Files { gen, ev: Ev::Read(id, r) });
    };
    if large { crate::pool::run_long(go) } else { crate::pool::run(go) }
}
pub fn now(b: &Body) -> Option<Vec<u8>> {
    let mut v = vec![];
    (b.len() <= WHOLE).then_some(())?;
    v.reserve_exact(b.len() as usize);
    b.read(0, b.len() as usize, &mut v).ok().map(|()| v)
}

/// Asks the user for files, if they have just done something here. Returns the number of the question.
pub fn choose(h: &Host, many: bool, folder: bool, accept: String) -> u32 {
    static NO: AtomicU32 = AtomicU32::new(1);
    const RECENT: Duration = Duration::from_secs(5);
    let mut u = h.ui.borrow_mut();
    let last = &mut u.last_input;
    if !last.is_some_and(|t: Instant| t.elapsed() < RECENT) {
        return 0;
    }
    // Once for every click.
    *last = Instant::now().checked_sub(RECENT);
    let ticket = NO.fetch_add(1, Ordering::Relaxed);
    // The answer is for this document, and for its last question.
    u.choice = ticket;
    h.send(Out::Choose { ticket, many, folder, accept: accept.chars().take(2000).collect() });
    ticket
}
/// The answer; `None` if the user does not want to.
pub fn chosen(cx: &Ctx, h: &Host, ticket: u32, l: Option<&[Picked]>) {
    {
        // Files are for the document that has asked for them. A frame may show another one by now, also of another
        // site, and that must not get to hold them.
        let mut u = h.ui.borrow_mut();
        if ticket == 0 || u.choice != ticket {
            return;
        }
        u.choice = 0;
    }
    let l = l.map(|l| values(cx, h, l)).transpose();
    if let Ok(l) = l {
        h.worlds.while_real(|| Real::some(None, &["input", "change"]), || call::<_, ()>(cx, h, "chosen", (ticket, Nul(l))));
    }
}
/// Files as script gets them: six values for each. The first is its number, or the bytes themselves.
pub fn values<'js>(cx: &Ctx<'js>, h: &Host, l: &[Picked]) -> rquickjs::Result<Vec<Value<'js>>> {
    let mut v = Vec::with_capacity(6 * l.len());
    for p in l {
        let from = match p.body.files().next() {
            Some(g) => keep(h, g.clone()).into_js(cx)?,
            None => Buf(p.body.whole().map(|b| b.to_vec()).unwrap_or_default()).into_js(cx)?,
        };
        v.extend([from, p.name.as_str().into_js(cx)?, given::mime(&p.name).into_js(cx)?, (p.body.len() as f64).into_js(cx)?, (p.date as f64).into_js(cx)?, p.path.as_str().into_js(cx)?]);
    }
    Ok(v)
}

pub fn news(cx: &Ctx, h: &Host, ev: Ev) {
    let (Ev::Read(id, _) | Ev::Sent(id, _)) = ev;
    let cx = &h.worlds.whose(cx, id);
    match ev {
        Ev::Read(id, r) => call::<_, ()>(cx, h, "blobRead", (id, Nul(r.ok().map(Buf)))),
        Ev::Sent(id, n) => call::<_, ()>(cx, h, "sent", (id, n as f64)),
    };
}
