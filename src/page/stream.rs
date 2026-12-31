//! Tracks as scripts have them (`js/stream.js`): each has a number here for where it comes from, and one for itself.
use super::bind;
use super::host::Host;
use super::js::{prims, Nul, S};
use crate::json::Json;
use crate::media::player::live::{Feed, Tap};
use crate::rtc::bits::Kind;
use crate::rtc::rtp::{Part, Plan, Say};
use rquickjs::{qjs, Ctx, Object, Result};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

/// Those of a document.
#[derive(Default)]
pub struct Streams {
    feeds: RefCell<HashMap<u32, Arc<Feed>>>,
    taps: RefCell<HashMap<u32, Arc<Tap>>>,
    last: Cell<u32>,
}
const MOST: usize = 20_000;
impl Streams {
    pub fn close(&self) {
        self.feeds.borrow_mut().clear();
        self.taps.borrow_mut().drain().for_each(|t| t.1.over.store(true, Relaxed));
    }
    fn next(&self) -> u32 {
        self.last.set(self.last.get() % (1 << 30) + 1);
        self.last.get()
    }
    pub fn feed(&self, no: u32) -> Option<Arc<Feed>> {
        self.feeds.borrow().get(&no).cloned()
    }
    pub fn tap(&self, no: u32) -> Option<Arc<Tap>> {
        self.taps.borrow().get(&no).cloned()
    }
}

/// What a connection is to do with sound and pictures, as scripts have worked it out.
pub fn plan(h: &Host, t: &str) -> Option<Plan> {
    let j = crate::json::parse(t)?;
    let part = |p: &Json| {
        let kinds = p.get("kinds")?.as_arr().iter().filter_map(|k| Some((k.n("pt") as u8 & 127, Kind::named(k.s("name"))?))).collect();
        let no = |k: &str| p.n(k) as u32;
        Some(Part {
            mid: p.s("mid").into(),
            kinds,
            mid_ext: no("mid_ext") as u8,
            all_ext: no("all_ext") as u8,
            look_ext: no("look_ext") as u8,
            level_ext: no("level_ext") as u8,
            hear: h.streams.feed(no("hear")),
            from: p.get("from").map(|l| l.as_arr().iter().filter_map(|n| n.as_f64()).map(|n| n as u32).collect()).unwrap_or_default(),
            nack: p.b("nack"),
            pli: p.b("pli"),
            say: Kind::named(p.s("say")).map(|k| Say { ssrc: no("ssrc"), kind: (no("say_pt") as u8 & 127, k), tones: Some(no("tones") as u8 & 127).filter(|n| *n > 0), tap: h.streams.tap(no("tap")) }),
        })
    };
    Some(Plan { parts: j.get("parts")?.as_arr().iter().take(1024).filter_map(part).collect(), name: j.s("name").into() })
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        // A place that something comes from, 0 if there are too many.
        strFeed |video: bool| {
            let mut l = h.streams.feeds.borrow_mut();
            if l.len() >= MOST { 0 } else {
                let no = h.streams.next();
                l.insert(no, Feed::new(video));
                no
            }
        };
        strDrop |no: u32| if let Some(f) = h.streams.feeds.borrow_mut().remove(&no) { f.on_key(None) };
        // A track of one of those.
        strTap |feed: u32, on: bool| {
            let (f, mut l) = (h.streams.feed(feed), h.streams.taps.borrow_mut());
            match f.filter(|_| l.len() < MOST) {
                Some(f) => {
                    let (no, t) = (h.streams.next(), Tap::new(f));
                    t.on.store(on, Relaxed);
                    l.insert(no, t);
                    no
                }
                None => 0,
            }
        };
        strSet |no: u32, on: bool| if let Some(t) = h.streams.taps.borrow().get(&no) { t.on.store(on, Relaxed) };
        strOver |no: u32| if let Some(t) = h.streams.taps.borrow_mut().remove(&no) { t.over.store(true, Relaxed) };
        mLive |n: u32, taps: Vec<u32>| Nul(super::media::live(h, n, taps.iter().filter_map(|t| h.streams.tap(*t)).collect()).err());
        rtcPlan |id: u32, t: S| if let Some(p) = plan(h, &t.0) { h.peers.plan(id, p) };
    }
    Ok(())
}
