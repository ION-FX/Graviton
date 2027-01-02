//! What scripts do with nodes all the time, without a detour through `js/dom.js`: these
//! functions take the place of methods and getters that could as well be written there.
use super::bind::{self, int, made, string, Argv, Entry, Home, Js, Raw, Ret, T};
use super::host::Host;
use super::js::{after_insert, before_remove, selectors, set_attr, Nul};
use crate::css::select;
use crate::dom::*;
use rquickjs::{qjs, Ctx, Error, Result, Value};
use std::borrow::Cow;
use std::cell::Cell;
use std::ffi::c_int;

/// What `js/dom.js` hands over.
pub struct Web {
    c: *mut qjs::JSContext,
    /// The symbol under which a wrapper has the number of its node.
    id: qjs::JSAtom,
    /// The wrappers by the numbers of their nodes, an array.
    wraps: Raw,
    /// Makes a wrapper, throws the exception for a bad selector, sets an attribute that
    /// others want to know about.
    make: Raw,
    bad: Raw,
    set: Raw,
    /// `NodeList.prototype`
    list: Raw,
    /// Does something with a node that is in another window.
    far: Raw,
    /// Whether there are documents besides that of the page.
    pub others: Cell<bool>,
}
impl Web {
    pub fn new<'js>(cx: &Ctx<'js>, l: &[Value<'js>]) -> Web {
        let c = cx.as_raw().as_ptr();
        // SAFETY: the references are given back in `drop`.
        let v = |i: usize| l.get(i).map_or(qjs::JS_UNDEFINED, |v| unsafe { qjs::JS_DupValue(c, v.as_raw()) });
        let id = unsafe { qjs::JS_ValueToAtom(c, l[0].as_raw()) };
        Web { c, id, wraps: v(1), make: v(2), bad: v(3), set: v(4), list: v(5), far: v(6), others: Cell::new(false) }
    }
}
impl Drop for Web {
    fn drop(&mut self) {
        // SAFETY: goes before the context (`bind::leave`).
        unsafe {
            [self.wraps, self.make, self.bad, self.set, self.list, self.far].into_iter().for_each(|v| qjs::JS_FreeValue(self.c, v));
            qjs::JS_FreeAtom(self.c, self.id);
        }
    }
}

impl Home {
    #[inline]
    fn c(&self) -> *mut qjs::JSContext {
        self.cx.as_raw().as_ptr()
    }
    pub fn web(&self) -> Result<&Web> {
        self.web.get().ok_or(Error::Unknown)
    }
    /// The node that a wrapper stands for.
    #[inline]
    fn id(&self, w: &Web, v: Raw) -> Option<NodeId> {
        // SAFETY: `v` is alive, as it comes from the caller.
        unsafe {
            if !qjs::JS_IsObject(v) {
                return None;
            }
            let i = qjs::JS_GetProperty(self.c(), v, w.id);
            // What a page has put around a node is none.
            int(i).filter(|_| !qjs::JS_IsProxy(v) || qjs::JS_IsOwnProxy(self.c(), v)).map(|i| i as NodeId).or_else(|| {
                qjs::JS_FreeValue(self.c(), i);
                None
            })
        }
    }
    fn this(&self, v: Raw) -> Result<Option<NodeId>> {
        Ok(self.id(self.web()?, v))
    }
    /// What has been asked of something that is no node of this window: `name` is got, set or called (`how` is 0, 1 or
    /// 2) where it is, or it is an error. With 3 this only finds out whether `this` is a node of another window.
    #[cold]
    fn far(&self, this: Raw, name: &str, how: i32, a: &Argv) -> Result<Raw> {
        let mut l = vec![name.ret(&self.cx)?, how.ret(&self.cx)?];
        // SAFETY: the values live until the call is over, and the text goes after it.
        unsafe {
            l.insert(0, this);
            l.extend_from_slice(a.all());
            let r = self.call(self.web()?.far, &mut l);
            qjs::JS_FreeValue(self.c(), l[1]);
            r
        }
    }
    /// Nothing of the document may be borrowed, as this can run scripts.
    #[inline]
    pub fn wrap(&self, id: NodeId) -> Result<Js> {
        if id == 0 {
            return Ok(Js(qjs::JS_NULL));
        }
        let w = self.web()?;
        // SAFETY: these are values of this context.
        unsafe {
            let v = qjs::JS_GetPropertyUint32(self.c(), w.wraps, id);
            if !qjs::JS_IsUndefined(v) {
                return made(v).map(Js);
            }
            self.call(w.make, &mut [id.ret(&self.cx)?]).map(Js)
        }
    }
    /// # Safety
    /// The values have to be alive.
    unsafe fn call(&self, f: Raw, a: &mut [Raw]) -> Result<Raw> {
        made(qjs::JS_Call(self.c(), f, qjs::JS_UNDEFINED, a.len() as c_int, a.as_mut_ptr()))
    }
    #[cold]
    fn bad(&self, s: &str) -> Error {
        let go = || -> Result<()> {
            let s = s.ret(&self.cx)?;
            // SAFETY: the text is ours, and the call always throws.
            unsafe {
                let r = self.call(self.web()?.bad, &mut [s]);
                qjs::JS_FreeValue(self.c(), s);
                r.map(|v| qjs::JS_FreeValue(self.c(), v))
            }
        };
        go().err().unwrap_or(Error::Unknown)
    }
    /// A `NodeList`, or something with another prototype.
    pub fn list(&self, l: &[NodeId], proto: Raw) -> Result<Js> {
        let mut v = Vec::with_capacity(l.len());
        for &n in l {
            match self.wrap(n) {
                Ok(w) => v.push(w.0),
                Err(e) => {
                    // SAFETY: nobody else has these references.
                    v.into_iter().for_each(|v| unsafe { qjs::JS_FreeValue(self.c(), v) });
                    return Err(e);
                }
            }
        }
        self.list_raw(&v, proto)
    }
    pub fn list_of(&self, mut l: bind::Items, proto: Raw) -> Result<Js> {
        self.list_raw(&std::mem::take(&mut l.0), proto)
    }
    /// Takes the references over.
    fn list_raw(&self, l: &[Raw], proto: Raw) -> Result<Js> {
        // SAFETY: so does the engine.
        unsafe {
            let proto = if qjs::JS_IsObject(proto) { proto } else { self.web()?.list };
            made(qjs::JS_NewListFrom(self.c(), proto, l.len() as c_int, l.as_ptr())).map(Js)
        }
    }
    fn tag(&self, n: NodeId) -> Result<Js> {
        let d = self.h.doc.borrow();
        match d.d.el(n) {
            Some(e) if e.ns == Ns::Html && !d.d.in_xml(n) => bind::js(&self.cx, d.d.full_name(n).to_ascii_uppercase()),
            _ => bind::js(&self.cx, &*d.d.full_name(n)),
        }
    }
    fn set(&self, this: Raw, n: NodeId, k: Raw, v: Raw) -> Result<()> {
        let k = string(&self.cx, k)?;
        let k = key(&self.h.doc.borrow().d, n, k.0);
        // Not every text may get into an attribute that is code, and an object that is trusted has to get there as such.
        if self.world == 0 && self.h.doc.borrow().csp.strict() != 0 {
            return self.set_by(this, &k, v);
        }
        let v = string(&self.cx, v)?;
        self.set_as(this, n, &k, v.0)
    }
    /// The same by way of the script.
    fn set_by(&self, this: Raw, k: &str, v: Raw) -> Result<()> {
        let (w, k) = (self.web()?, k.ret(&self.cx)?);
        // SAFETY: the name is ours, and the others belong to the caller.
        unsafe {
            let r = self.call(w.set, &mut [this, k, v]);
            qjs::JS_FreeValue(self.c(), k);
            r.map(|v| qjs::JS_FreeValue(self.c(), v))
        }
    }
    fn set_as(&self, this: Raw, n: NodeId, k: &str, v: &str) -> Result<()> {
        let custom = || {
            let d = &self.h.doc.borrow().d;
            !d.defined.is_empty() && d.el(n).is_some_and(|e| d.is_custom(e))
        };
        if self.world != 0 || self.h.worlds.ask(ATTRS) || self.h.askers(n, ATTRS).is_some() || k.starts_with("on") || matches!(k, "open" | "nonce") || !named_well(k) || custom() || matches!(k, "width" | "height") && self.h.s.borrow().canvases.contains_key(&n) {
            let v = v.ret(&self.cx)?;
            let r = self.set_by(this, k, v);
            // SAFETY: the text is ours.
            unsafe { qjs::JS_FreeValue(self.c(), v) }
            return r;
        }
        if set_attr(&self.h, n, k, v) {
            self.h.run_inserted(&self.cx);
        }
        Ok(())
    }
    /// The `<head>` or `<body>` of a document.
    fn part(&self, n: NodeId, tag: &str) -> Result<Js> {
        let c = {
            let d = &self.h.doc.borrow().d;
            let first = |n: NodeId, f: &dyn Fn(NodeId) -> bool| d.children(n).find(|&c| f(c)).unwrap_or(0);
            match first(n, &|c| d.el(c).is_some()) {
                0 => 0,
                h => first(h, &|c| d.el(c).is_some_and(|e| e.tag.as_str() == tag)),
            }
        };
        self.wrap(c)
    }
    /// The node next to `n` in some direction that is an element.
    fn element(&self, n: NodeId, first: fn(&Node) -> NodeId, next: fn(&Node) -> NodeId) -> Result<Js> {
        let d = self.h.doc.borrow();
        let mut c = first(d.d.n(n));
        while c != 0 && d.d.el(c).is_none() {
            c = next(d.d.n(c));
        }
        drop(d);
        self.wrap(c)
    }
}

