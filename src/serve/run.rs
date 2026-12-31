//! Workers that are running, and what they have to do.
use super::talk::{By, Run as Begin, Tell};
use super::{with, wrong, Back, Bytes, Done, Event, Got, Hub, Run, State, Who, Wrong, APART, IDLE, LONG, NOBODY, RUNS};
use crate::json::Json;
use crate::net::url::Url;
use crate::net::{net, Request};
use crate::obj;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What a worker runs in. Dropping it ends it.
pub(super) enum Own {
    Process(#[allow(dead_code)] crate::apart::outside::Peer),
    /// A thread here, which hears of its end from `stop`.
    Thread,
}

/// How often what is late is looked for.
const TICK: Duration = Duration::from_millis(500);

/// The process of a worker is there and can be talked to.
#[cfg(any(target_os = "linux", windows))]
pub fn moved_in(run: u32, peer: u32) {
    with(|h| {
        if let Some(r) = h.runs.get_mut(&run) {
            r.who.0 = peer;
        }
    });
}

impl Hub {
    /// Starts a worker if it does not run. `wait` hears when its script has run through.
    pub(super) fn start(&mut self, ver: u32, wait: Option<Box<dyn FnOnce(Result<(), Wrong>) + Send>>) {
        let no = self.number() | RUNS;
        let Some(v) = self.vers.get_mut(&ver) else { return };
        if let Some(r) = v.run.and_then(|r| self.runs.get_mut(&r)) {
            match wait {
                Some(w) if r.up => self.after.push(Box::new(move || w(Ok(())))),
                w => r.wait.extend(w),
            }
            return;
        }
        v.run = Some(no);
        let (url, module, reg) = (v.url.clone(), v.module, v.reg);
        let about = obj! { "reg": self.about(reg).unwrap_or(Json::Null), "me": self.about_ver(Some(ver)) }.to_string();
        self.runs.insert(no, Run { ver, who: (0, no), up: false, wait: wait.into_iter().collect(), busy: 0, since: Instant::now(), own: None });
        self.tick();
        let begin = Begin { no, url, module, about };
        if !APART.load(Ordering::Relaxed) {
            self.runs.get_mut(&no).unwrap().own = Some(Own::Thread);
            return self.tell((0, no), Tell::Run(Box::new(begin)), None);
        }
        // A process takes a while.
        let made = std::thread::Builder::new().name("worker-start".into()).spawn(move || {
            let p = crate::apart::outside::spawn_worker(begin);
            let left = with(|h| match (p, h.runs.get_mut(&no)) {
                (Ok(p), Some(r)) => {
                    r.own = Some(Own::Process(p));
                    None
                }
                // Nobody wants it any more.
                (Ok(p), None) => Some(p),
                (Err(e), _) => {
                    h.stop(no, &format!("the service worker cannot run: {e}"));
                    None
                }
            });
            drop(left);
        });
        if made.is_err() {
            self.stop(no, "the service worker cannot run");
        }
    }
    /// The script of a worker has run through, or it has not worked.
    pub(super) fn up(&mut self, no: u32, j: &Json) {
        let Some(r) = self.runs.get_mut(&no).filter(|r| !r.up) else { return };
        if !j.b("ok") {
            let e = wrong("TypeError", format!("ServiceWorker script evaluation failed: {:.500}", j.s("text")));
            let ver = r.ver;
            let wait = std::mem::take(&mut r.wait);
            self.after.push(Box::new(move || wait.into_iter().for_each(|w| w(Err(e.clone())))));
            self.stop(no, NOBODY);
            // What it had to do would only start it again.
            return self.forget(ver);
        }
        (r.up, r.since) = (true, Instant::now());
        let (ver, wait) = (r.ver, std::mem::take(&mut r.wait));
        self.after.push(Box::new(move || wait.into_iter().for_each(|w| w(Ok(())))));
        if let Some(v) = self.vers.get_mut(&ver).filter(|v| v.state == State::Parsed) {
            v.fetches = j.b("fetch");
        }
        self.pump(ver);
    }
    /// Ends a worker. What it was doing fails.
    pub(super) fn stop(&mut self, no: u32, why: &str) {
        let Some(r) = self.runs.remove(&no) else { return };
        if let Some(v) = self.vers.get_mut(&r.ver) {
            v.run = None;
        }
        self.tell(r.who, Tell::Stop(no), None);
        let (own, wait) = (r.own, r.wait);
        self.after.push(Box::new(move || {
            wait.into_iter().for_each(|w| w(Err(wrong("TypeError", "ServiceWorker script evaluation failed"))));
            drop(own);
        }));
        let l: Vec<(u32, bool)> = self.events.iter().filter(|e| e.1.ver == r.ver && (e.1.sent || !r.up)).map(|e| (*e.0, e.1.sent)).collect();
        for (ev, sent) in l {
            self.end_event(ev, Err(if sent { why.into() } else { NOBODY.into() }));
        }
        // What came meanwhile is for the next one.
        let events = &self.events;
        if self.vers.get_mut(&r.ver).is_some_and(|v| (v.todo.retain(|e| events.contains_key(e)), !v.todo.is_empty()).1) {
            self.start(r.ver, None);
        }
    }

