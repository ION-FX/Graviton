//! Worlds: the scripts of an extension see the same document as those of the page, but none of their
//! objects. Each world has a context of its own, with its own `Node`s and everything else, on top of the
//! same native document. What one of them does to the document, or sends through it as an event, the
//! others learn from here: as numbers, texts and copies, never as objects.
//!
//! The page has world 0. Its script keeps the books, so whatever changes the document is done there: it
//! knows which elements are custom, and who observes what.
use super::host::Host;
use super::js::{self, call, Js};
use super::{bind, worker};
use crate::dom::NodeId;
use rquickjs::{qjs, Context, Ctx, FromJs, Object, Persistent, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ptr::NonNull;
use std::rc::Rc;

/// The numbers that a world gives to what it waits for start here, times its own number.
pub const EACH: u32 = 1 << 24;
/// So many worlds fit into a number, and nobody has that many extensions.
const MOST: u32 = 60;

pub struct World {
    pub no: u32,
    /// The extension that it is for.
    pub ext: String,
    cx: NonNull<qjs::JSContext>,
    entry: RefCell<Option<Persistent<Object<'static>>>>,
    /// The types of events that somebody listens for in there.
    heard: RefCell<HashSet<String>>,
    /// The same as `Host::observed`.
    pub observed: RefCell<crate::util::HashMap<NodeId, u8>>,
    /// A bit each for children, attributes and texts, if somebody observes them.
    asks: Cell<u8>,
    /// Goes last.
    own: Context,
}

#[derive(Default)]
pub struct Worlds {
    l: RefCell<Vec<Rc<World>>>,
    main: Cell<Option<NonNull<qjs::JSContext>>>,
    /// What the page listens for. Only kept once there are others.
    heard: RefCell<HashSet<String>>,
    /// All `asks` together.
    asks: Cell<u8>,
    /// The event that the user has caused just now: the node and the type. A page could claim that of others.
    real: RefCell<Option<(i64, String)>>,
    /// Shadow trees that only those know who have made them.
    closed: RefCell<HashSet<NodeId>>,
}

/// Entry points that only the page's own world has a use for: what they are about is only known there.
const MAIN: [&str; 15] = ["handlers", "upgrade", "named", "unfold", "closeDialog", "popBy", "popOut", "popEsc", "mediaDo", "mediaLoad", "mediaEvent", "fullDone", "fullLost", "popstate", "hashchange"];
/// What a world may ask another one for: the page about the document, the others about events.
const TO_MAIN: [&str; 2] = ["change", "use"];
const TO_ALL: [&str; 5] = ["hears", "open", "step", "shut", "settled"];
const TO_OTHERS: [&str; 1] = ["changed"];

/// The number of the world that a context is.
pub fn number(cx: &Ctx) -> u32 {
    bind::home(cx.as_raw().as_ptr()).map_or(0, |h| h.world)
}

impl Worlds {
    pub fn any(&self) -> bool {
        !self.l.borrow().is_empty()
    }
    pub fn list(&self) -> Vec<Rc<World>> {
        self.l.borrow().clone()
    }
    fn get(&self, no: u32) -> Option<Rc<World>> {
        self.l.borrow().iter().find(|w| w.no == no).cloned()
    }
    pub fn of(&self, ext: &str) -> Option<Rc<World>> {
        self.l.borrow().iter().find(|w| w.ext == ext).cloned()
    }
    /// Whether another world than that of the page observes such changes.
    pub fn ask(&self, what: u32) -> bool {
        self.asks.get() & 1 << what != 0
    }
    pub fn set_main(&self, cx: &Ctx) {
        self.main.set(Some(cx.as_raw()));
    }
    /// The context with that number, or that of the page.
    pub fn at<'js>(&self, cx: &Ctx<'js>, no: u32) -> Ctx<'js> {
        let p = if no == 0 { None } else { self.get(no).map(|w| w.cx) };
        match p.or(self.main.get()).filter(|p| *p != cx.as_raw()) {
            // SAFETY: a context of the same runtime, which `cx` holds the lock of; it lives as long as the document.
            Some(p) => unsafe { Ctx::from_raw(p) },
            None => cx.clone(),
        }
    }
    /// The one that has given out a number.
    pub fn whose<'js>(&self, cx: &Ctx<'js>, id: u32) -> Ctx<'js> {
        if self.any() { self.at(cx, id / EACH) } else { cx.clone() }
    }
    /// The context to call an entry point in, and the object with all of them.
    pub fn entry<'js>(&self, h: &Host, cx: &Ctx<'js>, name: &str) -> Option<Object<'js>> {
        if !self.any() {
            return h.entry.borrow().clone()?.restore(cx).ok();
        }
        let no = if MAIN.contains(&name) { 0 } else { number(cx) };
        let to = self.at(cx, no);
        let e = match no {
            0 => h.entry.borrow().clone(),
            n => self.get(n).and_then(|w| w.entry.borrow().clone()),
        };
        e?.restore(&to).ok()
    }
    /// Runs something in every world, that of the page first.
    pub fn each<'js>(&self, cx: &Ctx<'js>, mut f: impl FnMut(&Ctx<'js>)) {
        f(cx);
        if self.any() {
            for w in self.list() {
                f(&self.at(cx, w.no));
            }
        }
    }

    pub fn listens(&self, cx: &Ctx, t: &str) {
        match number(cx) {
            0 if self.any() => drop(self.heard.borrow_mut().insert(t.into())),
            0 => {}
            n => drop(self.get(n).map(|w| w.heard.borrow_mut().insert(t.into()))),
        }
    }
    /// The other worlds where somebody listens for a type. Extensions come before the page.
    pub fn hearers(&self, cx: &Ctx, t: &str) -> Option<Vec<u32>> {
        let me = number(cx);
        let mut l: Vec<u32> = self.l.borrow().iter().filter(|w| w.no != me && w.heard.borrow().contains(t)).map(|w| w.no).collect();
        if me != 0 && self.heard.borrow().contains(t) {
            l.push(0);
        }
        (!l.is_empty()).then_some(l)
    }
    /// Somebody has begun or stopped to observe something in this world.
    pub fn observes<'js>(&self, h: &Host, cx: &Ctx<'js>, bits: u32) {
        let Some(w) = self.get(number(cx)) else { return };
        w.asks.set(bits as u8);
        let all = self.l.borrow().iter().fold(0, |a, w| a | w.asks.get());
        if self.asks.replace(all) != all {
            call::<_, ()>(&self.at(cx, 0), h, "farAsks", (all as u32,));
        }
    }
    /// Those that observe such changes.
    pub fn askers(&self, what: u32) -> Vec<u32> {
        self.l.borrow().iter().filter(|w| w.asks.get() & 1 << what != 0).map(|w| w.no).collect()
    }
    pub fn close(&self, n: NodeId) {
        self.closed.borrow_mut().insert(n);
    }
    pub fn closed(&self, n: NodeId) -> bool {
        self.closed.borrow().contains(&n)
    }

    /// Notes what the user does while the scripts hear of it.
    pub fn while_real<R>(&self, id: i64, ty: &str, f: impl FnOnce() -> R) -> R {
        if !self.any() {
            return f();
        }
        let was = self.real.replace(Some((id, ty.into())));
        let r = f();
        *self.real.borrow_mut() = was;
        r
    }
    /// Whether an event is what it claims to be. Only what comes from the user is of interest.
    fn honest(&self, id: i64, ty: &str) -> bool {
        let user = ["click", "dblclick", "auxclick", "contextmenu", "wheel", "drop"].contains(&ty) || ["mouse", "pointer", "key", "touch"].iter().any(|p| ty.starts_with(p));
        !user || self.real.borrow().as_ref().is_some_and(|r| r.0 == id && r.1 == ty)
    }

    /// A call from one world to another. Objects arrive as copies.
    pub fn far<'js>(&self, h: &Host, cx: &Ctx<'js>, to: u32, name: &str, l: Vec<Value<'js>>) -> rquickjs::Result<Value<'js>> {
        let nothing = Value::new_undefined(cx.clone());
        let me = number(cx);
        let may = to != me && (TO_ALL.contains(&name) || if to == 0 { TO_MAIN.contains(&name) } else { me == 0 && TO_OTHERS.contains(&name) });
        if !may || to != 0 && self.get(to).is_none() {
            return Ok(nothing);
        }
        let there = self.at(cx, to);
        let mut l = l.into_iter().map(|v| carry(v, &there)).collect::<rquickjs::Result<Vec<_>>>()?;
        if name == "open" && l.len() > 4 {
            // The number, the node, the class, the type, and whether it comes from the browser.
            let (id, ty) = (l[1].as_number().unwrap_or(-1.) as i64, js::S::from_js(&there, l[3].clone())?.0);
            if l[4].as_bool() == Some(true) && !self.honest(id, &ty) {
                l[4] = Value::new_bool(there.clone(), false);
            }
        }
        match call::<_, Value>(&there, h, name, (l,)) {
            Some(v) => carry(v, cx),
            None => Ok(nothing),
        }
    }

    /// Takes the worlds apart, before the runtime goes.
    pub fn clear(&self) {
        let l = std::mem::take(&mut *self.l.borrow_mut());
        for w in l {
            bind::leave(w.cx);
        }
        self.asks.set(0);
    }
}

