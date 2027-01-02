//! The JavaScript runtime of a document: engine setup, module loading and the native
//! primitives (`N` in `js/dom.js`) that the DOM classes are built on.
use super::ask::Kind as Asked;
use super::bind::{self, T};
use super::moves::{self, Much};
use super::nodes::{self, Web};
use super::{caret, wasm};
use super::canvas2d::{self, Ctx2d, Line, Params, Source};
use super::doc::{split_rules, Doc};
use super::ext::{CHROME, CHROME_JS};
use super::host::{Host, Nav};
use super::compile::{self, Scripts};
use super::decls;
use super::{fetch, files, input, ports, rules, storage, windows, worker, worlds, Msg, Out};
use crate::css::media;
use crate::css::computed;
use crate::css::parse::{parse_decl, parse_decls, parse_sheet_at, plain_name, supports, to_css, tokenize, trim, valid_rules, Decl, Rule, Tok};
use crate::css::select::{self, parse_selectors, Pseudo, Sels};
use crate::css::style::*;
use crate::css::values::{color, Cx, Easing, Rgba};
use crate::dom::*;
use crate::gfx::*;
use crate::html::Parser;
use crate::layout::Kind as BoxKind;
use crate::net::csp::{Dir, Trust};
use crate::svg::smil::Ask;
use crate::net::url::Url;
use rquickjs::convert::List;
use rquickjs::function::{IntoArgs, Rest};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{qjs, ArrayBuffer, CatchResultExt, CaughtError, Context, Ctx, Error, FromJs, Function, IntoJs, Module, Object, Persistent, Runtime, Value};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::Instant;

const DOM_JS: &str = include_str!("js/dom.js");
const CANVAS_JS: &str = include_str!("js/canvas.js");
const WEBGL_JS: &str = include_str!("js/webgl.js");
const MEDIA_JS: &str = include_str!("js/media.js");
const EDIT_JS: &str = include_str!("js/edit.js");
const WASM_JS: &str = include_str!("js/wasm.js");
const XPATH_JS: &str = include_str!("js/xpath.js");
const CRYPTO_JS: &str = include_str!("js/crypto.js");
const IDB_JS: &str = include_str!("js/idb.js");
const FILES_JS: &str = include_str!("js/files.js");
const WINDOWS_JS: &str = include_str!("js/windows.js");
const GEOMETRY_JS: &str = include_str!("js/geometry.js");
const SVG_JS: &str = include_str!("js/svg.js");
const SHAPE_JS: &str = include_str!("js/shape.js");
const MOVES_JS: &str = include_str!("js/moves.js");
const TRUSTED_JS: &str = include_str!("js/trusted.js");
const OPFS_JS: &str = include_str!("js/opfs.js");
const CACHE_JS: &str = include_str!("js/cache.js");
const NOTICE_JS: &str = include_str!("js/notice.js");
const SPEECH_JS: &str = include_str!("js/speech.js");
const RTC_JS: &str = include_str!("js/rtc.js");
const STREAM_JS: &str = include_str!("js/stream.js");
const PASSKEY_JS: &str = include_str!("js/passkey.js");
const SERVE_JS: &str = include_str!("js/sw.js");
const SHARED_JS: &str = include_str!("js/shared.js");
const SCRIPTLETS_JS: &str = include_str!("js/scriptlets.js");
const HIDE_JS: &str = include_str!("js/hide.js");
static INTL: Own = OnceLock::new();
static DOM: Own = OnceLock::new();
static SCRIPTLETS: Own = OnceLock::new();
static HIDE: Own = OnceLock::new();
type Own = OnceLock<Option<crate::net::cache::Code>>;
/// The parts of the browser's own script, where `dom.js` has lines with their names.
const PARTS: [(&str, &str); 24] = [
    ("__SERVE__", SERVE_JS),
    ("__CACHE__", CACHE_JS),
    ("__PASSKEY__", PASSKEY_JS),
    ("__SPEECH__", SPEECH_JS),
    ("__RTC__", RTC_JS),
    ("__STREAM__", STREAM_JS),
    ("__NOTICE__", NOTICE_JS),
    ("__OPFS__", OPFS_JS),
    ("__TRUSTED__", TRUSTED_JS),
    ("__MEDIA__", MEDIA_JS),
    ("__CANVAS__", CANVAS_JS),
    ("__WEBGL__", WEBGL_JS),
    ("__EDIT__", EDIT_JS),
    ("__WASM__", WASM_JS),
    ("__XPATH__", XPATH_JS),
    ("__CRYPTO__", CRYPTO_JS),
    ("__IDB__", IDB_JS),
    ("__FILES__", FILES_JS),
    ("__WINDOWS__", WINDOWS_JS),
    ("__GEOMETRY__", GEOMETRY_JS),
    ("__SVG__", SVG_JS),
    ("__SHAPE__", SHAPE_JS),
    ("__MOVES__", MOVES_JS),
    ("__SHARED__", SHARED_JS),
];
fn dom_text() -> String {
    // In one go, as every copy of a text of this length takes time when the browser starts.
    let mut out = String::with_capacity(DOM_JS.len() + PARTS.iter().map(|p| p.1.len()).sum::<usize>());
    for l in DOM_JS.split_inclusive('\n') {
        match PARTS.iter().find(|p| l.starts_with("__") && l.trim_end() == p.0) {
            Some(p) => {
                out.push_str(p.1);
                out.push_str(&l[p.0.len()..]);
            }
            None => out.push_str(l),
        }
    }
    out
}
/// Loads the browser's own scripts, as every page needs them.
pub fn prepare() {
    compile::prepare(&INTL, || INTL_JS.into(), "graviton:intl");
    compile::prepare(&DOM, dom_text, "graviton:dom");
    compile::prepare(&SCRIPTLETS, || SCRIPTLETS_JS.into(), "graviton:scriptlets");
    compile::prepare(&HIDE, || HIDE_JS.into(), "graviton:hide");
    compile::prepare(&CHROME, || CHROME_JS.into(), "graviton:chrome");
}
/// The same for the processes of tabs, with the names that `compile` has for them.
#[cfg(windows)]
pub fn code() -> Vec<(&'static str, &'static [u8])> {
    prepare();
    let l = [("graviton:intl", &INTL), ("graviton:dom", &DOM), ("graviton:scriptlets", &SCRIPTLETS), ("graviton:hide", &HIDE), ("graviton:chrome", &CHROME)];
    l.into_iter().filter_map(|(n, c)| Some((n, &**c.get()?.as_ref()?))).collect()
}
const INTL_JS: &str = include_str!("js/intl.js");

// ---------------------------------------------------------------- argument types

/// String argument; lone surrogates become U+FFFD.
pub struct S(pub String);
impl<'js> FromJs<'js> for S {
    fn from_js(cx: &Ctx<'js>, v: Value<'js>) -> rquickjs::Result<S> {
        if let Some(s) = v.as_string() {
            return Ok(S(s.to_string_lossy()?));
        }
        if v.is_null() || v.is_undefined() {
            return Ok(S(String::new()));
        }
        Ok(S(rquickjs::Coerced::<String>::from_js(cx, v)?.0))
    }
}
/// `None` becomes `null`.
pub struct Nul<T>(pub Option<T>);
impl<'js, T: IntoJs<'js>> IntoJs<'js> for Nul<T> {
    fn into_js(self, cx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        match self.0 {
            Some(v) => v.into_js(cx),
            None => Ok(Value::new_null(cx.clone())),
        }
    }
}
/// Bytes as an `ArrayBuffer`; `null` reads as empty.
pub struct Buf(pub Vec<u8>);
impl<'js> FromJs<'js> for Buf {
    fn from_js(_: &Ctx<'js>, v: Value<'js>) -> rquickjs::Result<Buf> {
        let Some(b) = ArrayBuffer::from_value(v) else { return Ok(Buf(vec![])) };
        // The bytes are copied before any script can run again.
        Ok(Buf(b.as_raw().map_or(vec![], |p| unsafe { p.as_ref() }.to_vec())))
    }
}
/// A copy of an `ArrayBuffer` or a `Uint8Array`; anything else reads as empty.
pub struct Bytes(pub Vec<u8>);
impl<'js> FromJs<'js> for Bytes {
    fn from_js(cx: &Ctx<'js>, v: Value<'js>) -> rquickjs::Result<Bytes> {
        match rquickjs::TypedArray::<u8>::from_value(v.clone()) {
            // SAFETY: the bytes are copied before any script can run again.
            Ok(a) => Ok(Bytes(unsafe { a.as_bytes() }.map_or(vec![], |b| b.to_vec()))),
            Err(_) => Buf::from_js(cx, v).map(|b| Bytes(b.0)),
        }
    }
}
impl<'js> IntoJs<'js> for Buf {
    fn into_js(self, cx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        Ok(ArrayBuffer::new(cx.clone(), self.0)?.into_value())
    }
}

// ---------------------------------------------------------------- calls and errors

fn describe(e: CaughtError) -> String {
    match e {
        CaughtError::Exception(x) => {
            let (name, message, stack) = (x.as_object().get::<_, String>("name").unwrap_or("Error".into()), x.message().unwrap_or_default(), x.stack().unwrap_or_default());
            if !stack.is_empty() && stack.contains(&message) { stack } else { format!("{name}: {message}\n{stack}") }
        }
        CaughtError::Value(v) => rquickjs::Coerced::<String>::from_js(&v.ctx().clone(), v).map_or("exception".into(), |s| s.0),
        CaughtError::Error(e) => e.to_string(),
    }
}
pub fn error_text(cx: &Ctx, e: Error) -> String {
    describe(CaughtError::from_error(cx, e))
}

/// Calls one of the entry points that `dom.js` returned.
pub fn call<'js, A: IntoArgs<'js>, R: FromJs<'js>>(cx: &Ctx<'js>, h: &Host, name: &str, a: A) -> Option<R> {
    let e = h.worlds.entry(h, cx, name)?;
    let f: Function = e.get(name).ok()?;
    let was = h.below.replace(unsafe { qjs::JS_IsRunning(cx.as_raw().as_ptr()) });
    let r = f.call::<A, R>(a).catch(cx);
    h.below.set(was);
    match r {
        Ok(r) => Some(r),
        Err(e) => {
            h.log("error", format!("{name}: {}", describe(e)));
            None
        }
    }
}

/// Makes code of attributes such as `onclick`, see `Dom::handlers`, as far as the policy of the page allows it.
fn handle(cx: &Ctx, h: &Host, on: Vec<(NodeId, &'static str)>) {
    if !on.is_empty() {
        call::<_, ()>(cx, h, "handlersIn", (on.into_iter().map(List).collect::<Vec<_>>(),));
    }
}

/// Dispatches a trusted event (-1 is the window). Returns false if it was cancelled.
pub fn fire<'js>(cx: &Ctx<'js>, h: &Host, id: i64, class: &str, ty: &str, bubbles: bool, cancelable: bool, props: Option<Object<'js>>) -> bool {
    h.name_ids(cx);
    // What a script does, like `click()`, is not the user's doing.
    let real = props.clone();
    let real = || (!h.nested.get()).then(|| worlds::Real::event(id, class, ty, real.as_ref())).flatten();
    let r = h.worlds.while_real(real, || call::<_, bool>(cx, h, "event", (id, class, ty, bubbles, cancelable, props)).unwrap_or(true));
    if !h.nested.get() {
        checkpoint(cx, h);
    }
    r
}

/// Runs microtasks, then reports rejections nobody handled.
pub fn checkpoint(cx: &Ctx, h: &Host) {
    run_promises(cx, h);
    if !super::frame_doc::busy(h) {
        h.owed.borrow_mut().clear();
    }
}
fn run_promises(cx: &Ctx, h: &Host) {
    let mut rounds = 0;
    loop {
        for _ in 0..100_000 {
            if h.worlds.any() {
                match worlds::drain(cx) {
                    None => break,
                    Some((cx, v)) => drop(call::<_, ()>(&cx, h, "report", (v,))),
                }
            } else {
                match cx.drain_jobs() {
                    Ok(()) => break,
                    Err(e) => {
                        if let Ok(v) = e.into_value(cx) {
                            call::<_, ()>(cx, h, "report", (v,));
                        }
                    }
                }
            }
            if h.stop.load(Ordering::Relaxed) || h.deadline.get().is_some_and(|d| Instant::now() > d) {
                return;
            }
        }
        let l = std::mem::take(&mut *h.rejections.borrow_mut());
        if l.is_empty() {
            if let Some(mut d) = h.doc.try_borrow_mut().ok().filter(|d| !d.soon.is_empty()) {
                d.ask_images();
            }
            h.get_ahead();
            rounds += 1;
            if rounds < 1000 && super::frame_doc::rest(cx, h) {
                continue;
            }
            return super::idb::rest(cx, h);
        }
        for (w, p, r) in l {
            let cx = &h.worlds.at(cx, w);
            if let (Ok(p), Ok(r)) = (p.restore(cx), r.restore(cx)) {
                call::<_, ()>(cx, h, "reject", (p, r));
            }
        }
    }
}

/// Says where the script begins that is run or compiled next: in the file `name`, if that is another one than it is said to
/// be from then, and at a line and column there. `injected`: a script has made it, and it is in no file.
pub fn starts_at(cx: &Ctx, name: Option<&str>, (line, col): (i32, i32), injected: bool) {
    let name = name.and_then(|n| std::ffi::CString::new(n).ok());
    // SAFETY: the engine makes a copy of the name.
    unsafe { qjs::JS_SetScriptStart(cx.as_raw().as_ptr(), name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), line - 1, col - 1, injected) };
}
/// Runs a classic script; errors go to `window.onerror` and the console.
pub fn eval(cx: &Ctx, h: &Host, text: &str, name: &str) {
    tried(cx, h, name, || Scripts::run(&h.scripts, cx, name).unwrap_or_else(|| classic(cx, text, name).map(|_| ())));
}
/// The same for a script that is not kept. Returns what comes out in the end, unless there was an error.
pub fn eval_value<'js>(cx: &Ctx<'js>, h: &Host, text: &str, name: &str) -> Option<Value<'js>> {
    tried(cx, h, name, || classic(cx, text, name))
}
fn classic<'js>(cx: &Ctx<'js>, text: &str, name: &str) -> rquickjs::Result<Value<'js>> {
    let mut o = rquickjs::context::EvalOptions::default();
    o.strict = false;
    o.filename = Some(name.into());
    cx.eval_with_options(text, o)
}
fn tried<T>(cx: &Ctx, h: &Host, name: &str, run: impl FnOnce() -> rquickjs::Result<T>) -> Option<T> {
    let far = foreign(h, name);
    // While a script of another origin runs, the page's `Error.prepareStackTrace` is not asked: the engine would hand it
    // every error there as it is made.
    // SAFETY: the context lives, and only a number in it changes.
    let quiet = |on| if far { unsafe { rquickjs::qjs::JS_SetErrorsQuiet(cx.as_raw().as_ptr(), on) } };
    quiet(true);
    // The error is taken out before anything else is called.
    let r = run().map_err(|e| CaughtError::from_error(cx, e));
    quiet(false);
    r.map_err(|e| tell(cx, h, e, name, far)).ok()
}
#[cfg(test)]
pub(super) fn failed(cx: &Ctx, h: &Host, e: Error, name: &str) {
    tell(cx, h, CaughtError::from_error(cx, e), name, false);
}
fn tell<'js>(cx: &Ctx<'js>, h: &Host, e: CaughtError<'js>, name: &str, far: bool) {
    let v = match e {
        CaughtError::Exception(x) => x.into_object().into_value(),
        CaughtError::Value(v) => v,
        CaughtError::Error(e) => return h.log("error", e.to_string()),
    };
    call::<_, ()>(cx, h, if far { "reportFar" } else { "report" }, (v, name));
}
/// Whether a script is of another origin than the page that runs it. What goes wrong in it is then not told to the
/// page, which could read from that what the file says: it has been given it to run, not to read.
fn foreign(h: &Host, name: &str) -> bool {
    let d = h.doc.borrow();
    // The scripts in the page itself run under its address.
    name != d.url.to_string() && Url::parse(name).is_some_and(|u| u.is_http() && u.origin() != d.site().origin())
}

/// Evaluates an expression and describes the result (`--eval`).
pub fn eval_text(cx: &Ctx, text: &str) -> String {
    let mut o = rquickjs::context::EvalOptions::default();
    o.strict = false;
    match cx.eval_with_options::<Value, _>(text, o) {
        Err(e) => error_text(cx, e),
        Ok(v) if v.is_object() && !v.is_function() => cx.json_stringify(v).ok().flatten().and_then(|s| s.to_string_lossy().ok()).unwrap_or("undefined".into()),
        Ok(v) => S::from_js(cx, v).map_or("?".into(), |s| s.0),
    }
}

// ---------------------------------------------------------------- runtime

struct Resolve(Rc<Host>);
impl Resolver for Resolve {
    fn resolve<'js>(&mut self, _: &Ctx<'js>, base: &str, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<String> {
        // Entry points are imported by their final URL, and by nobody: only the engine asks without a base.
        // What a script has written is resolved like any address, also if it looks like the name of an inline module.
        if base.is_empty() {
            return Ok(name.into());
        }
        self.0.module_name(base, name).ok_or_else(|| Error::new_resolving(base, name))
    }
}
struct Load(Rc<Host>);
impl Loader for Load {
    fn load<'js>(&mut self, cx: &Ctx<'js>, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<Module<'js, Declared>> {
        let t = self.0.fetch_module(name).ok_or_else(|| Error::new_loading(name))?;
        let m = match Scripts::module(&self.0.scripts, cx, name) {
            Some(m) => m,
            None => {
                if let Some(at) = self.0.module_place(name) {
                    starts_at(cx, None, at, false);
                }
                Module::declare(cx.clone(), name, t.as_str())?
            }
        };
        let meta = m.meta()?;
        let url = name.split("#inline").next().unwrap_or(name).to_string();
        meta.set("url", url.clone())?;
        let h = self.0.clone();
        meta.set("resolve", Function::new(cx.clone(), move |s: S| h.module_name(&url, &s.0))?)?;
        Ok(m)
    }
}

pub struct Js {
    pub cx: Context,
    pub rt: Runtime,
    pub host: Rc<Host>,
}
impl Drop for Js {
    fn drop(&mut self) {
        // Values kept outside the engine must go before the runtime does.
        bind::leave(self.cx.as_raw());
        self.host.worlds.clear();
        self.host.workers.borrow_mut().clear();
        self.host.entry.borrow_mut().take();
        self.host.rejections.borrow_mut().clear();
        self.host.wasm.clear();
        self.host.idb.close();
        self.host.own.close();
        self.rt.set_host_promise_rejection_tracker(None);
        self.rt.set_interrupt_handler(None);
    }
}

impl Js {
    pub fn new(host: Rc<Host>) -> Result<Js, String> {
        let err = |e: Error| e.to_string();
        let rt = Runtime::new().map_err(err)?;
        rt.set_max_stack_size(2 << 20);
        rt.set_memory_limit(1 << 30);
        rt.set_gc_threshold(8 << 20);
        rt.set_loader(Resolve(host.clone()), Load(host.clone()));
        let h = host.clone();
        rt.set_interrupt_handler(Some(Box::new(move || h.stop.load(Ordering::Relaxed) || h.deadline.get().is_some_and(|d| Instant::now() > d))));
        let h = Rc::downgrade(&host);
        rt.set_host_promise_rejection_tracker(Some(Box::new(move |cx, p, r, handled| {
            let Some(h) = h.upgrade() else { return };
            let mut l = h.rejections.borrow_mut();
            if handled {
                l.retain(|(_, q, _)| q.clone().restore(&cx).map_or(true, |q| q != p));
            } else {
                l.push((worlds::number(&cx), Persistent::save(&cx, p), Persistent::save(&cx, r)));
            }
        })));
        let cx = Context::full(&rt).map_err(err)?;
        let js = Js { cx, rt, host };
        js.host.entry.replace(Some(js.cx.with(|cx| {
            js.host.worlds.set_main(&cx);
            // For those who look for faults in our scripts, whose functions nobody else sees in the stacks of errors.
            if std::env::var_os("GRAVITON_STACKS").is_some() {
                unsafe { qjs::JS_ShowOwnFrames(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) };
            }
            fill(&cx, &js.host, 0)
        })?));
        Ok(js)
    }
}
/// Puts everything that scripts find into a new context, and returns the entry points.
pub fn fill(cx: &Ctx, h: &Rc<Host>, world: u32) -> Result<Persistent<Object<'static>>, String> {
    let fail = |e: Error| error_text(cx, e);
    compile::set_helpers(cx);
    bind::enter(cx, h, world);
    let n = install(cx, h).map_err(fail)?;
    n.set("world", world).map_err(fail)?;
    let g = cx.globals();
    let intl = compile::builtin(cx, &INTL, || INTL_JS.into(), "graviton:intl").map_err(fail)?;
    intl.call::<_, ()>((n.clone(), g.clone())).map_err(fail)?;
    let dom = compile::builtin(cx, &DOM, dom_text, "graviton:dom").map_err(fail)?;
    let e: Object = dom.call((n, g)).map_err(fail)?;
    compile::set_import(cx, e.get("import").map_err(fail)?);
    // Scripts of extensions have rules of their own, see `chrome.js`.
    if world == 0 {
        compile::set_eval(cx, e.get("mayEval").map_err(fail)?);
    }
    Ok(Persistent::save(cx, e))
}

