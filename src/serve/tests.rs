use super::*;
use std::sync::mpsc::{channel, Receiver};

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}
fn answer(body: &str) -> Response {
    Response { url: url("https://a.example/sw.js"), status: 200, status_text: "OK".into(), headers: vec![("content-type".into(), "text/javascript".into())], body: Arc::new(body.as_bytes().to_vec()), redirected: false, times: Default::default() }
}
/// What a process of these tests has been told: for whom, what, and what came along.
type Heard = Receiver<(Tell, Option<Bytes>)>;
/// A hub of its own with the processes 1 and 2, as if both ran pages.
struct Test(Hub, [Heard; 2]);
impl Test {
    fn new() -> Test {
        let mut h = Hub { read: true, last: 100, ..Hub::default() };
        let to = [1, 2].map(|p| {
            let (tx, rx) = channel();
            h.peers.insert(p, Box::new(move |t, d| drop(tx.send((t, d)))));
            rx
        });
        Test(h, to)
    }
    /// A registration with an active worker, which has the next number.
    fn reg(&mut self, no: u32, scope: &str) {
        let (scope, ver) = (url(scope), no + 1);
        let script = Url { path: "/sw.js".into(), query: None, ..scope.clone() };
        let (scripts, about) = (vec![(script.to_string(), Arc::new(answer("1")))], State::Activated);
        self.0.vers.insert(ver, Ver { no: ver, reg: no, url: script, module: false, state: about, scripts, lost: vec![], used: Default::default(), whole: true, fetches: true, skip: false, run: None, todo: Default::default() });
        self.0.regs.insert(no, Reg { no, scope, via: Via::Imports, active: Some(ver), waiting: None, installing: None, checked: 5., preload: false, header: "true".into(), gone: false, soon: false });
    }
    /// That worker runs in a process.
    fn run(&mut self, ver: u32, peer: u32) -> Who {
        let no = RUNS | ver;
        self.0.vers.get_mut(&ver).unwrap().run = Some(no);
        self.0.runs.insert(no, Run { ver, who: (peer, no), up: true, wait: vec![], busy: 0, since: Instant::now(), own: None });
        (peer, no)
    }
    /// What scripts of somebody have heard since the last time.
    fn news(&self, who: Who) -> Vec<Json> {
        self.1[who.0 as usize - 1].try_iter().filter_map(|m| if let Tell::News { id, what } = m.0 { (id == who.1).then(|| crate::json::parse(&what).unwrap()) } else { None }).collect()
    }
    /// Asks something. The answer, or the name of the error.
    fn ask(&mut self, who: Who, j: Json) -> Result<Json, String> {
        self.news(who);
        let mut j = j;
        j.set("ask", 7usize.into());
        self.0.asked(who, j, vec![], vec![]);
        let l = self.news(who);
        let a = l.iter().find(|n| n.s("is") == "did").unwrap_or(&Json::Null);
        a.get("ok").cloned().ok_or(a.s("name").into())
    }
}
const PAGE: Who = (1, 1);

#[test]
fn a_script_reaches_its_folder() {
    let ok = |allowed: Option<&str>, scope: &str| jobs::reaches(&url("https://a.example/app/sw.js"), allowed, &url(scope)).is_ok();
    assert!(ok(None, "https://a.example/app/") && ok(None, "https://a.example/app/x?y"));
    assert!(!ok(None, "https://a.example/") && !ok(None, "https://a.example/app") && !ok(None, "https://a.example/apps/"));
    assert!(ok(Some("/"), "https://a.example/other/") && ok(Some("../o"), "https://a.example/other/") && ok(Some("https://a.example/z"), "https://a.example/z/"));
    // Only the server itself can say that, and only for itself.
    assert!(!ok(Some("/z"), "https://a.example/app/") && !ok(Some("https://b.example/"), "https://a.example/") && !ok(Some("https://b.example/"), "https://a.example/app/"));
}

#[test]
fn a_script_is_one() {
    let judge = |status, mime: &str, main| jobs::judge(&Response { status, headers: vec![("content-type".into(), mime.into())], ..answer("") }, &url("https://a.example/sw.js"), main).map_err(|e| e.0);
    assert_eq!([judge(200, "text/javascript; charset=utf-8", true), judge(200, "application/x-ecmascript", false)], [Ok(()), Ok(())]);
    assert_eq!([judge(301, "text/javascript", true), judge(200, "text/html", true), judge(200, "", true)], [(); 3].map(|_| Err("SecurityError".into())));
    assert_eq!([judge(404, "text/javascript", true), judge(500, "text/javascript", false)], [(); 2].map(|_| Err("TypeError".into())));
}

