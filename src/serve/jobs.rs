//! Registering, updating and unregistering. All that is to be done for a scope happens one after the other, on
//! a thread that is there as long as there is something to do.
use super::{fits, now, with, wrong, Hub, Reg, State, Ver, Via, Who, Wrong, WAITING, DAY};
use crate::json::Json;
use crate::net::url::Url;
use crate::net::{net, Kept, Kind, Request, Response, Use};
use crate::obj;
use std::sync::mpsc::channel;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum What {
    Register,
    Update,
    Unregister,
}
pub(super) struct Job {
    /// Who waits for it, with the number of the question.
    pub who: Option<(Who, f64)>,
    pub what: What,
    pub reg: Option<u32>,
    pub url: Url,
    pub scope: Url,
    pub module: bool,
    pub via: Via,
    /// The page that wants it.
    pub from: Url,
}

impl Hub {
    pub(super) fn queue(&mut self, j: Job) {
        let scope = j.scope.to_string();
        let new = !self.jobs.contains_key(&scope);
        let l = self.jobs.entry(scope.clone()).or_default();
        if l.len() >= WAITING {
            let who = j.who;
            return self.end_job(who, Err(wrong("QuotaExceededError", "Too much is to be done for this scope.")));
        }
        // Nobody waits for it, and the server is going to be asked anyway.
        if j.who.is_none() && l.iter().any(|o| o.what != What::Unregister) {
            return;
        }
        l.push_back(j);
        if new && std::thread::Builder::new().name("worker-jobs".into()).spawn(move || work(scope)).is_err() {
            self.jobs.clear();
        }
    }
    fn end_job(&mut self, who: Option<(Who, f64)>, r: Result<Json, Wrong>) {
        if let Some((w, ask)) = who {
            self.did(w, ask, r);
        }
    }
}

fn work(scope: String) {
    loop {
        let job = with(|h| {
            let j = h.jobs.get_mut(&scope).and_then(|l| l.pop_front());
            if j.is_none() {
                h.jobs.remove(&scope);
            }
            j
        });
        let Some(j) = job else { return };
        let who = j.who;
        let r = match j.what {
            What::Unregister => with(|h| unregister(h, &j)),
            _ => update(j),
        };
        // It has been told already if there is a new worker.
        if let Err(e) = r {
            with(|h| h.end_job(who, Err(e)));
        }
    }
}

fn unregister(h: &mut Hub, j: &Job) -> Result<(), Wrong> {
    let reg = j.reg.filter(|r| h.regs.get(r).is_some_and(|r| !r.gone));
    if let Some(r) = reg {
        h.regs.get_mut(&r).unwrap().gone = true;
        h.save();
    }
    h.end_job(j.who, Ok(Json::Bool(reg.is_some())));
    // Pages that have it keep it until they go.
    reg.into_iter().for_each(|r| h.left(r));
    Ok(())
}