impl Js {
    /// Runs what the content blocker wants to do before the scripts of the page.
    pub fn scriptlets(&self, calls: &str, find: &str) {
        for (what, code, js, name) in [(calls, &SCRIPTLETS, SCRIPTLETS_JS, "graviton:scriptlets"), (find, &HIDE, HIDE_JS, "graviton:hide")] {
            if what.is_empty() {
                continue;
            }
            self.cx.with(|cx| {
                let f = compile::builtin(&cx, code, || js.into(), name);
                if let Err(e) = f.and_then(|f| f.call::<_, ()>((what,))) {
                    self.host.log("warn", format!("Content blocker: {}", error_text(&cx, e)));
                }
            });
        }
    }
}

// ---------------------------------------------------------------- helpers

fn url_parts(u: &Url) -> Vec<String> {
    vec![
        u.to_string(),
        format!("{}:", u.scheme),
        u.username.clone(),
        u.password.clone(),
        u.host.clone(),
        u.port.map_or(String::new(), |p| p.to_string()),
        u.path.clone(),
        u.query.as_ref().filter(|q| !q.is_empty()).map_or(String::new(), |q| format!("?{q}")),
        u.fragment.as_ref().filter(|q| !q.is_empty()).map_or(String::new(), |q| format!("#{q}")),
        if u.opaque || crate::net::url::is_special(&u.scheme) || u.scheme == "graviton" || u.is_ext() { u.origin() } else { "null".into() },
    ]
}
fn url_set(u: &mut Url, i: u32, v: &str) -> bool {
    // Line breaks and tabs are nowhere in an address.
    let v = &*v.replace(['\t', '\n', '\r'], "");
    match i {
        8 => u.set_fragment(v),
        7 => u.set_query(v),
        1 => u.set_scheme(v),
        _ if u.opaque || matches!(i, 2 | 3 | 5) && (u.host.is_empty() || u.scheme == "file") => {}
        2 => u.set_user(v),
        3 => u.set_password(v),
        4 | 10 => return u.set_host(v, i == 10),
        5 => u.set_port(v),
        6 => u.set_path(v),
        _ => {}
    }
    true
}

pub fn selectors(h: &Host, s: &str) -> Option<Sels> {
    let mut st = h.s.borrow_mut();
    if let Some(l) = st.selectors.get(s) {
        return l.clone();
    }
    let l: Option<Sels> = parse_selectors(&tokenize(s)).map(|v| Rc::new(v.into()));
    if st.selectors.len() > 500 {
        st.selectors.clear();
    }
    st.selectors.insert(s.into(), l.clone());
    l
}