/// What a `MutationObserver` can look at: children and attributes.
pub const KIDS: u32 = 0;
pub const ATTRS: u32 = 1;

/// A node as seen from `from`: what has the shadow tree that it is in, if `from` is outside of that.
pub fn seen_from(d: &Dom, mut n: NodeId, from: NodeId) -> NodeId {
    let up = |r: NodeId| if let Data::Shadow { host } = d.n(r).data { Some(d.root_of(host, false)) } else { None };
    loop {
        let root = d.root_of(n, false);
        let Data::Shadow { host } = d.n(root).data else { return n };
        if std::iter::successors(Some(d.root_of(from, false)), |&r| up(r)).any(|r| r == root) {
            return n;
        }
        n = host;
    }
}
/// The way of an event from `n` up: pairs of a node and the target as seen from there. `rel` is what else it is about,
/// like where the pointer comes from, or 0. Where both are the same nothing has happened, and the way ends.
pub fn path(d: &Dom, n: NodeId, composed: bool, rel: NodeId) -> Vec<NodeId> {
    let (first, mut n, mut seen) = (n, n, n);
    let same = |n: NodeId| rel != 0 && seen_from(d, rel, n) == n;
    if n != rel && same(n) {
        return vec![];
    }
    let mut v = vec![n, seen];
    loop {
        let p = d.n(n).parent;
        if p != 0 {
            n = match slot_of(d, n) { 0 => p, s => s };
        } else {
            let Data::Shadow { host } = d.n(n).data else { return v };
            // Others only stay in the tree they were sent in.
            if !composed && d.root_of(first, false) == n {
                return v;
            }
            if d.root_of(seen, false) == n {
                if same(host) {
                    return v;
                }
                seen = host;
            }
            n = host;
        }
        v.extend([n, seen]);
    }
}
/// The slot in which a child of an element with a shadow tree is shown.
pub fn slot_of(d: &Dom, n: NodeId) -> NodeId {
    let p = d.n(n).parent;
    if d.el(p).is_none_or(|e| e.shadow == 0) {
        return 0;
    }
    let f = d.flat_parent(n);
    if d.tag(f) == "slot" { f } else { 0 }
}

