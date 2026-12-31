//! The page's end of the files that it makes for itself (`crate::opfs`): what `js/opfs.js` asks for goes to the browser, and
//! the answer comes back as a list.
use super::bind;
use super::host::Host;
use super::js::{self, call, prims, Buf, S};
use super::Msg;
use crate::apart::wire::Wire;
use crate::given::Given;
use crate::opfs::{self, Answer, Client, Op};
use rquickjs::{qjs, Ctx, IntoJs, Object, Result, Value};
use std::cell::RefCell;
use std::fs::File;
use std::rc::Rc;
use std::sync::mpsc::sync_channel;

enum To {
    Here(Client),
    There(crate::apart::inside::OwnFiles),
}
/// Nothing until the page asks for such files.
#[derive(Default)]
pub struct Own(RefCell<Option<To>>);
impl Own {
    pub fn close(&self) {
        self.0.borrow_mut().take();
    }
    fn ask(&self, b: Vec<u8>, back: opfs::Back) {
        match self.0.borrow_mut().as_mut() {
            Some(To::Here(c)) => c.ask(b, back),
            Some(To::There(c)) => c.ask(b, back),
            None => opfs::refuse(back),
        }
    }
}

/// False if this page may not store anything.
fn start(h: &Host) -> bool {
    if h.own.0.borrow().is_some() {
        return true;
    }
    let (origin, lasts) = js::store(h, 1);
    if !lasts || origin.starts_with("null") || !h.secure() {
        return false;
    }
    *h.own.0.borrow_mut() = Some(match crate::apart::inside::me() {
        Some(me) => To::There(me.own_files(origin)),
        None => To::Here(crate::apart::outside::own_files(&origin, Default::default())),
    });
    true
}

/// What a script asks for: `what` is the number that `Op` has on the line. With the number 0 it waits for the answer.
fn ask<'js>(cx: &Ctx<'js>, h: &Host, id: u32, what: u32, path: Vec<String>, to: Vec<String>, a: f64, b: f64, data: Buf) -> Result<Value<'js>> {
    let (no, n) = (a as u32, b as u64);
    let op = match what {
        1 => Op::Get { path, dir: a != 0., make: b != 0. },
        2 => Op::List(path),
        3 => Op::Remove { path, all: a != 0. },
        4 => Op::Move { path, to },
        5 => Op::See(path),
        6 => Op::Open { path, mode: a as u8, keep: b != 0. },
        7 => Op::Put { no, at: n },
        8 => Op::Take { no, at: n, n: data.0.first_chunk().map_or(0, |b| u64::from_le_bytes(*b)) },
        9 => Op::Size(no),
        10 => Op::Cut { no, size: n },
        11 => Op::Flush(no),
        12 => Op::Close(no),
        13 => Op::Drop(no),
        _ => Op::Usage,
    };
    let mut o = Vec::with_capacity(data.0.len() + 64);
    op.put(&mut o);
    if matches!(op, Op::Put { .. }) {
        o.extend(&data.0);
    }
    if id != 0 {
        let (tx, gen) = {
            let d = h.doc.borrow();
            (d.tx.clone(), d.gen)
        };
        h.own.ask(o, Box::new(move |data, file| drop(tx.send(Msg::Own { gen, id, data, file }))));
        return Ok(Value::new_undefined(cx.clone()));
    }
    let (tx, rx) = sync_channel(1);
    h.own.ask(o, Box::new(move |b, f| drop(tx.send((b, f)))));
    let (b, f) = rx.recv().unwrap_or_default();
    answer(cx, h, &b, f)
}
pub fn came(cx: &Ctx, h: &Host, id: u32, data: Vec<u8>, file: Option<File>) {
    h.arm();
    let cx = &h.worlds.whose(cx, id);
    if let Ok(v) = answer(cx, h, &data, file) {
        call::<_, ()>(cx, h, "ownCame", (id, v));
    }
}
/// `[name, text]` if it did not work, and otherwise `[null, ...]`.
fn answer<'js>(cx: &Ctx<'js>, h: &Host, mut b: &[u8], file: Option<File>) -> Result<Value<'js>> {
    let none = || Value::new_null(cx.clone());
    let bad = |name: &str, text: &str| vec![name, text].into_js(cx);
    match Answer::get(&mut b) {
        None => bad("InvalidStateError", "There is no answer."),
        Some(Answer::No { name, text }) => bad(&name, &text),
        Some(Answer::Fine) => vec![none()].into_js(cx),
        Some(Answer::Number(n)) => vec![none(), (n as f64).into_js(cx)?].into_js(cx),
        Some(Answer::Bytes) => vec![none(), Buf(b.to_vec()).into_js(cx)?].into_js(cx),
        Some(Answer::List(l)) => {
            let (names, dirs): (Vec<_>, Vec<_>) = l.into_iter().unzip();
            vec![none(), names.into_js(cx)?, dirs.into_js(cx)?].into_js(cx)
        }
        Some(Answer::Seen { size, time }) => {
            let from = match file {
                Some(f) => match Given::new(f, None) {
                    Ok(g) => super::files::keep(h, g).into_js(cx)?,
                    Err(_) => return bad("NotReadableError", "The file could not be read."),
                },
                None => Buf(b.to_vec()).into_js(cx)?,
            };
            vec![none(), from, (size as f64).into_js(cx)?, (time as f64).into_js(cx)?].into_js(cx)
        }
    }
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        ownOpen | | start(h);
        secure | | h.secure();
        mimeOf |name: S| crate::given::mime(&name.0);
        ownDo |cx: Ctx<'js>, id: u32, what: u32, path: Vec<String>, to: Vec<String>, a: f64, b: f64, data: Buf| ask(&cx, h, id, what, path, to, a, b, data);
    }
    Ok(())
}