#[test]
fn the_longest_scope_wins() {
    let mut t = Test::new();
    for (no, s) in [(1, "https://a.example/"), (11, "https://a.example/shop/"), (21, "https://a.example/shop/old"), (31, "https://a.example:8443/"), (41, "http://localhost/")] {
        t.reg(no, s);
    }
    t.0.regs.get_mut(&21).unwrap().gone = true;
    let find = |u: &str| t.0.find(&url(u));
    assert_eq!([find("https://a.example/x"), find("https://a.example/shop/1#y"), find("https://a.example/shop/old/2"), find("https://a.example/shop")], [Some(1), Some(11), Some(11), Some(1)]);
    assert_eq!([find("https://a.example:8443/shop/"), find("http://localhost/x")], [Some(31), Some(41)]);
    // Neither another site nor one that anybody on the way can have changed.
    assert_eq!([find("https://b.example/"), find("http://a.example/shop/"), find("https://a.example.evil.example/"), find("data:text/html,x")], [None; 4]);
}

#[test]
fn registrations_are_kept() {
    let dir = std::env::temp_dir().join(format!("graviton-serve-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut t = Test::new();
    t.0.dir = Some(dir.clone());
    t.reg(1, "https://a.example/");
    t.reg(11, "https://b.example/x/");
    let r = t.0.regs.get_mut(&11).unwrap();
    (r.via, r.preload, r.header) = (Via::None, true, "yes".into());
    (t.0.keep(2), t.0.keep(12), t.0.save());
    let again = || {
        let mut h = Hub { dir: Some(dir.clone()), ..Hub::default() };
        h.load();
        h
    };
    let h = again();
    let r = &h.regs[&11];
    assert_eq!((h.regs.len(), h.last, r.scope.to_string().as_str(), r.via, r.preload, r.header.as_str(), r.active, r.checked), (2, 100, "https://b.example/x/", Via::None, true, "yes", Some(12), 5.));
    let v = &h.vers[&12];
    assert_eq!((v.state, v.whole, v.fetches, v.url.to_string().as_str(), v.scripts.len(), &v.scripts[0].1.body[..]), (State::Activated, true, true, "https://b.example/sw.js", 1, &b"1"[..]));
    // One without its script is none, nor is one that would run the script of another site.
    std::fs::remove_file(dir.join("2")).unwrap();
    assert_eq!(again().regs.keys().copied().collect::<Vec<_>>(), [11]);
    let list = std::fs::read_to_string(dir.join("index.json")).unwrap();
    std::fs::write(dir.join("index.json"), list.replace("https://b.example/sw.js", "https://c.example/sw.js")).unwrap();
    assert!(again().regs.is_empty());
    // What nobody has any more goes.
    t.0.regs.remove(&1);
    t.0.save();
    assert!(!dir.join("2").exists() && dir.join("12").exists());
    t.0.clear();
    assert!(!dir.exists());
}

#[test]
fn nobody_speaks_for_another_origin() {
    let mut t = Test::new();
    t.reg(1, "https://a.example/");
    t.reg(11, "https://b.example/");
    t.0.arrive(PAGE, url("https://a.example/page"), Kind::Page, 0, false);
    t.0.arrive((2, 1), url("https://b.example/page"), Kind::Page, 0, false);
    let theirs = t.0.clients[&(2, 1)].uid.clone();
    // What a page wants with the registration of another, or as one that is not there.
    assert_eq!(t.ask(PAGE, obj! { "do": "update", "reg": 11usize }), Err("InvalidStateError".into()));
    assert_eq!(t.ask(PAGE, obj! { "do": "unregister", "reg": 11usize }), Ok(Json::Bool(false)));
    assert_eq!(t.ask(PAGE, obj! { "do": "preload", "reg": 11usize, "on": true }), Err("InvalidStateError".into()));
    assert_eq!(t.ask(PAGE, obj! { "do": "get", "url": "https://b.example/" }), Err("SecurityError".into()));
    assert_eq!(t.ask(PAGE, obj! { "do": "notes", "reg": 11usize }), Ok(Json::Arr(vec![])));
    for (u, s, e) in [("https://b.example/sw.js", "https://a.example/", "SecurityError"), ("https://a.example/sw.js", "https://b.example/", "SecurityError"), ("data:text/javascript,1", "https://a.example/", "TypeError"), ("https://a.example/a%2fsw.js", "https://a.example/", "TypeError")] {
        assert_eq!(t.ask(PAGE, obj! { "do": "register", "url": u, "scope": s }), Err(e.into()), "{u} {s}");
    }
    let l = t.ask(PAGE, obj! { "do": "all" }).unwrap();
    assert_eq!(l.as_arr().iter().map(|r| r.n("reg")).collect::<Vec<_>>(), [1.]);
    assert_eq!(t.ask((1, 9), obj! { "do": "all" }), Err("InvalidStateError".into()), "nobody has this number");
    // Nor does its worker.
    let w = t.run(2, 1);
    let l = t.ask(w, obj! { "do": "clients", "all": true, "type": "all" }).unwrap();
    assert_eq!(l.as_arr().iter().map(|c| c.s("url")).collect::<Vec<_>>(), ["https://a.example/page"]);
    assert_eq!(t.ask(w, obj! { "do": "client", "id": theirs.as_str() }), Ok(Json::Null));
    assert_eq!(t.ask(w, obj! { "do": "go", "id": theirs.as_str(), "url": "https://a.example/" }), Err("TypeError".into()));
    t.news((2, 1));
    t.0.asked(w, obj! { "do": "tell", "to": theirs.as_str() }, vec![1], vec![]);
    t.0.asked(w, obj! { "do": "post", "to": 12usize }, vec![1], vec![]);
    t.0.asked(PAGE, obj! { "do": "post", "to": 12usize }, vec![1], vec![]);
    assert!(t.news((2, 1)).is_empty() && t.0.events.is_empty());
    // Another process that knows the number of the worker is not that one.
    t.0.asked((2, w.1), obj! { "do": "skip" }, vec![], vec![]);
    assert!(!t.0.vers[&2].skip);
}

#[test]
fn documents_have_a_worker() {
    let mut t = Test::new();
    t.reg(1, "https://a.example/in/");
    let held = |t: &Test, who| t.0.clients.get(&who).map(|c| c.held);
    t.0.arrive(PAGE, url("https://a.example/in/x"), Kind::Page, 0, false);
    t.0.arrive((1, 2), url("https://a.example/out"), Kind::Page, 0, false);
    t.0.arrive((1, 3), url("https://a.example/in/x"), Kind::Page, 0, true);
    assert_eq!([PAGE, (1, 2), (1, 3), (1, 4)].map(|w| held(&t, w)), [Some(Some(1)), Some(None), Some(None), None]);
    // What has no address of its own belongs to whoever has made it, in the same process.
    t.0.arrive((1, 4), url("about:srcdoc"), Kind::Frame, 1, false);
    t.0.arrive((2, 4), url("about:srcdoc"), Kind::Frame, 1, false);
    t.0.arrive((1, 5), url("http://a.example/in/"), Kind::Page, 0, false);
    assert_eq!([(1, 4), (2, 4), (1, 5)].map(|w| held(&t, w)), [Some(Some(1)), None, None]);
    // The worker takes the others when it says so, and is kept as long as somebody has it.
    let w = t.run(2, 1);
    assert_eq!(t.ask(w, obj! { "do": "claim" }), Ok(Json::Null));
    assert_eq!(held(&t, (1, 3)), Some(Some(1)));
    t.0.regs.get_mut(&1).unwrap().gone = true;
    [PAGE, (1, 3)].into_iter().for_each(|w| t.0.lose(w));
    assert!(t.0.regs.contains_key(&1));
    t.0.lose((1, 4));
    assert!(t.0.regs.is_empty() && t.0.vers.is_empty() && t.0.runs.is_empty());
}

#[test]
fn an_answer_fits_the_request() {
    let ask = |mode: &str, redirect: &str, new, sort, redirected| {
        let (tx, rx) = channel();
        let by = By { mode: mode.into(), redirect: redirect.into(), new, ..By::default() };
        let mut a = Ask { back: Some(Box::new(move |g| drop(tx.send(g)))), pieces: None, head: None, body: vec![], url: url("https://a.example/asked"), guard: None, new, by };
        let mut r = Response { redirected, ..answer("") };
        r.times.sw = sort;
        a.head(Reply::With(r)).or_else(|| a.part(b"body".to_vec(), true)).unwrap()();
        match rx.recv().unwrap() {
            Got::With(r) => Some((r.url.to_string(), r.body.len())),
            _ => None,
        }
    };
    let own = Some(("https://a.example/sw.js".to_string(), 4));
    assert_eq!([ask("cors", "follow", false, 1, false), ask("no-cors", "follow", false, OPAQUE, false), ask("cors", "manual", false, 5, false)], [(); 3].map(|_| own.clone()));
    // A document has the address that was asked for.
    assert_eq!(ask("navigate", "manual", true, 2, false), Some(("https://a.example/asked".into(), 4)));
    assert_eq!([ask("cors", "follow", false, OPAQUE, false), ask("navigate", "manual", true, OPAQUE, false), ask("same-origin", "follow", false, 3, false), ask("cors", "follow", false, 5, false), ask("navigate", "manual", true, 2, true)], [(); 5].map(|_| None));
}

#[test]
fn channels_go_from_process_to_process() {
    let mut t = Test::new();
    let key = |t: &Test, p: usize| t.1[p].try_iter().find_map(|m| if let Tell::PortNew { key, .. } | Tell::PortFar { key, .. } = m.0 { Some(key) } else { None });
    let said = |t: &Test, p: usize| t.1[p].try_iter().find_map(|m| if let Tell::Port(key) = m.0 { Some((key, m.1.unwrap()[0])) } else { None });
    t.0.hand(1, 2, vec![0.5]);
    let a = key(&t, 0).unwrap();
    assert_eq!(key(&t, 1), Some(a));
    t.0.port(1, a, vec![], vec![7]);
    assert_eq!(said(&t, 1), Some((a, 7)));
    // Nobody else gets in there by the number, and both ends are told of the end once.
    t.0.port(3, a, vec![], vec![8]);
    t.0.ways.join(2, a, a);
    t.0.hand(1, 2, vec![0.6]);
    let b = key(&t, 0).unwrap();
    assert_ne!(a, b);
    key(&t, 1);
    // The process 2 has both ends of what goes through it, and leaves: the two in the process 1 have each other.
    t.0.ways.join(2, a, b);
    t.0.port(1, a, vec![], vec![9]);
    assert_eq!((said(&t, 0), said(&t, 1)), (Some((b, 9)), None));
    t.0.ways.leave(2);
    t.0.port_end(1, a);
    assert!(t.1[0].try_iter().any(|m| matches!(m.0, Tell::PortEnd(k) if k == b)));
    t.0.port(1, b, vec![], vec![1]);
    assert_eq!(said(&t, 0), None);
    // A process alone does not need any.
    t.0.hand(1, 1, vec![0.7]);
    assert_eq!(key(&t, 0), None);
}

#[test]
fn windows_need_a_click() {
    use crate::shell::notice::Deed;
    let mut t = Test::new();
    let (tx, wants) = channel();
    t.0.shell = Some(Box::new(move |w| drop(tx.send(w))));
    t.reg(1, "https://a.example/");
    let w = t.run(2, 1);
    t.0.arrive(PAGE, url("https://a.example/page"), Kind::Page, 0, false);
    let me = t.0.clients[&PAGE].uid.clone();
    let (focus, open) = (obj! { "do": "focus", "id": me.as_str() }, |u: &str| obj! { "do": "open", "url": u });
    let no = Err("InvalidAccessError".to_string());
    assert_eq!([t.ask(w, focus.clone()), t.ask(w, open("https://b.example/"))], [no.clone(), no.clone()]);
    // Nobody has allowed this origin to show any, so there is nothing to click on.
    t.0.note(w, obj! { "ask": 7usize, "reg": 1usize, "what": obj! { "title": "x" } }, vec![], vec![]);
    assert_eq!(t.news(w).last().unwrap().s("name"), "TypeError");
    t.0.clicks.insert(1, Instant::now());
    let c = t.ask(w, focus.clone()).unwrap();
    assert!(c.b("focused") && c.s("id") == me);
    assert_eq!(t.ask(w, focus.clone()), no, "once for each click");
    assert_eq!(t.0.fronts.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["https://a.example"]);
    // Another site says nothing of itself.
    t.0.clicks.insert(1, Instant::now());
    assert_eq!(t.ask(w, open("https://b.example/")), Ok(Json::Null));
    assert!(matches!(wants.try_recv(), Ok(shown::Want::Tab(u, by)) if u.host == "b.example" && by.host == "a.example"));
    assert_eq!(t.ask(w, open("file:///x")), Err("TypeError".into()));
    // For its own page the worker waits: the next new tab, which then has to be there.
    t.0.clicks.insert(1, Instant::now());
    assert_eq!(t.ask(w, open("https://a.example/new")), Err("".into()));
    t.0.comes((1, 5), 1);
    t.0.comes((1, 6), 0);
    t.0.arrive((1, 6), url("https://a.example/new"), Kind::Page, 0, false);
    assert_eq!(t.news(w).last().unwrap().get("ok").unwrap().s("url"), "https://a.example/new");
    // Going elsewhere needs no click, but only pages that it controls go. Nothing comes of the second one.
    for (new, there) in [(8, true), (9, false)] {
        let from = if there { PAGE } else { (1, 8) };
        let id = t.0.clients[&from].uid.clone();
        assert_eq!(t.ask(w, obj! { "do": "go", "id": id.as_str(), "url": "https://a.example/next" }), Err("".into()));
        t.0.comes((1, new), from.1);
        t.0.has_gone(from);
        if there { t.0.arrive((1, new), url("https://a.example/next"), Kind::Page, 0, false) } else { t.0.has_gone((1, new)) }
        let l = t.news(w);
        assert_eq!(l.last().unwrap().get("ok").map(|c| c.s("url").to_string()), there.then(|| "https://a.example/next".into()));
    }
    // A notice that is gone does nothing.
    t.0.noticed(3, Deed::Clicked);
    assert!(t.0.events.is_empty() && t.0.clicks.is_empty());
}