    /// Gives a worker something to do. `done` hears how it went.
    pub(super) fn fire(&mut self, ver: u32, what: Json, data: Option<Bytes>, done: Done) -> u32 {
        let ev = self.number();
        let (n, full) = (data.as_ref().map_or(0, |d| d.len()), self.events.len() >= super::EVENTS);
        if full || self.load + n > super::LOAD {
            self.after.push(Box::new(move || with(|h| done(h, Err(NOBODY.into())))));
            return ev;
        }
        self.load += n;
        self.events.insert(ev, Event { ver, what, data, ports: Default::default(), sent: false, since: Instant::now(), done: Some(done), asked: None, cancel: None });
        let Some(v) = self.vers.get_mut(&ver).filter(|v| v.state != State::Redundant) else {
            self.end_event(ev, Err(NOBODY.into()));
            return ev;
        };
        v.todo.push_back(ev);
        // Whoever calls this has something to add to the event.
        self.after.push(Box::new(move || with(|h| {
            h.start(ver, None);
            h.pump(ver);
        })));
        ev
    }
    /// Hands a worker what it has to do, if it can take it.
    pub(super) fn pump(&mut self, ver: u32) {
        let Some(v) = self.vers.get_mut(&ver) else { return };
        let Some((run, r)) = v.run.and_then(|n| Some((n, self.runs.get_mut(&n)?))).filter(|r| r.1.up) else { return };
        let who = r.who;
        let (mut wait, mut go) = (std::collections::VecDeque::new(), vec![]);
        while let Some(ev) = v.todo.pop_front() {
            let Some(e) = self.events.get_mut(&ev) else { continue };
            // Pages wait until it has got ready for them.
            if v.state == State::Activating && e.what.s("type") == "fetch" {
                wait.push_back(ev);
                continue;
            }
            (e.sent, e.since) = (true, Instant::now());
            r.busy += 1;
            e.what.set("is", "event".into());
            e.what.set("ev", Json::Num(ev as f64));
            let (what, data) = (e.what.to_string(), e.data.take());
            self.load -= data.as_ref().map_or(0, |d| d.len());
            go.push((std::mem::take(&mut e.ports), what, data));
        }
        v.todo = wait;
        for ((from, ports), what, data) in go {
            self.hand(from, who.0, ports);
            self.tell(who, Tell::News { id: run, what }, data);
        }
    }
    /// A worker has done what it had to.
    pub(super) fn finished(&mut self, run: u32, ev: u32, j: &Json) {
        let Some(ver) = self.runs.get(&run).map(|r| r.ver) else { return };
        if self.events.get(&ev).is_some_and(|e| e.ver == ver && e.sent) {
            self.end_event(ev, Ok(j.clone()));
        }
    }
    fn end_event(&mut self, ev: u32, r: Result<Json, String>) {
        let Some(e) = self.events.remove(&ev) else { return };
        self.load -= e.data.as_ref().map_or(0, |d| d.len());
        if let Some(r) = self.vers.get(&e.ver).and_then(|v| v.run).and_then(|r| self.runs.get_mut(&r)).filter(|_| e.sent) {
            (r.busy, r.since) = (r.busy.saturating_sub(1), Instant::now());
        }
        if let Some(d) = e.done {
            d(self, r);
        }
        if let Some(reg) = self.vers.get(&e.ver).map(|v| v.reg) {
            self.advance(reg);
        }
    }
    /// Nobody will do any more what a worker had to.
    pub(super) fn forget(&mut self, ver: u32) {
        if let Some(v) = self.vers.get_mut(&ver) {
            v.todo.clear();
        }
        let l: Vec<u32> = self.events.iter().filter(|e| e.1.ver == ver).map(|e| *e.0).collect();
        l.into_iter().for_each(|e| self.end_event(e, Err(NOBODY.into())));
    }