fn inline_decls(d: &Dom, n: NodeId) -> Vec<Decl> {
    d.style(n).map_or(vec![], |s| parse_decls(&tokenize(s)))
}
/// Writes a value like other browsers do, as scripts compare them: `rgb(255, 255, 255)` for
/// `#fff`, `0px` for `0`, and a space after each comma.
pub(super) fn usual(d: &mut Decl) {
    fn spaced(t: &[Tok]) -> Option<Vec<Tok>> {
        let mut out: Option<Vec<Tok>> = None;
        for (i, x) in t.iter().enumerate() {
            let y = if let Tok::Func(n, a) = x { spaced(a).map(|a| Tok::Func(n.clone(), a.into())) } else { None };
            let slash = *x == Tok::Delim('/');
            let gap = (*x == Tok::Comma || slash || matches!(x, Tok::Func(..)) && matches!(t.get(i + 1), Some(Tok::Func(..)))) && t.get(i + 1).is_some_and(|t| *t != Tok::Ws);
            let before = slash && i > 0 && t[i - 1] != Tok::Ws;
            if out.is_none() && (y.is_some() || gap || before) {
                out = Some(t[..i].to_vec());
            }
            if let Some(o) = &mut out {
                o.extend(before.then_some(Tok::Ws));
                o.push(y.unwrap_or_else(|| x.clone()));
                o.extend(gap.then_some(Tok::Ws));
            }
        }
        out
    }
    let p = d.prop.as_str();
    if d.var || p.starts_with("--") {
        return;
    }
    if d.value.iter().any(|t| matches!(t, Tok::Func(..))) {
        d.value = d.value.iter().map(within).collect();
    }
    if p == "grid-template-areas" {
        d.value = d.value.iter().map(|t| if let Tok::Str(s) = t { Tok::Str(s.split_whitespace().collect::<Vec<_>>().join(" ").into()) } else { t.clone() }).collect();
        return;
    }
    if let Some(v) = crate::css::kept::rule(p).and_then(|r| r.text(&d.value, None)) {
        d.value = tokenize(&v).into();
        return;
    }
    if crate::css::anchor::USED.get() && (p.starts_with("inset") || p.starts_with("margin")) {
        // The same as for one side.
        let one = crate::css::kept::rule(if p.starts_with("inset") { "top" } else { "margin-top" });
        let l: Option<Vec<String>> = d.value.iter().filter(|t| **t != Tok::Ws).map(|t| one?.text(std::slice::from_ref(t), None)).collect();
        if let Some(l) = l {
            d.value = tokenize(&l.join(" ")).into();
            return short_as_can_be(d);
        }
    }
    if p == "display" {
        let w: Vec<&Tok> = d.value.iter().filter(|t| **t != Tok::Ws).collect();
        if let Some(k) = crate::css::style::display_word(&w) {
            d.value = [Tok::Ident(k.into())].into();
            return;
        }
    }
    let sum = |t: &Tok| matches!(t, Tok::Func(n, _) if n.eq_ignore_ascii_case("calc"));
    if d.value.iter().any(sum) {
        d.value = d.value.iter().map(|t| if sum(t) { tokenize(&crate::css::kept::calc(t)).pop().unwrap_or_else(|| t.clone()) } else { t.clone() }).collect();
    }
    if matches!(p, "transform" | "-webkit-transform") {
        let end = |n: &str| ["X", "Y", "Z"].into_iter().find(|k| ["translate", "scale", "rotate", "skew"].iter().any(|f| n.strip_prefix(f).is_some_and(|e| e.eq_ignore_ascii_case(k))));
        d.value = d.value.iter().map(|t| match t {
            Tok::Func(n, a) if end(n).is_some() => Tok::Func(format!("{}{}", &n[..n.len() - 1], end(n).unwrap_or_default()).into(), a.clone()),
            t => t.clone(),
        }).collect();
    }
    let len = matches!(p, "grid-template-columns" | "grid-template-rows" | "width" | "height" | "top" | "right" | "bottom" | "left" | "inset" | "font-size" | "gap" | "row-gap" | "column-gap") || ["margin", "padding", "inset-", "scroll-", "min-", "max-"].iter().any(|k| p.starts_with(k)) || p.starts_with("border-") && (p.ends_with("width") || p.ends_with("radius"));
    let rgb = |t: &Tok| matches!(t, Tok::Hash(_) | Tok::HashNo(_)) || matches!(t, Tok::Func(n, a) if matches!(&**n, "rgb" | "rgba" | "hsl" | "hsla" | "hwb") && !a.iter().any(|t| t.is_ident("from")));
    let len = len || matches!(p, "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "outline" | "outline-width" | "background" | "column-rule");
    let zero = |t: &Tok| len && *t == Tok::Num(0.);
    if d.value.iter().any(|t| zero(t) || rgb(t)) {
        let cx = Cx::plain(1280., 800.);
        d.value = d.value.iter().map(|t| match t {
            t if zero(t) => Tok::Dim(0., "px".into()),
            t if rgb(t) => color(t, &cx).and_then(|c| tokenize(&c.to_css()).pop()).unwrap_or_else(|| t.clone()),
            t => t.clone(),
        }).collect();
    }
    if let Some(v) = spaced(&d.value) {
        d.value = v.into();
    }
    short_as_can_be(d);
    // The case of letters only matters in names that a page has made up.
    let big = |t: &Tok| matches!(t, Tok::Ident(i) if i.bytes().any(|c| c.is_ascii_uppercase()));
    if d.value.iter().any(big) && !["font", "animation", "grid", "counter", "contain", "list-style", "will-change", "view-transition"].iter().any(|k| p.starts_with(k)) {
        d.value = d.value.iter().map(|t| match t {
            Tok::Ident(i) => Tok::Ident(i.to_ascii_lowercase().into()),
            t => t.clone(),
        }).collect();
    }
}
/// What is in the brackets of a function, with colors and lengths of nothing as they are outside of it.
fn within(t: &Tok) -> Tok {
    let Tok::Func(n, a) = t else { return t.clone() };
    let name = n.to_ascii_lowercase();
    if matches!(&name[..], "url" | "var" | "attr" | "env" | "calc" | "min" | "max" | "clamp" | "rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "color" | "cubic-bezier" | "steps" | "counter" | "counters" | "image-set") {
        return t.clone();
    }
    let long = name.starts_with("translate") || matches!(&name[..], "inset" | "polygon" | "circle" | "ellipse" | "rect" | "drop-shadow" | "perspective" | "blur");
    let long = long || matches!(&name[..], "linear-gradient" | "repeating-linear-gradient" | "radial-gradient" | "repeating-radial-gradient");
    let turn = name.starts_with("rotate") || name.starts_with("skew") || name == "hue-rotate";
    let mut l: Vec<Tok> = a.iter().map(|t| match t {
        Tok::Num(0.) if turn && !name.ends_with("3d") => Tok::Dim(0., "deg".into()),
        Tok::Num(0.) if long => Tok::Dim(0., "px".into()),
        Tok::Hash(_) | Tok::HashNo(_) | Tok::Func(..) => {
            let mut d = Decl { prop: Atom::new("color"), value: [t.clone()].into(), important: false, var: false };
            if matches!(t, Tok::Func(n, _) if !["rgb", "rgba", "hsl", "hsla", "hwb"].contains(&&*n.to_ascii_lowercase())) { within(t) } else { usual(&mut d); d.value.first().cloned().unwrap_or(Tok::Ws) }
        }
        t => t.clone(),
    }).collect();
    match &name[..] {
        // How light it is, is a number.
        "lab" | "lch" | "oklab" | "oklch" => if let Some(Tok::Pct(p)) = l.iter_mut().find(|t| **t != Tok::Ws) {
            let v = if name.starts_with("ok") { *p / 100. } else { *p };
            if let Some(t) = l.iter_mut().find(|t| **t != Tok::Ws) {
                *t = Tok::Num((v as f64 * 1e6).round() / 1e6);
            }
        },
        // That is where the center is anyway.
        "radial-gradient" | "repeating-radial-gradient" => {
            let end = l.iter().position(|t| *t == Tok::Comma).unwrap_or(l.len());
            let w: Vec<Tok> = l[..end].iter().filter(|t| **t != Tok::Ws).cloned().collect();
            let at = w.iter().position(|t| t.is_ident("at")).filter(|i| w[i + 1..].iter().all(|t| t.is_ident("center")));
            let less: Vec<Tok> = w[..at.unwrap_or(w.len())].iter().filter(|t| !t.is_ident("ellipse") || w.len() > 3).cloned().collect();
            if less.is_empty() && end < l.len() {
                l = trim(&l[end + 1..]).to_vec();
            } else if at.is_some() {
                l.splice(..end, decls::spread(&less));
            }
        }
        // Down is where it goes anyway.
        "linear-gradient" | "repeating-linear-gradient" => {
            let end = l.iter().position(|t| *t == Tok::Comma).unwrap_or(0);
            let down = match trim(&l[..end]) {
                [Tok::Dim(180., u)] => u.eq_ignore_ascii_case("deg"),
                [to, Tok::Ws, b] => to.is_ident("to") && b.is_ident("bottom"),
                _ => false,
            };
            if down {
                l = trim(&l[end + 1..]).to_vec();
            }
        }
        // With commas, whatever was there.
        "rect" if !l.contains(&Tok::Comma) => {
            l = l.into_iter().filter(|t| *t != Tok::Ws).enumerate().flat_map(|(i, t)| if i > 0 { vec![Tok::Comma, Tok::Ws, t] } else { vec![t] }).collect();
        }
        _ => {}
    }
    Tok::Func(n.clone(), l.into())
}
/// The words of a shorthand in the order that all browsers give them, and no more of them than it takes.
fn short_as_can_be(d: &mut Decl) {
    let l: Vec<Tok> = d.value.iter().filter(|t| **t != Tok::Ws).cloned().collect();
    if l.iter().any(decls::wide) || l.is_empty() {
        return;
    }
    use decls::spread;
    if let Some(v) = decls::order(d.prop.as_str(), &d.value) {
        d.value = v.into();
        return;
    }
    match d.prop.as_str() {
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color" if (2..=4).contains(&l.len()) && !l.iter().any(|t| matches!(t, Tok::Delim(_) | Tok::Comma)) => {
            d.value = spread(&decls::fewest(l)).into();
        }
        "flex" if exact(&l) => {
            let base = Style::default();
            let mut s = base.clone();
            if s.set(d.prop, &d.value, &base, &cx_for(&base, 16., 1280., 800., false)) {
                d.value = tokenize(&computed::value(&s, "flex", None)).into();
            }
        }
        "outline" if l.len() > 1 => {
            let rank = |t: &Tok| match t {
                Tok::Ident(w) if ["thin", "medium", "thick"].iter().any(|k| w.eq_ignore_ascii_case(k)) => 2,
                Tok::Ident(w) if ["auto", "none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset"].iter().any(|k| w.eq_ignore_ascii_case(k)) => 1,
                Tok::Num(_) | Tok::Dim(..) => 2,
                Tok::Func(n, _) if matches!(&**n, "calc" | "min" | "max" | "clamp") => 2,
                _ => 0,
            };
            let mut l = l;
            l.sort_by_key(rank);
            d.value = spread(&l).into();
        }
        "filter" | "backdrop-filter" => {
            let size = |t: &Tok| matches!(t, Tok::Num(_) | Tok::Dim(..)) || matches!(t, Tok::Func(n, _) if matches!(&**n, "calc" | "min" | "max" | "clamp"));
            d.value = d.value.iter().map(|t| match t {
                Tok::Func(n, a) if n.eq_ignore_ascii_case("drop-shadow") => {
                    let mut w: Vec<Tok> = a.iter().filter(|t| **t != Tok::Ws).cloned().collect();
                    w.sort_by_key(size);
                    Tok::Func(n.clone(), spread(&w).into())
                }
                t => t.clone(),
            }).collect();
        }
        _ => {}
    }
}
/// `d` if its value is valid, or what it stands for in quirks mode.
fn understood(d: Decl, quirks: bool) -> Option<Decl> {
    if d.var || supports_decl(&d) { Some(d) } else { loose(&d).filter(|d| quirks && supports_decl(d)) }
}
/// A style as other browsers write it, without what is not valid in it.
pub(super) fn style_text(s: &str) -> String {
    written(s, false, |_| true)
}
/// The same for a `@position-try`, where only some can stand.
pub(super) fn place_text(s: &str) -> String {
    written(s, false, |d| !d.important && crate::css::anchor::takes(d.prop.as_str()))
}
fn written(s: &str, quirks: bool, may: fn(&Decl) -> bool) -> String {
    let mut l: Vec<Decl> = vec![];
    for mut d in parse_decls(&tokenize(s)).into_iter().filter(may).filter_map(|d| understood(d, quirks)) {
        if l.iter().any(|x| x.prop == d.prop && x.important && !d.important) {
            continue;
        }
        l.retain(|x| x.prop != d.prop);
        usual(&mut d);
        l.push(d);
    }
    write_decls(&decls::pack(l, false))
}
pub(super) fn write_decls(l: &[Decl]) -> String {
    let name = |p: &str| match p.strip_prefix("--").filter(|r| r.contains(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric() && c != '-' && c != '_')) {
        Some(r) => r.chars().fold(String::from("--"), |s, c| match c {
            c if c.is_ascii_control() => s + &format!("\\{:x} ", c as u32),
            c if c.is_ascii() && !c.is_ascii_alphanumeric() && c != '-' && c != '_' => s + "\\" + c.encode_utf8(&mut [0; 4]),
            c => s + c.encode_utf8(&mut [0; 4]),
        }),
        None => p.to_string(),
    };
    l.iter().map(|d| format!("{}: {}{};", name(d.prop.as_str()), to_css(&d.value).trim(), if d.important { " !important" } else { "" })).collect::<Vec<_>>().join(" ")
}
/// Longhands whose value a shorthand sets, for reading `style.marginTop` after `margin: 1px`.
pub(super) fn covers(short: &str, long: &str) -> bool {
    if short == long {
        return true;
    }
    // Names that go by the direction of a text are only for shorthands that do so, too.
    if matches!(short, "margin" | "padding" | "border" | "border-width" | "border-style" | "border-color" | "border-radius" | "scroll-margin" | "scroll-padding") && (long.contains("-block") || long.contains("-inline") || long.contains("-start-") || long.contains("-end-")) {
        return false;
    }
    match short {
        "font" if long == "line-height" => true,
        "margin" | "padding" | "border" | "background" | "font" | "outline" | "transition" | "animation" | "text-decoration" | "list-style" => long.starts_with(short) && long.as_bytes().get(short.len()) == Some(&b'-') && !long.ends_with("-radius") && !matches!(long, "border-collapse" | "border-spacing" | "outline-offset" | "text-decoration-skip-ink"),
        "place-items" => matches!(long, "align-items" | "justify-items"),
        "place-content" => matches!(long, "align-content" | "justify-content"),
        "place-self" => matches!(long, "align-self" | "justify-self"),
        "background-position" => matches!(long, "background-position-x" | "background-position-y"),
        "border-top" | "border-right" | "border-bottom" | "border-left" => long.starts_with(short) && !long.ends_with("radius"),
        "border-width" | "border-style" | "border-color" => long.starts_with("border-") && !long.contains("-image-") && long.ends_with(&short[6..]),
        "border-radius" => long.starts_with("border-") && long.ends_with("-radius"),
        "overflow" => matches!(long, "overflow-x" | "overflow-y"),
        "flex" => matches!(long, "flex-grow" | "flex-shrink" | "flex-basis"),
        "flex-flow" => matches!(long, "flex-direction" | "flex-wrap"),
        "gap" => matches!(long, "row-gap" | "column-gap"),
        "inset" => matches!(long, "top" | "right" | "bottom" | "left"),
        "grid-area" => matches!(long, "grid-row-start" | "grid-row-end" | "grid-column-start" | "grid-column-end"),
        "grid-row" | "grid-column" => long.strip_prefix(short).is_some_and(|e| e == "-start" || e == "-end"),
        "white-space" => matches!(long, "white-space-collapse" | "text-wrap-mode"),
        "text-wrap" => matches!(long, "text-wrap-mode" | "text-wrap-style"),
        "container" => matches!(long, "container-name" | "container-type"),
        "mask" => long.starts_with("mask-") && long != "mask-type",
        "columns" => matches!(long, "column-count" | "column-width"),
        _ => decls::parts(short).contains(&long) || crate::css::kept::parts(short).contains(&crate::css::kept::plain(long)),
    }
}
/// The words of a shorthand that are for `long`, if they stand there as they are: `2em` for the left side of
/// `margin: 1px 2em`.
fn words_for(x: &Decl, long: &str) -> Option<Vec<Tok>> {
    let l: Vec<&Tok> = x.value.iter().filter(|t| **t != Tok::Ws).collect();
    if let [t @ Tok::Ident(w)] = l[..] {
        if matches!(&*w.to_ascii_lowercase(), "inherit" | "initial" | "unset" | "revert" | "revert-layer") {
            return Some(vec![t.clone()]);
        }
    }
    let short = x.prop.as_str();
    let at = |names: &[&str]| names.iter().position(|n| long.split('-').any(|w| w == *n));
    let i = match short {
        "margin" | "padding" | "inset" | "border-width" | "border-style" | "border-color" => at(&["top", "right", "bottom", "left"])?,
        "border-radius" => ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"].iter().position(|n| *n == long)?,
        "gap" => at(&["row", "column"])?,
        "overflow" => at(&["x", "y"])?,
        _ => return None,
    };
    if l.is_empty() || l.len() > if matches!(short, "gap" | "overflow") { 2 } else { 4 } || l.iter().any(|t| matches!(t, Tok::Comma | Tok::Delim(_))) {
        return None;
    }
    // Those that are missing are as on the other side.
    let i = if i < l.len() { i } else if i == 3 && l.len() > 1 { 1 } else { 0 };
    Some(vec![l[i].clone()])
}
/// Whether all lengths are the same everywhere, so that nothing is lost when they are worked out.
fn exact(l: &[Tok]) -> bool {
    l.iter().all(|t| match t {
        Tok::Dim(_, u) => matches!(&*u.to_ascii_lowercase(), "px" | "s" | "ms" | "deg" | "turn" | "rad" | "grad"),
        Tok::Func(n, a) => !matches!(&*n.to_ascii_lowercase(), "calc" | "min" | "max" | "clamp" | "env" | "light-dark") && exact(a),
        Tok::Paren(a) => exact(a),
        _ => true,
    })
}
/// What a style says about a property.
fn says<'a>(l: &'a [Decl], p: &str) -> Option<&'a Decl> {
    let mut on = l.iter().rev().filter(|x| covers(x.prop.as_str(), p));
    let last = on.next()?;
    if last.important { Some(last) } else { on.find(|x| x.important).or(Some(last)) }
}
/// The names that a shorthand stands for. Sides go around from the top.
fn parts_of(s: &str) -> Vec<&'static str> {
    if !decls::parts(s).is_empty() {
        return decls::parts(s).to_vec();
    }
    let mut parts: Vec<&'static str> = computed::NAMES.iter().copied().filter(|k| *k != s && covers(s, k)).collect();
    if s == "border" {
        parts.sort_by_key(|k| (k.contains("-image-"), ["-source", "-slice", "-image-width", "-outset", "-repeat", "-width", "-style", "-color"].iter().position(|e| k.ends_with(e)), ["top", "right", "bottom", "left"].iter().position(|w| k.split('-').any(|p| p == *w))));
    }
    parts
}
/// The names of what a style says. For a shorthand these are its parts, as in other browsers, unless something of it
/// would be lost.
fn style_names(d: &Dom, n: NodeId) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    let l = inline_decls(d, n);
    for (i, x) in l.iter().enumerate() {
        let s = x.prop.as_str();
        let parts = parts_of(s);
        // The height of lines may be a number, which is as many times the size of the text.
        let lines = s == "font" && x.value.contains(&Tok::Delim('/'));
        let whole = x.var || lines || parts.is_empty() || !exact(&x.value) && parts.iter().any(|k| words_for(x, k).is_none());
        let new = if whole { vec![s] } else { parts };
        // If it has only become important, it was there before.
        if new[..] != [s] && !l[..i].iter().any(|y| covers(y.prop.as_str(), s) && !y.important && x.important) {
            out.retain(|o| !new.contains(o));
        }
        // One of those from a shorthand that is set again keeps its place, as scripts change them while
        // they go through the list.
        for n in new {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}
fn style_get(d: &Dom, n: NodeId, p: &str) -> String {
    // No page has this color, so whatever gets it has none of its own.
    const OWN: Rgba = Rgba { r: 0.004, g: 0.996, b: 0.012, a: 0.0123 };
    let p = plain_name(p);
    let l = inline_decls(d, n);
    let Some(x) = says(&l, p) else { return String::new() };
    let same = x.prop.as_str() == p;
    if let Some(v) = if same { Some(x.value.to_vec()) } else { words_for(x, p).filter(|_| !x.var) } {
        let mut x = Decl { prop: Atom::new(p), value: v.into(), ..x.clone() };
        usual(&mut x);
        return to_css(&x.value).trim().to_string();
    }
    if x.var {
        return String::new();
    }
    let base = Style { color: OWN, ..Default::default() };
    let mut s = base.clone();
    let cx = cx_for(&s, 16., 1280., 800., false);
    s.set(x.prop, &x.value, &base, &cx);
    let v = computed::value(&s, p, None);
    if v == OWN.to_css() { "currentcolor".into() } else { v }
}
fn style_set(h: &Host, n: NodeId, p: &str, v: &str, important: bool) -> bool {
    let mut d = h.doc.borrow_mut();
    // What was written here the last time does not have to be read again, as animations change one thing again and again.
    let (old, mut l) = match d.written.remove(&n) {
        Some((t, l)) if d.d.style(n) == Some(&t) => (Some(t), l),
        _ => {
            let mut l = inline_decls(&d.d, n);
            l.iter_mut().for_each(usual);
            (None, l)
        }
    };
    let as_it_was = |d: &mut Doc, l: Vec<Decl>| {
        if let Some(t) = old {
            d.written.insert(n, (t, l));
        }
        false
    };
    let (before, mut same) = (l.len(), false);
    let (p, v) = (plain_name(p), v.trim());
    if v.is_empty() {
        l.retain(|x| !covers(p, x.prop.as_str()));
        // Of `margin: 1px`, all but the one that goes stays.
        let short = l.iter().rposition(|x| !x.var && covers(x.prop.as_str(), p));
        if let Some(i) = short {
            let (s, important) = (l[i].prop.as_str(), l[i].important);
            let rest: Vec<Decl> = parts_of(s).iter().filter(|k| !covers(p, k)).filter_map(|k| Some(Decl { important, ..parse_decl(&tokenize(&format!("{k}:{}", style_get(&d.d, n, k))))? })).collect();
            drop(l.splice(i..=i, rest));
        } else if l.len() == before {
            return as_it_was(&mut d, l);
        }
    } else {
        let mut t = tokenize(p);
        t.push(Tok::Colon);
        t.extend(tokenize(v));
        let Some(mut x) = parse_decl(&t).filter(|x| !x.important).and_then(|x| understood(x, d.d.quirks)) else { return as_it_was(&mut d, l) };
        x.important = important;
        usual(&mut x);
        match l.iter().position(|y| y.prop == x.prop) {
            // Its place is good as long as nothing after it says something about the same.
            Some(i) if !l[i + 1..].iter().any(|y| covers(p, y.prop.as_str()) || covers(y.prop.as_str(), p)) => {
                // Setting the same value again is common in animation loops.
                if l[i].value == x.value && l[i].important == x.important {
                    return as_it_was(&mut d, l);
                }
                // With another value of the same kind there is nothing new to put together.
                same = l[i].important == x.important && ![&l[i], &x].iter().any(|x| x.var || x.value.iter().any(decls::wide));
                l[i] = x;
            }
            _ => {
                l.retain(|y| !covers(p, y.prop.as_str()));
                l.push(x)
            }
        }
    }
    // Lists of attributes hold until this changes.
    if d.d.attr(n, "style").is_none() {
        h.s.borrow_mut().epoch += 1;
    }
    if !same {
        l = decls::pack(l, true);
    }
    let text = write_decls(&l);
    d.d.set_attr(n, "style", &text);
    if d.written.len() > 200 {
        d.written.clear();
    }
    d.written.insert(n, (text, l));
    // Scripts may style as they like, and of what was not allowed there is nothing left in this.
    d.d.barred.remove(&n);
    true
}

fn abs_pos(d: &Doc, mut b: u32) -> (f32, f32) {
    let (mut x, mut y) = (0., 0.);
    while b != 0 {
        let e = &d.l.b[b as usize];
        let (sx, sy) = d.l.sticky(&d.d, b);
        x += e.x + sx;
        y += e.y + sy;
        b = e.cp;
    }
    (x, y)
}
/// Whether `n` is the element around a page in quirks mode, where scripts scroll the body and never this one.
fn still(d: &Doc, n: NodeId) -> bool {
    n != 0 && n == d.d.html() && d.d.quirks
}
/// One of offsetLeft/Top/Width/Height, client box (four), scroll size (two) and offset parent.
fn metrics(d: &mut Doc, n: NodeId, k: usize) -> f64 {
    d.flush();
    let l = &d.l;
    let r = |v: f32| v.round() as f64;
    let html = d.d.html();
    let b = l.box_of(n);
    // In quirks mode the body stands for the window and not the element around it.
    let quirks = d.d.quirks && d.d.body() != 0;
    if n == html && (!quirks || k < 6) {
        let (mx, my) = l.max_scroll(0);
        let e = &l.b[b as usize];
        return [0., 0., r(e.w), r(e.h), 0., 0., r(d.vw), r(d.vh), r(d.vw + mx), r(d.vh + my), 0.][k];
    }
    if quirks && n == d.d.body() && (6..10).contains(&k) && (k < 8 || b != 0 && !l.b[b as usize].style.scrolls()) {
        let (mx, my) = l.max_scroll(0);
        return [r(d.vw), r(d.vh), r(d.vw + mx), r(d.vh + my)][k - 6];
    }
    if b == 0 || d.d.el(n).is_none() {
        return 0.;
    }
    let e = &l.b[b as usize];
    let body = d.d.body();
    // Pages add up the offsets of all `offsetParent`s, and others count from the page already.
    if k < 2 && n == body {
        return 0.;
    }
    let mut op = 0;
    // Sizes do not depend on where it is.
    let place = !(2..10).contains(&k);
    // What is above everything is in nothing else.
    if place && n != body && !e.style.top {
        let fixed = e.style.position == Position::Fixed;
        let mut p = d.d.flat_parent(n);
        while p != 0 {
            let pb = l.box_of(p);
            // One inside a shadow tree that `n` is only shown in is nothing for its scripts.
            if pb != 0 && d.d.el(p).is_some() && d.d.in_sight(p, n) {
                let s = &l.b[pb as usize].style;
                let holds = s.holds(fixed, matches!(l.b[pb as usize].kind, crate::layout::Kind::Inline));
                if holds || !fixed && (p == body || s.position != Position::Static) || (e.style.position == Position::Static && matches!(d.d.tag(p), "td" | "th" | "table")) {
                    op = p;
                    break;
                }
            }
            p = d.d.flat_parent(p);
        }
    }
    let org = if op == 0 {
        (0., 0.)
    } else {
        let pb = l.box_of(op);
        let q = &l.b[pb as usize];
        if op == body && q.style.position == Position::Static {
            (0., 0.)
        } else {
            let a = abs_pos(d, pb);
            (a.0 + q.bw[3], a.1 + q.bw[0])
        }
    };
    if matches!(e.kind, BoxKind::Inline) {
        let c = abs_pos(d, e.cp);
        let mut box_: Option<Rect> = None;
        for f in l.b[e.cp as usize].inl.iter().flat_map(|i| &i.lines).flat_map(|l| &l.frags).filter(|f| f.b == b) {
            let q = Rect::new(f.x, f.y, f.w, f.h);
            box_ = Some(box_.map_or(q, |a| a.union(&q)));
        }
        let q = box_.unwrap_or_default();
        return [r(c.0 + q.x - org.0), r(c.1 + q.y - org.1), r(q.w), r(q.h), 0., 0., 0., 0., 0., 0., op as f64][k];
    }
    let a = if place { abs_pos(d, b) } else { (0., 0.) };
    let (w, h) = l.size(b);
    let (cw, ch) = (w - e.bw[1] - e.bw[3], h - e.bw[0] - e.bw[2]);
    let (sw, sh) = (e.sw.max(cw), e.sh.max(ch));
    [r(a.0 - org.0), r(a.1 - org.1), r(e.w), r(e.h), r(e.bw[3]), r(e.bw[0]), r(cw), r(ch), r(sw), r(sh), op as f64][k]
}

fn rect_vec(r: Rect) -> Vec<f64> {
    vec![r.x as f64, r.y as f64, r.w as f64, r.h as f64]
}

/// Size of the content, size with border, and padding at the left and top.
fn content_box(d: &Doc, n: NodeId) -> [f64; 6] {
    let b = d.l.box_of(n);
    if b == 0 {
        return [0.; 6];
    }
    let e = &d.l.b[b as usize];
    [e.w - e.bw[1] - e.bw[3] - e.pad[1] - e.pad[3], e.h - e.bw[0] - e.bw[2] - e.pad[0] - e.pad[2], e.w, e.h, e.pad[3], e.pad[0]].map(|v| v as f64)
}

/// Bounding box plus the visible region left by scrolling ancestors.
fn clip_rect(d: &Doc, n: NodeId, root: NodeId) -> [f64; 9] {
    let l = d.rects(n);
    let (r, shown) = (crate::layout::Layout::union(&l), !l.is_empty() || d.l.box_of(n) != 0);
    let mut b = d.l.box_of(n);
    let (mut x0, mut y0, mut x1, mut y1) = (r.x, r.y, r.right(), r.bottom());
    while b != 0 {
        let c = d.l.b[b as usize].cp;
        if c == 0 || d.l.b[c as usize].node == root && root != 0 {
            break;
        }
        let e = &d.l.b[c as usize];
        if e.style.overflow_x != Overflow::Visible || e.style.overflow_y != Overflow::Visible {
            let q = d.l.rect(&d.d, c);
            (x0, y0, x1, y1) = (x0.max(q.x), y0.max(q.y), x1.min(q.right()), y1.min(q.bottom()));
        }
        b = c;
    }
    [r.x as f64, r.y as f64, r.w as f64, r.h as f64, x0 as f64, y0 as f64, x1 as f64, y1 as f64, (shown && x1 >= x0 && y1 >= y0) as u8 as f64]
}

fn computed_style(d: &mut Doc, n: NodeId, pseudo: &str, p: &str) -> String {
    if d.d.el(n).is_none() || !d.d.connected(n) {
        return String::new();
    }
    if p.starts_with("--") {
        d.flush_style();
        return d.st.var_of(&d.d, n, p).trim().to_string();
    }
    let p = plain_name(p);
    let geo = matches!(p, "grid-template-columns" | "grid-template-rows" | "width" | "height" | "inline-size" | "block-size" | "top" | "right" | "bottom" | "left" | "transform" | "transform-origin" | "perspective-origin") || ["margin", "padding", "inset"].iter().any(|s| p.starts_with(s));
    let placed = geo || crate::css::anchor::USED.get() && crate::css::anchor::takes(p);
    if placed { d.flush() } else { d.flush_style() }
    let ps = match pseudo.trim_start_matches(':') {
        "" => None,
        "before" => Some(Pseudo::Before),
        "after" => Some(Pseudo::After),
        "placeholder" => Some(Pseudo::Placeholder),
        "marker" => Some(Pseudo::Marker),
        "selection" => Some(Pseudo::Selection),
        "file-selector-button" => Some(Pseudo::FileButton),
        _ => Some(Pseudo::Other),
    };
    let mut own = d.st.style_of(&d.d, n);
    if let Some(ps) = ps {
        match d.st.pseudos.get(&(n, ps)).cloned() {
            Some(s) => own = s,
            None if p == "content" && matches!(ps, Pseudo::Before | Pseudo::After) => return "none".into(),
            // It is not there, but would look like this.
            None => return computed::value(&Style::inherit(&own), p, None),
        }
    }
    // It may have another place than the one that its style asks for first.
    let held = d.l.held(n, ps).filter(|_| placed).map(|h| (h.shown.clone(), h.inset, h.used.clone()));
    if let Some((Some(s), ..)) = &held {
        own = s.clone();
    }
    if crate::css::anchor::USED.get() && crate::css::anchor::level(p) > 0 && crate::css::anchor::Place::asks(&own) {
        // With lengths in place of anchors.
        own = held.as_ref().map_or_else(|| {
            let mut s = (*own).clone();
            crate::css::anchor::unheld(&mut s);
            Rc::new(s)
        }, |h| h.2.clone());
    }
    // Only there does it mean something: as small as what is in it.
    if ps.is_none() && matches!(p, "min-width" | "min-height" | "min-inline-size" | "min-block-size") && (if p.ends_with("width") || p.contains("inline") { &own.min_w } else { &own.min_h }).is_auto() && own.display != Display::None && !matches!(own.position, Position::Absolute | Position::Fixed) {
        let mut up = d.d.flat_parent(n);
        while d.d.el(up).is_some() && d.st.style_of(&d.d, up).display == Display::Contents {
            up = d.d.flat_parent(up);
        }
        // Nor does it where nothing is shown.
        let gone = std::iter::successors(Some(up), |&n| Some(d.d.flat_parent(n))).take_while(|&n| d.d.el(n).is_some()).any(|n| d.st.style_of(&d.d, n).display == Display::None);
        if !gone && d.d.el(up).is_some() && matches!(d.st.style_of(&d.d, up).display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid) {
            return "auto".into();
        }
    }
    let b = ps.map_or_else(|| d.l.box_of(n), |p| d.l.part_of(n, p));
    let used = (geo && b != 0 && own.display != Display::None).then(|| {
        let e = &d.l.b[b as usize];
        let (px, py, pw, ph) = if e.cp == 0 {
            (0., 0., d.vw, d.vh)
        } else {
            let c = &d.l.b[e.cp as usize];
            // In a grid, it is the area that counts.
            match d.l.area(b) {
                Some([x, y, w, h]) => (c.bw[3] + x, c.bw[0] + y, w, h),
                None => (c.bw[3], c.bw[0], c.w - c.bw[1] - c.bw[3], c.h - c.bw[0] - c.bw[2]),
            }
        };
        let abs = matches!(own.position, Position::Absolute | Position::Fixed);
        // How much is between the edges and those of what is around it.
        let gap = [e.y - py, px + pw - e.x - e.w, py + ph - e.y - e.h, e.x - px];
        let size = [ph, pw, ph, pw];
        let inset = if let Some((_, at, _)) = held {
            at
        } else if abs {
            std::array::from_fn(|i| own.inset[i].resolve(Some(size[i])).unwrap_or(gap[i] - e.m[i]))
        } else {
            let v = |i: usize, base: f32| if own.inset[i].is_auto() { None } else { Some(own.inset[i].px(base)) };
            let (t, r, bo, l) = (v(0, ph), v(1, pw), v(2, ph), v(3, pw));
            [t.or(bo.map(|x| -x)).unwrap_or(0.), r.or(l.map(|x| -x)).unwrap_or(0.), bo.or(t.map(|x| -x)).unwrap_or(0.), l.or(r.map(|x| -x)).unwrap_or(0.)]
        };
        let grid = d.l.grids.get(&b).filter(|_| matches!(own.display, Display::Grid | Display::InlineGrid)).cloned();
        let (w, h) = d.l.size(b);
        let mut m = d.l.margins(b);
        if abs {
            // Margins take what is left between two insets.
            let s = held.as_ref().map_or(&own, |h| &h.2);
            (0..4).filter(|&i| s.margin[i].is_auto() && !s.inset[i].is_auto() && !s.inset[(i + 2) % 4].is_auto()).for_each(|i| m[i] = gap[i] - inset[i]);
        }
        computed::Used { w, h, pad: e.pad, bw: e.bw, m, inset, grid, line: matches!(e.kind, crate::layout::Kind::Inline) }
    });
    let v = computed::value(&own, p, used.as_ref());
    if ps.is_none() && p == "content" && v == "none" {
        // That is only different where there is something before or after an element.
        return "normal".into();
    }
    whole_urls(d, v)
}
/// Addresses in a value as they are without the page that it belongs to.
fn whole_urls(d: &Doc, v: String) -> String {
    if !v.contains("url(\"") {
        return v;
    }
    let mut it = v.split("url(\"");
    let mut out = it.next().unwrap_or_default().to_string();
    for p in it {
        let (u, rest) = p.split_once('"').unwrap_or((p, ""));
        let u = if u.starts_with('#') || u.is_empty() { None } else { d.resolve(u) }.map_or(u.to_string(), |u| u.to_string());
        out += &format!("url(\"{u}\"{rest}");
    }
    out
}

fn inner_text(d: &mut Doc, n: NodeId) -> String {
    d.flush_style();
    // Of what is not shown, all there is.
    let mut up = if d.d.connected(n) { n } else { return d.d.text_content(n) };
    while up != 0 {
        if d.d.el(up).is_some() && d.st.style_of(&d.d, up).display == Display::None {
            return d.d.text_content(n);
        }
        up = d.d.flat_parent(up);
    }
    // `kept`: up to here spaces count, because of `white-space`.
    fn walk(d: &mut Doc, n: NodeId, pre: bool, out: &mut String, kept: &mut usize) {
        if let Data::Text(t) = &d.d.n(n).data {
            if pre {
                out.push_str(t);
                *kept = out.trim_end_matches('\n').len();
            } else {
                for c in t.chars() {
                    if c.is_ascii_whitespace() {
                        if !out.ends_with([' ', '\n']) && !out.is_empty() {
                            out.push(' ');
                        }
                    } else {
                        out.push(c);
                    }
                }
            }
            return;
        }
        if d.d.el(n).is_none() {
            return;
        }
        let tag = d.d.tag(n);
        if tag == "br" {
            out.push('\n');
            return;
        }
        let s = d.st.style_of(&d.d, n);
        if s.display == Display::None || matches!(tag, "script" | "style" | "noscript" | "template") {
            return;
        }
        let block = !matches!(s.display, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::Contents | Display::Cell);
        let brk = |out: &mut String, kept: usize| {
            while out.len() > kept && out.ends_with(' ') {
                out.pop();
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        };
        if block {
            brk(out, *kept);
        }
        for c in d.d.flat_children(n) {
            walk(d, c, s.ws_pre, out, kept);
        }
        if block {
            brk(out, *kept);
        } else if s.display == Display::Cell {
            out.push('\t');
        }
    }
    let (mut o, mut kept) = (String::new(), 0);
    let s = d.st.style_of(&d.d, n);
    for c in d.d.flat_children(n) {
        walk(d, c, s.ws_pre, &mut o, &mut kept);
    }
    let end = o.trim_end_matches(['\n', ' ', '\t']).len().max(kept);
    o[..end].trim_start_matches('\n').to_string()
}

/// Byte offset of a UTF-16 index.
fn utf16_at(s: &str, i: usize) -> usize {
    let mut n = 0;
    for (b, c) in s.char_indices() {
        if n >= i {
            return b;
        }
        n += c.len_utf16();
    }
    s.len()
}

/// Returns whether there is a script to run now.
pub fn set_attr(h: &Host, n: NodeId, k: &str, v: &str) -> bool {
    let mut d = h.doc.borrow_mut();
    d.d.set_attr(n, k, v);
    match k {
        "nonce" => drop(d.d.nonces.remove(&n)),
        "style" => d.judge_style(n, true),
        _ => {}
    }
    let script = matches!(k, "src" | "href" | "xlink:href") && d.d.tag(n) == "script" && d.script_src(n).is_some() && d.d.connected(n);
    d.attr_changed(n, k);
    drop(d);
    let mut s = h.s.borrow_mut();
    s.epoch += 1;
    if script && !s.started.contains(&n) {
        s.inserted.push((n, bind::world()));
        return true;
    }
    false
}

pub fn after_insert(h: &Host, l: &[NodeId]) -> u32 {
    let mut flags = 0;
    let mut d = h.doc.borrow_mut();
    let mut s = h.s.borrow_mut();
    s.epoch += 1;
    let any_custom = !d.d.defined.is_empty();
    let hides = d.csp.get().hides();
    for &r in l {
        if !d.d.connected(r) {
            continue;
        }
        let p = d.d.n(r).parent;
        d.style_text(p);
        // A script that was empty until now.
        if d.d.tag(p) == "script" && !s.started.contains(&p) && !s.parser.as_ref().is_some_and(|x| x.holds(p)) {
            s.inserted.push((p, bind::world()));
            flags |= 1;
        }
        let mut stack = vec![r];
        while let Some(n) = stack.pop() {
            if let Some(e) = d.d.el(n) {
                let (tag, sh) = (e.tag, e.shadow);
                if s.auto == 0 && d.d.attr(n, "autofocus").is_some() {
                    s.auto = n;
                }
                match tag.as_str() {
                    "script" => {
                        s.inserted.push((n, bind::world()));
                        flags |= 1;
                    }
                    "img" | "video" | "audio" | "iframe" | "object" | "embed" | "input" | "source" | "style" | "link" | "base" | "meta" => {
                        d.discover_one(n);
                        if tag.as_str() == "iframe" && !h.privileged && super::frames::empty(&d, n) {
                            s.inserted.push((n, bind::world()));
                            flags |= 1;
                        }
                    }
                    t if any_custom && t.contains('-') => flags |= 2,
                    _ => {}
                }
                if hides {
                    d.hide_nonce(n);
                }
                if sh != 0 {
                    stack.push(sh);
                }
            }
            let at = stack.len();
            stack.extend(d.d.children(n));
            stack[at..].reverse();
        }
    }
    flags
}
pub fn before_remove(h: &Host, n: NodeId) {
    let mut d = h.doc.borrow_mut();
    let p = d.d.n(n).parent;
    d.style_text(p);
    let mut c = n;
    while c != 0 {
        if matches!(d.d.tag(c), "style" | "link") {
            d.sheets_dirty = true;
            break;
        }
        c = d.d.next_in(c, n);
    }
    let mut s = h.s.borrow_mut();
    s.epoch += 1;
    s.orphans.push(n);
}

fn source_bitmap(h: &Host, n: NodeId) -> Option<(std::sync::Arc<Bitmap>, bool)> {
    if let Some(c) = h.s.borrow().canvases.get(&n) {
        return Some((std::sync::Arc::new(c.c.bm.clone()), c.tainted));
    }
    if let Some(e) = h.s.borrow().players.get(&n) {
        return h.doc.borrow_mut().imgs.full(n).map(|b| (b, e.foreign.load(Ordering::Relaxed)));
    }
    let mut d = h.doc.borrow_mut();
    let foreign = !d.imgs.open(n);
    d.imgs.full(n).map(|b| (b, foreign))
}

pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { T[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    o
}

fn path_len(p: &str, at: f64) -> Vec<f64> {
    let poly = Path::parse(p).flatten(&Mat::ID);
    let (mut len, mut pt) = (0f64, None);
    for q in &poly {
        // The way back to where a closed one began is a part of it.
        let back = match (q.0.first(), q.0.last()) { (Some(a), Some(z)) if q.1 && a != z => vec![*z, *a], _ => vec![] };
        for w in q.0.windows(2).chain(back.windows(2)) {
            let l = ((w[1].0 - w[0].0) as f64).hypot((w[1].1 - w[0].1) as f64);
            if pt.is_none() && at >= 0. && len + l >= at {
                let k = if l > 0. { ((at - len) / l) as f32 } else { 0. };
                pt = Some((w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k));
            }
            len += l;
        }
    }
    let p = pt.or(poly.last().and_then(|q| if q.1 { q.0.first() } else { q.0.last() }.copied())).unwrap_or((0., 0.));
    vec![len, p.0 as f64, p.1 as f64]
}

/// Session (`k` 0) or local (`k` 1) storage of this origin.
fn stored<R>(h: &Host, k: u32, f: impl FnOnce(&storage::Map) -> R) -> R {
    let (o, lasts) = store(h, k);
    if lasts { storage::local(&o, f) } else { f(h.sessions.lock().unwrap().entry(o).or_default()) }
}
/// Changes it, see `storage::store_local`.
fn restore(h: &Host, k: u32, key: Option<&str>, value: Option<&str>) -> bool {
    let (o, lasts) = store(h, k);
    let of = if lasts { ports::store_of(&o) } else { session_of(h, &o) };
    let heard = ports::heard(&of);
    let old = key.filter(|_| heard).and_then(|x| stored(h, k, |m| m.get(x).cloned()));
    if heard && key.is_none() && stored(h, k, |m| m.is_empty()) {
        return true;
    }
    let ok = if lasts { storage::store_local(&o, key, value) } else { storage::change(h.sessions.lock().unwrap().entry(o).or_default(), key, value) };
    if ok && heard && (key.is_none() || old.as_deref() != value) {
        let url = h.doc.borrow().url.to_string();
        ports::tell(&of, Some(h), |gen| Msg::Stored { gen, session: k == 0, key: key.map(Into::into), old: old.clone(), new: value.map(Into::into), url: url.clone() });
    }
    ok
}
/// Who hears of the session storage: only pages of the same tab.
fn session_of(h: &Host, o: &str) -> String {
    format!("{:p}{o}", std::sync::Arc::as_ptr(&h.sessions))
}
/// Its name, and whether it is the one that lasts.
pub fn store(h: &Host, k: u32) -> (String, bool) {
    let (o, part) = (h.origin(), h.part());
    // Pages without an origin have nothing that lasts.
    let lasts = k == 1 && !(o == "null" && h.within.is_some());
    // What a foreign frame gets to remember is kept apart for each site it is part of.
    let o = if part.is_empty() { o } else { format!("{o}^{part}") };
    (o, lasts)
}

/// Whether script may give the document this address (`pushState`): only one of the origin that it has. An
/// address that tells no origin (`file:`, `about:`, `blob:`) may differ in nothing but what follows the path.
fn own_place(h: &Host, n: &Url) -> bool {
    let d = h.doc.borrow();
    let u = &d.url;
    let same = n.scheme == u.scheme && n.opaque == u.opaque && n.host == u.host && n.port == u.port;
    if n.is_http() {
        // A frame without an address of its own has the origin of the page that made it.
        return same || d.from.as_ref().is_some_and(|f| f.origin() == n.origin());
    }
    same && n.path == u.path && (n.query == u.query || n.scheme == "file")
}

/// Files on their way to another thread go by a ticket that only the message has, as long as they wait there
/// (`given::put`). Their numbers run from one on for the whole process: by those, a page could ask for a file
/// that the user has given to another one.
static TICKETS: std::sync::Mutex<Vec<(Instant, f64, u32)>> = std::sync::Mutex::new(vec![]);
/// The ticket for a file that this document has, or 0.
fn file_send(h: &Host, no: u32) -> f64 {
    if !h.given.borrow().contains_key(&no) {
        return 0.;
    }
    files::send(h, no);
    let t = ports::ticket();
    let mut l = TICKETS.lock().unwrap();
    l.retain(|w| w.0.elapsed() < std::time::Duration::from_secs(600));
    if l.len() >= crate::given::MOST {
        l.remove(0);
    }
    l.push((Instant::now(), t, no));
    t
}
/// The number of the file that a ticket is for, which this document has from now on, or 0.
fn file_take(h: &Host, t: f64) -> u32 {
    let no = TICKETS.lock().unwrap().iter().find(|w| w.1 == t).map(|w| w.2);
    no.map_or(0, |no| files::take(h, no))
}

// ---------------------------------------------------------------- primitives

/// Adds functions to `$o`. `$h` is the host in all of them.
macro_rules! prims {
    ($o:ident, $cx:ident, $h:ident; $($name:ident |$($a:ident : $t:ty),*| $body:expr;)*) => {
        const L: &[bind::Entry] = &[$({
            #[allow(unused, clippy::redundant_closure_call)]
            fn f<'a, 'js>(cx: &'a Ctx<'js>, $h: &'a Rc<Host>, a: &'a bind::Argv<'a>) -> rquickjs::Result<bind::Raw> {
                let mut i = 0;
                let r = (|$($a: $t),*| $body)($({ let v = <$t as bind::Arg>::arg(cx, a, i)?; i += <$t as bind::Arg>::PLACES; v }),*);
                bind::Ret::ret(r, cx)
            }
            unsafe extern "C" fn c(cx: *mut qjs::JSContext, this: bind::Raw, n: std::ffi::c_int, v: *mut bind::Raw) -> bind::Raw {
                bind::run(cx, this, n, v, |x, a| f(&x.cx, &x.h, a))
            }
            bind::fun(concat!(stringify!($name), "\0"), 0, c)
        }),*];
        let _ = ($cx, $h);
        bind::add($o, L)?;
    };
}
pub(super) use prims;

fn home(cx: &Ctx) -> rquickjs::Result<&'static bind::Home> {
    bind::home(cx.as_raw().as_ptr()).ok_or(Error::Unknown)
}
fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>) -> rquickjs::Result<Object<'js>> {
    let o = Object::new(cx.clone())?;
    o.set("doc", h.doc.borrow().d.root)?;
    o.set("ua", crate::net::USER_AGENT)?;
    o.set("system", crate::net::PLATFORM)?;
    o.set("cores", std::thread::available_parallelism().map_or(2, |n| n.get()))?;
    o.set("headless", h.headless)?;
    o.set("priv", h.privileged)?;
    o.set("inWorker", Nul(h.worker.as_ref().map(|w| w.name.clone())))?;
    o.set("win", h.win)?;
    o.set("above", h.within.iter().flat_map(|w| w.above.iter().map(|a| a.0)).collect::<Vec<_>>())?;
    o.set("ancestors", h.within.iter().flat_map(|w| w.above.iter().map(|a| a.1.origin())).collect::<Vec<_>>())?;
    o.set("frameName", h.within.as_ref().map_or_else(|| h.far.name.borrow().clone(), |w| w.name.clone()))?;
    let f = Object::new(cx.clone())?;
    bind::add(&f, nodes::LIST)?;
    bind::add(&f, nodes::HIDE)?;
    o.set("F", f)?;
    tree(cx, h, &o)?;
    forms(cx, h, &o)?;
    geometry(cx, h, &o)?;
    styles(cx, h, &o)?;
    platform(cx, h, &o)?;
    canvas(cx, h, &o)?;
    super::webgl::install(cx, h, &o)?;
    media(cx, h, &o)?;
    webaudio(cx, h, &o)?;
    web_assembly(cx, h, &o)?;
    super::idb::install(cx, h, &o)?;
    super::serve::install(cx, h, &o)?;
    super::opfs::install(cx, h, &o)?;
    super::secret::install(cx, h, &o)?;
    super::wish::install(cx, h, &o)?;
    super::rtc::install(cx, h, &o)?;
    super::stream::install(cx, h, &o)?;
    Ok(o)
}

