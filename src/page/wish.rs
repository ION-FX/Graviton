//! What a page wishes from the browser that is outside of the page, and that takes a while: to show notices, and to be
//! allowed to. It goes to the window with a ticket (`Out::Wish`), and every `Cmd::Wished` with that is for the script that
//! has asked, be it in a frame or a worker.
use super::bind;
use super::host::Host;
use super::js::{call, prims, S};
use super::passkey::{owns, Passkey};
use super::{Cmd, Msg, Out, Sink};
use crate::shell::notice;
use rquickjs::{qjs, Ctx, Object, Result};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

#[derive(Clone)]
pub enum Wish {
    /// To be allowed to show notices.
    Right,
    Notice(Box<Notice>),
    /// The notice or the speech with this ticket is not wanted any more.
    End,
    /// To hear which voices there are.
    Voices,
    /// To have this read aloud.
    Say(Box<Speech>),
    /// To have that wait, or go on.
    Hold(bool),
    /// To hear what there is for passkeys.
    Keys,
    /// To have one made or used.
    Key(Box<Passkey>),
    /// To be in front, as a service worker has said.
    Front,
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Speech {
    pub text: String,
    /// `en-US`, or empty if nobody knows.
    pub lang: String,
    /// From 1 on, or 0 for any that speaks the language.
    pub voice: u32,
    /// How many times as fast as usual.
    pub rate: f32,
    /// 1 is the usual one, 0 the lowest and 2 the highest.
    pub pitch: f32,
    /// 0 to 1.
    pub volume: f32,
}
/// So many UTF-16 units can be read at once.
pub const LONGEST: usize = 32_767;
impl Speech {
    pub fn bound(mut self) -> Speech {
        let mut left = LONGEST;
        // Control characters mean something to those who read, and no text needs one.
        self.text = self.text.chars().map(|c| if c.is_control() && c != '\n' { ' ' } else { c }).take_while(|c| left.checked_sub(c.len_utf16()).inspect(|n| left = *n).is_some()).collect();
        self.lang = self.lang.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(35).collect();
        let part = |v: f32, a, b| if v.is_finite() { v.clamp(a, b) } else { 1. };
        (self.rate, self.pitch, self.volume) = (part(self.rate, 0.1, 10.), part(self.pitch, 0., 2.), part(self.volume, 0., 1.));
        self
    }
}
/// What a page has had read. It ends with the page.
pub struct Aloud {
    out: Sink,
    list: RefCell<Vec<u32>>,
}
impl Aloud {
    pub fn new(out: Sink) -> Aloud {
        Aloud { out, list: RefCell::default() }
    }
    pub fn end_all(&self) {
        let l = self.list.take();
        l.into_iter().for_each(|t| self.end(t));
    }
    fn end(&self, ticket: u32) {
        self.list.borrow_mut().retain(|t| *t != ticket);
        (self.out)(Out::Wish { ticket, origin: String::new(), what: Wish::End });
    }
}
impl Drop for Aloud {
    fn drop(&mut self) {
        self.end_all();
    }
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
        if !there || !matches!(got.split(' ').next(), Some("shown" | "clicked" | "began" | "word" | "sentence" | "paused" | "resumed")) {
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
        voices |id: u32| { send(&h, id, Wish::Voices); };
        // `voice` is its number in the list, from 1 on.
        speak |id: u32, text: S, lang: S, voice: u32, rate: f64, pitch: f64, volume: f64| {
            let ticket = send(&h, id, Wish::Say(Box::new(Speech { text: text.0, lang: lang.0, voice, rate: rate as f32, pitch: pitch as f32, volume: volume as f32 }.bound())));
            h.aloud.list.borrow_mut().push(ticket);
            ticket
        };
        hold |ticket: u32, wait: bool| h.send(Out::Wish { ticket, origin: h.origin(), what: Wish::Hold(wait) });
        // Also when it has ended by itself, which costs nothing.
        hush |ticket: u32| h.aloud.end(ticket);
        // Whether the page can have passkeys of this name: 0 if none at all, 1 if not these, 2 if so.
        mayKey |rp: S| {
            let at = h.site();
            if h.origin() == "null" || !h.secure() || !h.part().is_empty() || !at.is_http() { 0 } else { 1 + owns(&at, &rp.0) as u32 }
        };
        askKeys |id: u32| { send(&h, id, Wish::Keys); };
        passkey |id: u32, what: S| Passkey::read(&what.0).map_or(0, |k| send(&h, id, Wish::Key(Box::new(k))));
        srvFront | | { send(&h, 0, Wish::Front); };
        endNotice |ticket: u32| h.send(Out::Wish { ticket, origin: h.origin(), what: Wish::End });
    }
    Ok(())
}
