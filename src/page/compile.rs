//! Compiles page scripts on another thread as soon as they arrive; the page then only has to
//! load the bytecode, which includes the text of the script for `Function.prototype.toString`.
use super::modules;
use crate::net::cache::Code;
use crate::net::{net, Response};
use rquickjs::module::Declared;
use rquickjs::{qjs, Context, Ctx, Error, Function, Module, Runtime, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// Shorter scripts are not worth the detour.
const MIN: usize = 8 << 10;
/// Only for the time it takes to compile one script.
const LIMIT: usize = 512 << 20;

/// Bytecode of a script, compiled in a runtime of its own that is gone afterwards.
fn bytecode(text: &str, name: &str, module: bool, keep_text: bool) -> Option<Vec<u8>> {
    let rt = Runtime::new().ok()?;
    rt.set_max_stack_size(2 << 20);
    rt.set_memory_limit(LIMIT);
    rt.set_gc_threshold(LIMIT);
    let (src, file) = (CString::new(text).ok()?, CString::new(name).ok()?);
    Context::full(&rt).ok()?.with(|cx| unsafe {
        if keep_text {
            // Otherwise it is a script of the browser itself: there is one copy for all pages.
            set_helpers(&cx);
        }
        let c = cx.as_raw().as_ptr();
        let kind = if module { qjs::JS_EVAL_TYPE_MODULE } else { qjs::JS_EVAL_TYPE_GLOBAL };
        let f = qjs::JS_Eval(c, src.as_ptr(), text.len() as _, file.as_ptr(), (kind | qjs::JS_EVAL_FLAG_COMPILE_ONLY | qjs::JS_EVAL_FLAG_NO_RESOLVE) as i32);
        if qjs::JS_IsException(f) {
            return None;
        }
        let mut n = 0;
        let p = qjs::JS_WriteObject(c, &mut n, f, (qjs::JS_WRITE_OBJ_BYTECODE | if keep_text { 0 } else { qjs::JS_WRITE_OBJ_STRIP_SOURCE }) as i32);
        qjs::JS_FreeValue(c, f);
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, n as usize).to_vec();
        qjs::js_free(c, p as _);
        Some(v)
    })
}

/// Where the bytecode of the browser's own scripts is kept between starts.
pub static OWN: OnceLock<PathBuf> = OnceLock::new();

/// The same in the process of a tab, which gets it from the browser.
#[cfg(windows)]
static MADE: Mutex<std::collections::BTreeMap<String, &'static [u8]>> = Mutex::new(std::collections::BTreeMap::new());
#[cfg(windows)]
pub fn made(name: String, code: &'static [u8]) {
    MADE.lock().unwrap().insert(name, code);
}

/// Bytecode of a script of the browser itself. Compiling them all takes a good part of a start.
fn own(text: impl FnOnce() -> String, name: &str, keep_text: bool) -> Option<Code> {
    #[cfg(windows)]
    if let Some(c) = MADE.lock().unwrap().get(name) {
        return Some(Code::Shared(c));
    }
    let make = || catch_unwind(AssertUnwindSafe(|| bytecode(&text(), name, false, keep_text))).unwrap_or(None);
    match OWN.get() {
        Some(dir) => Code::own(dir, name, make),
        None => make().map(Code::New),
    }
}

/// Runs bytecode and returns the script's completion value. Functions are only made when they are
/// called for the first time; until then the engine uses `b` if it stays (`JS_READ_OBJ_STATIC` in `how`), or a copy.
fn start<'js>(cx: &Ctx<'js>, b: &[u8], how: u32) -> Option<rquickjs::Result<Value<'js>>> {
    unsafe {
        let c = cx.as_raw().as_ptr();
        let f = qjs::JS_ReadObject(c, b.as_ptr(), b.len() as _, (qjs::JS_READ_OBJ_BYTECODE | how) as i32);
        if qjs::JS_IsException(f) {
            cx.catch();
            return None;
        }
        let v = qjs::JS_EvalFunction(c, f);
        Some(if qjs::JS_IsException(v) { Err(Error::Exception) } else { Ok(Value::from_raw(cx.clone(), v)) })
    }
}

/// Runs a script of the browser itself that evaluates to a function, compiling it only once per
/// process. Its functions have no text and present themselves as native code.
pub fn builtin<'js>(cx: &Ctx<'js>, code: &'static OnceLock<Option<Code>>, text: impl FnOnce() -> String, name: &str) -> rquickjs::Result<Function<'js>> {
    // What these give to pages has things in it that are only for themselves: their names begin with `_`.
    let how = qjs::JS_READ_OBJ_STATIC | if matches!(name, "graviton:dom" | "graviton:intl") { qjs::JS_READ_OBJ_INNER_NAMES } else { 0 };
    let v = code.get_or_init(|| own(text, name, false)).as_ref().and_then(|b| start(cx, b, how)).unwrap_or(Err(Error::Unknown))?;
    v.into_function().ok_or(Error::Unknown)
}