fn tree<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        // The symbol for the numbers of nodes, all wrappers and some functions, for `nodes`.
        link |c: Ctx<'js>, l: Rest<Value<'js>>| home(&c).map(|x| drop(x.web.set(Web::new(&c, &l.0))));
        // What `MutationObserver`s want to know about a node, and where they asked about a change.
        // 128 asks for the pointer: false if a sandbox does not leave it to this frame, as `dom.js` cannot know.
        observed |c: Ctx<'js>, n: u32, what: u32| {
            let may = what as u8 != 128 || h.allowed(|a| a.lock);
            if may { h.observe(n, what as u8, worlds::number(&c)) }
            may
        };
        askers |c: Ctx<'js>, n: u32, what: u32| Nul(match worlds::number(&c) {
            0 => h.askers(n, what),
            w => h.worlds.list().iter().find(|x| x.no == w).and_then(|x| h.askers_in(&x.observed.borrow(), n, what)),
        });
        // What the worlds in a document have to say to each other.
        far |c: Ctx<'js>, w: u32, name: T, l: Vec<Value<'js>>| h.worlds.far(&h, &c, w, name.0, l);
        hearers |c: Ctx<'js>, t: T| Nul(h.worlds.hearers(&c, t.0));
        asks |c: Ctx<'js>, bits: u32| h.worlds.observes(&h, &c, bits);
        askWorlds |what: u32| h.worlds.askers(what);
        closed |n: u32| h.worlds.closed(n);
        hides |n: u32, from: u32| h.worlds.hides(&h.doc.borrow().d, n, from);
        // A symbol that no script gets to see, whatever it does with the objects that have it.
        secret |c: Ctx<'js>, name: T| {
            let name = std::ffi::CString::new(&*name.0)?;
            // SAFETY: `c` holds the lock of the runtime, and the new symbol belongs to the `Value`.
            Ok::<_, rquickjs::Error>(unsafe { Value::from_raw(c.clone(), qjs::JS_NewPrivateSymbol(c.as_raw().as_ptr(), name.as_ptr())) })
        };
        others |c: Ctx<'js>| home(&c).and_then(|x| Ok(x.web()?.others.set(true)));
        // Words of an attribute. For what is no word: 1 if it is empty, else 2.
        badWord |w: T| if w.0.is_empty() { 1 } else if w.0.contains(['\t', '\n', '\u{c}', '\r', ' ']) { 2 } else { 0 };
        hasWord |n: u32, k: T, w: T| h.doc.borrow().d.attr(n, k.0).is_some_and(|v| v.split_ascii_whitespace().any(|x| x == w.0));
        wordList |c: Ctx<'js>, n: u32, k: T| bind::js(&c, nodes::word_list(h.doc.borrow().d.attr(n, k.0).unwrap_or("")));
        // The word at a place, or how many there are.
        wordAt |c: Ctx<'js>, n: u32, k: T, i: i32| {
            let d = h.doc.borrow();
            let l = nodes::word_list(d.d.attr(n, k.0).unwrap_or(""));
            if i < 0 { bind::js(&c, l.len()) } else { bind::js(&c, l.get(i as usize).copied()) }
        };
        words |n: u32, k: T, l: T, add: bool| Nul(nodes::words(h.doc.borrow().d.attr(n, k.0), l.0, add));
        type |n: u32| nodes::kind(&h.doc.borrow().d, n);
        undetectable |v: Value<'js>| { crate::page::compile::undetectable(&v); v };
        ns |n: u32| h.doc.borrow().d.el(n).map_or(0, |e| e.ns as u32);
        tag |n: u32| h.doc.borrow().d.tag(n);
        host |n: u32| if let Data::Shadow { host } = h.doc.borrow().d.n(n).data { host } else { 0 };
        parent |n: u32| h.doc.borrow().d.n(n).parent;
        first |n: u32| h.doc.borrow().d.n(n).first;
        last |n: u32| h.doc.borrow().d.n(n).last;
        prev |n: u32| h.doc.borrow().d.n(n).prev;
        next |n: u32| h.doc.borrow().d.n(n).next;
        kids |n: u32| h.doc.borrow().d.children(n).collect::<Vec<u32>>();
        elems |n: u32| { let d = h.doc.borrow(); d.d.children(n).filter(|&c| d.d.el(c).is_some()).collect::<Vec<u32>>() };
        tree |n: u32| {
            let d = h.doc.borrow();
            let (mut out, mut st) = (vec![], vec![n]);
            while let Some(n) = st.pop() {
                out.push(n);
                st.extend(d.d.children(n));
                if let Some(e) = d.d.el(n) {
                    st.extend([e.shadow, e.content].into_iter().filter(|&x| x != 0));
                }
            }
            out
        };
        contains |a: u32, b: u32| h.doc.borrow().d.contains(a, b);
        // Where `NodeIterator`s are: the node, and whether they are before it.
        walk |k: u32, root: u32, at: u32, before: bool| {
            let l = &mut h.doc.borrow_mut().d.walks;
            l.retain(|w| w.k != k);
            // Those that nobody goes on with drop out at the front.
            if l.len() == 16 { l.remove(0); }
            if at != 0 { l.push(Walk { k, root, at, before }); }
        };
        walked |k: u32| Nul(h.doc.borrow().d.walks.iter().find(|w| w.k == k).map(|w| vec![w.at, w.before as u32]));
        wrong |p: u32, n: u32, b: u32, old: u32| nodes::wrong(&h.doc.borrow().d, p, n, b, old);
        same |a: u32, b: u32| h.doc.borrow().d.same(a, b);
        // The ends of ranges, by their numbers: they move with the document.
        spot |k: u32, a: u32, i: u32, b: u32, j: u32| {
            let (l, ends) = (&mut h.doc.borrow_mut().d.spots, [(a, i), (b, j)]);
            match l.binary_search_by_key(&k, |s| s.k) {
                Ok(at) => l[at].ends = ends,
                Err(at) => l.insert(at, Spot { k, ends }),
            }
        };
        spotAt |k: u32| {
            let l = &h.doc.borrow().d.spots;
            Nul(l.binary_search_by_key(&k, |s| s.k).ok().map(|at| { let [a, b] = l[at].ends; vec![a.0, a.1, b.0, b.1] }))
        };
        unspot |k: u32| {
            let l = &mut h.doc.borrow_mut().d.spots;
            if let Ok(at) = l.binary_search_by_key(&k, |s| s.k) { l.remove(at); }
        };
        shift |n: u32, lo: u32, hi: u32, to: u32, at: u32| h.doc.borrow_mut().d.shift(n, lo, hi, to, at);
        // Which of two places in one tree comes first.
        places |a: u32, i: u32, b: u32, j: u32| nodes::places(&h.doc.borrow().d, (a, i), (b, j));
        // What a document of a script is: the type and the address. Then these nodes, not in any document, belong to it.
        docIs |n: u32, kind: T, url: T| { h.doc.borrow_mut().d.docs.insert(n, crate::dom::Doc { kind: kind.0.into(), url: url.0.into() }); };
        docKind |c: Ctx<'js>, n: u32, url: bool| bind::js(&c, Nul(h.doc.borrow().d.docs.get(&n).map(|d| if url { &*d.url } else { &*d.kind })));
        home |n: u32, doc: u32| {
            let d = &mut h.doc.borrow_mut().d;
            if doc == d.root { d.homes.remove(&n); } else { d.homes.insert(n, doc); }
        };
        docOf |n: u32| h.doc.borrow().d.doc_of(n);
        inXml |n: u32| h.doc.borrow().d.in_xml(n);
        createDoctype |t: T| { let n = h.doc.borrow_mut().d.alloc(Data::Doctype(t.0.into())); h.s.borrow_mut().orphans.push(n); n };
        // Makes this text a CDATA section, this comment an instruction for `to`, and gives this element its namespace.
        asCdata |n: u32| { h.doc.borrow_mut().d.odd.insert(n, Odd::Cdata); };
        asPi |n: u32, to: T| { h.doc.borrow_mut().d.odd.insert(n, Odd::Pi(to.0.into())); };
        piTo |c: Ctx<'js>, n: u32| bind::js(&c, match h.doc.borrow().d.odd.get(&n) { Some(Odd::Pi(t)) => &**t, _ => "" });
        named |n: u32, space: T, prefix: T| { h.doc.borrow_mut().d.odd.insert(n, Odd::Name { space: space.0.into(), prefix: prefix.0.into() }); };
        // The namespace of an attribute, and the full name of the one with a namespace and a name without prefix.
        attrSpace |c: Ctx<'js>, n: u32, k: T| bind::js(&c, h.doc.borrow().d.attr_space(n, k.0));
        attrIn |c: Ctx<'js>, n: u32, space: T, k: T| {
            let b = h.doc.borrow();
            let l = b.d.el(n).map_or(&[][..], |e| &e.attrs);
            let own = |a: &str| { let s = b.d.attr_space(n, a); s == space.0 && if s.is_empty() { a == k.0 } else { a.split_once(':').map_or(a, |x| x.1) == k.0 } };
            bind::js(&c, Nul(l.iter().map(|a| a.0.as_str()).find(|a| own(a))))
        };
        setSpace |n: u32, k: T, space: T| {
            let (d, k) = (&mut h.doc.borrow_mut().d, Atom::new(k.0));
            if d.attr_space(n, k.as_str()) != space.0 {
                let l = d.spaces.entry(n).or_default();
                l.retain(|x| x.0 != k);
                l.push((k, space.0.into()));
            }
        };
        // Elements below `n` by namespace and name, where `*` is any: with the name as it was written if there is no namespace.
        byNames |c: Ctx<'js>, n: u32, any: bool, space: T, k: T, p: Value<'js>| {
            let l = nodes::by_names(&h.doc.borrow().d, n, Some(space.0).filter(|_| any), k.0);
            home(&c).and_then(|x| x.list(&l, p.as_raw()))
        };
        prefixed | | h.doc.borrow().d.odd.values().any(|o| matches!(o, Odd::Name { prefix, .. } if !prefix.is_empty()));
        connected |n: u32| h.doc.borrow().d.connected(n);
        rootOf |n: u32, c: Rest<bool>| h.doc.borrow().d.root_of(n, c.0.first() == Some(&true));
        order |a: u32, b: u32| h.doc.borrow().d.order(a, b) as i32;
        byId |s: T| h.doc.borrow().d.by_id(&s.0);
        attr |c: Ctx<'js>, n: u32, k: T| bind::js(&c, Nul(h.doc.borrow().d.attr(n, k.0)));
        attrs |n: u32| h.doc.borrow().d.el(n).map_or(vec![], |e| e.attrs.iter().flat_map(|(k, v)| [k.as_str().to_string(), v.to_string()]).collect::<Vec<String>>());
        setAttr |n: u32, k: T, v: T| set_attr(&h, n, k.0, v.0);
        // The `style` attribute from a script that has the style itself in hand: no policy has anything against that.
        setCss |n: u32, v: T| {
            let mut d = h.doc.borrow_mut();
            d.d.set_attr(n, "style", v.0);
            d.d.barred.remove(&n);
            d.attr_changed(n, "style");
            h.s.borrow_mut().epoch += 1;
        };
        nonce |n: u32| h.doc.borrow().d.nonce(n).to_string();
        setNonce |n: u32, v: T| { h.doc.borrow_mut().d.nonces.insert(n, v.0.into()); };
        mayHandle |n: u32, k: T, t: T, tell: bool| {
            let mut d = h.doc.borrow_mut();
            // In a frame without scripts this is no code, even if the page around it wants that.
            let runs = h.allowed(|a| a.scripts);
            if !runs && !k.0.is_empty() {
                d.mute(n, k.0, Some(Mute::Stopped));
            }
            runs && d.may_handle(n, k.0, t.0, tell)
        };
        // A script has put something else in the place of what an attribute such as `onclick` says.
        mute |n: u32, k: T| h.doc.borrow_mut().mute(n, k.0, Some(Mute::Replaced));
        // Whether a text may become code. The browser's own scripts have asked in another way before `passEval`.
        mayEval |c: Ctx<'js>, v: Value<'js>| h.doc.borrow().csp.get().is_empty() || h.doc.borrow_mut().may_eval(false, &String::from_js(&c, v).unwrap_or_default());
        passEval |on: bool| h.passes.set(on);
        // The next text that becomes code is one of the page, and its first line counts as this one. 0: it is not.
        linesFrom |c: Ctx<'js>, n: i32, named: bool| {
            let u = named.then(|| h.doc.borrow().url.to_string());
            starts_at(&c, u.as_deref(), (if named { n } else { 1 }, 1), false);
        };
        // A text that a timer has been given is a script.
        runText |c: Ctx<'js>, t: S| {
            let u = h.doc.borrow().url.to_string();
            starts_at(&c, None, (1, 1), true);
            eval(&c, &h, &t.0, &u);
        };
        passed | | h.passes.replace(false);
        // Whether the page wants something trusted where text becomes markup or code: 2, or 1 if it only wants to be told.
        ttMode | | if bind::world() != 0 { 0 } else { h.doc.borrow().csp.strict() as u32 };
        // Something is not, at a place with a name. Whether that stops it.
        ttSink |k: T, v: T, at: Vec<String>| h.doc.borrow_mut().untrusted(k.0, v.0, at);
        // The same for the name of a policy, which there has been before if `had`.
        ttPolicy |k: T, had: bool, at: Vec<String>| h.doc.borrow_mut().bad_policy(k.0, had, at);
        // For which world the next call does something, see `bind::next_for`.
        actFor |w: u32| bind::next_for(w);
        // What the `style` attribute says, if the policy of the page lets it say something.
        css |n: u32| h.doc.borrow().d.style(n).unwrap_or("").to_string();
        sheetBarred |n: u32| h.doc.borrow_mut().sheet_barred(n);
        removeAttr |n: u32, k: T| {
            let mut d = h.doc.borrow_mut();
            d.d.remove_attr(n, &k.0);
            if k.0 == "nonce" {
                d.d.nonces.remove(&n);
            }
            d.attr_changed(n, &k.0);
            h.s.borrow_mut().epoch += 1;
        };
        create |t: T, ns: u32| {
            let n = h.doc.borrow_mut().d.element(&t.0, [Ns::Html, Ns::Svg, Ns::MathMl, Ns::Other][ns.min(3) as usize]);
            h.s.borrow_mut().orphans.push(n);
            n
        };
        createText |t: T| { let n = h.doc.borrow_mut().d.text(&t.0); h.s.borrow_mut().orphans.push(n); n };
        createComment |t: S| { let n = h.doc.borrow_mut().d.alloc(Data::Comment(t.0.into())); h.s.borrow_mut().orphans.push(n); n };
        createFragment | | { let n = h.doc.borrow_mut().d.alloc(Data::Fragment); h.s.borrow_mut().orphans.push(n); n };
        // A copy for the document `to`, or with 0 for the one that `n` is in. With -1 it is only there to be looked at, and
        // its attributes are no handlers.
        clone |cx_: Ctx<'js>, n: u32, deep: bool, to: i32| {
            let mut on = vec![];
            let c = {
                let d = &mut h.doc.borrow_mut().d;
                let c = d.clone_with(n, deep, &mut on);
                let doc = if to > 0 { to as u32 } else { d.doc_of(n) };
                if doc != d.root && doc != n {
                    d.homes.insert(c, doc);
                }
                c
            };
            h.shaded();
            h.copy_started(n, c);
            h.s.borrow_mut().orphans.push(c);
            if to >= 0 {
                handle(&cx_, &h, on);
            }
            c
        };
        // A tree for another window of this origin, or a copy of it, as bytes and the nodes in it; and the same back
        // from what has come (`moves`), with the attributes that are handlers and whether there are shadow trees.
        pack |c: Ctx<'js>, n: u32| { let (b, l) = moves::pack(&h, n, Much::All); List((Buf(b), l)).into_js(&c) };
        look |n: u32, all: bool| Buf(moves::pack(&h, n, if all { Much::All } else { Much::Top }).0);
        copyOf |n: u32, deep: bool| Buf(moves::copy(&h, n, deep));
        unpack |c: Ctx<'js>, b: Buf| moves::unpack(&h, &b.0).map(|(l, on, s)| List((l, on.into_iter().map(List).collect::<Vec<_>>(), s)).into_js(&c)).transpose().map(Nul);
        // The same as `same` and `wrong` for a node that is only there as such bytes.
        sameAs |n: u32, b: Buf| moves::with(&h, &b.0, |d, m| d.same(n, m)).unwrap_or(false);
        wrongAs |p: u32, b: Buf, before: u32, old: u32| moves::with(&h, &b.0, |d, m| nodes::wrong(d, p, m, before, old)).unwrap_or(1);
        // Whether the frame of a window, or one around it, is in a tree.
        frameIn |n: u32, win: u32| moves::frame_within(&h, n, win);
        // The element has come from a window where there is a class for its name.
        customToo |t: T| { let (mut d, t) = (h.doc.borrow_mut(), Atom::new(t.0)); if !d.d.defined.contains(&t) { d.d.define(t) } };
        insert |p: u32, l: Vec<u32>, before: u32| {
            {
                let mut d = h.doc.borrow_mut();
                for &n in &l {
                    d.d.insert(p, n, before);
                }
            }
            after_insert(&h, &l)
        };
        put |c: Ctx<'js>, p: u32, n: u32, b: u32| match nodes::put(&h, p, n, b) { Ok(l) => bind::js(&c, l), Err(i) => bind::js(&c, i) };
        // Lists of wrappers: from numbers, from values, the children, and what a selector finds.
        // They are a `NodeList` or have the prototype `p`.
        nodes |c: Ctx<'js>, l: Vec<u32>, p: Value<'js>| home(&c).and_then(|x| x.list(&l, p.as_raw()));
        list |c: Ctx<'js>, l: bind::Items, p: Value<'js>| home(&c).and_then(|x| x.list_of(l, p.as_raw()));
        childList |c: Ctx<'js>, n: u32, all: bool, p: Value<'js>| {
            let l: Vec<u32> = { let d = h.doc.borrow(); d.d.children(n).filter(|&c| all || d.d.el(c).is_some()).collect() };
            home(&c).and_then(|x| x.list(&l, p.as_raw()))
        };
        found |c: Ctx<'js>, n: u32, s: T, p: Value<'js>| {
            let l = selectors(&h, s.0).map_or(vec![], |l| select::query(&h.doc.borrow().d, n, &l, false));
            home(&c).and_then(|x| x.list(&l, p.as_raw()))
        };
        remove |n: u32| { before_remove(&h, n); h.doc.borrow_mut().d.detach(n) };
        clear |n: u32| {
            let l: Vec<u32> = h.doc.borrow().d.children(n).collect();
            for c in l {
                before_remove(&h, c);
                h.doc.borrow_mut().d.detach(c);
            }
        };
        text |n: u32| h.doc.borrow().d.text_content(n);
        data |c: Ctx<'js>, n: u32| match &h.doc.borrow().d.n(n).data { Data::Text(s) | Data::Comment(s) => bind::js(&c, &**s), Data::Doctype(s) => bind::js(&c, &**s), _ => bind::js(&c, "") };
        // The text of a node is now `s`: `come` characters have come to `at`, where `gone` were.
        setData |n: u32, s: T, at: u32, gone: u32, come: u32| {
            let mut d = h.doc.borrow_mut();
            d.d.splice_text(n, at, gone, come, &s.0);
            let p = d.d.n(n).parent;
            d.style_text(p);
        };
        html |n: u32, outer: Rest<bool>| { let mut s = String::new(); h.doc.borrow().d.serialize(n, outer.0.first() == Some(&true), &mut s); s };
        innerText |n: u32| inner_text(&mut h.doc.borrow_mut(), n);
        // `shades`: templates can be shadow trees.
        parse |cx_: Ctx<'js>, n: u32, s: T, shades: Rest<bool>| {
            let (f, fresh) = {
                let mut d = h.doc.borrow_mut();
                let (tag, ns) = d.d.el(n).map_or(("body", Ns::Html), |e| (e.tag.as_str(), e.ns));
                d.d.fresh.clear();
                let f = Parser::parse_fragment(&mut d.d, tag, ns, &s.0, shades.0.first() == Some(&true));
                let fresh = std::mem::take(&mut d.d.fresh);
                if !d.csp.get().is_empty() {
                    let l: Vec<u32> = fresh.iter().copied().filter(|&n| d.d.attr(n, "style").is_some()).collect();
                    l.into_iter().for_each(|n| d.judge_style(n, true));
                }
                (f, fresh)
            };
            h.shaded();
            h.mark_started(f);
            h.s.borrow_mut().orphans.push(f);
            let on: Vec<u32> = { let d = h.doc.borrow(); fresh.into_iter().filter(|&n| d.d.el(n).is_some_and(|e| e.attrs.iter().any(|a| a.0.as_str().starts_with("on")))).collect() };
            if !on.is_empty() {
                call::<_, ()>(&cx_, &h, "handlers", (on,));
            }
            f
        };
        xml |n: u32| { let mut s = String::new(); h.doc.borrow().d.xml(n, None, &mut s); s };
        // Scripts in here may run after all.
        unstart |n: u32| {
            let (d, mut s, mut c) = (h.doc.borrow(), h.s.borrow_mut(), n);
            while c != 0 {
                s.started.remove(&c);
                c = d.d.next_in(c, n);
            }
        };
        // The text is read as XML if there are two arguments, and as nothing if the second is false. With three
        // it is HTML whose templates can be shadow trees.
        parseDoc |cx_: Ctx<'js>, s: S, xml: Rest<bool>| {
            // Built in the same arena, with the live document's root and id index put aside.
            let mut d = h.doc.borrow_mut();
            let r = d.d.alloc(Data::Document);
            let (root, ids, quirks) = (std::mem::replace(&mut d.d.root, r), std::mem::take(&mut d.d.ids), (d.d.quirks, d.d.thin));
            let html = match xml.0[..] {
                [] | [_, _, ..] => Some(s.0),
                [false] => None,
                [true] => crate::html::parse_xml(&mut d.d, s.0).err().map(|e| {
                    let l: Vec<u32> = d.d.children(r).collect();
                    for c in l {
                        d.d.detach(c);
                        d.d.free(c);
                    }
                    d.d.fresh.clear();
                    format!("<body><parsererror>This page contains the following errors: {e}</parsererror>")
                }),
            };
            if let Some(t) = html {
                let mut p = Parser::new(t);
                if xml.0.len() > 1 {
                    p = p.with_shades();
                }
                p.scripting = false;
                while let crate::html::Step::Script(_) = p.run(&mut d.d) {}
            }
            (d.d.root, d.d.ids, (d.d.quirks, d.d.thin)) = (root, ids, quirks);
            // What is in there can come into the page as it is.
            let mut l = std::mem::take(&mut d.d.fresh);
            l.extend(std::mem::take(&mut d.d.late).iter().map(|x| x.0));
            l.iter().for_each(|&n| d.judge_style(n, false));
            // What can be code is looked for in all of it.
            let mut on = d.d.handlers(r);
            l.extend(on.iter().map(|x| x.0));
            l.into_iter().for_each(|n| d.judge_handlers(n, !h.allowed(|a| a.scripts)));
            if !d.d.mute.is_empty() {
                on = d.d.handlers(r);
            }
            drop(d);
            h.shaded();
            h.mark_started(r);
            h.s.borrow_mut().orphans.push(r);
            handle(&cx_, &h, on);
            r
        };
        query |n: u32, s: T, first: bool| Nul(selectors(&h, &s.0).map(|l| select::query(&h.doc.borrow().d, n, &l, first)));
        matches |n: u32, s: T| Nul(selectors(&h, &s.0).map(|l| select::matches_any(&l, &h.doc.borrow().d, n, select::Ctx { scope: n, ..Default::default() })));
        closest |n: u32, s: T| Nul(selectors(&h, &s.0).map(|l| {
            let d = h.doc.borrow();
            let mut c = n;
            while c != 0 && !(d.d.el(c).is_some() && select::matches_any(&l, &d.d, c, select::Ctx { scope: n, ..Default::default() })) {
                c = d.d.n(c).parent;
            }
            c
        }));
        customs |n: u32, below: Rest<bool>| nodes::customs(&h.doc.borrow().d, n, below.0.first() == Some(&true));
        // Returns the elements with that tag if that is quick, which it is not with shadow trees.
        define |s: T, deep: bool| {
            let (mut d, t) = (h.doc.borrow_mut(), Atom::new(s.0));
            d.d.define(t);
            Nul(d.d.named(Name::Tag(t)).filter(|_| !deep).map(|l| { let mut l = l.to_vec(); l.sort_by(|&a, &b| d.d.order(a, b)); l }))
        };
        shadow |n: u32| h.doc.borrow().d.el(n).map_or(0, |e| e.shadow);
        canHost |n: u32| h.doc.borrow().d.can_host(n);
        noShade |s: T| h.doc.borrow_mut().d.no_shade.push(Atom::new(s.0));
        // The bits of `dom::shade`; with `to` they change.
        shade |s: u32, to: Rest<u32>| {
            let mut d = h.doc.borrow_mut();
            if let (Some(h), Some(to)) = (d.d.shades.get_mut(&s), to.0.first()) { *h = *to as u8 }
            u32::from(d.d.shades.get(&s).copied().unwrap_or(0))
        };
        attachShadow |n: u32, how: u32| {
            let mut d = h.doc.borrow_mut();
            let s = d.d.attach(n, how as u8);
            d.sheets_dirty = true;
            h.s.borrow_mut().epoch += 1;
            h.worlds.close(s, how as u8 & crate::dom::shade::CLOSED != 0);
            s
        };
        slotOf |n: u32| nodes::slot_of(&h.doc.borrow().d, n);
        path |n: u32, composed: bool, rel: u32| nodes::path(&h.doc.borrow().d, n, composed, rel);
        seenFrom |n: u32, from: u32| nodes::seen_from(&h.doc.borrow().d, n, from);
        assigned |n: u32| h.doc.borrow().d.assigned(n);
        content |n: u32| h.doc.borrow().d.el(n).map_or(0, |e| e.content);
        touch |n: u32| h.doc.borrow_mut().d.touch(n);
        runInserted |c: Ctx<'js>| h.run_inserted(&c);
        // Any look at the window can lead here, also one of our own while the document is in use.
        newNames |c: Ctx<'js>| if h.doc.try_borrow_mut().is_ok() { h.name_ids(&c) };
        dynScript |n: u32| h.dyn_script(n);
        setAsync |n: u32, on: bool| h.set_async(n, on);
        curScript | | h.s.borrow().cur_script;
        epoch | | h.s.borrow().epoch;
        write |cx_: Ctx<'js>, s: S| h.write(&h.worlds.at(&cx_, 0), &s.0);
        openDoc | | h.open();
        closeDoc | | h.close_text();
        quirks | | h.doc.borrow().d.quirks;
        ready | | h.ready_state();
        listens |c: Ctx<'js>, t: S| {
            h.worlds.listens(&c, &t.0);
            if t.0 == "storage" && h.worker.is_none() && h.origin() != "null" {
                // The browser only tells those who have it.
                let (o, _) = store(&h, 1);
                storage::local(&o, |_| ());
                ports::hear(&c, &h, session_of(&h, &o));
                ports::hear(&c, &h, ports::store_of(&o));
            }
            h.s.borrow_mut().listens.insert(t.0);
        };
    }
    Ok(())
}

