//! Connections between pages, as far as it is scripts that want something of them (`js/rtc.js`). What they have to say to
//! each other goes through `rtc/`; the keys stay here, and scripts only have a number for each.
use super::bind;
use super::host::Host;
use super::js::{call, prims, Buf, Nul, S};
use super::Msg;
use crate::json::Json;
use crate::rtc::cert::{self, Cert};
use crate::rtc::peer::{self, About, Peer};
use crate::rtc::ways::{Do, Server, Way};
use rquickjs::{qjs, Ctx, Object, Result};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub enum Ev {
    Peer(peer::Ev),
    /// A key that somebody has asked for.
    Key(Option<Vec<u8>>, f64),
}
/// Those of a document.
#[derive(Default)]
pub struct Peers {
    all: RefCell<HashMap<u32, Peer>>,
    certs: RefCell<HashMap<u32, Arc<Cert>>>,
    last: Cell<u32>,
}
/// More than a page needs; each has threads and sockets.
const MOST: usize = 200;
const MOST_CERTS: usize = 10_000;

impl Peers {
    pub fn any(&self) -> bool {
        !self.all.borrow().is_empty()
    }
    pub fn close(&self) {
        self.all.borrow_mut().clear();
    }
    pub fn plan(&self, id: u32, p: crate::rtc::rtp::Plan) {
        self.with(id, |c| c.plan(p));
    }
    fn with(&self, id: u32, f: impl FnOnce(&Peer)) {
        self.all.borrow().get(&id).inspect(|p| f(p));
    }
    /// What scripts get to know of one: its number, until when it is good, and its fingerprint.
    fn keep(&self, c: Cert) -> String {
        let no = self.last.get() + 1;
        self.last.set(no);
        let r = format!("{no} {} {}", c.until, c.print());
        let mut l = self.certs.borrow_mut();
        if l.len() < MOST_CERTS {
            l.insert(no, Arc::new(c));
        }
        r
    }
}
/// A month, as long as nobody says anything else.
fn until(t: f64) -> f64 {
    if t < 0. { cert::now() + 30. * 864e5 } else { t }
}
fn servers(t: &str) -> Vec<Server> {
    let l = crate::json::parse(t);
    let one = |j: &Json| Server { url: j.s("url").into(), host: j.s("host").into(), port: j.n("port") as u16, user: j.s("user").into(), pass: j.s("pass").into(), other: j.b("other") };
    l.iter().flat_map(|l| l.as_arr()).take(20).map(one).collect()
}

/// Passes on what has become of one.
pub fn news(cx: &Ctx, h: &Host, id: u32, ev: Ev) {
    let cx = &h.worlds.whose(cx, id);
    let ev = match ev {
        Ev::Peer(e) => e,
        Ev::Key(k, until) => {
            let c = k.and_then(|k| Cert::rsa(k, until)).map(|c| h.peers.keep(c));
            call::<_, ()>(cx, h, "rtc", (id, "key", Nul(c)));
            return;
        }
    };
    if !h.peers.all.borrow().contains_key(&id) {
        return;
    }
    match ev {
        peer::Ev::Way(w) => match w {
            Way::Own { kind, host, port, prio, foundation, url } => call::<_, ()>(cx, h, "rtc", (id, "own", vec![kind as u32, port as u32, prio, foundation], vec![host, url])),
            Way::Trouble { url, code, text } => call::<_, ()>(cx, h, "rtc", (id, "trouble", url, code as u32, text)),
            Way::Gathered => call::<_, ()>(cx, h, "rtc", (id, "gathered")),
            Way::State(n) => call::<_, ()>(cx, h, "rtc", (id, "state", n as u32)),
            Way::Chosen { own, far, prio } => call::<_, ()>(cx, h, "rtc", (id, "chosen", vec![own.0 as u32, own.2 as u32, far.0 as u32, far.2 as u32, prio], far.1)),
            Way::Count { trip, sent, got } => call::<_, ()>(cx, h, "rtc", (id, "count", trip, sent as f64, got as f64)),
            Way::Data => None,
        },
        peer::Ev::Secure(state, why, der) => {
            let print = if der.is_empty() { None } else { cert::print("sha-256", &der) };
            call::<_, ()>(cx, h, "rtc", (id, "secure", state, why, Buf(der), print.unwrap_or_default()))
        }
        peer::Ev::Up(n) => call::<_, ()>(cx, h, "rtc", (id, "up", n as u32)),
        peer::Ev::Open(chan, stream) => call::<_, ()>(cx, h, "rtc", (id, "open", chan, stream as u32)),
        peer::Ev::Came(chan, stream, a) => {
            let n = |n: Option<u16>| n.map_or(-1, |n| n as i32);
            call::<_, ()>(cx, h, "rtc", (id, "came", chan, vec![stream as i32, a.ordered as i32, n(a.tries), n(a.life)], vec![a.label, a.protocol]))
        }
        peer::Ev::Message { chan, text, data } => {
            let n = data.len();
            let r = if text {
                // It says that it is text, so what is none becomes some.
                let t = String::from_utf8(data).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
                call::<_, ()>(cx, h, "rtc", (id, "message", chan, t))
            } else {
                call::<_, ()>(cx, h, "rtc", (id, "message", chan, Buf(data)))
            };
            // The page has had it, so more may come.
            h.peers.with(id, |p| p.read(n));
            r
        }
        peer::Ev::Drained(chan, n) => call::<_, ()>(cx, h, "rtc", (id, "drained", chan, n as f64)),
        peer::Ev::Closing(chan) => call::<_, ()>(cx, h, "rtc", (id, "closing", chan)),
        peer::Ev::Closed(chan, why) => call::<_, ()>(cx, h, "rtc", (id, "closed", chan, Nul(why))),
        peer::Ev::Heard(mid, ssrc) => call::<_, ()>(cx, h, "rtc", (id, "heard", mid, ssrc as f64)),
        peer::Ev::Numbers(t) => call::<_, ()>(cx, h, "rtc", (id, "numbers", t)),
        peer::Ev::Down => call::<_, ()>(cx, h, "rtc", (id, "down")),
    };
}