/// The same without running it.
pub fn prepare(code: &OnceLock<Option<Code>>, text: impl FnOnce() -> String, name: &str) {
    code.get_or_init(|| own(text, name, false));
}

/// Whether an answer may run as a script, going by what the server calls it. What it gives away as
/// something else must not run, or uploaded files could be used as scripts and the files of other
/// sites be tried out as one. `strict`: it has to be called a script, or JSON if `json` will do, as
/// modules and the scripts of workers have to be in every browser. The classic scripts of pages run
/// under most names, as they always did.
pub fn is_script(r: &Response, strict: bool, json: bool) -> Result<(), String> {
    let mime = r.mime();
    let script = mime.contains("javascript") || mime.contains("ecmascript") || matches!(mime.as_str(), "text/jscript" | "text/livescript");
    // Never what is called a picture, a sound, a film or a table: the list of the Fetch standard.
    let never = ["image/", "audio/", "video/"].iter().any(|t| mime.starts_with(t)) || mime == "text/csv";
    if script || json && mime.ends_with("json") || !(strict || never || super::fetch::nosniff(r)) {
        return Ok(());
    }
    Err(format!("the server says that it is not a script but {mime:?}"))
}

/// A script file that has arrived, with everything done that can be done before the page needs it.
pub struct Loaded {
    pub text: Arc<String>,
    pub module: bool,
    /// Served as JSON.
    pub json: bool,
    /// A module may read it: it is the page's own, or was asked for as a module and allowed.
    pub open: bool,
    /// Where it came from in the end, and whether a server has sent the browser there.
    pub url: String,
    pub turned: bool,
    /// What it imports, if it is a module.
    pub imports: Vec<String>,
    ahead: Option<Arc<Ahead>>,
}
impl Loaded {
    /// `name` is the address that was asked for, `how` see `Trust::cross`, `sums` what `integrity` says, `from` the origin of the page. Runs on a thread of
    /// the network, and has the script compiled on another one.
    pub fn new(r: Result<Response, String>, name: &str, module: bool, how: Option<bool>, sums: &str, from: &str) -> Result<Loaded, String> {
        let r = r?;
        if r.status >= 400 {
            return Err(format!("HTTP {}", r.status));
        }
        // What the page has made itself or has on its own disk comes without a name worth checking.
        is_script(&r, module && r.url.is_http(), module)?;
        // Whoever imports a module can read it, so another origin has to allow that (CORS). A classic
        // script from there runs without being asked, but stays closed to modules, unless the page wants to
        // have it allowed (`crossorigin`).
        let asks = module || how.is_some();
        let far = !super::serve::open(&r).unwrap_or_else(|| !r.url.is_http() || r.url.origin() == from);
        if asks && far && !super::fetch::allowed(&r, from, how == Some(true)) {
            return Err("the other origin does not allow reading it (CORS)".into());
        }
        crate::net::csp::sound(sums, asks || !far, &r.body)?;
        let json = r.mime().ends_with("json");
        let secret = r.header("cache-control").is_some_and(|c| c.to_ascii_lowercase().contains("no-store"));
        // The bytecode is kept on disk for the next visit. Not for the process of a tab: it would get
        // back whatever an earlier one of the site has handed in, and the engine runs bytecode unchecked.
        let site = (r.url.is_http() && !secret && r.times.sw == 0 && crate::apart::inside::me().is_none()).then(|| from.to_string());
        let (url, turned) = (r.url.to_string(), r.redirected);
        let text = Arc::new(r.into_text());
        let imports = if module && !json { catch_unwind(|| modules::imports(&text)).unwrap_or_default() } else { vec![] };
        let ahead = (text.len() >= MIN && !(json && module)).then(|| Ahead::start(text.clone(), name.into(), module, site));
        Ok(Loaded { text, module, json, open: asks || !far, url, turned, imports, ahead })
    }
}

/// Compilation of a script that has arrived but is not needed yet.
struct Ahead {
    name: String,
    module: bool,
    /// The site for which the bytecode may be kept.
    site: Option<String>,
    stage: Mutex<Stage>,
    done: Condvar,
}
enum Stage {
    Waiting(Arc<String>),
    Busy,
    Done(Option<Arc<Code>>),
}