fn forms<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        value |n: u32| select::control_value(&h.doc.borrow().d, n);
        setValue |n: u32, v: S| input::set_value(&mut h.doc.borrow_mut(), n, &v.0);
        resetControl |n: u32| {
            let mut d = h.doc.borrow_mut();
            let opts = super::forms::options(&d.d, n);
            for n in opts.into_iter().chain([n]) {
                if let Some(e) = d.d.el_mut(n) { (e.value, e.checked, e.sel) = (None, None, (0, 0)) }
                d.d.tried.retain(|&t| t != n);
                d.d.touch(n);
            }
            d.d.relayout = true;
        };
        checked |n: u32| select::is_checked(&h.doc.borrow().d, n);
        setChecked |n: u32, v: bool| input::set_checked(&mut h.doc.borrow_mut(), n, v);
        options |n: u32| super::forms::options(&h.doc.borrow().d, n);
        selected |n: u32| super::forms::selected_option(&h.doc.borrow().d, n);
        formOf |n: u32| h.doc.borrow().d.form_of(n);
        select |n: u32, opt: u32| input::select_option(&mut h.doc.borrow_mut(), n, opt);
        sel |n: u32| {
            let d = h.doc.borrow();
            let v = select::control_value(&d.d, n);
            let u = |c: usize| v.chars().take(c).map(char::len_utf16).sum::<usize>() as u32;
            d.d.el(n).map_or(vec![0, 0, 0], |e| vec![u(e.sel.0.min(e.sel.1)), u(e.sel.0.max(e.sel.1)), (e.sel.1 < e.sel.0) as u32])
        };
        setSel |n: u32, a: f64, z: f64, back: bool| {
            let mut d = h.doc.borrow_mut();
            let v = select::control_value(&d.d, n);
            let c = |i: f64| v[..utf16_at(&v, i.max(0.) as usize)].chars().count();
            let (a, z) = (c(a), c(z));
            if let Some(e) = d.d.el_mut(n) { e.sel = if back { (z, a.min(z)) } else { (a.min(z), z) } }
            d.need_paint = true;
        };
        // All that script of this world has marked: how many places each name has, and those one after the other.
        marks |c: Ctx<'js>, names: Vec<String>, first: Vec<f64>, n: Vec<u32>, at: Vec<u32>| {
            let (world, mut d) = (worlds::number(&c), h.doc.borrow_mut());
            d.marks.retain(|m| m.world != world);
            let mut at = at.chunks_exact(4).map(|p| ((p[0], p[1]), (p[2], p[3])));
            for ((name, priority), n) in names.iter().zip(first).zip(n) {
                let places = at.by_ref().take(n as usize).collect();
                d.marks.push(super::doc::Marked { world, name: Atom::new(name), priority, places });
            }
            d.marks.sort_by(|a, b| a.priority.total_cmp(&b.priority));
            d.need_paint = true;
        };
        chosen | | { let s = h.doc.borrow().d.sel; if s.0 .0 == 0 { vec![] } else { vec![s.0 .0, s.0 .1, s.1 .0, s.1 .1] } };
        selSet |a: u32, i: u32, b: u32, j: u32| h.doc.borrow_mut().select((a, i), (b, j));
        hostOf |n: u32| caret::host_of(&h.doc.borrow().d, n);
        index |n: u32| caret::index(&h.doc.borrow().d, n);
        kidCount |n: u32| h.doc.borrow().d.children(n).count() as u32;
        // Where a step from a place leads: in what is edited, or on the page.
        step |n: u32, off: u32, how: S| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            let host = match caret::host_of(&d.d, n) { 0 => d.d.body(), x => x };
            let p = caret::step(&d, host, (n, off), &how.0, None);
            vec![p.0, p.1]
        };
        turned |n: u32, off: u32| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            caret::turned(&d, (n, off))
        };
        placeAt |x: f64, y: f64| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            let b = d.l.hit(&d.d, x as f32, y as f32);
            let host = caret::host_of(&d.d, d.l.owner(&d.d, b));
            let p = if host != 0 { Some(caret::near(&d, host, x as f32, y as f32)) } else { super::input::text_pos(&d, x as f32, y as f32) };
            p.map_or(vec![], |p| vec![p.0, p.1])
        };
        selText | | { let mut d = h.doc.borrow_mut(); d.flush(); d.selected_text() };
        settle |c: Ctx<'js>| {
            if !h.nested.get() && !h.below.get() {
                checkpoint(&c, &h);
            }
        };
        focus | | h.doc.borrow().d.focus;
        setFocus |c: Ctx<'js>, n: u32, scroll: bool, ring: u32| {
            // What cannot have the focus does not take it from others.
            if n != 0 && { let mut d = h.doc.borrow_mut(); d.flush(); !input::focusable(&d, n) } { return }
            let was = h.nested.replace(true);
            h.ui.borrow_mut().ring = (ring != 0).then_some(ring == 1);
            input::focus(&c, &h, n, scroll, false);
            h.nested.set(was);
            if h.within.is_some() && n != 0 && h.doc.borrow().d.focus == n && !h.doc.borrow().focused {
                h.send(Out::Wants(h.origin()));
            }
        };
        wantFocus | | if h.within.is_some() && !h.doc.borrow().focused { h.send(Out::Wants(h.origin())) };
        hasFocus | | h.doc.borrow().focused;
        click |c: Ctx<'js>, n: u32| {
            let was = h.nested.replace(true);
            input::click(&c, &h, n, None);
            h.nested.set(was);
        };
        address |c: Ctx<'js>, u: T| input::run_address(&c, &h, &u.0);
        // Only a pressed button can be held on to.
        captured | | h.s.borrow().capture;
        capture |n: u32| { let on = n == 0 || h.ui.borrow().buttons() != 0; if on { h.s.borrow_mut().capture = n } };
        off |n: u32| select::is_disabled(&h.doc.borrow().d, n);
        typed |n: u32| h.ui.borrow().typed.iter().any(|t| t.0 == n);
        tried |l: Vec<u32>| {
            let mut d = h.doc.borrow_mut();
            for n in l {
                if !d.d.tried.contains(&n) { d.d.tried.push(n) }
                d.d.touch(n);
            }
        };
        near |n: u32, v: f64| { let s = super::forms::Steps::of(&h.doc.borrow().d, n); s.near(if v.is_nan() { s.middle } else { v }) };
        stepped |n: u32, by: f64| super::forms::Steps::of(&h.doc.borrow().d, n).go(by);
        mixed |n: u32| select::is_mixed(&h.doc.borrow().d, n);
        setMixed |n: u32, on: bool| input::set_mixed(&mut h.doc.borrow_mut(), n, on);
        isModal |n: u32| h.doc.borrow().d.modal.contains(&n);
        pop |n: u32, on: bool, by: u32| {
            let mut d = h.doc.borrow_mut();
            d.d.pop.retain(|&m| m != n);
            if on { d.d.pop.push(n) }
            if on && by != 0 { d.d.opener.insert(n, by); } else { d.d.opener.remove(&n); }
            d.d.touch(n);
            d.d.relayout = true;
        };
        modal |n: u32, on: bool| {
            let mut d = h.doc.borrow_mut();
            d.d.modal.retain(|&m| m != n);
            if on { d.d.modal.push(n) }
            d.d.touch(n);
            d.d.relayout = true;
        };
    }
    Ok(())
}