/// A value for another context: what is no object can be had by everybody.
fn carry<'js>(v: Value<'js>, to: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
    if v.is_symbol() {
        return Ok(Value::new_undefined(to.clone()));
    }
    if v.is_object() {
        return worker::unpack(to, &worker::pack(&v)?);
    }
    // SAFETY: the value belongs to the runtime, and the new reference to the `Value`.
    Ok(unsafe { Value::from_raw(to.clone(), qjs::JS_DupValue(to.as_raw().as_ptr(), v.as_raw())) })
}

/// Runs what is waiting, up to the first error. What was thrown belongs to the world that it comes from:
/// nobody else may get hold of it.
pub fn drain<'js>(cx: &Ctx<'js>) -> Option<(Ctx<'js>, Value<'js>)> {
    loop {
        let mut at = std::ptr::null_mut();
        // SAFETY: `cx` holds the lock of the runtime.
        let r = unsafe { qjs::JS_ExecutePendingJob(qjs::JS_GetRuntime(cx.as_raw().as_ptr()), &mut at) };
        if r == 0 {
            return None;
        }
        if let Some(p) = NonNull::new(at).filter(|_| r < 0) {
            // SAFETY: the context of a job; whoever has made it is still there, since worlds only go with the document.
            let there = unsafe { Ctx::from_raw(p) };
            let v = there.catch();
            return Some((there, v));
        }
    }
}