/// Which of two places, as nodes with offsets, comes first in the tree that both are in: -1, 0 or 1.
pub fn places(d: &Dom, a: (NodeId, u32), b: (NodeId, u32)) -> i32 {
    // Where in `p` the node `n` is that is somewhere below.
    let within = |p: NodeId, mut n: NodeId| {
        while d.n(n).parent != p {
            n = d.n(n).parent;
        }
        super::caret::index(d, n)
    };
    if a.0 == b.0 {
        a.1.cmp(&b.1) as i32
    } else if d.contains(a.0, b.0) {
        if within(a.0, b.0) < a.1 { 1 } else { -1 }
    } else if d.contains(b.0, a.0) {
        if within(b.0, a.0) < b.1 { -1 } else { 1 }
    } else {
        d.order(a.0, b.0) as i32
    }
}
/// The elements below `n` with a name: in the namespace `space`, empty for none, or with a prefix as it was written. `*`
/// is any.
pub fn by_names(d: &Dom, n: NodeId, space: Option<&str>, name: &str) -> Vec<NodeId> {
    let (mut l, mut c, xml) = (vec![], d.next_in(n, n), d.in_xml(n));
    let low = if xml { name.to_string() } else { name.to_ascii_lowercase() };
    while c != 0 {
        if let Some(e) = d.el(c) {
            let fits = match space {
                Some(s) => (s == "*" || s == d.space(c)) && (name == "*" || name == e.tag.as_str()),
                None => name == "*" || *d.full_name(c) == *if e.ns == Ns::Html { &low[..] } else { name },
            };
            if fits {
                l.push(c);
            }
        }
        c = d.next_in(c, n);
    }
    l
}

/// The words of an attribute like `class`, each once.
pub fn word_list(s: &str) -> Vec<&str> {
    let mut l: Vec<&str> = vec![];
    for w in s.split_ascii_whitespace() {
        if !l.contains(&w) {
            l.push(w);
        }
    }
    l
}
/// Changes a list of words like `class`: adds those of `words`, or removes them. `None` if it
/// is right already.
pub fn words(old: Option<&str>, words: &str, add: bool) -> Option<String> {
    let mut l = word_list(old.unwrap_or(""));
    for w in words.split(' ') {
        if !add {
            l.retain(|x| *x != w);
        } else if !l.contains(&w) {
            l.push(w);
        }
    }
    let v = l.join(" ");
    if Some(&*v) == old || v.is_empty() && old.is_none() { None } else { Some(v) }
}

/// Attributes of HTML elements have small letters.
fn key<'a>(d: &Dom, n: NodeId, k: &'a str) -> Cow<'a, str> {
    if k.bytes().any(|b| b.is_ascii_uppercase()) && d.el(n).is_none_or(|e| e.ns == Ns::Html) && !d.in_xml(n) { k.to_ascii_lowercase().into() } else { k.into() }
}
fn named_well(k: &str) -> bool {
    !k.is_empty() && !k.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '=' | '/' | '\u{feff}'))
}
/// The type of a node, as scripts count them.
pub fn kind(d: &Dom, n: NodeId) -> u32 {
    match d.n(n).data {
        Data::Element(_) => 1,
        Data::Text(_) if matches!(d.odd.get(&n), Some(Odd::Cdata)) => 4,
        Data::Text(_) => 3,
        Data::Comment(_) if matches!(d.odd.get(&n), Some(Odd::Pi(_))) => 7,
        Data::Comment(_) => 8,
        Data::Document => 9,
        Data::Doctype(_) => 10,
        _ => 11,
    }
}