impl Ahead {
    fn start(text: Arc<String>, name: String, module: bool, site: Option<String>) -> Arc<Ahead> {
        let a = Arc::new(Ahead { name, module, site, stage: Mutex::new(Stage::Waiting(text)), done: Condvar::new() });
        let b = a.clone();
        crate::pool::run_long(move || {
            let Stage::Waiting(t) = std::mem::replace(&mut *b.stage.lock().unwrap(), Stage::Busy) else { return };
            let key = b.key(&t);
            let kept = key.as_ref().and_then(|k| net().cache.code(k));
            let new = kept.is_none();
            let ours = !module && b.name.starts_with("graviton://");
            let code = kept.or_else(|| if ours { own(|| t.to_string(), &b.name, true) } else { catch_unwind(|| bytecode(&t, &b.name, module, true)).unwrap_or(None).map(Code::New) }.map(Arc::new));
            *b.stage.lock().unwrap() = Stage::Done(code.clone());
            b.done.notify_one();
            if let (true, Some(k), Some(c)) = (new, key, code) {
                net().cache.keep_code(&k, &c);
            }
        });
        a
    }

    /// What the bytecode goes by in the cache.
    fn key(&self, text: &str) -> Option<String> {
        self.site.as_ref().map(|s| net().cache.code_key(s, &self.name, self.module, text))
    }

    /// The bytecode, or `None` if there is an error to report or nobody has started on it.
    fn finish(&self) -> Option<Arc<Code>> {
        let mut s = self.stage.lock().unwrap();
        loop {
            match std::mem::replace(&mut *s, Stage::Busy) {
                Stage::Waiting(t) => {
                    drop(s);
                    return self.key(&t).and_then(|k| net().cache.code(&k));
                }
                Stage::Done(c) => return c,
                Stage::Busy => s = self.done.wait(s).unwrap(),
            }
        }
    }
}

/// Scripts that have been compiled, or are about to be, but have not run yet.
#[derive(Default)]
pub struct Scripts(HashMap<String, Arc<Ahead>>);

impl Scripts {
    pub fn add(&mut self, name: &str, l: &mut Loaded) {
        if let Some(a) = l.ahead.take() {
            self.0.insert(name.into(), a);
        }
    }

    fn take(this: &RefCell<Scripts>, name: &str, module: bool) -> Option<Arc<Code>> {
        let a = this.borrow_mut().0.remove(name)?;
        a.finish().filter(|_| a.module == module)
    }

    /// Runs a classic script. `None` if it still has to be compiled.
    pub fn run<'js>(this: &RefCell<Scripts>, cx: &Ctx<'js>, name: &str) -> Option<rquickjs::Result<()>> {
        start(cx, &Scripts::take(this, name, false)?, 0).map(|r| r.map(|_| ()))
    }

    /// Declares a module; `None` as above.
    pub fn module<'js>(this: &RefCell<Scripts>, cx: &Ctx<'js>, name: &str) -> Option<Module<'js, Declared>> {
        let b = Scripts::take(this, name, true)?;
        let m = unsafe { Module::load(cx.clone(), &b) };
        if m.is_err() {
            // The exception must not surface in whatever the page does next.
            cx.catch();
        }
        m.ok()
    }
}

// ---------------------------------------------------------------- texts of scripts

unsafe extern "C" fn pack(from: *const u8, n: usize, to: *mut u8, size: usize) -> usize {
    crate::lz::pack(std::slice::from_raw_parts(from, n), std::slice::from_raw_parts_mut(to, size)).unwrap_or(0)
}

unsafe extern "C" fn unpack(from: *const u8, n: usize, to: *mut u8, size: usize) -> bool {
    crate::lz::unpack(std::slice::from_raw_parts(from, n), std::slice::from_raw_parts_mut(to, size)).is_some()
}

/// Lets the engine compress the texts it keeps for `toString`, and bytecode. On Windows it does not get to know much of
/// the time zone without help.
pub fn set_helpers(cx: &Ctx) {
    unsafe {
        let rt = qjs::JS_GetRuntime(cx.as_raw().as_ptr());
        qjs::JS_SetSourcePacker(rt, Some(pack), Some(unpack));
        #[cfg(windows)]
        qjs::JS_SetZoneFunctions(Some(zone_name), Some(zone_offset));
    }
}