/// A script from the server. `main`: it is the one that has been registered. Modules are asked for without cookies.
fn load(url: &Url, from: &Url, kept: Kept, main: bool, module: bool) -> Result<Arc<Response>, Wrong> {
    let mut q = Request::get(url.clone(), Kind::Script, Some(from.clone()));
    (q.kept, q.credentials, q.bound) = (kept, !module, Some(crate::apart::outside::site(from).as_str().into()));
    if main {
        (q.follow, q.role) = (false, Use::Service);
        q.headers.push(("Service-Worker".into(), "script".into()));
    }
    let (tx, rx) = channel();
    net().fetch(q, move |r| drop(tx.send(r)));
    let r = rx.recv().unwrap_or_else(|_| Err("aborted".into())).map_err(|e| wrong("TypeError", format!("An unknown error occurred when fetching the script: {e}")))?;
    // `register()` tells more of that than `update()`.
    judge(&r, url, main).map_err(|e| if from == url { wrong("TypeError", e.1) } else { e })?;
    Ok(Arc::new(r))
}
/// Whether an answer can be a script of a service worker.
pub(super) fn judge(r: &Response, url: &Url, main: bool) -> Result<(), Wrong> {
    if main && (300..400).contains(&r.status) {
        return Err(wrong("SecurityError", "The script resource is behind a redirect, which is disallowed."));
    }
    if !(200..300).contains(&r.status) {
        return Err(wrong("TypeError", format!("A bad HTTP response code ({}) was received when fetching the script.", r.status)));
    }
    let mime = r.mime();
    let script = mime.contains("javascript") || mime.contains("ecmascript") || matches!(mime.as_str(), "text/jscript" | "text/livescript");
    if url.is_http() && !script {
        return Err(wrong("SecurityError", if mime.is_empty() { "The script does not have a MIME type.".into() } else { format!("The script has an unsupported MIME type ('{mime:.200}').") }));
    }
    Ok(())
}
/// How far a script reaches: the folder that it is in, or what the server allows.
pub(super) fn reaches(url: &Url, allowed: Option<&str>, scope: &Url) -> Result<(), Wrong> {
    let most = match allowed {
        Some(a) => url.join(a).filter(|u| u.origin() == url.origin()).map(|u| u.path),
        None => url.join("./").map(|u| u.path),
    };
    let most = most.ok_or_else(|| wrong("SecurityError", "An invalid Service-Worker-Allowed header value was received when fetching the script."))?;
    if scope.path_query().starts_with(&most) {
        return Ok(());
    }
    Err(wrong("SecurityError", format!("The path of the provided scope ('{:.200}') is not under the max scope allowed ('{most:.200}'). Adjust the scope, move the Service Worker script, or use the Service-Worker-Allowed HTTP header to allow the scope.", scope.path_query())))
}