/// How wide letters are together. What is one picture counts once.
fn breadth(l: &[crate::svg::Letter]) -> f64 {
    l.iter().enumerate().filter(|(i, q)| *i == 0 || l[i - 1].of != q.of).map(|(_, q)| q.w as f64).sum()
}
fn geometry<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        rect |n: u32| { let mut d = h.doc.borrow_mut(); d.flush(); let r = d.svg_box(n).map(|(r, m)| m.map_rect(&r)); rect_vec(r.unwrap_or_else(|| d.bounding(n))) };
        svgBox |n: u32| { let mut d = h.doc.borrow_mut(); d.flush(); d.svg_box(n).map_or(vec![], |(r, m)| rect_vec(r).into_iter().chain(m.0.map(|v| v as f64)).collect()) };
        // How many letters a text in a drawing has and how wide they are; one of them; the width of `z` from `a` on.
        svgCount |n: u32| { let mut d = h.doc.borrow_mut(); d.flush(); let l = d.svg_letters(n); vec![l.len() as f64, breadth(&l)] };
        svgLetter |n: u32, i: u32| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            d.svg_letters(n).get(i as usize).map_or(vec![], |l| {
                let (a, z) = (l.end(false), l.end(true));
                rect_vec(l.extent()).into_iter().chain([a.0, a.1, z.0, z.1, l.turn].map(|v| v as f64)).collect()
            })
        };
        svgPart |n: u32, a: u32, z: u32| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            let l = d.svg_letters(n);
            l.get(a as usize..).filter(|l| !l.is_empty()).map_or(-1., |l| breadth(&l[..l.len().min(z as usize)]))
        };
        svgAt |n: u32, x: f64, y: f64| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            d.svg_letters(n).iter().position(|l| l.has(x as f32, y as f32)).map_or(-1, |i| i as i32)
        };
        rects |n: u32| { let mut d = h.doc.borrow_mut(); d.flush(); d.rects(n).into_iter().map(rect_vec).collect::<Vec<_>>() };
        // Which of the elements are to be seen in `r` otherwise than they were: the number of
        // the threshold they are past, 0 if not at all. Eleven numbers for each.
        inter |l: Vec<u32>, was: Vec<f64>, th: Vec<f64>, root: u32, r: Vec<f64>| {
            let (mut d, mut out) = (h.doc.borrow_mut(), vec![]);
            d.flush();
            for (i, (&n, &was)) in l.iter().zip(&was).enumerate() {
                let c = clip_rect(&d, n, root);
                let (l, t, rr, b) = (c[4].max(r[0]), c[5].max(r[1]), c[6].min(r[2]), c[7].min(r[3]));
                let (shown, area) = (c[8] == 1. && rr >= l && b >= t, c[2] * c[3]);
                let ratio = if !shown { 0. } else if area > 0. { ((rr - l) * (b - t) / area).min(1.) } else { 1. };
                let st = if shown { th.iter().take_while(|v| **v <= ratio).count() as f64 + 1. } else { 0. };
                if st != was {
                    out.extend([i as f64, st, ratio, c[0], c[1], c[2], c[3], l, t, rr, b]);
                }
            }
            out
        };
        // Which of the elements have another size: seven numbers for each.
        sizes |l: Vec<u32>, w: Vec<f64>, k: Vec<f64>| {
            let (mut d, mut out) = (h.doc.borrow_mut(), vec![]);
            d.flush();
            for (i, &n) in l.iter().enumerate() {
                let c = content_box(&d, n);
                if c[0] == w[i] && c[1] == k[i] || w[i] < 0. && c[0] == 0. && c[1] == 0. && !d.d.connected(n) {
                    continue;
                }
                out.push(i as f64);
                out.extend(c);
            }
            out
        };
        metrics |n: u32, k: u32| metrics(&mut h.doc.borrow_mut(), n, k as usize);
        textRects |n: u32, a: f64, z: f64| {
            let mut d = h.doc.borrow_mut();
            d.flush();
            let (a, z) = (caret::shown(&d, n, a as u32), caret::shown(&d, n, z as u32));
            d.text_boxes(n, a, z, false).into_iter().map(rect_vec).collect::<Vec<_>>()
        };
        scroll |n: u32, k: u32| { let mut d = h.doc.borrow_mut(); d.flush(); let s = if still(&d, n) { (0., 0.) } else { d.scroll(n) }; if k == 0 { s.0 as f64 } else { s.1 as f64 } };
        scrollTo |n: u32, x: f64, y: f64, smooth: u32| { let mut d = h.doc.borrow_mut(); d.flush(); d.st.now = h.now() / 1000.; if !still(&d, n) { d.scroll_to(n, x as f32, y as f32, (smooth != 0).then_some(smooth == 1)) } };
        scrollIntoView |n: u32, b: S, i: S, smooth: u32| { let mut d = h.doc.borrow_mut(); d.st.now = h.now() / 1000.; d.scroll_into_view(n, &b.0, &i.0, (smooth != 0).then_some(smooth == 1)) };
        // The screen is never smaller than the window, which a test can make as large as it likes.
        view |k: u32| { let (d, o) = (h.doc.borrow(), h.outer.get()); [d.vw, d.vh, h.screen.0.max(o.0), h.screen.1.max(o.1), d.scale, o.0, o.1][k as usize] as f64 };
        // Whether the user has just done something.
        recent | | h.ui.borrow().last_input.is_some_and(|t| t.elapsed().as_secs_f32() < 5.);
        fullAsk |on: bool| (h.out)(Out::Fullscreen(on));
        full |l: Vec<u32>| {
            let mut d = h.doc.borrow_mut();
            d.d.full = l;
            (d.d.full_restyle, d.d.relayout, d.need_paint) = (true, true, true);
        };
        hit |x: f64, y: f64| { let mut d = h.doc.borrow_mut(); d.flush(); let b = d.l.hit(&d.d, x as f32, y as f32); d.l.owner(&d.d, b) };
        hits |x: f64, y: f64| { let mut d = h.doc.borrow_mut(); d.flush(); d.l.hits(&d.d, x as f32, y as f32) };
        image |c: Ctx<'js>, n: u32| (|| -> rquickjs::Result<Vec<Value<'js>>> {
            let d = h.doc.borrow();
            let (s, w, k, u) = d.imgs.status(n);
            let s = if s == 0 && d.waits(n) { 1 } else { s };
            Ok(vec![s.into_js(&c)?, w.round().into_js(&c)?, k.round().into_js(&c)?, u.to_string().into_js(&c)?])
        })();
        visible | | h.doc.borrow().visible;
        media |q: T| media::matches(&tokenize(&q.0), &h.doc.borrow().st.env);
        mediaList |q: T| media::texts(&tokenize(&q.0));
        smil |n: u32, what: u32, v: f64| {
            let mut d = h.doc.borrow_mut();
            d.smil(n, match what { 0 => Ask::Time, 1 => Ask::Go(v), 2 => Ask::Hold(true), 3 => Ask::Hold(false), 4 => Ask::Begin(v), 5 => Ask::End(v), _ => Ask::Start })
        };
        pathLen |p: S, at: f64| path_len(&p.0, at);
        needFrame | | h.s.borrow_mut().raf = true;
        needShow | | { let mut s = h.s.borrow_mut(); (s.raf, s.show) = (true, true) };
        watch | | { let mut s = h.s.borrow_mut(); (s.raf, s.watch) = (true, true) };
    }
    Ok(())
}

fn styles<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        computed |n: u32, ps: T, p: T| computed_style(&mut h.doc.borrow_mut(), n, &ps.0, &p.0);
        // Those with a prefix come last.
        cssNames | | { let n = computed::NAMES; let i = n.iter().take_while(|p| p.starts_with('-')).count(); [&n[i..], &n[..i]].concat() };
        cssVars |n: u32| { let d = &mut *h.doc.borrow_mut(); if d.d.el(n).is_none() || !d.d.connected(n) { vec![] } else { d.flush_style(); d.st.vars_of(&d.d, n) } };
        // See `rules.rs` for what `how` is.
        ruleText |s: S, how: u32| rules::rule(&s.0, how.into());
        ruleSel |s: S, how: u32| rules::selectors(&s.0, how.into());
        inBlock |s: S, how: u32| { let mut l = rules::block(&s.0, how.into()); if how > 0 && style_text(&l[0][1..]).is_empty() { l[0] = ";".into(); } l };
        keyText |s: S| rules::key(&s.0);
        contText |s: S| rules::container(&tokenize(&s.0));
        descText |s: S| rules::descriptors(&s.0);
        // A name or a string as what it stands for.
        wordOf |s: S| match tokenize(&s.0).first() { Some(Tok::Ident(n) | Tok::Str(n)) => n.to_string(), _ => String::new() };
        // Those that scripts can ask a style for.
        cssAll | | computed::names();
        cssSupports |s: T| supports(&tokenize(&s.0));
        cssRegister |n: T, s: T, i: bool, has: bool, v: T| { let d = &mut *h.doc.borrow_mut(); d.st.register(&mut d.d, &n.0, &s.0, i, has.then_some(&v.0)) as i32 };
        color |s: S| Nul(canvas2d::css_color(&s.0).map(|c| c.to_css()));
        styleText |s: T| written(&s.0, h.doc.borrow().d.quirks, |_| true);
        styleGet |n: u32, p: T| style_get(&h.doc.borrow().d, n, &p.0);
        styleSet |n: u32, p: T, v: T, i: bool| style_set(&h, n, &p.0, &v.0, i);
        stylePrio |n: u32, p: T| if says(&inline_decls(&h.doc.borrow().d, n), plain_name(&p.0)).is_some_and(|x| x.important) { "important" } else { "" };
        styleNames |n: u32| style_names(&h.doc.borrow().d, n);
        // `how` is 0 for a whole sheet, 1 for what is within another rule and 2 for key frames.
        splitRules |s: S, how: u32| { let l = split_rules(&s.0); if how == 2 { l } else { valid_rules(l, how == 1) } };
        sheetList |n: u32| h.doc.borrow_mut().sheet_list(n);
        sheetShut |n: u32| h.doc.borrow().sheet_shut(n);
        sheetIns |n: u32, i: u32, r: S| {
            let mut ok = false;
            h.doc.borrow_mut().sheet_edit(n, |l| if i as usize <= l.len() { l.insert(i as usize, r.0); ok = true });
            ok
        };
        // The rule `old` becomes `new`. It is the one with that number, unless somebody has changed the sheet.
        sheetSwap |n: u32, i: u32, old: S, new: S| h.doc.borrow_mut().sheet_edit(n, |l| {
            let at = if l.get(i as usize) == Some(&old.0) { Some(i as usize) } else { l.iter().position(|r| *r == old.0) };
            if let Some(i) = at {
                l[i] = new.0;
            }
        });
        sheetDel |n: u32, i: u32| h.doc.borrow_mut().sheet_edit(n, |l| if (i as usize) < l.len() { l.remove(i as usize); });
        styleTexts | | h.doc.borrow().style_texts;
        sheetOff |n: u32, v: Rest<bool>| h.doc.borrow_mut().sheet_off(n, v.0.first().copied());
        adopted |c: Ctx<'js>, scope: u32, l: Vec<String>| {
            let mut d = h.doc.borrow_mut();
            let (w, v) = (worlds::number(&c), l.iter().map(|t| d.parse_shared(t, None)).collect());
            let l = d.adopted.entry(scope).or_default();
            l.retain(|a| a.0 != w);
            l.push((w, v));
            d.sheets_dirty = true;
        };
        animate |a: Rest<Value<'js>>| (|| -> rquickjs::Result<u32> {
            let c = a.0[0].ctx().clone();
            let (g, s) = (|i: usize| f64::from_js(&c, a.0[i].clone()), |i: usize| S::from_js(&c, a.0[i].clone()));
            let (n, css, dur, delay, ease, count, dir, fill) = (g(0)? as u32, s(1)?, g(2)?, g(3)?, s(4)?, g(5)?, s(6)?, s(7)?);
            let mut d = h.doc.borrow_mut();
            let id = { let mut s = h.s.borrow_mut(); s.anim_id += 1; s.anim_id };
            let r = parse_sheet_at(&format!("@keyframes x{{{}}}", css.0), None, &mut d.st.layers, None);
            let kf = r.into_iter().find_map(|r| if let Rule::Keyframes(_, f) = r { Some(f) } else { None }).unwrap_or_default();
            let a = Animation {
                name: Atom::new("x"), dur: dur as f32, delay: delay as f32, ease: tokenize(&ease.0).first().and_then(|t| Easing::parse(t, &cx_for(&Style::default(), 16., 0., 0., false))).unwrap_or(Easing::Linear(vec![(0., 0.), (1., 1.)])),
                count: count as f32, reverse: dir.0.contains("reverse") && !dir.0.starts_with("reverse reverse"), alternate: dir.0.contains("alternate"),
                fill_fwd: matches!(fill.0.as_str(), "forwards" | "both"), fill_back: matches!(fill.0.as_str(), "backwards" | "both"), paused: dir.0.ends_with("paused"),
            };
            d.st.now = h.now() / 1000.;
            // One that starts over stays below those that were made after it.
            let (l, old) = (d.st.web_anims.entry(n).or_default(), g(8)? as u32);
            match l.iter_mut().find(|a| a.0 == old) {
                Some(o) => *o = (id, a, kf),
                None => l.push((id, a, kf)),
            }
            d.d.touch(n);
            Ok(id)
        })();
        cancelAnim |n: u32, id: u32| {
            let mut d = h.doc.borrow_mut();
            if let Some(l) = d.st.web_anims.get_mut(&n) {
                l.retain(|a| a.0 != id);
                if l.is_empty() { d.st.web_anims.remove(&n); }
            }
            d.d.touch(n);
        };
        // `0` is for the whole page, and `deep` for what is in the element as well.
        styleAnims |n: u32, deep: bool| {
            let mut d = h.doc.borrow_mut();
            d.flush_style();
            let d = &*d;
            let l = d.st.style_anims(|e| n == 0 && d.d.connected(e) || n == e || deep && d.d.contains(n, e));
            l.into_iter().map(|a| {
                let way = match (a.how.reverse, a.how.alternate) { (false, false) => "normal", (true, false) => "reverse", (false, _) => "alternate", _ => "alternate-reverse" };
                let fill = match (a.how.fill_fwd, a.how.fill_back) { (true, true) => "both", (true, _) => "forwards", (_, true) => "backwards", _ => "none" };
                let ps = a.pseudo.map_or(String::new(), |p| format!("::{}", format!("{p:?}").to_lowercase()));
                let head = [a.no.to_string(), a.node.to_string(), ps, a.transition.to_string(), a.name, a.start.to_string(), a.held.map_or(String::new(), |h| h.to_string()), a.done.to_string(), a.how.dur.to_string(), a.how.delay.to_string(), if a.how.count.is_finite() { a.how.count.to_string() } else { "Infinity".into() }, way.into(), fill.into(), computed::ease(&a.how.ease)];
                head.into_iter().chain(a.frames.into_iter().flat_map(|f| [f.0.to_string(), f.1.to_string(), f.2])).collect::<Vec<String>>()
            }).collect::<Vec<_>>()
        };
        steerAnim |no: u32, what: u32, at: f64| { let d = &mut *h.doc.borrow_mut(); d.st.steer(&mut d.d, no, what, at) };
        fontsBusy |look: bool| { let mut d = h.doc.borrow_mut(); if look { d.flush(); } d.fonts_busy() };
        fontFaces |f: S, t: S, ask: bool| h.doc.borrow_mut().font_faces(&f.0, &t.0, ask);
        isFont |b: Buf| crate::gfx::woff::to_sfnt(&b.0).is_some();
        giveFont |u: S, b: Buf| h.doc.borrow_mut().give_font(&u.0, &b.0);
    }
    Ok(())
}