#[cfg(windows)]
unsafe extern "C" fn zone_name(t: f64, to: *mut u8, size: usize) -> bool {
    let name = crate::system::zone_of_user().and_then(|z| crate::system::zone_name(&z, t));
    let Some(n) = name.filter(|n| n.is_ascii() && !n.is_empty() && n.len() < size) else { return false };
    std::slice::from_raw_parts_mut(to, n.len()).copy_from_slice(n.as_bytes());
    *to.add(n.len()) = 0;
    true
}
#[cfg(windows)]
unsafe extern "C" fn zone_offset(t: f64, to: *mut i32) -> bool {
    let n = crate::system::zone_of_user().and_then(|z| crate::system::zone_offset(&z, t));
    n.is_some_and(|n| { *to = n as i32; true })
}

/// Makes `f` answer `import()`; it gets the name of the script and the specifier.
pub fn set_import<'js>(cx: &Ctx<'js>, f: Function<'js>) {
    unsafe { qjs::JS_SetImportFunction(cx.as_raw().as_ptr(), f.as_raw()) }
}

/// Has `f` asked whether a text may become code, by `eval` or as the body of a function.
pub fn set_eval<'js>(cx: &Ctx<'js>, f: Function<'js>) {
    // SAFETY: the function belongs to this context, which takes a reference of its own.
    unsafe { qjs::JS_SetEvalFunction(cx.as_raw().as_ptr(), f.as_raw()) }
}

/// Makes an object count as undefined, like `document.all`.
pub fn undetectable(v: &Value) {
    unsafe { qjs::JS_SetIsHTMLDDA(v.ctx().as_raw().as_ptr(), v.as_raw()) }
}

/// Lets go of what was unpacked of texts and bytecode, and compresses about `max` bytes of the
/// texts of scripts that were compiled in place. Returns whether that was not all.
pub fn pack_texts(cx: &Ctx, max: usize) -> bool {
    unsafe { qjs::JS_PackSources(qjs::JS_GetRuntime(cx.as_raw().as_ptr()), max) }
}

/// What `pack_texts` would let go of.
pub fn unpacked_bytes(cx: &Ctx) -> usize {
    unsafe { qjs::JS_GetUnpackedSize(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) }
}

/// Puts away functions that have not been called since the last time. They come back when they are.
pub fn rest_functions(cx: &Ctx) {
    unsafe { qjs::JS_RestFunctions(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) }
}

/// What the bytecode takes from which functions are made when they are called.
pub fn code_bytes(cx: &Ctx) -> usize {
    unsafe { qjs::JS_GetCodeSize(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) }
}

/// Returns the free memory of the page's scripts to the system.
pub fn trim(cx: &Ctx) {
    unsafe { qjs::JS_TrimHeap(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) }
}

/// How many objects, arrays, functions, other objects, variables, shapes and codes of functions
/// the scripts of a page have, and their size.
pub fn heap_parts(cx: &Ctx) -> [[usize; 2]; 7] {
    let mut p = [[0; 2]; 7];
    unsafe { qjs::JS_GetHeapParts(qjs::JS_GetRuntime(cx.as_raw().as_ptr()), p.as_mut_ptr()) }
    p
}