macro_rules! natives {
    ($($how:ident $name:literal |$x:ident, $n:ident $(, $a:ident)?| $body:expr;)*) => {
        &[$(natives!(@ $how, $name, |$x, $n $(, $a)?| $body)),*]
    };
    (@ get, $name:literal, |$x:ident, $n:ident| $body:expr) => {{
        unsafe extern "C" fn c(cx: *mut qjs::JSContext, this: Raw) -> Raw {
            bind::run(cx, this, 0, std::ptr::null_mut(), |$x, a| { let Some($n) = $x.this(a.this)? else { return $x.far(a.this, $name, 0, a) }; Ret::ret($body, &$x.cx) })
        }
        bind::getter(concat!("get ", $name, "\0"), c)
    }};
    (@ set, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => {{
        unsafe extern "C" fn c(cx: *mut qjs::JSContext, this: Raw, v: Raw) -> Raw {
            let mut v = v;
            bind::run(cx, this, 1, &mut v, |$x, $a| { let Some($n) = $x.this($a.this)? else { return $x.far($a.this, $name, 1, $a) }; Ret::ret($body, &$x.cx) })
        }
        bind::setter(concat!("set ", $name, "\0"), c)
    }};
    (@ none, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => { natives!(@@ 0, $name, |$x, $n, $a| $body) };
    (@ one, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => { natives!(@@ 1, $name, |$x, $n, $a| $body) };
    (@ two, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => { natives!(@@ 2, $name, |$x, $n, $a| $body) };
    (@@ $len:literal, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => {{
        unsafe extern "C" fn c(cx: *mut qjs::JSContext, this: Raw, n: c_int, v: *mut Raw) -> Raw {
            if n < $len {
                return qjs::JS_ThrowTypeError(cx, concat!($len, " argument(s) required for '", $name, "'.\0").as_ptr().cast());
            }
            bind::run(cx, this, n, v, |$x, $a| { let Some($n) = $x.this($a.this)? else { return $x.far($a.this, $name, 2, $a) }; Ret::ret($body, &$x.cx) })
        }
        bind::fun(concat!($name, "\0"), $len, c)
    }};
}

/// `hide(o, k, v)`: gives `o` a property that nobody lists, and returns `o`.
unsafe extern "C" fn hide(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n < 3 {
        return qjs::JS_ThrowTypeError(cx, c"hide".as_ptr());
    }
    let (o, k, v) = (*v, *v.add(1), *v.add(2));
    let k = qjs::JS_ValueToAtom(cx, k);
    if k == qjs::JS_ATOM_NULL {
        return qjs::JS_EXCEPTION;
    }
    let r = qjs::JS_DefinePropertyValue(cx, o, k, qjs::JS_DupValue(cx, v), (qjs::JS_PROP_CONFIGURABLE | qjs::JS_PROP_WRITABLE | qjs::JS_PROP_THROW) as c_int);
    qjs::JS_FreeAtom(cx, k);
    if r < 0 { qjs::JS_EXCEPTION } else { qjs::JS_DupValue(cx, o) }
}
/// `def(o, props)`: gives `o` all properties of `props`, unlisted; `def(o, props, true)` only the inner ones.
unsafe extern "C" fn def(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    use qjs::*;
    if n < 2 {
        return JS_ThrowTypeError(cx, c"def".as_ptr());
    }
    let (o, from) = (*v, *v.add(1));
    let (mut tab, mut len) = (std::ptr::null_mut(), 0);
    let which = if n > 2 && JS_ToBool(cx, *v.add(2)) == 1 { JS_GPN_PRIVATE_MASK } else { JS_GPN_STRING_MASK | JS_GPN_SYMBOL_MASK | JS_GPN_PRIVATE_MASK };
    if JS_GetOwnPropertyNames(cx, &mut tab, &mut len, from, which as c_int) < 0 {
        return JS_EXCEPTION;
    }
    let mut ok = true;
    for i in 0..len as usize {
        let k = (*tab.add(i)).atom;
        let mut d: JSPropertyDescriptor = std::mem::zeroed();
        if JS_GetOwnProperty(cx, &mut d, from, k) <= 0 {
            ok = false;
            break;
        }
        let has = if d.flags as u32 & JS_PROP_GETSET != 0 { JS_PROP_HAS_GET | JS_PROP_HAS_SET } else { JS_PROP_HAS_VALUE | JS_PROP_HAS_WRITABLE };
        let how = d.flags as u32 & (JS_PROP_CONFIGURABLE | JS_PROP_WRITABLE) | has | JS_PROP_HAS_CONFIGURABLE | JS_PROP_HAS_ENUMERABLE | JS_PROP_THROW;
        ok = JS_DefineProperty(cx, o, k, d.value, d.getter, d.setter, how as c_int) >= 0;
        [d.value, d.getter, d.setter].into_iter().for_each(|v| JS_FreeValue(cx, v));
        if !ok {
            break;
        }
    }
    JS_FreePropertyEnum(cx, tab, len);
    if ok { JS_UNDEFINED } else { JS_EXCEPTION }
}
/// `shape(o)`: what kinds of properties an object has, see `JS_PropertyKinds`. Runs nothing of it. `shape(o, true)`: only
/// whether it is a proxy.
// SAFETY: the engine calls this with its own context and `n` live values, and no more than those are read.
unsafe extern "C" fn shape(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    match n {
        0 => qjs::JS_UNDEFINED,
        1 => qjs::JS_MKVAL(qjs::JS_TAG_INT, qjs::JS_PropertyKinds(cx, *v)),
        _ => if qjs::JS_IsProxy(*v) { qjs::JS_TRUE } else { qjs::JS_FALSE },
    }
}
/// `part(o, most)`: what another window gets of an ordinary list or record, see `JS_PlainPart`.
// SAFETY: the engine calls this with its own context and `n` live values, and no more than those are read.
unsafe extern "C" fn part(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    let mut most = 0.0;
    if n < 2 || qjs::JS_ToFloat64(cx, &mut most, *v.add(1)) < 0 { qjs::JS_UNDEFINED } else { qjs::JS_PlainPart(cx, *v, most) }
}
/// `quiet(o, k)`: whether nothing runs when the property is read, see `JS_ReadsQuietly`.
// SAFETY: the engine calls this with its own context and `n` live values, and no more than those are read.
unsafe extern "C" fn quiet(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n > 1 && qjs::JS_ReadsQuietly(cx, *v, *v.add(1)) { qjs::JS_TRUE } else { qjs::JS_FALSE }
}
/// `kept(proto, k, set)`: gives a class an attribute that its instances keep in `_k`. Without `set` only our script can
/// change it, with an assignment.
unsafe extern "C" fn kept(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n < 3 {
        return qjs::JS_ThrowTypeError(cx, c"kept".as_ptr());
    }
    if qjs::JS_DefineKept(cx, *v, *v.add(1), *v.add(2)) < 0 { qjs::JS_EXCEPTION } else { qjs::JS_UNDEFINED }
}
/// `inner(k)`: the key that `_k` is in our script.
unsafe extern "C" fn inner(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n < 1 { qjs::JS_UNDEFINED } else { qjs::JS_InnerName(cx, *v) }
}
/// `prop(o, k, get, set)`: gives `o` a listed property.
unsafe extern "C" fn prop(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    use qjs::*;
    if n < 3 {
        return JS_ThrowTypeError(cx, c"prop".as_ptr());
    }
    let k = JS_ValueToAtom(cx, *v.add(1));
    if k == JS_ATOM_NULL {
        return JS_EXCEPTION;
    }
    let how = JS_PROP_CONFIGURABLE | JS_PROP_ENUMERABLE | JS_PROP_HAS_CONFIGURABLE | JS_PROP_HAS_ENUMERABLE | JS_PROP_HAS_GET | JS_PROP_HAS_SET | JS_PROP_THROW;
    let r = JS_DefineProperty(cx, *v, k, JS_UNDEFINED, *v.add(2), if n > 3 { *v.add(3) } else { JS_UNDEFINED }, how as c_int);
    JS_FreeAtom(cx, k);
    if r < 0 { JS_EXCEPTION } else { JS_UNDEFINED }
}
/// How many arguments functions want, where that is not what our script has for them: a line for each class, with
/// `:number` for the class itself, then its methods, those of the class itself with a dot; or for a function of the window.
const ARGS: &str = include_str!("js/args.txt");
/// Gives functions the `length` that `ARGS` has for them. After it is `!` for a class that only the browser makes
/// something of, and `~` for a function that gives a promise even if it is called in the wrong way.
unsafe fn lengths(cx: *mut qjs::JSContext, g: Raw, late: Option<Raw>) -> bool {
    use qjs::*;
    let own = |o: Raw, name: &str, asked: bool| {
        let k = JS_NewAtomLen(cx, name.as_ptr().cast(), name.len() as _);
        let mut d: JSPropertyDescriptor = std::mem::zeroed();
        let r = JS_GetOwnProperty(cx, &mut d, o, k);
        JS_FreeAtom(cx, k);
        if r <= 0 {
            return JS_UNDEFINED;
        }
        JS_FreeValue(cx, d.setter);
        // For a property that is asked for, what does that.
        if asked && JS_IsFunction(cx, d.getter) {
            JS_FreeValue(cx, d.value);
            return d.getter;
        }
        JS_FreeValue(cx, d.getter);
        d.value
    };
    let mut ok = true;
    // For a class that comes later only its own line.
    let of = late.map(|c| { let k = JS_GetPropertyStr(cx, c, c"name".as_ptr()); let t = JS_ToCString(cx, k); JS_FreeValue(cx, k); let r = if t.is_null() { String::new() } else { std::ffi::CStr::from_ptr(t).to_string_lossy().into_owned() }; JS_FreeCString(cx, t); r });
    for l in ARGS.lines() {
        let mut w = l.split(' ').map(|w| w.split_once(':').unwrap_or((w, "")));
        let number = |n: &str| n.trim_end_matches(['!', '~']).parse::<c_int>().ok();
        let Some((name, n)) = w.next() else { continue };
        if of.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let c = late.map_or_else(|| own(g, name, false), |c| JS_DupValue(cx, c));
        if JS_IsObject(c) {
            if let Some(n) = number(n) {
                ok &= JS_SetFunctionLength(cx, c, n) >= 0;
            }
            if n.ends_with('!') {
                JS_SetFunctionCalls(c, JS_CALLS_NONE);
            }
            let proto = if w.clone().next().is_some() { JS_GetPropertyStr(cx, c, c"prototype".as_ptr()) } else { JS_UNDEFINED };
            for (k, n) in w {
                let of_class = k.strip_prefix('.');
                let k = of_class.unwrap_or(k);
                let mut f = if JS_IsObject(proto) && of_class.is_none() { own(proto, k, true) } else { JS_UNDEFINED };
                if !JS_IsFunction(cx, f) {
                    JS_FreeValue(cx, f);
                    f = own(c, k, true);
                }
                if JS_IsFunction(cx, f) {
                    if let Some(n) = number(n) {
                        ok &= JS_SetFunctionLength(cx, f, n) >= 0;
                    }
                    if n.ends_with('~') {
                        JS_SetFunctionCalls(f, JS_CALLS_REJECT);
                    }
                }
                JS_FreeValue(cx, f);
            }
            JS_FreeValue(cx, proto);
        }
        JS_FreeValue(cx, c);
    }
    ok
}
/// `listed(window, names, Node, EventTarget)`: gives all that the browser has put on the window, so all that is not one
/// of `names`, the attributes that Web IDL wants. Functions can be listed, and so can what classes and their prototypes
/// have; constants cannot be changed. What is made when somebody asks for it stays as it is. And calls with too few
/// arguments or on the wrong thing fail from now on.
unsafe extern "C" fn listed(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    use qjs::*;
    if n < 4 {
        return JS_ThrowTypeError(cx, c"listed".as_ptr());
    }
    let (g, names) = (*v, *v.add(1));
    let of = |k: usize| { let p = JS_GetPropertyStr(cx, *v.add(k), c"prototype".as_ptr()); JS_FreeValue(cx, p); p };
    // The classes keep both.
    let (node, target) = (of(2), of(3));
    let is = |a: Raw, b: Raw| JS_IsObject(a) && JS_VALUE_GET_PTR(a) == JS_VALUE_GET_PTR(b);
    // What calls of the functions of a prototype need.
    let guard = |proto: Raw| {
        if is(proto, target) {
            return JS_GUARD_GLOBAL;
        }
        let mut p = JS_DupValue(cx, proto);
        while JS_IsObject(p) && !is(p, node) {
            let q = JS_GetPrototype(cx, p);
            JS_FreeValue(cx, p);
            p = q;
        }
        let found = JS_IsObject(p);
        JS_FreeValue(cx, p);
        if found { JS_GUARD_BRAND } else { JS_GUARD_THIS }
    };
    let mut first = std::collections::HashSet::new();
    for i in 0.. {
        let k = JS_GetPropertyUint32(cx, names, i);
        if !JS_IsString(k) {
            JS_FreeValue(cx, k);
            break;
        }
        first.insert(JS_ValueToAtom(cx, k));
        JS_FreeValue(cx, k);
    }
    let (mut tab, mut len, mut ok) = (std::ptr::null_mut(), 0, lengths(cx, g, None));
    if JS_GetOwnPropertyNames(cx, &mut tab, &mut len, g, JS_GPN_STRING_MASK as c_int) < 0 {
        (len, ok) = (0, false);
    }
    for k in (0..len as usize).map(|k| (*tab.add(k)).atom).filter(|k| !first.contains(k)) {
        let mut d: JSPropertyDescriptor = std::mem::zeroed();
        if JS_GetOwnProperty(cx, &mut d, g, k) <= 0 {
            continue;
        }
        if JS_IsFunction(cx, d.value) {
            let name = JS_AtomToCStringLen(cx, std::ptr::null_mut(), k);
            // The old names of some classes begin with `webkit`.
            let class = !name.is_null() && { let b = std::ffi::CStr::from_ptr(name).to_bytes(); b.first().is_some_and(u8::is_ascii_uppercase) || b.starts_with(b"webkit") };
            JS_FreeCString(cx, name);
            if class {
                ok &= JS_GuardProperties(cx, d.value, JS_GUARD_ARGS) == 0;
                let proto = JS_GetPropertyStr(cx, d.value, c"prototype".as_ptr());
                ok &= JS_ListProperties(cx, d.value, true) == 0 && JS_ListProperties(cx, proto, false) == 0;
                if JS_IsObject(proto) {
                    ok &= JS_GuardProperties(cx, proto, guard(proto)) == 0;
                }
                JS_FreeValue(cx, proto);
            } else {
                ok &= JS_DefineProperty(cx, g, k, JS_UNDEFINED, JS_UNDEFINED, JS_UNDEFINED, (JS_PROP_HAS_ENUMERABLE | JS_PROP_ENUMERABLE) as c_int) >= 0;
            }
        } else if JS_IsObject(d.value) {
            // What only holds functions.
            let name = JS_AtomToCStringLen(cx, std::ptr::null_mut(), k);
            if !name.is_null() && matches!(std::ffi::CStr::from_ptr(name).to_bytes(), b"CSS" | b"WebAssembly") {
                ok &= JS_GuardProperties(cx, d.value, JS_GUARD_ARGS) == 0;
            }
            JS_FreeCString(cx, name);
        }
        [d.value, d.getter, d.setter].into_iter().for_each(|v| JS_FreeValue(cx, v));
    }
    ok &= JS_GuardProperties(cx, g, JS_GUARD_GLOBAL) == 0;
    JS_FreePropertyEnum(cx, tab, len);
    first.into_iter().for_each(|k| JS_FreeAtom(cx, k));
    if ok { JS_UNDEFINED } else { JS_ThrowOutOfMemory(cx) }
}
/// `shaped(class)`: what `listed` does, for a class that comes after it.
unsafe extern "C" fn shaped(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    use qjs::*;
    if n > 0 {
        let proto = JS_GetPropertyStr(cx, *v, c"prototype".as_ptr());
        if !lengths(cx, *v, Some(*v)) || JS_ListProperties(cx, *v, true) != 0 || JS_ListProperties(cx, proto, false) != 0 || JS_GuardProperties(cx, proto, JS_GUARD_THIS) != 0 {
            JS_FreeValue(cx, proto);
            return JS_ThrowOutOfMemory(cx);
        }
        JS_FreeValue(cx, proto);
    }
    JS_UNDEFINED
}
/// `places(f)`: what tells what our objects have at their numbers, see `JS_SetPlaces`. `placed(o)`: `o` is one of those.
/// `placed(o, f)`: before something that `o` does not have is said not to be there, `f` can put it there.
// SAFETY: the engine calls these with its own context and `n` live values, and no more than those are read.
unsafe extern "C" fn set_places(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n > 0 {
        qjs::JS_SetPlaces(cx, *v);
    }
    qjs::JS_UNDEFINED
}
unsafe extern "C" fn placed(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n > 0 {
        qjs::JS_GivePlaces(cx, *v, if n > 1 { *v.add(1) } else { qjs::JS_UNDEFINED });
    }
    qjs::JS_UNDEFINED
}
/// `brands(a, b, far, f)`: nodes have one of the first two private symbols, and what is in another window has `far`:
/// `f` is called with it, the function that somebody has called on it and the arguments.
unsafe extern "C" fn brands(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if n == 4 {
        qjs::JS_SetBrands(cx, *v, *v.add(1), *v.add(2), *v.add(3));
    }
    qjs::JS_UNDEFINED
}
/// `first(...)`: all classes, and these objects, were there before the page. What it changes there does not change
/// what our script finds, see `JS_KeepFirst`.
unsafe extern "C" fn first(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    if qjs::JS_KeepFirst(cx, n, v) < 0 { qjs::JS_EXCEPTION } else { qjs::JS_UNDEFINED }
}
pub const HIDE: &[Entry] = &[bind::fun("brands\0", 0, brands), bind::fun("listed\0", 0, listed), bind::fun("places\0", 0, set_places), bind::fun("placed\0", 0, placed), bind::fun("shaped\0", 0, shaped), bind::fun("hide\0", 0, hide), bind::fun("def\0", 0, def), bind::fun("shape\0", 0, shape), bind::fun("part\0", 0, part), bind::fun("quiet\0", 0, quiet), bind::fun("prop\0", 0, prop), bind::fun("apply\0", 0, qjs::JS_ApplyForPage), bind::fun("construct\0", 0, qjs::JS_ConstructForPage), bind::fun("get\0", 0, qjs::JS_GetForPage), bind::fun("has\0", 0, qjs::JS_HasForPage), bind::fun("seen\0", 0, qjs::JS_GetForAsker), bind::fun("there\0", 0, qjs::JS_HasForAsker), bind::fun("first\0", 0, first), bind::fun("kept\0", 0, kept), bind::fun("inner\0", 0, inner)];

/// What is wrong with `n` as a child of `p`, before `b` or in the place of `old` if they are not 0: 0 for nothing, 1 if
/// it cannot be there, 2 if `b` or `old` is no child of `p`. No node can be in itself, not even by way of a shadow tree.
/// If `n` is 0 only the rest counts, as for one that is still in another window.
pub fn wrong(d: &Dom, p: NodeId, n: NodeId, b: NodeId, old: NodeId) -> u32 {
    let doctype = |n: NodeId| matches!(d.n(n).data, Data::Doctype(_));
    if matches!(d.n(p).data, Data::Text(_) | Data::Comment(_) | Data::Doctype(_)) || around(d, n, p) {
        return 1;
    }
    if [b, old].iter().any(|&c| c != 0 && d.n(c).parent != p) {
        return 2;
    }
    if n == 0 {
        return 0;
    }
    let top = matches!(d.n(p).data, Data::Document);
    // An element in a document: only one, and after the doctype. Even the one that is there already is one too many.
    let element = || {
        let from = if old != 0 { d.n(old).next } else { b };
        d.children(p).any(|c| c != old && d.el(c).is_some()) || std::iter::successors(Some(from), |&c| Some(d.n(c).next)).take_while(|&c| c != 0).any(doctype)
    };
    let ok = match &d.n(n).data {
        Data::Document | Data::Shadow { .. } | Data::Free => false,
        Data::Text(_) => !top,
        Data::Doctype(_) => {
            let to = if old != 0 { old } else { b };
            top && !d.children(p).any(|c| c != old && doctype(c)) && !d.children(p).take_while(|&c| c != to).any(|c| d.el(c).is_some())
        }
        Data::Element(_) => !top || !element(),
        Data::Fragment if top => {
            let l = d.children(n).filter(|&c| d.el(c).is_some()).count();
            l < 2 && !d.children(n).any(|c| matches!(d.n(c).data, Data::Text(_))) && (l == 0 || !element())
        }
        _ => true,
    };
    !ok as u32
}
/// Whether `p` is `n` or in it, shadow trees included.
fn around(d: &Dom, n: NodeId, mut p: NodeId) -> bool {
    let content = d.el(n).map_or(0, |e| e.content);
    if d.n(n).first == 0 && content == 0 && d.el(n).is_none_or(|e| e.shadow == 0) {
        return p == n;
    }
    while p != n {
        let x = d.n(p);
        p = if x.parent != 0 {
            x.parent
        } else if let Data::Shadow { host } = x.data {
            host
        } else {
            // What is in a template can't be around it.
            return content != 0 && content == p;
        };
    }
    true
}

/// Puts `n` or the children of a fragment into `p`, before `b`. Returns -1 if that needs a
/// closer look: it is wrong, somebody observes it, or custom elements leave the document. Otherwise
/// the custom elements that have come, with whether there are scripts to run in front.
pub fn put(h: &Host, p: NodeId, n: NodeId, b: NodeId) -> std::result::Result<Vec<u32>, i32> {
    if n == b || h.worlds.ask(KIDS) {
        return Err(-1);
    }
    let l: Vec<NodeId> = {
        let d = &h.doc.borrow().d;
        let frag = kind(d, n) == 11;
        if wrong(d, p, n, b, 0) != 0 || h.askers(p, KIDS).is_some() || h.askers(if frag { n } else { d.n(n).parent }, KIDS).is_some() {
            return Err(-1);
        }
        if frag {
            d.children(n).collect()
        } else {
            if d.n(n).parent != 0 && !d.defined.is_empty() && d.connected(n) && !customs(d, n, false).is_empty() {
                return Err(-1);
            }
            vec![n]
        }
    };
    if l.is_empty() {
        return Err(0);
    }
    if l[0] == n && h.doc.borrow().d.n(n).parent != 0 {
        before_remove(h, n);
        h.doc.borrow_mut().d.detach(n);
    }
    {
        let d = &mut h.doc.borrow_mut().d;
        l.iter().for_each(|&n| d.insert(p, n, b));
    }
    let flags = after_insert(h, &l);
    if flags & 2 != 0 {
        let d = &h.doc.borrow().d;
        let mut v = vec![flags & 1];
        l.iter().for_each(|&n| v.extend(customs(d, n, false)));
        if v.len() > 1 {
            return Ok(v);
        }
    }
    Err((flags & 1) as i32)
}
/// Elements with a definition at and below `n`, or only below, in tree order.
pub fn customs(d: &Dom, n: NodeId, below: bool) -> Vec<NodeId> {
    let (mut out, mut st) = (vec![], vec![n]);
    let mut skip = below;
    while let Some(n) = st.pop() {
        if let Some(e) = d.el(n).filter(|_| !skip) {
            if d.is_custom(e) {
                out.push(n);
            }
            if e.shadow != 0 {
                st.push(e.shadow)
            }
        }
        skip = false;
        let at = st.len();
        st.extend(d.children(n));
        st[at..].reverse();
    }
    out
}

pub const LIST: &[Entry] = natives! {
    get "nodeType" |x, n| kind(&x.h.doc.borrow().d, n);
    get "parentNode" |x, n| { let p = x.h.doc.borrow().d.n(n).parent; x.wrap(p) };
    get "parentElement" |x, n| { let p = { let d = x.h.doc.borrow(); let p = d.d.n(n).parent; if d.d.el(p).is_some() { p } else { 0 } }; x.wrap(p) };
    get "firstChild" |x, n| { let p = x.h.doc.borrow().d.n(n).first; x.wrap(p) };
    get "lastChild" |x, n| { let p = x.h.doc.borrow().d.n(n).last; x.wrap(p) };
    get "nextSibling" |x, n| { let p = x.h.doc.borrow().d.n(n).next; x.wrap(p) };
    get "previousSibling" |x, n| { let p = x.h.doc.borrow().d.n(n).prev; x.wrap(p) };
    get "firstElementChild" |x, n| x.element(n, |n| n.first, |n| n.next);
    get "lastElementChild" |x, n| x.element(n, |n| n.last, |n| n.prev);
    get "nextElementSibling" |x, n| x.element(n, |n| n.next, |n| n.next);
    get "previousElementSibling" |x, n| x.element(n, |n| n.prev, |n| n.prev);
    get "documentElement" |x, n| x.element(n, |n| n.first, |n| n.next);
    get "head" |x, n| x.part(n, "head");
    get "body" |x, n| x.part(n, "body");
    get "childElementCount" |x, n| { let d = x.h.doc.borrow(); d.d.children(n).filter(|&c| d.d.el(c).is_some()).count() };
    // In a document, be it one without a window.
    get "isConnected" |x, n| { let d = &x.h.doc.borrow().d; matches!(d.n(d.root_of(n, true)).data, Data::Document) };
    get "ownerDocument" |x, n| {
        let r = {
            let d = &x.h.doc.borrow().d;
            if matches!(d.n(n).data, Data::Document) { 0 } else if x.web()?.others.get() { d.doc_of(n) } else { d.root }
        };
        x.wrap(r)
    };
    get "textContent" |x, n| match &x.h.doc.borrow().d {
        d if matches!(d.n(n).data, Data::Document | Data::Doctype(_)) => Ok(Js(qjs::JS_NULL)),
        d => match d.text_of(n) { Some(s) => bind::js(&x.cx, s), None => bind::js(&x.cx, d.text_content(n)) },
    };
    get "nodeValue" |x, n| bind::js(&x.cx, Nul(x.h.doc.borrow().d.text_of(n)));
    get "data" |x, n| bind::js(&x.cx, x.h.doc.borrow().d.text_of(n).unwrap_or(""));
    get "tagName" |x, n| x.tag(n);
    get "localName" |x, n| bind::js(&x.cx, x.h.doc.borrow().d.tag(n));
    get "namespaceURI" |x, n| bind::js(&x.cx, Nul(Some(x.h.doc.borrow().d.space(n)).filter(|s| !s.is_empty())));
    get "prefix" |x, n| bind::js(&x.cx, Nul(Some(x.h.doc.borrow().d.prefix(n)).filter(|s| !s.is_empty())));
    get "id" |x, n| bind::js(&x.cx, x.h.doc.borrow().d.attr(n, "id").unwrap_or(""));
    get "className" |x, n| bind::js(&x.cx, x.h.doc.borrow().d.attr(n, "class").unwrap_or(""));
    set "id" |x, n, a| x.set_as(a.this, n, "id", string(&x.cx, a.at(0))?.0);
    set "className" |x, n, a| x.set_as(a.this, n, "class", string(&x.cx, a.at(0))?.0);
    none "hasChildNodes" |x, n, _a| x.h.doc.borrow().d.n(n).first != 0;
    one "contains" |x, n, a| {
        let v = a.at(0);
        // SAFETY: only looks at the tag.
        if unsafe { qjs::JS_IsNull(v) || qjs::JS_IsUndefined(v) } { return false.ret(&x.cx) }
        // One of another window is not in here.
        let Some(m) = x.id(x.web()?, v) else { return x.far(v, "", 3, a).map(|_| qjs::JS_FALSE) };
        x.h.doc.borrow().d.contains(n, m)
    };
    one "getAttribute" |x, n, a| { let k = string(&x.cx, a.at(0))?; let d = &x.h.doc.borrow().d; bind::js(&x.cx, Nul(d.attr(n, &key(d, n, k.0)))) };
    one "hasAttribute" |x, n, a| { let k = string(&x.cx, a.at(0))?; let d = &x.h.doc.borrow().d; d.attr(n, &key(d, n, k.0)).is_some() };
    two "setAttribute" |x, n, a| x.set(a.this, n, a.at(0), a.at(1));
    one "matches" |x, n, a| {
        let s = string(&x.cx, a.at(0))?;
        let l = selectors(&x.h, s.0).ok_or_else(|| x.bad(s.0))?;
        select::matches_any(&l, &x.h.doc.borrow().d, n, select::Ctx { scope: n, ..Default::default() })
    };
    one "closest" |x, n, a| {
        let s = string(&x.cx, a.at(0))?;
        let l = selectors(&x.h, s.0).ok_or_else(|| x.bad(s.0))?;
        let c = {
            let d = &x.h.doc.borrow().d;
            let mut c = n;
            while c != 0 && !(d.el(c).is_some() && select::matches_any(&l, d, c, select::Ctx { scope: n, ..Default::default() })) {
                c = d.n(c).parent;
            }
            c
        };
        x.wrap(c)
    };
    one "querySelector" |x, n, a| {
        let s = string(&x.cx, a.at(0))?;
        let l = selectors(&x.h, s.0).ok_or_else(|| x.bad(s.0))?;
        let r = select::query(&x.h.doc.borrow().d, n, &l, true);
        x.wrap(r.first().copied().unwrap_or(0))
    };
    one "querySelectorAll" |x, n, a| {
        let s = string(&x.cx, a.at(0))?;
        let l = selectors(&x.h, s.0).ok_or_else(|| x.bad(s.0))?;
        let r = select::query(&x.h.doc.borrow().d, n, &l, false);
        x.list(&r, qjs::JS_UNDEFINED)
    };
    one "getElementById" |x, n, a| {
        let k: T = string(&x.cx, a.at(0))?;
        let r = {
            let d = &x.h.doc.borrow().d;
            if k.0.is_empty() {
                0
            } else if n == d.root {
                d.by_id(k.0)
            } else {
                let mut c = d.next_in(n, n);
                while c != 0 && d.attr(c, "id") != Some(k.0) {
                    c = d.next_in(c, n);
                }
                c
            }
        };
        x.wrap(r)
    };
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_of_words() {
        let w = |old, l, add| words(old, l, add);
        assert_eq!(w(Some(" a  b a\n"), "c", true).unwrap(), "a b c");
        assert_eq!(w(Some("a b"), "b a", true), None);
        assert_eq!(w(Some("a  b"), "x", false).unwrap(), "a b");
        assert_eq!((w(Some("a"), "a", false).unwrap(), w(None, "a", false), w(None, "a a", true).unwrap()), ("".into(), None, "a".into()));
        assert_eq!(word_list("\tq\u{c}w q"), ["q", "w"]);
    }

    #[test]
    fn what_can_be_where() {
        let mut d = Dom::new();
        let (doc, a, b, t, two) = (d.root, d.element("a", Ns::Html), d.element("b", Ns::Html), d.text("x"), d.alloc(Data::Document));
        let s = d.alloc(Data::Shadow { host: a });
        d.el_mut(a).unwrap().shadow = s;
        d.append(s, b);
        let l = [(a, t), (a, b), (s, t), (doc, a), (t, a), (a, two), (doc, t), (b, a), (s, a), (a, a), (a, s)].map(|(p, n)| wrong(&d, p, n, 0, 0) == 0);
        assert_eq!(l, [true, true, true, true, false, false, false, false, false, false, false]);
        d.append(doc, a);
        assert_eq!((wrong(&d, doc, b, 0, 0), wrong(&d, doc, b, 0, a), wrong(&d, doc, a, 0, 0), wrong(&d, a, t, b, 0)), (1, 0, 1, 2));
        assert_eq!((wrong(&d, doc, 0, 0, 0), wrong(&d, a, 0, b, 0), wrong(&d, t, 0, 0, 0)), (0, 2, 1));
        // The doctype comes first, and there is one.
        let (x, y, f) = (d.alloc(Data::Doctype("x".into())), d.alloc(Data::Doctype("y".into())), d.alloc(Data::Fragment));
        assert_eq!((wrong(&d, doc, x, 0, 0), wrong(&d, doc, x, a, 0), wrong(&d, a, x, 0, 0)), (1, 0, 1));
        d.insert(doc, x, a);
        assert_eq!((wrong(&d, doc, y, x, 0), wrong(&d, doc, y, 0, x), wrong(&d, doc, b, 0, a), wrong(&d, doc, f, 0, 0)), (1, 0, 0, 0));
        let u = d.text("u");
        d.append(f, u);
        assert_eq!((wrong(&d, doc, f, 0, 0), wrong(&d, a, f, 0, 0)), (1, 0));
        let t = d.element("template", Ns::Html);
        let c = d.el(t).unwrap().content;
        assert!(c != 0 && wrong(&d, c, b, 0, 0) == 0 && wrong(&d, c, t, 0, 0) == 1);
    }
}