fn platform<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        now | | h.now();
        // When that was 0, by the clock.
        born | | h.clock.wall();
        timings |c: Ctx<'js>, from: u32| super::timing::list(&c, &h, from);
        timed |n: u32| super::timing::wake(&h, n);
        visited |c: Ctx<'js>| super::timing::page(&c, &h).map(Nul);
        nextPaint | | super::timing::next_paint(&h);
        lastPaint | | super::timing::last_paint(&h);
        // When there was something to see, and something to read or a picture; 0 is not yet.
        firstPaint |k: u32| h.clock.first.get()[(k == 1) as usize];
        begun | | h.clock.begun.get();
        inModule | | h.worker.as_ref().is_some_and(|w| w.module);
        timer |c: Ctx<'js>, ms: f64, rep: bool| h.add_timer(ms, rep, worlds::number(&c));
        clearTimer |id: f64| h.clear_timer(id as u32);
        random |n: u32| Buf(crate::crypto::random(n.min(65536) as usize));
        crypt |id: u32, op: S, name: S, hash: S, n: Vec<f64>, b: Rest<Bytes>| {
            let j = crate::crypto::Job { op: op.0, name: name.0, hash: hash.0, n, b: b.0.into_iter().map(|b| b.0).collect() };
            let (tx, gen) = { let d = h.doc.borrow(); (d.tx.clone(), d.gen) };
            // An empty list means that it takes a while.
            Nul(match crate::crypto::start(j, std::sync::Arc::downgrade(&h.alive), move |res| drop(tx.send(Msg::Crypto { gen, id, res }))) {
                crate::crypto::Start::Done(r) => r.map(|r| r.into_iter().map(Buf).collect::<Vec<_>>()),
                crate::crypto::Start::Later => Some(vec![]),
            })
        };
        zip |f: S, pack: bool, b: Buf| Nul(crate::net::zip(&f.0, pack, &b.0).map(Buf));
        utf8 |s: S| Buf(s.0.into_bytes());
        decode |b: Buf, label: S, fatal: bool| {
            let l = label.0.trim().to_ascii_lowercase();
            match l.as_str() {
                "utf-8+" => return Nul(match std::str::from_utf8(&b.0) { Ok(s) => Some(s.to_string()), Err(_) if fatal => None, _ => Some(String::from_utf8_lossy(&b.0).into_owned()) }),
                "utf-16le" | "utf-16be" => {
                    let u: Vec<u16> = b.0.chunks_exact(2).map(|c| if l == "utf-16le" { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
                    let odd = b.0.len() % 2 == 1;
                    return Nul(match String::from_utf16(&u) { Ok(s) if !odd => Some(s), _ if fatal => None, _ => Some(String::from_utf16_lossy(&u) + if odd { "\u{fffd}" } else { "" }) });
                }
                "windows-1252" => return Nul(Some(crate::net::latin(&b.0))),
                "x-user-defined" => return Nul(Some(b.0.iter().map(|&c| if c < 128 { c as char } else { char::from_u32(0xf700 + c as u32).unwrap() }).collect())),
                _ => {}
            }
            if matches!(l.as_str(), "" | "utf-8" | "utf8" | "unicode-1-1-utf-8") {
                let t = b.0.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b.0);
                return match std::str::from_utf8(t) { Ok(s) => Nul(Some(s.to_string())), Err(_) if fatal => Nul(None), _ => Nul(Some(String::from_utf8_lossy(t).into_owned())) };
            }
            Nul(crate::net::decode_as(&b.0, &l))
        };
        charset | | { let d = h.doc.borrow(); d.early.as_ref().and_then(|e| e.charset()).unwrap_or(d.charset) };
        // The encoding that is meant by a label.
        encoding |c: Ctx<'js>, l: T| bind::js(&c, Nul(crate::net::labels::encoding(l.0)));
        // How many bytes at the end are the start of a letter of which the rest is still to come, in UTF-8 and others.
        unfinished |b: Buf, l: S| crate::net::unfinished(&b.0, &l.0) as u32;
        half |b: Buf| (1..(b.0.len() + 1).min(4)).find(|n| matches!(std::str::from_utf8(&b.0[b.0.len() - n..]), Err(e) if e.valid_up_to() == 0 && e.error_len().is_none())).unwrap_or(0) as u32;
        b64 |b: Buf| base64(&b.0);
        unb64 |s: T| Buf(crate::net::base64_decode(s.0.as_bytes()));
        unpct |s: T| String::from_utf8_lossy(&crate::net::url::percent_decode(&s.0)).into_owned();
        url |u: S, b: S| Nul(if b.0.is_empty() { Url::parse(&u.0) } else { Url::parse(&b.0).and_then(|b| b.join(&u.0)) }.map(|u| url_parts(&u)));
        urlSet |u: S, i: u32, v: S| Nul(Url::parse(&u.0).and_then(|mut u| url_set(&mut u, i, &v.0).then(|| url_parts(&u))));
        resolve |u: T| Nul(h.doc.borrow().resolve(&u.0).map(|u| u.to_string()));
        baseUrl | | h.doc.borrow().base.to_string();
        href | | h.doc.borrow().url.to_string();
        referrer | | h.doc.borrow().referrer.clone();
        opened | | h.doc.borrow().opened as u32;
        stage |k: u32| h.stages.get()[k as usize];
        cookie | | if h.origin() == "null" { String::new() } else { crate::net::net().cookies(&h.site(), h.reach(), &h.part()) };
        setCookie |s: S| if h.origin() != "null" { crate::net::net().set_cookie(&h.site(), &s.0, h.reach(), &h.part()) };
        origin | | h.origin();
        frame |n: u32| super::frames::window(&h, n);
        kidWin |id: u32| super::frame_doc::is_kid(&h, id);
        holdFrame |id: u32, held: bool| super::frames::hold_frame(&h, id, held);
        frameNode |id: u32| super::frames::node_of_win(&h, id);
        // Extensions only see the pages in frames with scripts that run in there.
        frameBridge |c: Ctx<'js>, id: u32, v: Value<'js>| if worlds::number(&c) == 0 { super::frame_doc::ask(&c, &h, id, v).map(Nul) } else { Ok(Nul(None)) };
        frameTell |c: Ctx<'js>, id: u32, v: Value<'js>| if worlds::number(&c) == 0 { super::frame_doc::tell(&c, &h, id, v) } else { Ok(false) };
        // Deals with what other windows have sent.
        frameHear |c: Ctx<'js>| if worlds::number(&c) == 0 { super::frame_doc::pump_within(&c, &h); };
        frameFn |c: Ctx<'js>, win: u32, id: u32, name: S, len: u32, ctor: bool, inst: S| super::frame_doc::make_win_fn(&c, &h, win, id, &name.0, len, ctor, &inst.0);
        // Channels between documents of the same origin.
        tune |c: Ctx<'js>, name: S, on: bool| if h.origin() != "null" {
            let (o, _) = store(&h, 1);
            storage::local(&o, |_| ());
            let of = ports::channel_of(&o, &name.0);
            if on { ports::hear(&c, &h, of) } else { ports::deaf(&c, &h, &of) };
        };
        cast |c: Ctx<'js>, name: S, v: Value<'js>| ports::cast(&c, &h, &name.0, &v);
        portPair |c: Ctx<'js>| super::ports::pair(&c, &h);
        portTake |c: Ctx<'js>, id: u32| super::ports::take(&c, &h, id);
        portClaim |c: Ctx<'js>, t: f64| super::ports::claim(&c, &h, t);
        portGive |c: Ctx<'js>, id: u32| super::ports::give(&c, &h, id);
        portClose |c: Ctx<'js>, id: u32| super::ports::close(&c, &h, id);
        portPost |id: u32, v: Value<'js>, back: bool| super::ports::post(&h, id, &v, back);
        winAlive |id: u32| super::frames::alive(&h, id);
        // What pages of all origins may know of a window: how many frames it has, and which one is at a place or has a name.
        winForeign |id: u32| super::frame_doc::foreign(id, &h.origin());
        winParent |id: u32| super::frame_doc::parent_of(&h, id);
        winFrames |id: u32| super::frame_doc::frames_of(&h, id, |l| l.len() as u32);
        winFrame |id: u32, i: u32| super::frame_doc::frames_of(&h, id, |l| l.get(i as usize).map_or(0, |f| f.0));
        winNamed |id: u32, name: S| super::frame_doc::frames_of(&h, id, |l| l.iter().find(|f| !f.1.is_empty() && f.1 == name.0).map_or(0, |f| f.0));
        winGo |id: u32, u: S| super::frames::go(&h, id, u.0);
        frameGo |n: u32, u: S| super::frames::send(&h, n, Nav { url: u.0, ..Default::default() });
        mail |id: u32, to: S, v: Value<'js>| super::frames::mail(&h, id, to.0, &v);
        blobPut |c: Ctx<'js>, u: S, b: Value<'js>, t: S| files::body(&h, &c, b).map(|b| {
            let mut d = h.doc.borrow_mut();
            d.blobs.lock().unwrap().insert(u.0.clone(), (b, t.0));
            d.lent.names.insert(u.0);
        });
        blobDel |u: S| {
            let mut d = h.doc.borrow_mut();
            d.blobs.lock().unwrap().remove(&u.0);
            d.lent.names.remove(&u.0);
        };
        blobRead |c: Ctx<'js>, id: u32, b: Value<'js>| files::body(&h, &c, b).map(|b| files::read(&h, id, b));
        blobNow |c: Ctx<'js>, b: Value<'js>| files::body(&h, &c, b).map(|b| Nul(files::now(&b).map(Buf)));
        fileDrop |no: u32| files::drop(&h, no);
        fileSend |no: u32| file_send(&h, no);
        fileTake |t: f64| file_take(&h, t);
        choose |many: bool, folder: bool, accept: S| files::choose(&h, many, folder, accept.0);
        worker |id: u32, u: S, name: S, module: bool| Nul(worker::start(&h, id, &u.0, name.0, module).err());
        endWorker |id: u32| { let w = h.workers.borrow_mut().remove(&id); drop(w); };
        post |id: u32, v: Value<'js>| worker::pack(&v).map(|b| match &h.worker {
            Some(w) if id == 0 => w.say(worker::Ev::Post(b)),
            _ => { h.workers.borrow().get(&id).inspect(|w| w.post(b)); }
        });
        workerReady |c: Ctx<'js>| { h.worker.as_ref().inspect(|w| w.ready.set(true)); super::ext::started(&c, &h) };
        workerError |text: S, file: S, line: u32, all: S| { h.worker.as_ref().inspect(|w| w.say(worker::Ev::Error(text.0, file.0, line, all.0))); };
        runScript |c: Ctx<'js>, u: S| worker::import(&c, &h, &u.0).map(Nul);
        fetch |a: Rest<Value<'js>>| (|| -> rquickjs::Result<()> {
            let c = a.0[0].ctx().clone();
            let g = |i: usize| a.0.get(i).cloned().unwrap_or_else(|| Value::new_null(c.clone()));
            let s = |i: usize| S::from_js(&c, g(i)).map(|s| s.0);
            fetch::start(&h, fetch::Call { id: u32::from_js(&c, g(0))?, method: s(1)?, url: s(2)?, headers: Vec::<String>::from_js(&c, g(3))?, body: files::body(&h, &c, g(4))?, credentials: s(5)?, redirect: s(6)?, cache: s(7)?, mode: s(8)?, flows: bool::from_js(&c, g(9))?, tells: bool::from_js(&c, g(10))?, by: u32::from_js(&c, g(11))?, sums: s(12)? });
            Ok(())
        })();
        fetchSync |c: Ctx<'js>, m: S, u: S, hd: Vec<String>, b: Value<'js>, cr: S| (|| -> rquickjs::Result<Vec<Value<'js>>> {
            fetch::sync(&h, fetch::Call { id: 0, method: m.0, url: u.0, headers: hd, body: files::body(&h, &c, b)?, credentials: cr.0, flows: false, tells: false, redirect: "follow".into(), cache: "default".into(), mode: "cors".into(), by: 1, sums: String::new() }).into_values(&h, &c)
        })();
        abort |id: u32| h.doc.borrow_mut().abort(id);
        wsOpen |id: u32, u: S, protocols: Vec<String>, unsafe_line: bool| fetch::open_socket(&h, id, &u.0, protocols, unsafe_line);
        wsText |id: u32, t: S| if let Some(w) = h.sockets.borrow().get(&id) { w.send(true, t.0.into_bytes()); };
        wsData |id: u32, b: Buf| if let Some(w) = h.sockets.borrow().get(&id) { w.send(false, b.0); };
        wsClose |id: u32, code: u32, why: S| if let Some(w) = h.sockets.borrow().get(&id) { w.close((code != 0).then_some(code as u16), why.0); };
        wsUnsent |id: u32| h.sockets.borrow().get(&id).map_or(0, |w| w.unsent()) as f64;
        maySend |u: S| Url::parse(&u.0).is_none_or(|u| h.doc.borrow_mut().may_load(Dir::Form, &u, &Trust::default()));
        // `GET` is what links do, `get` and `POST` come from forms.
        navigate |c: Ctx<'js>, u: S, replace: bool, method: S, ct: S, body: Value<'js>, target: S| if method.0 != "GET" && !h.allowed(|a| a.forms) {
            h.log("error", format!("A frame may not send forms: {:.200}", u.0));
        } else if method.0 != "GET" && !Url::parse(&u.0).is_none_or(|u| h.doc.borrow_mut().may_load(Dir::Form, &u, &Trust::default())) {
            h.log("error", format!("The Content Security Policy of the page does not allow a form to be sent there: {:.200}", u.0));
        } else {
            let post = method.0.eq_ignore_ascii_case("post").then(|| (ct.0, files::body(&h, &c, body).unwrap_or_default()));
            let was = h.nested.replace(true);
            h.go_to(&c, Nav { url: u.0, replace, post, target: target.0, form: method.0 != "GET", ..Default::default() });
            h.nested.set(was);
        };
        reload | | h.s.borrow_mut().reload = true;
        // False if the address is none of this document's origin: the check is here, where no script can change it.
        pushState |u: S, r: bool, j: S| match Url::parse(&u.0).filter(|n| own_place(&h, n)) {
            Some(n) => { h.add_place(n, r, j.0); true }
            None => false,
        };
        histGo |n: i32| h.s.borrow_mut().go.push(n);
        histManual |on: bool| h.s.borrow_mut().manual = on;
        histLen | | h.s.borrow().hist_len;
        winOpen |u: S, name: S, link: bool, quiet: bool| windows::open(&h, Nav { url: u.0, target: name.0, ..Default::default() }, windows::Way { link, quiet, asked: false });
        winAt |id: u32| Nul(windows::at(&h, id));
        winName |id: u32| windows::name(&h, id);
        winOpener | | windows::opener(&h);
        winDisown | | windows::disown(&h);
        // The same from the side that has opened the window. Not for this page's own opener: that has another one.
        winFree |id: u32| if id != windows::opener(&h) { windows::act(&h, id, windows::Do::Disown) };
        winNav |id: u32, u: S, replace: bool| windows::go(&h, id, Nav { url: u.0, replace, ..Default::default() });
        winClose |id: u32| windows::close(&h, id);
        winFocus |id: u32| windows::act(&h, id, windows::Do::Focus);
        winReload |id: u32| windows::act(&h, id, windows::Do::Reload);
        winWrite |id: u32, t: S| windows::write(&h, id, t.0);
        winSay |id: u32, to: S, t: S, b: Buf| windows::say(&h, id, to.0, t.0, b.0);
        closeWindow | | h.s.borrow_mut().close = true;
        // `null` if the user did not agree, or was not asked.
        ask |kind: u32, text: S, default: S| Nul({
            let kind = [Asked::Alert, Asked::Confirm, Asked::Prompt][kind.min(2) as usize];
            super::ask::ask(&h, kind, &text.0, &default.0).filter(|a| a.0).map(|a| a.1)
        });
        // What the user has copied is not lost to a page, or an ad in it, that nobody has clicked.
        // What is wrong with a form, which the user asked to send or a script.
        notify |s: S| h.send(Out::Notify(s.0));
        copy |s: S| { let ok = { let u = h.ui.borrow(); u.touched || u.last_input.is_some() || h.ext.borrow().copies }; if ok { h.send(Out::Copy(s.0)); } ok };
        log |c: Ctx<'js>, l: S, s: S| super::ext::log(&c, &h, &l.0, s.0);
        langs | | crate::system::languages();
        stGet |k: u32, p: T| Nul(stored(&h, k, |m| m.get(p.0).cloned()));
        stSet |k: u32, p: T, v: T| restore(&h, k, Some(&p.0), Some(&v.0));
        stDel |k: u32, p: T| { restore(&h, k, Some(p.0), None); };
        stClear |k: u32| { restore(&h, k, None, None); };
        stKeys |k: u32| stored(&h, k, |m| m.keys().cloned().collect::<Vec<_>>());
        tz | | storage::local_zone();
        tzOffset |z: S, t: f64| storage::zone_offset(&z.0, t);
        tzList | | storage::zones();
        locale |l: S, names: u32| Nul(super::words::locale(&l.0, names != 0));
        isPlain |l: S| super::words::is_plain(&l.0);
        collate |a: S, b: S, l: S, how: u32| Nul((how & 32 != 0 || a.0.is_ascii() && b.0.is_ascii()).then(|| super::words::collate(&a.0, &b.0, &l.0, how) as i32));
        import |id: u32, base: S, spec: S| Nul(h.start_import(id, &base.0, &spec.0).err());
        invoke |id: u32, chan: S, args: S| h.send(Out::Invoke { id, chan: chan.0, args: args.0 });
    }
    // SAFETY: a new function of this context, and the places stay as long as the program.
    o.set("plainOrder", unsafe { rquickjs::Value::from_raw(cx.clone(), rquickjs::qjs::JS_NewPlainOrder(cx.as_raw().as_ptr(), super::words::places().as_ptr())) })
}

