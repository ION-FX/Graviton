//! What scripts do with nodes all the time, without a detour through `js/dom.js`: these
//! functions take the place of methods and getters that could as well be written there.
use super::bind::{self, int, made, string, Entry, Home, Js, Raw, Ret, T};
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
    /// Whether there are documents besides that of the page.
    pub others: Cell<bool>,
}
impl Web {
    pub fn new<'js>(cx: &Ctx<'js>, l: &[Value<'js>]) -> Web {
        let c = cx.as_raw().as_ptr();
        // SAFETY: the references are given back in `drop`.
        let v = |i: usize| l.get(i).map_or(qjs::JS_UNDEFINED, |v| unsafe { qjs::JS_DupValue(c, v.as_raw()) });
        let id = unsafe { qjs::JS_ValueToAtom(c, l[0].as_raw()) };
        Web { c, id, wraps: v(1), make: v(2), bad: v(3), set: v(4), list: v(5), others: Cell::new(false) }
    }
}
impl Drop for Web {
    fn drop(&mut self) {
        // SAFETY: goes before the context (`bind::leave`).
        unsafe {
            [self.wraps, self.make, self.bad, self.set, self.list].into_iter().for_each(|v| qjs::JS_FreeValue(self.c, v));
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
            int(i).map(|i| i as NodeId).or_else(|| {
                qjs::JS_FreeValue(self.c(), i);
                None
            })
        }
    }
    fn this(&self, v: Raw) -> Result<NodeId> {
        self.id(self.web()?, v).ok_or_else(|| self.type_error("Illegal invocation"))
    }
    #[cold]
    fn type_error(&self, s: &str) -> Error {
        rquickjs::Exception::throw_type(&self.cx, s)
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
            Some(e) if e.ns == Ns::Html => bind::js(&self.cx, e.tag.as_str().to_uppercase()),
            _ => bind::js(&self.cx, d.d.tag(n)),
        }
    }
    fn set(&self, this: Raw, k: Raw, v: Raw) -> Result<()> {
        let n = self.this(this)?;
        let (k, v) = (string(&self.cx, k)?, string(&self.cx, v)?);
        let k = key(&self.h.doc.borrow().d, n, k.0);
        self.set_as(this, n, &k, v.0)
    }
    fn set_as(&self, this: Raw, n: NodeId, k: &str, v: &str) -> Result<()> {
        let w = self.web()?;
        let custom = || {
            let d = &self.h.doc.borrow().d;
            !d.defined.is_empty() && d.el(n).is_some_and(|e| d.defined.contains(&e.tag))
        };
        if self.world != 0 || self.h.worlds.ask(ATTRS) || self.h.askers(n, ATTRS).is_some() || k.starts_with("on") || k == "open" || !named_well(k) || custom() || matches!(k, "width" | "height") && self.h.s.borrow().canvases.contains_key(&n) {
            let (k, v) = (k.ret(&self.cx)?, v.ret(&self.cx)?);
            // SAFETY: the texts are ours, and `this` belongs to the caller.
            unsafe {
                let r = self.call(w.set, &mut [this, k, v]);
                qjs::JS_FreeValue(self.c(), k);
                qjs::JS_FreeValue(self.c(), v);
                return r.map(|v| qjs::JS_FreeValue(self.c(), v));
            }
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

/// The way of an event from `n` up: pairs of a node and the target as seen from there.
pub fn path(d: &Dom, n: NodeId, composed: bool) -> Vec<NodeId> {
    let (first, mut n, mut seen) = (n, n, n);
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
    if d.el(n).is_none_or(|e| e.ns == Ns::Html) && k.bytes().any(|b| b.is_ascii_uppercase() || b >= 128) { k.to_lowercase().into() } else { k.into() }
}
fn named_well(k: &str) -> bool {
    !k.is_empty() && !k.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '=' | '/' | '\u{feff}'))
}
/// The type of a node, as scripts count them.
pub fn kind(d: &Dom, n: NodeId) -> u32 {
    match d.n(n).data {
        Data::Element(_) => 1,
        Data::Text(_) => 3,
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
            bind::run(cx, this, 0, std::ptr::null_mut(), |$x, a| { let $n = $x.this(a.this)?; Ret::ret($body, &$x.cx) })
        }
        bind::getter(concat!("get ", $name, "\0"), c)
    }};
    (@ set, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => {{
        unsafe extern "C" fn c(cx: *mut qjs::JSContext, this: Raw, v: Raw) -> Raw {
            let mut v = v;
            bind::run(cx, this, 1, &mut v, |$x, $a| { let $n = $x.this($a.this)?; Ret::ret($body, &$x.cx) })
        }
        bind::setter(concat!("set ", $name, "\0"), c)
    }};
    (@ one, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => { natives!(@@ 1, $name, |$x, $n, $a| $body) };
    (@ two, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => { natives!(@@ 2, $name, |$x, $n, $a| $body) };
    (@@ $len:literal, $name:literal, |$x:ident, $n:ident, $a:ident| $body:expr) => {{
        unsafe extern "C" fn c(cx: *mut qjs::JSContext, this: Raw, n: c_int, v: *mut Raw) -> Raw {
            bind::run(cx, this, n, v, |$x, $a| { let $n = $x.this($a.this)?; Ret::ret($body, &$x.cx) })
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
/// `def(o, props)`: gives `o` all properties of `props`, unlisted.
unsafe extern "C" fn def(cx: *mut qjs::JSContext, _: Raw, n: c_int, v: *mut Raw) -> Raw {
    use qjs::*;
    if n < 2 {
        return JS_ThrowTypeError(cx, c"def".as_ptr());
    }
    let (o, from) = (*v, *v.add(1));
    let (mut tab, mut len) = (std::ptr::null_mut(), 0);
    if JS_GetOwnPropertyNames(cx, &mut tab, &mut len, from, (JS_GPN_STRING_MASK | JS_GPN_SYMBOL_MASK) as c_int) < 0 {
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
pub const HIDE: &[Entry] = &[bind::fun("hide\0", 0, hide), bind::fun("def\0", 0, def), bind::fun("prop\0", 0, prop)];

/// Whether `n` can be a child of `p`, in the place of `old` if that is not 0. No node can be in
/// itself, not even by way of a shadow tree.
pub fn fits(d: &Dom, p: NodeId, n: NodeId, old: NodeId) -> bool {
    let taken = || d.children(p).any(|c| c != n && c != old && d.el(c).is_some());
    let kind = match (&d.n(p).data, &d.n(n).data) {
        (Data::Text(_) | Data::Comment(_) | Data::Doctype(_), _) | (_, Data::Document | Data::Shadow { .. }) | (Data::Document, Data::Text(_)) => false,
        (Data::Document, Data::Element(_)) => !taken(),
        (x, Data::Doctype(_)) => matches!(x, Data::Document),
        _ => true,
    };
    kind && !around(d, n, p)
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
        if !fits(d, p, n, 0) || b != 0 && d.n(b).parent != p || h.askers(p, KIDS).is_some() || h.askers(if frag { n } else { d.n(n).parent }, KIDS).is_some() {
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
            if e.tag.as_str().contains('-') && d.defined.contains(&e.tag) {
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
    get "isConnected" |x, n| x.h.doc.borrow().d.connected(n);
    get "ownerDocument" |x, n| {
        let r = {
            let d = &x.h.doc.borrow().d;
            let r = if x.web()?.others.get() { d.root_of(n, true) } else { d.root };
            if matches!(d.n(n).data, Data::Document) { 0 } else if matches!(d.n(r).data, Data::Document) { r } else { d.root }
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
    get "localName" |x, n| {
        let b = x.h.doc.borrow();
        let (d, t) = (&b.d, b.d.tag(n));
        bind::js(&x.cx, if d.el(n).is_some_and(|e| e.ns == Ns::Other) { t.rsplit(':').next().unwrap_or(t) } else { t })
    };
    get "id" |x, n| bind::js(&x.cx, x.h.doc.borrow().d.attr(n, "id").unwrap_or(""));
    get "className" |x, n| bind::js(&x.cx, x.h.doc.borrow().d.attr(n, "class").unwrap_or(""));
    set "id" |x, n, a| x.set_as(a.this, n, "id", string(&x.cx, a.at(0))?.0);
    set "className" |x, n, a| x.set_as(a.this, n, "class", string(&x.cx, a.at(0))?.0);
    one "hasChildNodes" |x, n, _a| x.h.doc.borrow().d.n(n).first != 0;
    one "contains" |x, n, a| {
        let v = a.at(0);
        // SAFETY: only looks at the tag.
        if unsafe { qjs::JS_IsNull(v) || qjs::JS_IsUndefined(v) } { return false.ret(&x.cx) }
        let m = x.id(x.web()?, v).ok_or_else(|| x.type_error("parameter is not of type 'Node'"))?;
        x.h.doc.borrow().d.contains(n, m)
    };
    one "getAttribute" |x, n, a| { let k = string(&x.cx, a.at(0))?; let d = &x.h.doc.borrow().d; bind::js(&x.cx, Nul(d.attr(n, &key(d, n, k.0)))) };
    one "hasAttribute" |x, n, a| { let k = string(&x.cx, a.at(0))?; let d = &x.h.doc.borrow().d; d.attr(n, &key(d, n, k.0)).is_some() };
    two "setAttribute" |x, _n, a| x.set(a.this, a.at(0), a.at(1));
    one "matches" |x, n, a| {
        let s = string(&x.cx, a.at(0))?;
        let l = selectors(&x.h, s.0).ok_or_else(|| x.bad(s.0))?;
        select::matches_any(&l, &x.h.doc.borrow().d, n, select::Ctx { scope: n, host: 0 })
    };
    one "closest" |x, n, a| {
        let s = string(&x.cx, a.at(0))?;
        let l = selectors(&x.h, s.0).ok_or_else(|| x.bad(s.0))?;
        let c = {
            let d = &x.h.doc.borrow().d;
            let mut c = n;
            while c != 0 && !(d.el(c).is_some() && select::matches_any(&l, d, c, select::Ctx { scope: n, host: 0 })) {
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
        let l = [(a, t), (a, b), (s, t), (doc, a), (t, a), (a, two), (doc, t), (b, a), (s, a), (a, a), (a, s)].map(|(p, n)| fits(&d, p, n, 0));
        assert_eq!(l, [true, true, true, true, false, false, false, false, false, false, false]);
        d.append(doc, a);
        assert!(!fits(&d, doc, b, 0) && fits(&d, doc, b, a) && fits(&d, doc, a, 0));
        let t = d.element("template", Ns::Html);
        let c = d.el(t).unwrap().content;
        assert!(c != 0 && fits(&d, c, b, 0) && !fits(&d, c, t, 0));
    }
}