    /// Looks after the time as long as there is something to wait for.
    pub(super) fn tick(&mut self) {
        if self.ticks {
            return;
        }
        self.ticks = std::thread::Builder::new().name("workers".into()).spawn(|| loop {
            std::thread::sleep(TICK);
            if !with(Hub::tock) {
                return;
            }
        }).is_ok();
    }
    fn tock(&mut self) -> bool {
        let now = Instant::now();
        let (due, wait) = std::mem::take(&mut self.later).into_iter().partition(|l| l.0 <= now);
        self.later = wait;
        let due: Vec<(Instant, Box<dyn FnOnce(&mut Hub) + Send>)> = due;
        due.into_iter().for_each(|d| d.1(self));
        // The page does not want it any more.
        let l: Vec<u32> = self.events.iter().filter(|e| e.1.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))).map(|e| *e.0).collect();
        for ev in l {
            let e = self.events.get_mut(&ev).unwrap();
            e.cancel = None;
            let (sent, a, ver) = (e.sent, e.asked.clone(), e.ver);
            // The worker may still have something to do for it.
            if let Some(a) = a {
                self.after.push(Box::new(move || {
                    let after = a.lock().unwrap().over(Some("aborted".into()));
                    after.into_iter().for_each(|a| a());
                }));
            }
            match self.vers.get(&ver).and_then(|v| v.run).and_then(|r| self.runs.get(&r)).filter(|_| sent) {
                Some(r) => {
                    let w: Who = r.who;
                    self.tell(w, Tell::News { id: w.1, what: obj! { "is": "abort", "ev": ev as usize }.to_string() }, None);
                }
                None => self.end_event(ev, Err("aborted".into())),
            }
        }
        // Workers that take too long, and those without anything to do.
        let late = |h: &Hub, no: u32, r: &Run| if !r.up { r.since.elapsed() > LONG } else { h.events.values().any(|e| e.sent && e.since.elapsed() > LONG && h.vers.get(&e.ver).is_some_and(|v| v.run == Some(no))) };
        let l: Vec<u32> = self.runs.iter().filter(|(no, r)| late(self, **no, r) || r.up && r.busy == 0 && r.since.elapsed() > IDLE).map(|r| *r.0).collect();
        l.into_iter().for_each(|r| self.stop(r, "the service worker has taken too long"));
        let hope = self.hopeless();
        self.ticks = hope || !self.runs.is_empty() || !self.later.is_empty() || !self.events.is_empty();
        self.ticks
    }
}

/// A script that belongs to a worker. While it is being installed the server is asked, afterwards it has all that it
/// will ever have.
pub(super) fn script(by: &By, req: &Request, back: Back) {
    let key = req.url.without_fragment().to_string();
    let known = with(|h| {
        let r = h.runs.get(&by.client).filter(|r| r.who.0 == by.peer)?;
        let v = h.vers.get_mut(&r.ver)?;
        if v.lost.contains(&key) {
            return None;
        }
        if !v.whole && v.used.len() < 5000 {
            v.used.insert(key.clone());
        }
        Some((v.no, v.scripts.iter().find(|s| s.0 == key).map(|s| s.1.clone()), v.whole, (v.url.clone(), v.module), h.regs.get(&v.reg).map(|r| r.via)))
    });
    let Some((ver, have, whole, (from, module), via)) = known else { return back(Got::No("the service worker cannot have it".into())) };
    if let Some(r) = have {
        return back(Got::With((*r).clone()));
    }
    if whole {
        return back(Got::No("it was not imported when the service worker was installed".into()));
    }
    let mut q = req.clone();
    (q.by, q.pieces, q.initiator) = (None, None, Some(Url { around: Default::default(), ..from }));
    q.credentials &= !module;
    if via == Some(super::Via::None) {
        q.kept = crate::net::Kept::Checked;
    }
    net().fetch(q, move |r| {
        let r = match r {
            Ok(r) => r,
            Err(e) => return back(Got::No(e)),
        };
        if (200..300).contains(&r.status) {
            let kept = Arc::new(r.clone());
            with(|h| {
                if let Some(v) = h.vers.get_mut(&ver).filter(|v| !v.whole && v.scripts.len() < 5000) {
                    v.scripts.push((key, kept));
                }
            });
        }
        back(Got::With(r))
    });
}