pub fn text_bytes(cx: &Ctx) -> usize {
    unsafe { qjs::JS_GetSourceSize(qjs::JS_GetRuntime(cx.as_raw().as_ptr())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the bytecode of the engine's own scripts anew, see `third_party/README.md`.
    #[test]
    #[ignore]
    fn make_engine_scripts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("third_party/rquickjs-sys/quickjs");
        for name in ["array-fromasync", "iterator-zip", "iterator-zip-keyed"] {
            let text = std::fs::read_to_string(dir.join(format!("builtin-{name}.js"))).unwrap();
            let rt = Runtime::new().unwrap();
            let b = Context::full(&rt).unwrap().with(|cx| unsafe {
                let (c, src) = (cx.as_raw().as_ptr(), CString::new(&*text).unwrap());
                let f = qjs::JS_Eval(c, src.as_ptr(), text.len() as _, c"x.js".as_ptr(), (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32);
                let mut n = 0;
                let p = qjs::JS_WriteObject(c, &mut n, f, (qjs::JS_WRITE_OBJ_BYTECODE | qjs::JS_WRITE_OBJ_STRIP_SOURCE | qjs::JS_WRITE_OBJ_STRIP_DEBUG) as i32);
                qjs::JS_FreeValue(c, f);
                let v = std::slice::from_raw_parts(p, n as usize).to_vec();
                qjs::js_free(c, p as _);
                v
            });
            let at = format!("qjsc_builtin_{}", name.replace('-', "_"));
            let rows: String = b.chunks(8).map(|r| r.iter().fold(String::new(), |s, b| format!("{s} 0x{b:02x},")) + "\n").collect();
            let t = format!("/* File generated automatically by the QuickJS-ng compiler. */\n\n#include <inttypes.h>\n\nconst uint32_t {at}_size = {};\n\nconst uint8_t {at}[{}] = {{\n{rows}}};\n\n", b.len(), b.len());
            std::fs::write(dir.join(format!("builtin-{name}.h")), t).unwrap();
        }
    }
    use rquickjs::loader::{ImportAttributes, Loader, Resolver};

    /// The texts of functions in the forms that minified scripts have, where columns do not help.
    const FORMS: &str = r#"
var out = [], add = (...f) => { out.push(...f); return f[0]; };
function plain(a, b) { return (function inner(x) { return x + "ü"; })(a) + b } add(plain);
class A extends Array { constructor(q) { super(); this.q = q } get size() { return 1 } static async s(x) { await x } *gen() { yield 1 } ['comp' + 1]() {} #p() {} f = () => this.#p }
add(A, A.s, A.prototype.gen, A.prototype.comp1, Object.getOwnPropertyDescriptor(A.prototype, 'size').get, new A(1).f);
class B {} add(B); add(class{ m(){} }, async x => x*2, async function(){ }, (a, b = `t${(() => 7)()}`) => ({ a, b }), x=>y=>x+y); add((x=>y=>x+y)(1));
var o = { m() { return /[/}]"/.test('') }, async *ag() {}, get g() { return 1 }, "str key"() {}, k: function () {
  // multi-line }
} }; add(o.m, o.ag, o['str key'], o.k, Object.getOwnPropertyDescriptor(o, 'g').get); /* é */ add(function late() { return 'é' });
add({render:()=>{return 1}}.render,()=>{return 1},(a,b)=>{return a+b});(function(){this.z=()=>this;add(this.z)}).call({});class C{static{this.z=()=>5;add(this.z)}}
add(Function('a','return a'), eval('(x)=>x'), Math.max, add.bind(null));
"#;

    fn loose<'js, T: rquickjs::FromJs<'js>>(cx: &Ctx<'js>, t: &str) -> T {
        let mut o = rquickjs::context::EvalOptions::default();
        o.strict = false;
        cx.eval_with_options(t, o).unwrap()
    }

    #[test]
    fn functions_keep_their_text() {
        let forms = &format!("{FORMS}add(function(){{/*{}*/}})", "text ".repeat(500));
        let run = |ahead: bool, packed: bool| {
            let rt = Runtime::new().unwrap();
            Context::full(&rt).unwrap().with(|cx| {
                set_helpers(&cx);
                if ahead {
                    start(&cx, &bytecode(forms, "a.js", false, true).unwrap(), 0).unwrap().unwrap();
                } else {
                    loose::<()>(&cx, forms);
                }
                if packed {
                    while pack_texts(&cx, 1000) {}
                    assert!(text_bytes(&cx) < forms.len() * 3 / 4);
                }
                loose::<Vec<String>>(&cx, "out.map(String)")
            })
        };
        let want = run(false, false);
        let has = |t: &str| want.iter().filter(|w| *w == t).count();
        for (t, n) in [("()=>{return 1}", 2), ("(a,b)=>{return a+b}", 1), ("()=>this", 1), ("()=>5", 1), ("async s(x) { await x }", 1), ("get g() { return 1 }", 1), ("class B {}", 1), ("(x)=>x", 1), ("function max() {\n    [native code]\n}", 1)] {
            assert_eq!(has(t), n, "{t}: {want:#?}");
        }
        for (ahead, packed) in [(true, false), (true, true), (false, true)] {
            assert_eq!(run(ahead, packed), want, "{ahead} {packed}");
        }
    }

    #[test]
    fn functions_wait_for_their_first_call() {
        const T: &str = r#"
function outer(n) { let k = n * 2; return { get() { return k }, add: d => (k += d, `${k}`), tag: () => (s => s)`a${k}b`, fail() {

  throw Error(k) } } }
function* gen(a) { for (let i = 0; i < 9; i++) yield [a, i, () => i] }
async function wait(v) { const w = await v; return (() => w + 1)() }
class P { #q = 1n; static #c = 0; constructor() { P.#c++ } up() { return ++this.#q } static get c() { return P.#c } }
class Q extends P { up() { return super.up() + 10n } get [Symbol.toStringTag]() { return 'Q\u00fc\u4e00' } }
function sites() { return () => (s => s)`x${1}` }
function never() { return /(?<x>a+)b/y.exec('aab').groups.x + 1.5 + 'never' }
var o = outer(4), g = gen('g'), g1 = g.next().value, q = new Q, later, tag = o.tag(), site = sites()();
wait(Promise.resolve(41)).then(v => later = v);
"#;
        let rt = Runtime::new().unwrap();
        Context::full(&rt).unwrap().with(|cx| {
            set_helpers(&cx);
            let filler = "function no_one_calls_this() { return 'this' + 1 }\n".repeat(100);
            start(&cx, &bytecode(&format!("{T}{filler}"), "https://h/a.js", false, true).unwrap(), 0).unwrap().unwrap();
            let before = code_bytes(&cx);
            for i in 1..5 {
                let t = loose::<Vec<String>>(&cx, "[o.get(), o.add(1), o.tag() === tag, sites()() === site && Object.isFrozen(site) && Object.isFrozen(site.raw), g.next().value[1], g1[2](), q.up(), P.c, String(q), later, never(), String(never)].map(String)");
                let want = [&*(7 + i).to_string(), &(8 + i).to_string(), "true", "true", &i.to_string(), "0", &(11 + i).to_string(), "1", "[object Q\u{fc}\u{4e00}]", if i > 1 { "42" } else { "undefined" }, "aa1.5never", T.lines().find(|l| l.contains("never")).unwrap()];
                assert_eq!(t, want, "{i}");
                let e = loose::<String>(&cx, "try { o.fail() } catch (e) { e.stack }");
                assert!(e.contains("at fail (https://h/a.js:4:"), "{e}");
                let mut c = std::ptr::null_mut();
                while unsafe { qjs::JS_ExecutePendingJob(qjs::JS_GetRuntime(cx.as_raw().as_ptr()), &mut c) } > 0 {}
                rest_functions(&cx);
                while pack_texts(&cx, 1) {}
                assert!(code_bytes(&cx) < before * 2 / 3, "{} {before}", code_bytes(&cx));
            }
        });
    }

    /// A page that has used up its memory is tidied up all the same, and wakes nobody for what cannot be done.
    #[test]
    fn resting_without_memory() {
        let rt = Runtime::new().unwrap();
        let cx = Context::full(&rt).unwrap();
        cx.with(|cx| {
            set_helpers(&cx);
            let many = format!("var f = [{}]; f.forEach(f => f())", (0..2000).map(|i| format!("() => {i} + 1")).collect::<Vec<_>>().join(","));
            start(&cx, &bytecode(&many, "a.js", false, true).unwrap(), 0).unwrap().unwrap();
            loose::<()>(&cx, &format!("var g = () => {{ /*{}*/ return 7 }}", "text ".repeat(300 << 10)));
        });
        for full in [true, false] {
            // With no memory left, and with a little that is used up on the way.
            for more in [0, 3000, 5000] {
                rt.set_memory_limit(if full { rt.memory_usage().malloc_size as usize + more } else { 0 });
                cx.with(|cx| {
                    let mut turns = 0;
                    while pack_texts(&cx, 512 << 10) {
                        turns += 1;
                        assert!(!full && turns < 5);
                    }
                    // Makes room.
                    rest_functions(&cx);
                    rest_functions(&cx);
                });
            }
            assert_eq!(cx.with(|cx| text_bytes(&cx) > 1 << 20), full);
        }
        cx.with(|cx| assert_eq!(loose::<Vec<i32>>(&cx, "f.forEach((f, i) => { if (f() != i + 1) throw i }); [f[1999](), g()]"), [2000, 7]));
    }

    /// Libraries recognise a template by its strings, which must stay the same however old the function around it is.
    #[test]
    fn templates_stay_the_same() {
        let rt = Runtime::new().unwrap();
        Context::full(&rt).unwrap().with(|cx| {
            set_helpers(&cx);
            const T: &str = "function tag(s) { return s } function comp() { return { deep: { render: () => tag`<b>${1}</b>` } } } function plain() { return () => 1 } var a = comp(); plain();";
            start(&cx, &bytecode(T, "a.js", false, true).unwrap(), 0).unwrap().unwrap();
            for early in [true, false] {
                for _ in 0..3 {
                    rest_functions(&cx);
                }
                if early {
                    loose::<()>(&cx, "var t = a.deep.render()");
                }
                assert!(loose::<bool>(&cx, "a.deep.render() === t && comp().deep.render() === t && plain()() === 1"), "{early}");
            }
        });
    }

    #[test]
    fn texts_go_with_their_functions() {
        let rt = Runtime::new().unwrap();
        Context::full(&rt).unwrap().with(|cx| {
            set_helpers(&cx);
            // Does not get smaller.
            let filler = format!("/*{}*/", (0..MIN as u32).map(|i| char::from(b'0' + (i.wrapping_mul(2654435761) >> 26) as u8)).collect::<String>());
            for i in 0..50 {
                let b = bytecode(&format!("var last=function(){{return {i};{filler}}}"), &format!("https://h/poll?{i}"), false, true).unwrap();
                start(&cx, &b, 0).unwrap().unwrap();
            }
            assert!(text_bytes(&cx) < 3 * MIN, "{}", text_bytes(&cx));
            assert!(loose::<String>(&cx, "String(last)").contains("return 49"));
        });
    }

    struct Files(Vec<(&'static str, String)>, RefCell<Scripts>);
    impl Files {
        fn text(&self, name: &str) -> String {
            self.0.iter().find(|f| f.0 == name).unwrap().1.clone()
        }
    }
    struct Names;
    impl Resolver for Names {
        fn resolve<'js>(&mut self, _: &Ctx<'js>, _: &str, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<String> {
            Ok(name.into())
        }
    }
    struct Load(std::rc::Rc<Files>);
    impl Loader for Load {
        fn load<'js>(&mut self, cx: &Ctx<'js>, name: &str, _: Option<ImportAttributes<'js>>) -> rquickjs::Result<Module<'js, Declared>> {
            match Scripts::module(&self.0 .1, cx, name) {
                Some(m) => Ok(m),
                None => Module::declare(cx.clone(), name, self.0.text(name)),
            }
        }
    }
    fn loaded(text: &str, name: &str) -> Loaded {
        let mime = if name.ends_with("json") { "application/json" } else { "text/javascript" };
        let r = Response { url: crate::net::url::Url::parse("data:x").unwrap(), status: 200, status_text: String::new(), headers: vec![("content-type".into(), mime.into())], body: Arc::new(text.into()), redirected: false, times: Default::default() };
        Loaded::new(Ok(r), name, true, None, "", "").unwrap()
    }
    /// Imports a module; those marked are compiled ahead. Returns what they left in `log`.
    fn import(files: Vec<(&'static str, bool, &str)>) -> String {
        let files = std::rc::Rc::new(Files(files.iter().map(|f| (f.0, format!("{}{}", f.2, if f.1 { " ".repeat(MIN) } else { String::new() }))).collect(), Default::default()));
        for f in &files.0 {
            files.1.borrow_mut().add(f.0, &mut loaded(&f.1, f.0));
        }
        let rt = Runtime::new().unwrap();
        rt.set_loader(Names, Load(files.clone()));
        Context::full(&rt).unwrap().with(|cx| {
            set_helpers(&cx);
            cx.globals().set("log", "").unwrap();
            let p = Module::import(&cx, files.0[0].0).and_then(|p| p.finish::<Value>());
            let why = p.err().map(|e| crate::page::js::error_text(&cx, e)).unwrap_or_default();
            assert!(!cx.has_exception());
            cx.globals().get::<_, String>("log").unwrap() + &why
        })
    }

    #[test]
    fn import_cycles() {
        for n in 0..8 {
            let l = vec![
                ("a", n & 1 > 0, "import {b} from 'b'; import {c} from 'c'; export const a = () => 1; log += 'a' + b() + c();"),
                ("b", n & 2 > 0, "import {a} from 'a'; export function b() { return 2 } log += 'b' + typeof a;"),
                ("c", n & 4 > 0, "import * as a from 'a'; export function c() { return 3 } log += 'c' + Object.keys(a);"),
            ];
            let l = l.into_iter().map(|(n, b, t)| (n, b, if n == "b" { t.replace(" + typeof a", "") } else { t.replace("Object.keys(a)", "typeof a") })).collect::<Vec<_>>();
            assert_eq!(import(l.iter().map(|l| (l.0, l.1, &*l.2)).collect()), "bcobjecta23", "{n}");
        }
    }

    #[test]
    fn import_attributes() {
        for n in 0..4 {
            let l = vec![
                ("x", n & 1 > 0, "import d from 'd.json' with {type: 'json'}; import {y} from 'y'; log += '' + d.v + y;"),
                ("y", n & 2 > 0, "import d from 'd.json' with {type: 'json'}; export const y = d.v; d.v++;"),
                ("d.json", false, "export default {v: 1}"),
            ];
            assert_eq!(import(l), "21", "{n}");
        }
    }

    #[test]
    fn failed_modules_leave_nothing_behind() {
        for big in [false, true] {
            let e = import(vec![("a", big, "import {nope} from 'b'; log += 'ran'"), ("b", big, "export const yes = 1")]);
            assert!(e.starts_with("SyntaxError"), "{e}");
            let e = import(vec![("a", big, "import {yes} from 'b'; log += 'ran'"), ("b", big, "export const yes = ")]);
            assert!(e.starts_with("SyntaxError"), "{e}");
        }
        let rt = Runtime::new().unwrap();
        Context::full(&rt).unwrap().with(|cx| {
            let l = RefCell::new(Scripts::default());
            l.borrow_mut().add("m", &mut loaded(&" ".repeat(MIN), "m"));
            // Bytecode that cannot be loaded. The other thread has to be done, or it would still change this.
            let a = l.borrow().0["m"].clone();
            while !matches!(*a.stage.lock().unwrap(), Stage::Done(_)) {
                std::thread::yield_now();
            }
            *a.stage.lock().unwrap() = Stage::Done(Some(Arc::new(Code::New(vec![1, 2, 3]))));
            assert!(Scripts::module(&l, &cx, "m").is_none());
            assert!(!cx.has_exception());
        });
    }

    #[test]
    fn what_may_run() {
        fn load(url: &str, h: &[(&str, &str)], module: bool) -> Result<Loaded, String> {
            let r = Response { url: crate::net::url::Url::parse(url).unwrap(), status: 200, status_text: String::new(), headers: h.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), body: Arc::new(b"1".to_vec()), redirected: false, times: Default::default() };
            Loaded::new(Ok(r), url, module, None, "", "https://a.test")
        }
        let (js, text) = (("content-type", "text/javascript"), ("content-type", "text/plain"));
        // A module of another origin needs its leave. A classic script runs without, but no module reads it.
        assert!(load("https://b.test/m.js", &[js], true).is_err());
        assert!(load("https://b.test/m.js", &[js, ("access-control-allow-origin", "*")], true).is_ok_and(|l| l.open));
        assert!(load("https://b.test/m.js", &[js], false).is_ok_and(|l| !l.open));
        assert!(load("https://a.test/m.js", &[js], true).is_ok_and(|l| l.open) && load("https://a.test/m.js", &[js], false).is_ok_and(|l| l.open));
        // A module has to be called a script. A classic one only must not be called a picture or a table.
        assert!(load("https://a.test/m", &[text], true).is_err() && load("https://a.test/m", &[text], false).is_ok());
        assert!(load("https://a.test/m", &[("content-type", "text/csv")], false).is_err() && load("https://a.test/m", &[("content-type", "image/png")], false).is_err());
        assert!(load("https://a.test/m", &[text, ("x-content-type-options", "nosniff")], false).is_err());
        assert!(load("https://a.test/d.json", &[("content-type", "application/json")], true).is_ok_and(|l| l.json));
        // With `crossorigin` the other origin is asked for a classic script as well. Only then the page hears whether it is
        // the right file.
        let far = |h: &[(&str, &str)], how, sums: &str| {
            let r = Response { url: crate::net::url::Url::parse("https://b.test/m.js").unwrap(), status: 200, status_text: String::new(), headers: h.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), body: Arc::new(b"1".to_vec()), redirected: false, times: Default::default() };
            Loaded::new(Ok(r), "https://b.test/m.js", false, how, sums, "https://a.test").map(|l| l.open)
        };
        let (all, us, money) = (("access-control-allow-origin", "*"), ("access-control-allow-origin", "https://a.test"), ("access-control-allow-credentials", "true"));
        // `echo -n 1 | openssl dgst -sha256 -binary | openssl base64`
        const ONE: &str = "sha256-a4ayc/80/OGda4BO/1o/V0etpOqiLx1JwB5S3beHW0s=";
        assert!(far(&[js], Some(false), "").is_err() && far(&[js, all], Some(true), "").is_err());
        assert_eq!([far(&[js, all], Some(false), ""), far(&[js, us, money], Some(true), ""), far(&[js, all], Some(false), ONE)], [const { Ok(true) }; 3]);
        assert!(far(&[js, all], Some(false), "sha256-b4ayc/80/OGda4BO/1o/V0etpOqiLx1JwB5S3beHW0s=").is_err() && far(&[js, all], None, ONE).is_err());
    }

    #[test]
    fn compiling_has_a_limit() {
        // Every function takes several hundred bytes while its script is parsed.
        let t = format!("x=[{}]", "()=>0,".repeat(2 << 20));
        assert!(bytecode(&t, "a.js", false, true).is_none());
    }
}