fn web_assembly<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        wasmModule |c: Ctx<'js>, b: Buf| match if h.doc.borrow_mut().may_eval(true, "") { wasm::module(&h, b.0) } else { Err("the Content Security Policy of the page does not allow it ('wasm-unsafe-eval' is missing)".into()) } { Ok(n) => n.into_js(&c), Err(e) => e.into_js(&c) };
        wasmValid |b: Buf| crate::wasm::Module::new(b.0).is_ok();
        wasmParts |m: u32| wasm::parts(&h, m);
        wasmCustoms |m: u32, n: S| wasm::customs(&h, m, &n.0).into_iter().map(Buf).collect::<Vec<_>>();
        wasmCode |m: u32| Buf(wasm::code(&h, m));
        wasmHost |c: Ctx<'js>, m: u32, i: u32, f: Function<'js>| wasm::host(&c, &h, m, i, f);
        wasmLink |c: Ctx<'js>, m: u32, l: Vec<u32>| wasm::link(&c, &h, m, l);
        wasmExports |i: u32| wasm::exports(&h, i);
        wasmStart |c: Ctx<'js>, i: u32| wasm::start(&c, &h, i);
        wasmAbout |f: u32| wasm::about(&h, f);
        wasmCall |c: Ctx<'js>, f: u32, a: Vec<Value<'js>>| wasm::call_func(&c, &h, f, a);
        wasmMemory |a: f64, z: f64| wasm::memory(&h, a, z);
        wasmBuffer |c: Ctx<'js>, m: u32| wasm::buffer(&c, &h, m);
        wasmGrow |c: Ctx<'js>, m: u32, n: f64| wasm::grow(&c, &h, m, n);
        wasmTable |c: Ctx<'js>, t: u32, a: f64, z: f64, v: Value<'js>| wasm::table(&c, &h, t, a, z, v);
        wasmTableLen |t: u32| wasm::table_len(&h, t);
        wasmTableGet |c: Ctx<'js>, t: u32, i: u32| wasm::table_get(&c, &h, t, i);
        wasmTableSet |c: Ctx<'js>, t: u32, i: u32, v: Value<'js>| wasm::table_set(&c, &h, t, i, v);
        wasmTableGrow |c: Ctx<'js>, t: u32, n: f64, v: Value<'js>| wasm::table_grow(&c, &h, t, n, v);
        wasmGlobal |c: Ctx<'js>, t: u32, m: bool, v: Value<'js>| wasm::global(&c, &h, t, m, v);
        wasmGlobalGet |c: Ctx<'js>, g: u32| wasm::global_get(&c, &h, g);
        wasmGlobalSet |c: Ctx<'js>, g: u32, v: Value<'js>| wasm::global_set(&c, &h, g, v);
    }
    Ok(())
}

fn canvas<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        cvSize |n: u32, w: f64, k: f64, opaque: bool| {
            h.s.borrow_mut().canvases.insert(n, Ctx2d::new(w as i32, k as i32, opaque));
            h.doc.borrow_mut().need_layout = true;
        };
        cvOp |n: u32, k: u32, a: Vec<f64>| h.s.borrow_mut().canvases.get_mut(&n).map_or(vec![], |c| c.op(k, &a));
        cvSvg |n: u32, p: T| if let Some(c) = h.s.borrow_mut().canvases.get_mut(&n) { c.svg(&p.0) };
        cvDraw |a: Rest<Value<'js>>| (|| -> rquickjs::Result<()> {
            let c = a.0[0].ctx().clone();
            let g = |i: usize| a.0.get(i).cloned().unwrap_or_else(|| Value::new_null(c.clone()));
            let (n, kind) = (u32::from_js(&c, g(0))?, u32::from_js(&c, g(1))?);
            let nums = |i| Vec::<f64>::from_js(&c, g(i));
            let (args, text) = (nums(2)?, S::from_js(&c, g(3))?.0);
            let (pn, ps) = (nums(4)?, Vec::<String>::from_js(&c, g(5))?);
            let (pk, pa, st, cols, pat) = (u32::from_js(&c, g(6))?, nums(7)?, nums(8)?, Vec::<String>::from_js(&c, g(9))?, u32::from_js(&c, g(10))?);
            let bm = if pk == 3 { source_bitmap(&h, pat) } else { None };
            let mut s = h.s.borrow_mut();
            let Some(x) = s.canvases.get_mut(&n) else { return Ok(()) };
            x.tainted |= bm.as_ref().is_some_and(|b| b.1);
            let first = cols.first().map_or("", |s| s);
            let src = match pk { 0 => Source::Flat(first), 3 => Source::Pattern(bm.map(|b| b.0), first, &pa), k => Source::Grad(k, &pa, &st, &cols) };
            x.draw(kind, &args, &text, &Params { nums: &pn, strs: &ps }, &src, &mut h.doc.borrow_mut().fonts);
            Ok(())
        })();
        cvImage |n: u32, src: u32, r: Vec<f64>, pn: Vec<f64>, ps: Vec<String>| {
            // In the units of the picture, of which there can be fewer or more pixels.
            let whole = |w: f64, k: f64| match r[..] {
                [x, y] => Some([0., 0., w, k, x, y, w, k]),
                [x, y, tw, tk] => Some([0., 0., w, k, x, y, tw, tk]),
                _ => <[f64; 8]>::try_from(&r[..]).ok(),
            };
            let film = h.s.borrow().players.get(&src).map(|e| e.foreign.load(Ordering::Relaxed));
            let Some((b, foreign, Some(r))) = (match film {
                // Pictures come at the size at which they are shown, but script counts in their own.
                Some(foreign) => h.doc.borrow_mut().imgs.film_pixels(src).map(|(b, (w, k))| {
                    let (w, k) = (w as f64, k as f64);
                    let mut r = whole(w, k);
                    let (x, y) = (b.w as f64 / w, b.h as f64 / k);
                    r.iter_mut().for_each(|r| r.iter_mut().take(4).enumerate().for_each(|(i, v)| *v *= [x, y][i % 2]));
                    (b, foreign, r)
                }),
                None => source_bitmap(&h, src).map(|(b, foreign)| {
                    let r = whole(b.w as f64, b.h as f64);
                    (b, foreign, r)
                }),
            }) else { return };
            if let Some(c) = h.s.borrow_mut().canvases.get_mut(&n) {
                c.tainted |= foreign;
                c.image(&b, &r, &Params { nums: &pn, strs: &ps });
            }
        };
        cvFont |f: S| Nul(canvas2d::font_text(&f.0));
        cvFilter |f: S| !canvas2d::filter_ops(&f.0).is_empty();
        cvMeasure |f: S, l: S, w: S, b: S, t: S| {
            let x = Line::new(&mut h.doc.borrow_mut().fonts, &f.0, &l.0, &w.0, &b.0, &t.0, false);
            [x.w, x.asc, x.desc, x.down, x.em.0, x.em.1].map(|v| v as f64).to_vec()
        };
        cvInk |f: S, l: S, w: S, b: S, _a: S, d: S, t: S| {
            let fonts = &mut h.doc.borrow_mut().fonts;
            Line::new(fonts, &f.0, &l.0, &w.0, &b.0, &t.0, &*d.0 == "rtl").ink(fonts).map(|v| v as f64).to_vec()
        };
        cvGet |n: u32, x: i32, y: i32, w: i32, k: i32| Nul(h.s.borrow().canvases.get(&n).filter(|c| !c.tainted && (w as i64 * k as i64) < 64 << 20).map(|c| Buf(c.get(x, y, w, k))));
        cvPut |n: u32, b: Buf, w: i32, r: Vec<f64>| if let (Some(c), Ok(r)) = (h.s.borrow_mut().canvases.get_mut(&n), <[f64; 6]>::try_from(r)) { c.put(&b.0, w, r.map(|v| v as i32)) };
        cvLook |b: Buf| Nul(image::dimensions(&b.0).map(|(w, k)| vec![w, k]));
        // Pictures as RGBA with the colours that they have in the file: of an element, and of a file.
        cvPlain |n: u32, w: i32, k: i32| Nul(h.doc.borrow_mut().imgs.plain(n, w, k).map(|b| Buf(b.to_vec())));
        cvPlainOf |b: Buf| Nul(super::images::plain_bytes(&b.0).map(Buf));
        cvLoad |n: u32, b: Buf| {
            // A picture that is broken in a new way must not end the worker.
            let bm = std::panic::catch_unwind(|| image::decode(&b.0)).ok().flatten();
            let mut s = h.s.borrow_mut();
            let Some((c, bm)) = s.canvases.get_mut(&n).zip(bm).filter(|(c, b)| (c.c.bm.w, c.c.bm.h) == (b.w, b.h)) else { return false };
            c.c.bm = bm;
            true
        };
        cvPng |n: u32| Nul(h.s.borrow().canvases.get(&n).filter(|c| !c.tainted).map(|c| Buf(image::encode_png(&c.c.bm))));
        blankPng |w: f64, k: f64| Buf(image::encode_png(&Bitmap::new((w as i32).clamp(1, 4096), (k as i32).clamp(1, 4096))));
    }
    Ok(())
}

/// The bytes of a typed array, without copying them.
pub struct View<'js>(rquickjs::TypedArray<'js, u8>);
impl<'js> FromJs<'js> for View<'js> {
    fn from_js(_: &Ctx<'js>, v: Value<'js>) -> rquickjs::Result<View<'js>> {
        rquickjs::TypedArray::from_value(v).map(View)
    }
}

fn media<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    use super::media;
    prims! { o, cx, h;
        mOpen |n: u32, u: S, cors: bool| Nul(media::open(&h, n, &u.0, cors).err());
        mClose |n: u32| media::close(&h, n);
        mDo |n: u32, k: u32, v: f64| media::command(&h, n, k, v);
        mState |n: u32| media::state(&h, n);
        mNow |n: u32| media::now(&h, n);
        mAll | | h.s.borrow().players.keys().copied().collect::<Vec<u32>>();
        mRanges |n: u32| media::ranges(&h, n);
        mCan |t: S| media::can(&t.0);
        mAvoid |t: S| media::avoid(&t.0);
        mSmooth |t: S, w: f64, k: f64, fps: f64| { let r = media::smooth(&t.0, (w, k), fps); [r.0, r.1].to_vec() };
        mMissing |n: u32| media::complain(&h, n);
        mLack |t: S| media::lack(&t.0);
        mNote | | media::note(&h);
        touched | | h.ui.borrow().touched || h.ui.borrow().last_input.is_some();
        msAdd |n: u32, id: u32, t: S| media::add_buffer(&h, n, id, &t.0);
        msDrop |n: u32, id: u32| media::drop_buffer(&h, n, id);
        msType |n: u32, id: u32, t: S| media::change_type(&h, n, id, &t.0);
        msRoom |n: u32, id: u32, len: f64| media::room(&h, n, id, len as usize);
        msAppend |n: u32, id: u32, b: View<'js>, off: f64, a: f64, z: f64, seq: bool| {
            // SAFETY: no script runs before the call is over, so the buffer stays as it is.
            let Some(b) = (unsafe { b.0.as_bytes() }) else { return Nul(Some("The buffer is detached.".into())) };
            Nul(media::append(&h, n, id, b, &media::Append { offset: media::micros(off), window: (media::micros(a), media::micros(z)), sequence: seq }).err())
        };
        msDur |n: u32, id: u32| Nul(media::told_duration(&h, n, id));
        msShift |n: u32, id: u32| Nul(media::shift(&h, n, id));
        msReset |n: u32, id: u32, g: f64| media::reset(&h, n, id, (!g.is_nan()).then(|| media::micros(g)));
        msErase |n: u32, id: u32, a: f64, z: f64| media::erase(&h, n, id, media::micros(a), media::micros(z));
        msRanges |n: u32, id: u32| media::buffered(&h, n, id);
    }
    Ok(())
}


/// What is being decoded has numbers that nobody else has had.
static DECODED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Has a document ask what there is of new sound.
fn sound(h: &Rc<Host>) -> impl Fn() + Send + Sync + 'static {
    let d = h.doc.borrow();
    let (tx, gen) = (std::sync::Mutex::new(d.tx.clone()), d.gen);
    move || drop(tx.lock().map(|tx| tx.send(Msg::Sound { gen })))
}
fn doubles(b: &[u8]) -> Vec<f64> {
    b.chunks_exact(8).map(|b| f64::from_ne_bytes(b.try_into().unwrap())).collect()
}

/// Web Audio API contexts, graph nodes, parameters and decoding (`media/webaudio.rs`).
fn webaudio<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    use crate::media::webaudio as wa;
    prims! { o, cx, h;
        waOpen |hz: f64, channels: u32, len: f64| wa::open(Rc::as_ptr(h) as usize, hz, channels as usize, len as u64, sound(h));
        waClose |id: u32| wa::close(id);
        waEnd |id: u32| wa::end(id);
        waRun |id: u32, on: bool| wa::run(id, on);
        waTime |id: u32| wa::time(id);
        waLate |id: u32| wa::late(id);
        waStopAt |id: u32, frame: f64| wa::stop_at(id, frame as u64);
        waNews |id: u32| wa::news(id);
        waTake |id: u32| wa::take(id).into_iter().map(Buf).collect::<Vec<_>>();
        waNode |ctx: u32, kind: u32, a: f64, b: f64, l: Rest<f64>| wa::node(ctx, kind, a, b, &l.0);
        waIir |ctx: u32, forward: Buf, back: Buf| wa::iir(ctx, doubles(&forward.0), doubles(&back.0));
        waHear |ctx: u32, tap: u32| h.streams.tap(tap).map_or(0, |t| wa::hear(ctx, &t));
        waTell |ctx: u32, feed: u32| h.streams.feed(feed).map_or(0, |f| wa::tell(ctx, f));
        waLeave |ctx: u32, node: u32| wa::leave(ctx, node);
        waConnect |ctx: u32, src: u32, out: u32, dst: u32, at: u32, param: bool| wa::connect(ctx, src, out, dst, at, param);
        waDisconnect |ctx: u32, src: u32, out: i32, dst: i32, at: i32, param: bool| wa::disconnect(ctx, src, out, dst, at, param);
        waPut |ctx: u32, node: u32, what: u32, v: f64| wa::put(ctx, node, what, v);
        waData |ctx: u32, node: u32, key: u32, rate: f64, flag: bool, l: Rest<ArrayBuffer>| {
            // SAFETY: no script runs before all of it has been copied.
            let l: Vec<&[u8]> = l.0.iter().map(|b| b.as_raw().map_or(&[][..], |p| unsafe { p.as_ref() })).collect();
            wa::data(Rc::as_ptr(h) as usize, ctx, node, key, rate, flag, &l)
        };
        waStart |ctx: u32, node: u32, when: f64, offset: f64, len: f64| wa::start(ctx, node, when, offset, len);
        waStop |ctx: u32, node: u32, when: f64| wa::stop(ctx, node, when);
        waAsk |ctx: u32, node: u32, what: u32, a: f64, b: f64, tones: Buf| Buf(wa::ask(ctx, node, what, a, b, &tones.0));
        waParamGet |ctx: u32, node: u32, slot: u32| Nul(wa::param_get(ctx, node, slot));
        waParamSet |ctx: u32, node: u32, slot: u32, v: f64| wa::param_set(ctx, node, slot, v);
        waParamSlow |ctx: u32, node: u32, slot: u32, slow: bool| wa::param_slow(ctx, node, slot, slow);
        waParamPlan |ctx: u32, node: u32, slot: u32, kind: u32, v: f64, t: f64, x: f64| wa::param_plan(ctx, node, slot, kind, v, t, x);
        waParamCurve |ctx: u32, node: u32, slot: u32, t: f64, time: f64, l: Buf| wa::param_curve(ctx, node, slot, t, time, &l.0);
        waDecStart |data: Buf, rate: f64| {
            let k = DECODED.fetch_add(1, Ordering::Relaxed);
            wa::decode_start(Rc::as_ptr(h) as usize, k, data.0, rate as u32, sound(h));
            k
        };
        waDecPoll |id: u32| Nul(wa::decode_poll(Rc::as_ptr(h) as usize, id).map(Buf));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use rquickjs::{Context, Runtime};

    use std::cell::Cell;
    use std::time::{Duration, Instant};

    /// The shortcuts of the script engine (caches of properties, arrays without iterators, regular
    /// expressions without calls) must not show, whatever scripts do to objects and prototypes.
    #[test]
    fn shortcuts_do_not_show() {
        let rt = Runtime::new().unwrap();
        Context::full(&rt).unwrap().with(|cx| {
            let mut o = rquickjs::context::EvalOptions::default();
            o.strict = false;
            if let Err(e) = cx.eval_with_options::<(), _>(include_str!("../../tests/props.js"), o) {
                panic!("{e}: {:?}", cx.catch());
            }
        });
    }

    /// At its memory limit a page gets an error, wherever the memory runs out while a script is compiled.
    #[test]
    fn compiling_without_memory() {
        // In short scripts nothing after the first failure needs as much memory again.
        const T: [(&str, &str); 6] = [
            ("new Function('return 1')() + ''", "1"),
            ("(() => () => 2)()() + ''", "2"),
            ("new class { a = 3; static b = 4 }().a + ''", "3"),
            ("(function () { function f() { return 5 } return f() })() + ''", "5"),
            ("eval('(x => x)(6)') + ''", "6"),
            (r"(() => { class A { a = 1; #b = () => this.a; static { A.c = 2 } get d() { return this.#b() } }
                class B extends A { constructor(x = () => 3) { super(); this.x = x } *e({ f, ...g }, [h = 4]) { yield* [f, h] } }
                async function i(j) { for await (let k of j) try { await k() } catch { return () => k } }
                function l() { return `m${(n => n + 1.5)(2)}` + /o(?<p>q)/u.source } label: for (var r in { l, i }) { switch (r) { case 'l': let s = () => r; s(); continue label } }
                return new B().x() + l() })()", "3m3.5o(?<p>q)"),
        ];
        let rt = Runtime::new().unwrap();
        let cx = Context::full(&rt).unwrap();
        for (text, want) in T {
            let run = || cx.with(|cx| cx.eval::<String, _>(text).map_err(|_| cx.catch()).ok());
            assert_eq!(run().as_deref(), Some(want));
            let (mut failed, mut fine) = (0, 0);
            for more in (0..).step_by(8) {
                rt.run_gc();
                rt.set_memory_limit(rt.memory_usage().malloc_size as usize + more);
                let r = run();
                rt.set_memory_limit(0);
                (failed, fine) = if r.as_deref() == Some(want) { (failed, fine + 1) } else { (failed + 1, 0) };
                if fine == 40 {
                    break;
                }
            }
            assert!(failed > 50, "{failed} {text}");
            assert_eq!(run().as_deref(), Some(want));
        }
    }

    /// Closing a tab has to end its scripts, also one that finds millions of matches in a text.
    #[test]
    fn regular_expressions_can_be_stopped() {
        let rt = Runtime::new().unwrap();
        let end = std::rc::Rc::new(Cell::new(None));
        let e = end.clone();
        rt.set_interrupt_handler(Some(Box::new(move || e.get().is_some_and(|t| Instant::now() > t))));
        Context::full(&rt).unwrap().with(|cx| {
            for f in ["replace(/x(?=x{0,900})/g, 'y')", "replace(/x(?=x{0,900})/g, '')", "match(/x(?=x{0,900})/g)", "split(/x(?=x{0,900})/)"] {
                let t = Instant::now();
                end.set(Some(t + Duration::from_millis(30)));
                assert!(cx.eval::<(), _>(format!("void 'x'.repeat(1 << 22).{f}")).is_err(), "{f}");
                assert!(t.elapsed() < Duration::from_secs(5), "{f}");
                end.set(None);
                cx.catch();
            }
        });
    }
}