/// Gets a script and makes a worker of it if it is new. An error is told to whoever waits.
fn update(j: Job) -> Result<(), Wrong> {
    let Job { who, what, reg, url, scope, module, via, from } = j;
    if !fits(&url) {
        return Err(wrong("SecurityError", "Only secure origins are allowed."));
    }
    // What there is already, with its scripts.
    let old = with(|h| {
        let r = match reg {
            Some(r) => h.regs.get(&r).filter(|r| !r.gone),
            None => h.regs.values().find(|r| !r.gone && r.scope.to_string() == scope.to_string()),
        };
        let Some(r) = r else { return if reg.is_some() { Err(wrong("TypeError", "The registration does not exist any more.")) } else { Ok(None) } };
        let newest = h.newest(r).map(|v| (v.url.clone(), v.module, v.scripts.clone()));
        let (no, same, checked) = (r.no, r.via == via, r.checked);
        if what == What::Register && same && newest.as_ref().is_some_and(|n| n.0.to_string() == url.to_string() && n.1 == module) {
            let known = match who {
                Some((w, _)) => h.show(w, no),
                None => Json::Null,
            };
            h.end_job(who, Ok(known));
            return Ok(Some((no, None, checked)));
        }
        if what == What::Update && newest.as_ref().is_none_or(|n| n.0.to_string() != url.to_string()) {
            return Err(wrong("TypeError", "The script of the registration has changed."));
        }
        Ok(Some((no, newest, checked)))
    })?;
    if matches!(old, Some((_, None, _))) && what == What::Register {
        return Ok(());
    }
    // The cache does for what the page has agreed to, but not for ever.
    let late = old.as_ref().is_some_and(|o| now() - o.2 > DAY);
    let kept = |main: bool| if late || via == Via::None || main && via == Via::Imports { Kept::Checked } else { Kept::Fresh };
    let main = load(&url, &from, kept(true), true, module)?;
    reaches(&url, main.header("service-worker-allowed"), &scope)?;
    // What has come of that is what the new worker gets, if there is to be one. Without an answer it cannot be had.
    let mut got: Vec<(String, Option<Arc<Response>>)> = vec![];
    let same = match &old {
        Some((_, Some((u, m, l)), _)) => {
            u.to_string() == url.to_string() && *m == module && l.first().is_some_and(|s| s.1.body == main.body) && l[1..].iter().all(|(at, r)| {
                let Some(u) = Url::parse(at).filter(|u| u.scheme != "data") else { return true };
                let new = load(&u, &url, kept(false), false, module).ok();
                // One that cannot be had now does not make a new worker.
                let same = new.as_ref().is_none_or(|n| n.body == r.body);
                got.push((at.clone(), new));
                same
            })
        }
        _ => false,
    };
    let regno = old.as_ref().map(|o| o.0);
    if let (true, Some(no)) = (same, regno) {
        with(|h| {
            if let Some(r) = h.regs.get_mut(&no) {
                (r.checked, r.via) = (now(), via);
            }
            let known = match who {
                Some((w, _)) => h.show(w, no),
                None => Json::Null,
            };
            h.end_job(who, Ok(known));
            h.save();
        });
        return Ok(());
    }
    // It has to run through once before anybody hears of it.
    let (tx, rx) = channel();
    let (ver, reg, fresh) = with(|h| {
        let reg = regno.filter(|r| h.regs.contains_key(r));
        let (no, fresh) = (reg.unwrap_or_else(|| h.number()), reg.is_none());
        if fresh {
            h.regs.insert(no, Reg { no, scope: scope.clone(), via, active: None, waiting: None, installing: None, checked: now(), preload: false, header: "true".into(), gone: false, soon: false });
        }
        let v = h.number();
        h.vers.insert(v, Ver { no: v, reg: no, url: url.clone(), module, state: State::Parsed, scripts: [(url.to_string(), main)].into_iter().chain(got.iter().filter_map(|g| Some((g.0.clone(), g.1.clone()?)))).collect(), lost: got.into_iter().filter(|g| g.1.is_none()).map(|g| g.0).collect(), used: Default::default(), whole: false, fetches: false, skip: false, run: None, todo: Default::default() });
        h.start(v, Some(Box::new(move |r| drop(tx.send(r)))));
        (v, no, fresh)
    });
    let drop_it = |h: &mut Hub| {
        h.retire(ver);
        if fresh && h.regs.get(&reg).is_some_and(|r| r.active.is_none() && r.waiting.is_none()) {
            h.drop_reg(reg);
        }
    };
    if let Err(e) = rx.recv().unwrap_or_else(|_| Err(wrong("TypeError", "ServiceWorker script evaluation failed"))) {
        with(drop_it);
        return Err(e);
    }
    // Now everybody may know.
    let (tx, rx) = channel();
    with(|h| {
        let Some(r) = h.regs.get_mut(&reg) else { return };
        (r.installing, r.via, r.checked) = (Some(ver), via, now());
        if let Some(v) = h.vers.get_mut(&ver) {
            v.state = State::Installing;
        }
        h.changed(reg);
        let known = match who {
            Some((w, _)) => h.show(w, reg),
            None => Json::Null,
        };
        h.end_job(who, Ok(known));
        h.say_all(reg, obj! { "is": "found", "reg": reg as usize });
        h.fire(ver, obj! { "type": "install" }, None, Box::new(move |_, r| drop(tx.send(r.map(|j| j.b("ok"))))));
    });
    let ok = matches!(rx.recv(), Ok(Ok(true)));
    with(|h| {
        let there = h.vers.contains_key(&ver) && h.regs.get(&reg).is_some_and(|r| r.installing == Some(ver));
        if !there {
            return;
        }
        if !ok {
            h.regs.get_mut(&reg).unwrap().installing = None;
            h.changed(reg);
            return drop_it(h);
        }
        let v = h.vers.get_mut(&ver).unwrap();
        v.whole = true;
        // What only the old one has imported.
        let (used, mut first) = (std::mem::take(&mut v.used), true);
        v.scripts.retain(|s| std::mem::take(&mut first) || used.contains(&s.0));
        h.keep(ver);
        let r = h.regs.get_mut(&reg).unwrap();
        let before = r.waiting.replace(ver);
        r.installing = None;
        h.changed(reg);
        before.into_iter().for_each(|v| h.retire(v));
        h.turn(ver, State::Installed);
        h.save();
        h.advance(reg);
        // It may have been taken back in the meantime.
        if h.regs.get(&reg).is_some_and(|r| r.gone) {
            h.left(reg);
        }
    });
    Ok(())
}