fn open(h: &Host, id: u32) -> bool {
    if !h.doc.borrow_mut().may_peer() || h.peers.all.borrow().len() >= MOST {
        return false;
    }
    let (tx, gen) = {
        let d = h.doc.borrow();
        (std::sync::Mutex::new(d.tx.clone()), d.gen)
    };
    let p = Peer::open(Arc::new(move |e| _ = tx.lock().unwrap().send(Msg::Rtc { gen, id, ev: Ev::Peer(e) })));
    p.map(|p| h.peers.all.borrow_mut().insert(id, p)).is_ok()
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        rtcOpen |id: u32| open(h, id);
        rtcGather |id: u32, user: S, pass: S, controlling: bool, hidden: bool, l: S| h.peers.with(id, |p| p.tell(Do::Gather { user: user.0, pass: pass.0, controlling, hidden, servers: servers(&l.0) }));
        rtcFar |id: u32, user: S, pass: S, lite: bool| h.peers.with(id, |p| p.tell(Do::Far { user: user.0, pass: pass.0, lite }));
        rtcAdd |id: u32, kind: u32, host: S, port: u32, prio: f64| h.peers.with(id, |p| p.tell(Do::Add { kind: kind as u8, host: host.0, port: port as u16, prio: prio as u32 }));
        rtcEnd |id: u32| h.peers.with(id, |p| p.tell(Do::End));
        rtcTone |id: u32, mid: S, code: u32, ms: u32| h.peers.with(id, |p| p.tone(mid.0, code as u8 & 15, ms.min(6000)));
        rtcCount |id: u32| h.peers.with(id, |p| p.count());
        rtcSecure |id: u32, client: bool, no: u32, prints: Vec<String>| if let Some(c) = h.peers.certs.borrow().get(&no) {
            h.peers.with(id, |p| p.secure(client, c.clone(), prints.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect()));
        };
        rtcSctp |id: u32, own: u32, far: u32| h.peers.with(id, |p| p.sctp(own as u16, far as u16));
        rtcChannel |id: u32, chan: u32, stream: i32, label: S, protocol: S, ordered: bool, tries: i32, life: i32, told: bool| h.peers.with(id, |p| {
            let n = |n: i32| u16::try_from(n).ok();
            p.channel(chan, n(stream), About { label: label.0, protocol: protocol.0, ordered, tries: n(tries), life: n(life) }, told);
        });
        rtcText |id: u32, chan: u32, t: S| h.peers.with(id, |p| p.send(chan, true, t.0.into_bytes()));
        rtcData |id: u32, chan: u32, b: Buf| h.peers.with(id, |p| p.send(chan, false, b.0));
        rtcShut |id: u32, chan: u32| h.peers.with(id, |p| p.shut(chan));
        rtcClose |id: u32| drop(h.peers.all.borrow_mut().remove(&id));
        rtcCert |t: f64| h.peers.keep(Cert::new(until(t)));
        rtcCertRsa |id: u32, bits: u32, t: f64| {
            let j = crate::crypto::Job { op: "make".into(), name: "RSA".into(), hash: String::new(), n: vec![bits as f64, 0.], b: vec![] };
            let (tx, gen) = { let d = h.doc.borrow(); (d.tx.clone(), d.gen) };
            let say = move |r: crate::crypto::Answer| _ = tx.send(Msg::Rtc { gen, id, ev: Ev::Key(r.and_then(|l| l.into_iter().next()), until(t)) });
            let no = say.clone();
            if let crate::crypto::Start::Done(r) = crate::crypto::start(j, Arc::downgrade(&h.alive), say) {
                no(r);
            }
        };
        rtcCertDrop |no: u32| drop(h.peers.certs.borrow_mut().remove(&no));
        rtcCertText |no: u32| h.peers.certs.borrow().get(&no).map_or(Buf(vec![]), |c| Buf(c.der.clone()));
        rtcPlays |name: S| match name.0.as_str() {
            "opus" => crate::media::av::plays(crate::media::Codec::Opus),
            "VP8" => crate::media::av::plays(crate::media::Codec::Vp8),
            "VP9" => crate::media::av::plays(crate::media::Codec::Vp9),
            "AV1" => crate::media::av::plays(crate::media::Codec::Av1),
            _ => true,
        };
        utf8Length |t: S| t.0.len() as u32;
    }
    Ok(())
}
