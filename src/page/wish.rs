//! What a page wishes from the browser that is outside of the page, and that takes a while: to show notices, and to be
//! allowed to. It goes to the window with a ticket (`Out::Wish`), and every `Cmd::Wished` with that is for the script that
//! has asked, be it in a frame or a worker.
use super::bind;
use super::host::Host;
use super::js::{call, prims, S};
use super::{Cmd, Msg, Out};
use crate::shell::notice;
use rquickjs::{qjs, Ctx, Object, Result};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

pub enum Wish {
    /// To be allowed to show notices.
    Right,
    Notice(Box<Notice>),
    /// The notice with this ticket is not wanted any more.
    End,
}
#[derive(Clone, Default)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub tag: String,
    /// `SIDE` rows of as many pixels, as RGBA, or nothing.
    pub icon: Vec<u8>,
    pub silent: bool,
    /// Until the user does something.
    pub stays: bool,
}
pub const SIDE: usize = 96;
impl Notice {
    /// Only what can be shown.
    pub fn bound(mut self) -> Notice {
        let clean = |t: &str, n, line| super::ask::short(&t.chars().filter(|c| !c.is_control() || line && *c == '\n').collect::<String>(), n);
        (self.title, self.body, self.tag) = (clean(&self.title, 200, false), clean(&self.body, 1000, true), super::ask::short(&self.tag, 1000));
        if self.icon.len() != SIDE * SIDE * 4 {
            self.icon.clear();
        }
        self
    }
}

/// Who waits for what comes back: the ticket, the page, and what the script calls it.
struct Wait {
    ticket: u32,
    gen: u32,
    id: u32,
    tx: Sender<Msg>,
}
static WAITS: Mutex<Vec<Wait>> = Mutex::new(vec![]);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn send(h: &Host, id: u32, what: Wish) -> u32 {
    let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, gen) = {
        let d = h.doc.borrow();
        (d.tx.clone(), d.gen)
    };
    WAITS.lock().unwrap_or_else(|e| e.into_inner()).push(Wait { ticket, gen, id, tx });
    h.send(Out::Wish { ticket, origin: h.origin(), what });
    ticket
}
/// Takes what the window says to wherever it belongs. True if that was all.
pub fn hear(c: &Cmd) -> bool {
    let Cmd::Wished { ticket, got } = c else { return false };
    let mut l = WAITS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = l.iter().position(|w| w.ticket == *ticket) {
        let there = l[i].tx.send(Msg::Wished { gen: l[i].gen, id: l[i].id, got: got.clone() }).is_ok();
        // These are not the last ones.
        if !there || !matches!(got.as_str(), "shown" | "clicked") {
            l.swap_remove(i);
        }
    }
    true
}
pub fn came(cx: &Ctx, h: &Host, id: u32, got: String) {
    h.arm();
    call::<_, ()>(&h.worlds.whose(cx, id), h, "wished", (id, got));
}
/// Whether this page may show notices: 0 if the user has to be asked, 1, or 2 if not. What is in a page of another site
/// must not, as the user would not know who that is.
fn may(h: &Host) -> u32 {
    let origin = h.origin();
    if origin == "null" || !h.secure() || !h.part().is_empty() || h.privileged || !h.site().is_http() {
        return 2;
    }
    crate::apart::inside::me().map_or_else(|| notice::may(&origin) as u32, |me| me.may(&origin))
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        mayNotice | | may(&h);
        askNotice |id: u32| { send(&h, id, Wish::Right); };
        // `icon`: the number of a canvas, which can have a picture that the page must not read.
        notice |id: u32, title: S, body: S, tag: S, silent: bool, stays: bool, icon: u32| {
            let k = SIDE as i32;
            let icon = h.s.borrow().canvases.get(&icon).map_or(vec![], |c| c.get(0, 0, k, k));
            send(&h, id, Wish::Notice(Box::new(Notice { title: title.0, body: body.0, tag: tag.0, icon, silent, stays }.bound())))
        };
        endNotice |ticket: u32| h.send(Out::Wish { ticket, origin: h.origin(), what: Wish::End });
    }
    Ok(())
}