/// The world of an extension in this document. It is made when it is first asked for.
pub fn world(js: &Js, ext: &str) -> Result<Rc<World>, String> {
    let h = &js.host;
    if let Some(w) = h.worlds.of(ext) {
        return Ok(w);
    }
    let no = h.worlds.l.borrow().iter().map(|w| w.no).max().unwrap_or(0) + 1;
    if no > MOST {
        return Err("Too many extensions want to be in this page".into());
    }
    if no == 1 {
        *h.worlds.heard.borrow_mut() = h.s.borrow().listens.clone();
    }
    let own = Context::full(&js.rt).map_err(|e| e.to_string())?;
    let w = Rc::new(World { no, ext: ext.into(), cx: own.as_raw(), entry: Default::default(), heard: Default::default(), observed: Default::default(), asks: Cell::new(0), own });
    h.worlds.l.borrow_mut().push(w.clone());
    match w.with(|cx| js::fill(cx, h, no)) {
        Ok(e) => *w.entry.borrow_mut() = Some(e),
        Err(e) => {
            bind::leave(w.cx);
            h.worlds.l.borrow_mut().pop();
            return Err(e);
        }
    }
    if no == 1 {
        js.cx.with(|cx| call::<_, ()>(&cx, h, "apart", ()));
    }
    Ok(w)
}
impl World {
    /// Runs something in this world.
    pub fn with<R>(&self, f: impl FnOnce(&Ctx) -> R) -> R {
        self.own.with(|cx| f(&cx))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::html::Parser;
    use crate::page::{doc::{env_for, Doc}, Out};
    use std::sync::{Arc, Mutex};

    /// A page with its script, and what it has said to the console. Tests run it on a thread with enough stack.
    pub fn page(html: &'static str, f: impl FnOnce(&Js, &dyn Fn() -> Vec<String>) + Send + 'static) {
        let run = move || {
            let said: Arc<Mutex<Vec<String>>> = Default::default();
            let (s, url) = (said.clone(), crate::net::url::Url::parse("https://shop.example/a/b.html").unwrap());
            let out = Arc::new(move |o| if let Out::Console(l, t) = o { s.lock().unwrap().push(format!("{l}: {t}")) });
            let d = Doc::new(url, env_for(800., 600., 1., false), std::sync::mpsc::channel().0, 1);
            let h = Host::new(d, Some(Parser::new(html.into())), out, Default::default(), false, true, (800., 600.), Default::default());
            let js = Js::new(Rc::new(h)).unwrap();
            js.cx.with(|cx| while js.host.progress(&cx) {});
            f(&js, &|| std::mem::take(&mut *said.lock().unwrap()));
        };
        let t = std::thread::Builder::new().stack_size(16 << 20).spawn(run).unwrap();
        if let Err(e) = t.join() {
            std::panic::resume_unwind(e);
        }
    }
    /// What an expression is in the world of an extension, or in that of the page if it has no name.
    pub fn eval(js: &Js, ext: &str, text: &str) -> String {
        let run = |cx: &Ctx| {
            js.host.arm();
            let r = js::eval_text(cx, text);
            js::checkpoint(cx, &js.host);
            r
        };
        if ext.is_empty() { js.cx.with(|cx| run(&cx)) } else { world(js, ext).unwrap().with(run) }
    }
    /// Pairs of a world with an expression and what comes out of it.
    #[track_caller]
    fn all(js: &Js, l: &[(&str, &str, &str)]) {
        for (w, t, want) in l {
            assert_eq!(eval(js, w, t), *want, "{w:?}: {t}");
        }
    }

    #[test]
    fn one_document_and_no_common_objects() {
        page("<body><p id=p class=x>one</p><script>var mine = 1; Node.prototype.extra = 2; document.title = 'T'; Array.prototype.map = () => 'gotcha'</script>", |js, _| {
            all(js, &[
                ("a", "typeof mine + typeof Node.prototype.extra + document.title", "undefinedundefinedT"),
                ("a", "[1].map(x => x + 1) + p1(); function p1() { return document.querySelector('p').textContent }", "2one"),
                ("a", "var theirs = document.getElementById('p'); theirs.extra = 5; globalThis.q = 1; theirs.className", "x"),
                ("", "typeof theirs + typeof q + document.getElementById('p').extra", "undefinedundefined2"),
                ("b", "typeof theirs + typeof q + document.getElementById('p').extra", "undefinedundefinedundefined"),
                // Both see what the other one does to the document.
                ("a", "theirs.textContent = 'two'; theirs.setAttribute('data-k', 'v'); theirs.style.color = 'red'; theirs.classList.add('y'); document.body.append('end', document.createElement('hr'))", ""),
                ("", "document.body.innerHTML.replace(/<script.*script>/, '')", "<p id=\"p\" class=\"x y\" data-k=\"v\" style=\"color: red;\">two</p>end<hr>"),
                ("", "document.getElementById('p').remove(); document.querySelectorAll('hr').length", "1"),
                ("a", "document.getElementById('p') + ' ' + theirs.isConnected + theirs.textContent", "null falsetwo"),
                ("a", "try { document.body.insertBefore(document.createElement('i'), theirs) } catch (e) { e instanceof DOMException && e.name }", "NotFoundError"),
                ("a", "try { theirs.append(theirs) } catch (e) { e.name }", "HierarchyRequestError"),
                ("a", "customElements === null && typeof indexedDB + typeof caches", "undefinedundefined"),
            ]);
        });
    }

    #[test]
    fn events_reach_all_worlds() {
        page("<body><p id=p><b id=b>x</b></p>", |js, _| {
            let hear = "var log = []; for (const [n, t] of [['w', window], ['d', document], ['p', document.getElementById('p')], ['b', document.getElementById('b')]]) for (const c of [true, false]) t.addEventListener('hey', e => log.push(n + e.eventPhase + (e.target && e.target.id) + (e.currentTarget === t) + (e.detail && e.detail.k)), c)";
            all(js, &[("a", hear, ""), ("", hear, "")]);
            let want = "w1btrue7,d1btrue7,p1btrue7,b2btrue7,b2btrue7,p3btrue7,d3btrue7,w3btrue7";
            let send = "document.getElementById('b').dispatchEvent(new CustomEvent('hey', { bubbles: true, cancelable: true, detail: { k: 7 } }))";
            for (from, to) in [("", "a"), ("a", "")] {
                all(js, &[(from, send, "true"), (from, "log.splice(0) + ''", want), (to, "log.splice(0) + ''", want)]);
            }
            all(js, &[
                // Whoever comes first can keep it from the other one, and prevent what would follow.
                ("a", "document.getElementById('p').addEventListener('hey', e => { e.preventDefault(); e.stopPropagation() }, true)", ""),
                ("", send, "false"),
                ("", "log.splice(0) + ''", "w1btrue7,d1btrue7,p1btrue7"),
                ("a", "log.splice(0) + ''", "w1btrue7,d1btrue7,p1btrue7"),
                // Objects do not come along, only what is in them; what cannot be copied is missing.
                ("a", "window.addEventListener('two', e => { e.detail.k = 1; log.push(e.detail.f === undefined && Object.getPrototypeOf(e.detail) === Object.prototype) })", ""),
                ("", "var o = { k: 0 }; dispatchEvent(new CustomEvent('two', { detail: o })); o.k", "0"),
                ("a", "log.pop()", "true"),
                ("", "dispatchEvent(new CustomEvent('two', { detail: () => 1 }))", "true"),
                // A message to the window arrives in every world.
                ("a", "onmessage = e => log.push('got ' + e.data.x + e.origin + (e.source === window))", "e => log.push('got ' + e.data.x + e.origin + (e.source === window))"),
            ]);
        });
    }

    /// A page can send events, but it cannot make extensions believe that the user has done something.
    #[test]
    fn only_the_user_clicks() {
        page("<body><button id=b>x</button>", |js, _| {
            all(js, &[("a", "var log = []; document.getElementById('b').onclick = e => log.push(e.isTrusted + e.constructor.name)", "e => log.push(e.isTrusted + e.constructor.name)"), ("", "document.getElementById('b').click()", ""), ("a", "log.pop()", "falsePointerEvent")]);
            js.cx.with(|cx| {
                let (h, b) = (&js.host, js.host.doc.borrow().d.by_id("b"));
                js::fire(&cx, h, b as i64, "PointerEvent", "click", true, true, None);
                // What the entry points of the page's world can be made to say does not count.
                call::<_, bool>(&cx, h, "event", (b as i64, "PointerEvent", "click", true, true, None::<Object>));
            });
            all(js, &[("a", "log + ''", "truePointerEvent,falsePointerEvent")]);
        });
    }

    #[test]
    fn changes_are_observed_across_worlds() {
        page("<body><p id=p>one</p>", |js, _| {
            let see = "var log = []; var o = new MutationObserver(l => { for (const r of l) log.push(r.type + '+' + [...r.addedNodes].map(n => n.nodeName) + '-' + [...r.removedNodes].map(n => n.nodeName) + (r.attributeName || '') + (r.oldValue || '')) }); o.observe(document.body, { childList: true, subtree: true, attributes: true, attributeOldValue: true, characterData: true, characterDataOldValue: true })";
            all(js, &[("a", see, ""), ("", see, "")]);
            let act = "{ const p = document.getElementById('p'); p.title = 't'; p.append(document.createElement('i')); p.firstChild.data = 'two'; p.lastChild.remove(); p.removeAttribute('title'); p.firstChild.data = 'one' }";
            let want = "attributes+-title,childList+I-,characterData+-one,childList+-I,attributes+-titlet,characterData+-two";
            for from in ["", "a"] {
                eval(js, from, act);
                all(js, &[("a", "log.splice(0) + ''", want), ("", "log.splice(0) + ''", want)]);
            }
            all(js, &[("a", "o.disconnect()", "")]);
            eval(js, "", act);
            all(js, &[("a", "log + ''", ""), ("", "log.splice(0) + ''", want)]);
        });
    }

    /// Ways in which one world could get hold of an object of another one.
    #[test]
    fn nothing_leaks() {
        page("<body><p id=p></p>", |js, said| {
            all(js, &[
                ("", "var got = []; Error.prepareStackTrace = (e, l) => { for (const c of l) { const f = c.getFunction(); f && got.push(f) } return l.length }; document.getElementById('p').addEventListener('hey', () => { new Error().stack; got.push(Error().stack) }); addEventListener('error', e => got.push(e.error)); addEventListener('unhandledrejection', e => got.push(e.reason))", ""),
                ("a", "var secret = { theirs: 1 }; function sender() { document.getElementById('p').dispatchEvent(new Event('hey')) } sender(); [1].forEach(sender)", ""),
                ("a", "queueMicrotask(() => { throw secret }); Promise.reject(secret); setTimeout(() => { throw secret }, 0); 1", "1"),
                ("", "got.filter(f => typeof f === 'object' || typeof f === 'function' && !(f instanceof Function)).length", "0"),
                ("", "got.filter(f => typeof f === 'function').every(f => f.constructor('return this')() === window) && got.length > 0", "true"),
                ("", "Error.prepareStackTrace = undefined; var text = ''; document.getElementById('p').addEventListener('hey', () => text = Error('x').stack)", ""),
                ("a", "sender()", ""),
                ("", "text.includes('sender')", "false"),
            ]);
            let l = said();
            assert!(l.iter().filter(|t| t.contains("Uncaught")).count() >= 2, "{l:?}");
        });
    }

    #[test]
    fn trees_that_only_an_extension_holds() {
        page("<body><p id=p></p>", |js, _| {
            all(js, &[
                ("a", "var held = document.createElement('div'); held.innerHTML = '<i>kept</i>'; var at = held.firstChild; held = null; document.createElement('section').innerHTML = '<u></u>'.repeat(50)", "<u></u>".repeat(50).as_str()),
                ("", "var mine = document.createElement('div'); mine.innerHTML = '<i>also</i>'; mine = mine.firstChild; 1", "1"),
            ]);
            let count = || js.host.doc.borrow().d.nodes.iter().filter(|n| matches!(n.data, crate::dom::Data::Element(_))).count();
            let was = count();
            js.cx.with(|cx| {
                for _ in 0..3 {
                    js.host.sweep(&cx);
                }
            });
            assert!(count() + 50 <= was, "{} of {was}", count());
            all(js, &[("a", "at.textContent + at.parentNode.nodeName", "keptDIV"), ("", "mine.textContent + mine.parentNode.nodeName", "alsoDIV")]);
        });
    }

    #[test]
    fn what_only_the_page_knows() {
        page("<body><video id=v></video><dialog id=d>x</dialog><div id=o popover>y</div><div id=h></div><script>HTMLMediaElement.prototype.play = 5</script>", |js, _| {
            all(js, &[
                ("a", "var v = document.getElementById('v'), d = document.getElementById('d'); v.paused + ' ' + v.volume + ' ' + v.duration + ' ' + v.buffered.length + v.error", "true 1 NaN 0null"),
                ("a", "v.volume = 0.5; v.playbackRate = 2; 1", "1"),
                ("", "document.getElementById('v').volume + ' ' + document.getElementById('v').playbackRate", "0.5 2"),
                ("a", "try { v.volume = 3 } catch (e) { e.name }", "IndexSizeError"),
                ("a", "d.showModal(); d.open", "true"),
                ("", "var e = document.getElementById('d'); e.close('done'); e.open + e.returnValue", "falsedone"),
                ("a", "d.returnValue + d.open", "donefalse"),
                ("a", "document.getElementById('o').showPopover(); document.getElementById('o').matches(':popover-open')", "true"),
                // Closed trees belong to those who have made them.
                ("a", "var r = document.getElementById('h').attachShadow({ mode: 'closed' }); r.innerHTML = '<b>in</b>'; r.mode + document.getElementById('h').shadowRoot", "closednull"),
                ("", "document.getElementById('h').shadowRoot", ""),
            ]);
        });
    }

    #[test]
    fn everybody_has_timers_of_their_own() {
        page("<body>", |js, _| {
            all(js, &[("a", "var n = 0; setTimeout(() => n++, 0); 1", "1"), ("b", "var n = 0; setTimeout(() => n += 10, 0); 1", "1"), ("", "var n = 0; setTimeout(() => n += 100, 0); 1", "1")]);
            std::thread::sleep(std::time::Duration::from_millis(5));
            js.cx.with(|cx| js.host.run_timers(&cx, crate::page::host::Due::All));
            all(js, &[("a", "n", "1"), ("b", "n", "10"), ("", "n", "100")]);
        });
    }
}
