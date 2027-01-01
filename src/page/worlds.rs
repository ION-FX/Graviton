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
use crate::dom::{Data, Dom, NodeId};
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
    /// What the user has caused just now. A page could claim that of other events.
    real: RefCell<Option<Real>>,
    /// Shadow trees that only those know who have made them.
    closed: RefCell<HashSet<NodeId>>,
}

/// Entry points that only the page's own world has a use for: what they are about is only known there.
const MAIN: [&str; 16] = ["handlers", "handlersIn", "upgrade", "named", "unfold", "closeDialog", "popBy", "popOut", "popEsc", "mediaDo", "mediaLoad", "mediaEvent", "fullDone", "fullLost", "popstate", "hashchange"];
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
    /// The numbers of nodes are used again, so this is said of every new tree.
    pub fn close(&self, n: NodeId, yes: bool) {
        let mut l = self.closed.borrow_mut();
        if yes { l.insert(n) } else { l.remove(&n) };
    }
    pub fn closed(&self, n: NodeId) -> bool {
        self.closed.borrow().contains(&n)
    }
    /// Whether a node is in a closed tree, and `from` is not. Nobody tells `from` about it then.
    pub fn hides(&self, d: &Dom, n: NodeId, from: NodeId) -> bool {
        let l = self.closed.borrow();
        let up = |n: NodeId| match d.n(d.root_of(n, false)).data {
            Data::Shadow { host } => Some((d.root_of(n, false), host)),
            _ => None,
        };
        let within = |tree: NodeId| std::iter::successors((from != 0).then(|| up(from)).flatten(), |u| up(u.1)).any(|u| u.0 == tree);
        !l.is_empty() && std::iter::successors(up(n), |u| up(u.1)).any(|u| l.contains(&u.0) && !within(u.0))
    }

    /// Notes what the user does while the scripts hear of it, or that it is none of the user's doing.
    pub fn while_real<R>(&self, real: impl FnOnce() -> Option<Real>, f: impl FnOnce() -> R) -> R {
        if !self.any() {
            return f();
        }
        let was = self.real.replace(real());
        let r = f();
        *self.real.borrow_mut() = was;
        r
    }
    /// An event goes to another world, and claims to come from the user. `l`: see `open` in `dom.js`.
    fn vouch<'js>(&self, there: &Ctx<'js>, l: &mut [Value<'js>]) -> rquickjs::Result<()> {
        let (no, id, ty) = (l[0].as_number().unwrap_or(0.) as u32, l[1].as_number().unwrap_or(-1.) as i64, js::S::from_js(there, l[3].clone())?.0);
        if l[4].as_bool() != Some(true) || !by_user(&ty) {
            return Ok(());
        }
        let mut real = self.real.borrow_mut();
        let Some(r) = real.as_mut().filter(|r| r.types.contains(&ty) && r.id.is_none_or(|i| i == id) && (r.class.is_empty() || r.event.is_none_or(|e| e == no))) else {
            l[4] = Value::new_bool(there.clone(), false);
            return Ok(());
        };
        if r.class.is_empty() {
            return Ok(());
        }
        // One event, and it says what the browser has said and not what the page has made of that.
        r.event = Some(no);
        let (o, had) = (Object::new(there.clone())?, l[12].as_object().cloned());
        for (k, v) in &r.says {
            let k = format!("${k}");
            match v {
                Plain::Nothing => o.set(k, Value::new_null(there.clone()))?,
                Plain::Bool(b) => o.set(k, *b)?,
                Plain::Number(n) => o.set(k, *n)?,
                Plain::Text(t) => o.set(k, t.as_str())?,
                // As `toFar` writes it.
                Plain::Node(0) => o.set(k, Value::new_null(there.clone()))?,
                Plain::Node(n) => o.set(k, vec![1, *n])?,
            }
        }
        // What is dragged is only known in the page.
        if let Some(t) = had.map(|h| h.get::<_, Value>("$dataTransfer")).transpose()?.filter(|t| !t.is_undefined()) {
            o.set("$dataTransfer", t)?;
        }
        (l[2], l[12]) = (rquickjs::String::from_str(there.clone(), &r.class)?.into_value(), o.into_value());
        Ok(())
    }

    /// A call from one world to another. Objects arrive as copies.
    pub fn far<'js>(&self, h: &Host, cx: &Ctx<'js>, to: u32, name: &str, l: Vec<Value<'js>>) -> Value<'js> {
        self.pass(h, cx, to, name, l).unwrap_or_else(|_| {
            // When the memory is full or the calls are too deep, the error can be one of the other world. With an object of
            // it one has all of it, so that error stays here.
            drop(cx.catch());
            Value::new_undefined(cx.clone())
        })
    }
    fn pass<'js>(&self, h: &Host, cx: &Ctx<'js>, to: u32, name: &str, l: Vec<Value<'js>>) -> rquickjs::Result<Value<'js>> {
        let nothing = Value::new_undefined(cx.clone());
        let me = number(cx);
        let may = to != me && (TO_ALL.contains(&name) || if to == 0 { TO_MAIN.contains(&name) } else { me == 0 && TO_OTHERS.contains(&name) });
        if !may || to != 0 && self.get(to).is_none() {
            return Ok(nothing);
        }
        let there = self.at(cx, to);
        let mut l = l.into_iter().map(|v| carry(v, &there)).collect::<rquickjs::Result<Vec<_>>>()?;
        if name == "open" && l.len() > 12 {
            self.vouch(&there, &mut l)?;
        }
        // Whoever wants a change is told as well, as other rules go for an extension than for the page.
        match call::<_, Value>(&there, h, name, (l, me)) {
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

/// Something that the user does, for the worlds of extensions: which events come from that.
pub struct Real {
    /// The node, or `None` if only the page's script knows.
    id: Option<i64>,
    types: Vec<String>,
    /// Of the event, if there is exactly one, and what is in it.
    class: String,
    says: Vec<(String, Plain)>,
    /// The number of that event, once it has been sent.
    event: Option<u32>,
}
enum Plain {
    Nothing,
    Bool(bool),
    Number(f64),
    Text(String),
    Node(u32),
}
impl Real {
    pub fn event(id: i64, class: &str, ty: &str, props: Option<&Object>) -> Option<Real> {
        if !by_user(ty) {
            return None;
        }
        // The object is new, so nobody has changed it.
        let says = props.into_iter().flat_map(|o| o.props::<String, Value>()).filter_map(|p| {
            let (k, v) = p.ok()?;
            let v = match (v.as_bool(), v.as_number(), v.as_string()) {
                (_, Some(n), _) if k == "relatedTarget" => Plain::Node(n as u32),
                (Some(b), ..) => Plain::Bool(b),
                (_, Some(n), _) => Plain::Number(n),
                (.., Some(t)) => Plain::Text(t.to_string().ok()?),
                _ if v.is_null() => Plain::Nothing,
                _ => return None,
            };
            Some((k, v))
        }).collect();
        Some(Real { id: Some(id), types: vec![ty.into()], class: class.into(), says, event: None })
    }
    /// The page's script sends these events, as long as it is called for that.
    pub fn some(id: Option<i64>, types: &[&str]) -> Option<Real> {
        Some(Real { id, types: types.iter().map(|t| t.to_string()).collect(), class: String::new(), says: vec![], event: None })
    }
}
/// Whether an event of this type says that somebody sits in front of the page. For all others it does not matter who
/// sends them.
fn by_user(ty: &str) -> bool {
    ["click", "dblclick", "auxclick", "contextmenu", "wheel", "drop", "input", "beforeinput", "change", "submit", "paste", "copy", "cut"].contains(&ty)
        || ["mouse", "pointer", "key", "touch", "drag", "composition"].iter().any(|p| ty.starts_with(p)) && !ty.starts_with("pointerlock")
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
    use crate::page::{doc::{env_for, Doc}, ports, Out};
    use std::sync::{Arc, Mutex};

    /// A page with its script, and what it has said to the console. Tests run it on a thread with enough stack.
    pub fn page(html: &'static str, f: impl FnOnce(&Js, &dyn Fn() -> Vec<String>) + Send + 'static) {
        page_at("https://shop.example/a/b.html", html, f);
    }
    fn page_at(url: &'static str, html: &'static str, f: impl FnOnce(&Js, &dyn Fn() -> Vec<String>) + Send + 'static) {
        let run = move || {
            let said: Arc<Mutex<Vec<String>>> = Default::default();
            let (s, url) = (said.clone(), crate::net::url::Url::parse(url).unwrap());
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
    /// Runs something, and then what has been sent to the document because of it.
    fn delivers(js: &Js, f: impl FnOnce()) {
        let (tx, rx) = std::sync::mpsc::channel();
        js.host.doc.borrow_mut().tx = tx;
        f();
        while let Ok(m) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
            js.cx.with(|cx| worker::arrived(&cx, &js.host, m));
        }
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
                ("a", "customElements === null && typeof indexedDB + typeof caches", "objectundefined"),
            ]);
        });
    }

    /// An extension may do what the policy of the page forbids the page. The page's own scripts may not, also not while
    /// they react to what the extension does.
    #[test]
    fn the_policy_of_the_page_is_not_for_extensions() {
        page("<meta http-equiv=content-security-policy content=\"script-src 'unsafe-inline'; style-src 'none'\"><body><div id=d></div><script>
            var log = [], watch = false; const code = String.prototype.charCodeAt, bytes = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]);
            const react = t => { const p = document.createElement('p'); p.setAttribute('style', 'width: 1px'); log.push(t + p.style.length); };
            String.prototype.charCodeAt = function (i) { if (watch) { watch = false; react('patched'); } return code.call(this, i); };
            customElements.define('x-a', class extends HTMLElement { static observedAttributes = ['class']; attributeChangedCallback() { react('attr'); } connectedCallback() { react('in'); } disconnectedCallback() { react('out'); } });
        </script>", |js, _| {
            let wasm = "try { typeof new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0])) } catch (e) { e.name }";
            all(js, &[
                ("", "d.setAttribute('style', 'height: 5px'); d.style.length + d.style.cssText", "0"),
                ("a", "var d = document.getElementById('d'); d.setAttribute('style', 'height: 5px'); d.style.length + d.style.cssText", "1height: 5px;"),
                ("a", "var x = document.createElement('x-a'); d.append(x); x.className = 'y'; x.removeAttribute('class'); x.remove(); d.append(x); d.textContent = ''", ""),
                ("", "log.splice(0) + ''", "in0,attr0,attr0,out0,in0,out0"),
                ("", "watch = true", "true"),
                ("a", "d.setAttribute('title', 'x')", ""),
                // What the page has put in the place of a function of the language is only for itself.
                ("", "log.splice(0) + ''", ""),
                ("", "'a'.charCodeAt(0) + log.splice(0).join()", "97patched0"),
                ("", wasm, "CompileError"),
                ("a", wasm, "object"),
                ("", "try { eval('1') } catch (e) { e.name }", "EvalError"),
            ]);
        });
        // A link in the page is of the page, whoever clicks on it.
        page("<meta http-equiv=content-security-policy content=\"script-src 'nonce-a'\"><body><a id=l href='javascript:void(self.ran = 1)'>x</a>", |js, _| {
            all(js, &[("a", "document.getElementById('l').click()", ""), ("", "typeof ran", "undefined")]);
        });
        page("<body><a id=l href='javascript:void(self.ran = 1)'>x</a>", |js, _| {
            all(js, &[("a", "document.getElementById('l').click()", ""), ("", "typeof ran", "number")]);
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
        // The same for what follows from a click.
        page("<body><form action='javascript:1'><button id=b>x</button></form>", |js, _| {
            all(js, &[("a", "var log = []; document.addEventListener('submit', e => log.push(e.isTrusted + ' ' + e.submitter.id)); 1", "1"), ("", "document.getElementById('b').click(); document.forms[0].requestSubmit(document.getElementById('b'))", "")]);
            let b = js.host.doc.borrow().d.by_id("b");
            js.cx.with(|cx| crate::page::input::click(&cx, &js.host, b, None));
            all(js, &[("a", "log + ''", "false b,false b,true b")]);
        });
    }

    /// Whatever a page changes in the functions that its world uses, it cannot add a key to those that somebody presses.
    #[test]
    fn a_page_cannot_make_up_events() {
        page("<body><input id=i>", |js, _| {
            let show = |k: &str| {
                js.cx.with(|cx| {
                    let o = Object::new(cx.clone()).unwrap();
                    o.set("key", k).unwrap();
                    o.set("ctrlKey", false).unwrap();
                    let i = js.host.doc.borrow().d.by_id("i") as i64;
                    js::fire(&cx, &js.host, i, "KeyboardEvent", "keydown", true, true, Some(o));
                });
            };
            all(js, &[("a", "var log = []; addEventListener('keydown', e => log.push(e.isTrusted + e.key + e.ctrlKey), true)", "")]);
            // Nothing of an event or a node shows the names that the engine has for its parts, not even to a proxy.
            all(js, &[
                ("", "var i = document.getElementById('i'), seen = []; Object.getOwnPropertySymbols(i).length + Object.getOwnPropertySymbols(new Event('x')).length", "0"),
                ("", "var spy = new Proxy(i, { get(t, k) { seen.push(k); return Reflect.get(t, k) }, has(t, k) { seen.push(k); return k in t }, getOwnPropertyDescriptor(t, k) { seen.push(k) } }); try { document.body.contains(spy); spy.addEventListener('x', () => { }); Node.prototype.contains.call(spy, i) } catch { } seen.filter(k => typeof k === 'symbol').length", "0"),
                ("", "Object.setPrototypeOf(i, new Proxy(HTMLInputElement.prototype, { get(t, k, r) { seen.push(k); return Reflect.get(t, k, r) } })); i.click(); i.onclick; i.childNodes; seen.filter(k => typeof k === 'symbol' && k.description !== 'Symbol.toPrimitive').length", "0"),
            ]);
            // It would get at the state of its own event while that is on its way, and say that it is real, if the
            // browser's scripts used what it has put in the place of `Object.keys`. They do not, so that there is no second event.
            eval(js, "", "var keys = Object.keys, busy = false; Object.keys = o => { if (o && 'trusted' in o) { o.trusted = true; o.$key = 'forged'; if (!busy) { busy = true; i.dispatchEvent(new KeyboardEvent('keydown', { key: 'other', bubbles: true })); busy = false } } return keys(o) }");
            all(js, &[("", "i.dispatchEvent(new KeyboardEvent('keydown', { key: 'mine', bubbles: true }))", "true"), ("a", "log.splice(0).filter(l => l.startsWith('true')).length", "0")]);
            show("k");
            all(js, &[("a", "log.filter(l => l.startsWith('true')) + ''", "truekfalse"), ("a", "log.length", "1"), ("", "busy = 0; Object.keys({ trusted: 1 }); busy", "false")]);
        });
    }

    /// Errors belong to the world in which they happen, also if that is because the page has left no memory.
    #[test]
    fn a_full_memory_leaks_nothing() {
        page("<body><p id=p></p>", |js, _| {
            all(js, &[
                ("a", "var n = 0; document.getElementById('p').addEventListener('hey', e => n++)", ""),
                // The way of an event is long, and takes more room as an object than on its way to the other world.
                ("", "var at = document.getElementById('p'), theirs = 0, ours = 0; for (let i = 0; i < 4000; i++) at = at.appendChild(document.createElement('b')); 1", "1"),
                // Scripts cannot catch such an error, but the page hears of it afterwards. Without memory for an error it is `null`.
                ("", "onerror = (m, f, l, c, e) => { e === null || e instanceof Error ? ours++ : theirs++ }; 1", "1"),
                ("", "var go = () => at.dispatchEvent(new Event('hey', { bubbles: true })), deep = n => { try { deep(n + 1) } catch (e) { if (!(e instanceof Error)) theirs++; } if (n % 7 === 0) go() }; 1", "1"),
            ]);
            for more in (0..200).map(|k| k << 12) {
                js.rt.run_gc();
                js.rt.set_memory_limit(js.rt.memory_usage().malloc_size as usize + more);
                js.cx.with(|cx| {
                    js.host.arm();
                    let r = cx.eval::<Value, _>("go()");
                    // SAFETY: `cx` holds the lock of the runtime.
                    unsafe { qjs::JS_SetMemoryLimit(qjs::JS_GetRuntime(cx.as_raw().as_ptr()), 0) };
                    if let Err(e) = r { js::failed(&cx, &js.host, e, "") }
                });
            }
            all(js, &[("", "theirs", "0"), ("", "ours > 0", "true"), ("a", "n > 0", "true")]);
            eval(js, "", "deep(0)");
            all(js, &[("", "theirs", "0")]);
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
                // Nor do events tell others what is in there.
                ("", "var way = []; document.addEventListener('hey', e => way.push(e.composedPath().map(n => n.nodeName || 'window') + ' ' + e.target.id)); 1", "1"),
                ("a", "var way = []; r.addEventListener('hey', e => way.push(e.composedPath().map(n => n.nodeName || 'window') + ' ' + e.target.nodeName)); r.firstChild.dispatchEvent(new Event('hey', { bubbles: true, composed: true })); way + ''", "B,#document-fragment,DIV,BODY,HTML,#document,window B"),
                ("", "way + ''", "DIV,BODY,HTML,#document,window h"),
            ]);
        });
    }

    /// What the page has written runs as the page, also if an extension clicks on it.
    #[test]
    fn scripts_of_the_page_stay_in_its_world() {
        const HTML: &str = "<body><a href='javascript:who += typeof mine + typeof who'>x</a><form action='javascript:who += typeof mine'></form>";
        let go = |js: &Js, w: &str| {
            eval(js, w, "document.querySelector('a').click(); document.querySelector('form').submit(); location.href = 'javascript:who += typeof mine'");
            js.cx.with(|cx| js.host.run_timers(&cx, crate::page::host::Due::All));
        };
        page(HTML, move |js, _| {
            all(js, &[("", "var who = ''", ""), ("a", "var mine = 1, who = 1", "")]);
            go(js, "a");
            all(js, &[("", "who", "undefinedstringundefinedundefined"), ("a", "who", "1")]);
        });
        // An extension's own pages have none at all: such an address can come from anywhere.
        page_at("chrome-extension://aaaaaaaaaaaaaaaabbbbbbbbbbbbbbbb/x.html", HTML, move |js, _| {
            eval(js, "", "var who = ''");
            go(js, "");
            all(js, &[("", "who + location.protocol", "chrome-extension:")]);
        });
    }

    #[test]
    fn everybody_gets_their_own_answers() {
        page("<body>", |js, _| {
            // One end of a channel, the other one has gone to another document.
            let port = "var got = [], c = new MessageChannel(); c.port1.onmessage = e => got.push(e.data)";
            // What gives it away has a name that no page can say.
            let leave = |cx: &Ctx| -> f64 {
                let port: Object = cx.eval("c.port2").unwrap();
                // SAFETY: all of it is of this context.
                let name = unsafe { Value::from_raw(cx.clone(), qjs::JS_InnerName(cx.as_raw().as_ptr(), rquickjs::String::from_str(cx.clone(), "leave").unwrap().as_raw())) };
                port.get::<_, rquickjs::Function>(name).unwrap().call((rquickjs::function::This(port.clone()),)).unwrap()
            };
            let cast = |n: &str| format!("var heard = [], b = new BroadcastChannel('news'); b.onmessage = e => heard.push(e.data + (e.data instanceof Object)); b.name + '{n}'");
            delivers(js, || {
                for w in ["a", "", "b"] {
                    eval(js, w, port);
                    let ticket = if w.is_empty() { js.cx.with(|cx| leave(&cx)) } else { world(js, w).unwrap().with(leave) };
                    js.cx.with(|cx| {
                        let id = ports::claim(&cx, &js.host, ticket);
                        ports::post(&js.host, id ^ 1, &cx.eval(format!("['for {w}', [], []]")).unwrap(), false).unwrap();
                    });
                    assert_eq!(eval(js, w, &cast(w)), format!("news{w}"));
                }
                all(js, &[("a", "b.postMessage('of a'); 1", "1"), ("", "b.postMessage('of the page'); 1", "1"), ("b", "b.close(); 1", "1"), ("a", "b.postMessage('later'); 1", "1")]);
            });
            for w in ["a", "", "b"] {
                assert_eq!(eval(js, w, "got.join()"), format!("for {w}"));
            }
            all(js, &[("a", "heard.join()", "of the pagefalse"), ("", "heard.join()", "of afalse,laterfalse"), ("b", "heard.join()", "")]);
        });
    }
    /// The numbers of the ends of a channel are easy to guess, so they are of no use to another world.
    #[test]
    fn ends_of_channels_belong_to_a_world() {
        page("<body>", |js, _| {
            eval(js, "a", "1");
            js.cx.with(|cx| {
                let (h, a) = (&js.host, js.host.worlds.at(&cx, js.host.worlds.list()[0].no));
                assert_eq!([number(&cx), number(&a)].map(|n| n == 0), [true, false]);
                let id = ports::pair(&cx, h);
                ports::close(&a, h, id);
                assert_eq!(ports::give(&a, h, id), 0.);
                let ticket = ports::give(&cx, h, id);
                assert_eq!([ports::claim(&a, h, ticket + 1.), ports::claim(&a, h, ticket), ports::claim(&cx, h, ticket)], [0, id, 0]);
                assert!(ports::give(&cx, h, id) == 0. && ports::give(&a, h, id) != 0.);
            });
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
