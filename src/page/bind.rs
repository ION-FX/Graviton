//! The bridge between scripts and native primitives: plain C functions of the engine
//! that read their arguments in place, instead of boxed closures behind objects.
use super::host::Host;
use super::js::{Buf, Bytes, Nul, S};
use rquickjs::function::Rest;
use rquickjs::{qjs, ArrayBuffer, Ctx, Error, FromJs, Function, Result, Value};
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::c_int;
use std::ptr::{null, NonNull};
use std::rc::Rc;

pub type Raw = qjs::JSValue;
pub type Entry = qjs::JSCFunctionListEntry;

// ---------------------------------------------------------------- where a call belongs

/// What the primitives of a context need to know.
pub struct Home {
    /// Set up by `js/dom.js`.
    pub web: OnceCell<super::nodes::Web>,
    pub cx: Ctx<'static>,
    pub h: Rc<Host>,
    /// The number of its world, which is 0 for that of the page (`worlds`).
    pub world: u32,
}
thread_local! {
    /// The contexts of this thread; nearly always there is just one.
    static HOMES: RefCell<Vec<Box<Home>>> = const { RefCell::new(vec![]) };
    static LAST: Cell<*const Home> = const { Cell::new(null()) };
    static WORLD: Cell<u32> = const { Cell::new(0) };
    static NEXT: Cell<u32> = const { Cell::new(0) };
}
/// The world of the script that is calling the browser at the moment, or for which the page's own world does it.
/// 0 is the page itself, and also if none does.
pub fn world() -> u32 {
    WORLD.get()
}
/// As long as it is there, what is done counts as done by one world.
pub struct Acting(u32);
pub fn acting(w: u32) -> Acting {
    Acting(WORLD.replace(w))
}
impl Drop for Acting {
    fn drop(&mut self) {
        WORLD.set(self.0);
    }
}
/// The page's own world changes something for the world `w`, for which the next call counts. Only that one: scripts of
/// the page have their turn before a change is over, and must not get what an extension may.
pub fn next_for(w: u32) {
    NEXT.set(w);
}

pub fn enter(cx: &Ctx, h: &Rc<Host>, world: u32) {
    // SAFETY: only used during calls from this context, and gone before it is (`leave`).
    let own = unsafe { std::mem::transmute::<Ctx<'_>, Ctx<'static>>(cx.clone()) };
    HOMES.with(|l| l.borrow_mut().push(Box::new(Home { web: OnceCell::new(), cx: own, h: h.clone(), world })));
}
pub fn leave(cx: NonNull<qjs::JSContext>) {
    LAST.set(null());
    let gone: Vec<_> = HOMES.with(|l| {
        let mut l = l.borrow_mut();
        let (gone, stay) = l.drain(..).partition(|x| x.cx.as_raw() == cx);
        *l = stay;
        gone
    });
    drop(gone);
}
#[inline]
pub fn home(cx: *mut qjs::JSContext) -> Option<&'static Home> {
    let p = LAST.get();
    // SAFETY: `LAST` points to one of `HOMES`, which are boxed and only go in `leave`.
    if let Some(x) = unsafe { p.as_ref() }.filter(|x| x.cx.as_raw().as_ptr() == cx) {
        return Some(x);
    }
    find(cx)
}
#[cold]
fn find(cx: *mut qjs::JSContext) -> Option<&'static Home> {
    let p = HOMES.with(|l| l.borrow().iter().find(|x| x.cx.as_raw().as_ptr() == cx).map(|x| &**x as *const Home))?;
    LAST.set(p);
    unsafe { p.as_ref() }
}

// ---------------------------------------------------------------- calls

/// The arguments of a call. They live until it returns.
pub struct Argv<'a> {
    pub this: Raw,
    v: &'a [Raw],
}
impl Argv<'_> {
    pub fn all(&self) -> &[Raw] {
        self.v
    }
    #[inline]
    pub fn at(&self, i: usize) -> Raw {
        self.v.get(i).copied().unwrap_or(qjs::JS_UNDEFINED)
    }
}

/// Runs something for a script, with the `n` arguments at `v`.
///
/// # Safety
/// The engine has to be the caller.
#[inline]
pub unsafe fn run(cx: *mut qjs::JSContext, this: Raw, n: c_int, v: *mut Raw, f: impl for<'a> FnOnce(&'a Home, &'a Argv<'a>) -> Result<Raw>) -> Raw {
    let Some(x) = home(cx) else { return qjs::JS_ThrowTypeError(cx, c"The page is gone".as_ptr()) };
    let a = Argv { this, v: if n > 0 { std::slice::from_raw_parts(v, n as usize) } else { &[] } };
    let was = WORLD.replace(if x.world == 0 { NEXT.replace(0) } else { x.world });
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(x, &a)));
    WORLD.set(was);
    match r {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => throw(&x.cx, e),
        Err(p) => carry(&x.cx, p),
    }
}
#[cold]
fn throw(cx: &Ctx, e: Error) -> Raw {
    let t = std::ffi::CString::new(e.to_string().replace('\0', " ")).unwrap_or_default();
    let c = cx.as_raw().as_ptr();
    // SAFETY: the context is alive, and the engine copies the text.
    unsafe {
        match e {
            Error::Exception => qjs::JS_EXCEPTION,
            Error::Allocation => qjs::JS_ThrowOutOfMemory(c),
            Error::Unknown => qjs::JS_ThrowInternalError(c, c"%s".as_ptr(), t.as_ptr()),
            _ => qjs::JS_ThrowTypeError(c, c"%s".as_ptr(), t.as_ptr()),
        }
    }
}
/// A panic goes past the frames of the engine the way `rquickjs` does it for its own functions.
#[cold]
fn carry(cx: &Ctx, p: Box<dyn std::any::Any + Send>) -> Raw {
    let p = Cell::new(Some(p));
    if let Ok(f) = Function::new(cx.clone(), move || if let Some(p) = p.take() { std::panic::resume_unwind(p) }) {
        // SAFETY: a call without arguments; the result is the exception.
        unsafe { qjs::JS_Call(cx.as_raw().as_ptr(), f.as_raw(), qjs::JS_UNDEFINED, 0, std::ptr::null_mut()) };
    }
    qjs::JS_EXCEPTION
}

type Call = unsafe extern "C" fn(*mut qjs::JSContext, Raw, c_int, *mut Raw) -> Raw;
type Getter = unsafe extern "C" fn(*mut qjs::JSContext, Raw) -> Raw;
type Setter = unsafe extern "C" fn(*mut qjs::JSContext, Raw, Raw) -> Raw;
/// `name` ends with a zero byte.
const fn item(name: &'static str, len: u8, kind: qjs::JSCFunctionEnum, cfunc: qjs::JSCFunctionType) -> Entry {
    use qjs::*;
    Entry {
        name: name.as_ptr() as *const _,
        prop_flags: (JS_PROP_WRITABLE | JS_PROP_CONFIGURABLE | JS_PROP_ENUMERABLE) as u8,
        def_type: JS_DEF_CFUNC as u8,
        magic: 0,
        u: JSCFunctionListEntry__bindgen_ty_1 { func: JSCFunctionListEntry__bindgen_ty_1__bindgen_ty_1 { length: len, cproto: kind as u8, cfunc } },
    }
}
pub const fn fun(name: &'static str, len: u8, f: Call) -> Entry {
    item(name, len, qjs::JSCFunctionEnum_JS_CFUNC_generic, qjs::JSCFunctionType { generic: Some(f) })
}
pub const fn getter(name: &'static str, f: Getter) -> Entry {
    item(name, 0, qjs::JSCFunctionEnum_JS_CFUNC_getter, qjs::JSCFunctionType { getter: Some(f) })
}
pub const fn setter(name: &'static str, f: Setter) -> Entry {
    item(name, 1, qjs::JSCFunctionEnum_JS_CFUNC_setter, qjs::JSCFunctionType { setter: Some(f) })
}
/// Gives `o` functions, which the engine makes when somebody asks for them.
pub fn add(o: &rquickjs::Object, l: &'static [Entry]) -> Result<()> {
    // SAFETY: the list is static, as it is looked at later.
    match unsafe { qjs::JS_SetPropertyFunctionList(o.ctx().as_raw().as_ptr(), o.as_raw(), l.as_ptr(), l.len() as c_int) } {
        0 => Ok(()),
        _ => Err(Error::Exception),
    }
}

// ---------------------------------------------------------------- arguments

pub trait Arg<'a, 'js>: Sized {
    /// How many of the values that the script passes it takes.
    const PLACES: usize = 1;
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<Self>;
}

#[inline]
fn val<'js>(cx: &Ctx<'js>, v: Raw) -> Value<'js> {
    // SAFETY: the new reference belongs to the `Value`.
    unsafe { Value::from_raw(cx.clone(), qjs::JS_DupValue(cx.as_raw().as_ptr(), v)) }
}
#[cold]
fn other<'js, T: FromJs<'js>>(cx: &Ctx<'js>, v: Raw) -> Result<T> {
    T::from_js(cx, val(cx, v))
}
#[inline]
pub fn int(v: Raw) -> Option<i32> {
    // SAFETY: only looks at the tag.
    unsafe { qjs::JS_IsInt(v).then(|| qjs::JS_VALUE_GET_INT(v)) }
}
impl<'a, 'js> Arg<'a, 'js> for u32 {
    #[inline]
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<u32> {
        int(a.at(i)).and_then(|v| u32::try_from(v).ok()).map_or_else(|| other(cx, a.at(i)), Ok)
    }
}
impl<'a, 'js> Arg<'a, 'js> for i32 {
    #[inline]
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<i32> {
        int(a.at(i)).map_or_else(|| other(cx, a.at(i)), Ok)
    }
}
impl<'a, 'js> Arg<'a, 'js> for f64 {
    #[inline]
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<f64> {
        int(a.at(i)).map_or_else(|| other(cx, a.at(i)), |v| Ok(v as f64))
    }
}
impl<'a, 'js> Arg<'a, 'js> for bool {
    #[inline]
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<bool> {
        let v = a.at(i);
        // SAFETY: only looks at the tag.
        if unsafe { qjs::JS_IsBool(v) } { Ok(unsafe { qjs::JS_VALUE_GET_BOOL(v) }) } else { other(cx, v) }
    }
}

/// Text of a script, read where it is if possible. `null` and `undefined` are empty,
/// and lone surrogates U+FFFD.
pub struct T<'a>(pub &'a str, #[allow(unused)] Keep);
struct Keep(*mut qjs::JSContext, *const std::ffi::c_char);
impl Drop for Keep {
    #[inline]
    fn drop(&mut self) {
        if !self.1.is_null() {
            // SAFETY: comes from `JS_ToCStringLen2`.
            unsafe { qjs::JS_FreeCString(self.0, self.1) }
        }
    }
}
impl<'a, 'js> Arg<'a, 'js> for T<'a> {
    #[inline]
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<T<'a>> {
        text(cx, a.at(i))
    }
}
fn text<'a>(cx: &Ctx, v: Raw) -> Result<T<'a>> {
    // SAFETY: only looks at the tag.
    if unsafe { qjs::JS_IsNull(v) || qjs::JS_IsUndefined(v) } {
        return Ok(T("", Keep(cx.as_raw().as_ptr(), null())));
    }
    string(cx, v)
}
/// What `String(v)` says.
pub fn string<'a>(cx: &Ctx, v: Raw) -> Result<T<'a>> {
    let c = cx.as_raw().as_ptr();
    // SAFETY: the bytes stay as they are until `Keep` lets go of them, and `T` ends with the call.
    unsafe {
        let mut n = 0;
        let p = qjs::JS_ToCStringLen(c, &mut n, v);
        if p.is_null() {
            return Err(Error::Exception);
        }
        let k = Keep(c, p);
        let b = std::slice::from_raw_parts(p as *const u8, n as usize);
        match std::str::from_utf8(b) {
            Ok(s) => Ok(T(s, k)),
            Err(_) => {
                let s = String::from_utf8_lossy(b);
                let v = qjs::JS_NewStringLen(c, s.as_ptr() as *const _, s.len() as _);
                let p = qjs::JS_ToCStringLen(c, &mut n, v);
                qjs::JS_FreeValue(c, v);
                if p.is_null() {
                    return Err(Error::Exception);
                }
                Ok(T(std::str::from_utf8_unchecked(std::slice::from_raw_parts(p as *const u8, n as usize)), Keep(c, p)))
            }
        }
    }
}
impl<'a, 'js> Arg<'a, 'js> for S {
    #[inline]
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<S> {
        text(cx, a.at(i)).map(|t| S(t.0.to_string()))
    }
}
impl<'a, 'js> Arg<'a, 'js> for Ctx<'js> {
    const PLACES: usize = 0;
    #[inline]
    fn arg(cx: &'a Ctx<'js>, _: &'a Argv<'a>, _: usize) -> Result<Self> {
        Ok(cx.clone())
    }
}
/// The elements of an array, with a reference to each.
pub struct Items(pub Vec<Raw>, *mut qjs::JSContext);
impl Drop for Items {
    fn drop(&mut self) {
        // SAFETY: the references are ours.
        self.0.iter().for_each(|v| unsafe { qjs::JS_FreeValue(self.1, *v) });
    }
}
impl<'a, 'js> Arg<'a, 'js> for Items {
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<Items> {
        let (c, v, mut n) = (cx.as_raw().as_ptr(), a.at(i), 0);
        // SAFETY: `v` is alive during the call.
        unsafe {
            if !qjs::JS_IsArray(v) {
                return Err(Error::new_from_js("value", "array"));
            }
            if qjs::JS_GetLength(c, v, &mut n) < 0 {
                return Err(Error::Exception);
            }
            let mut l = Items(Vec::with_capacity(n.clamp(0, 1 << 20) as usize), c);
            for i in 0..n {
                l.0.push(made(qjs::JS_GetPropertyInt64(c, v, i))?);
            }
            Ok(l)
        }
    }
}
impl<'a, 'js> Arg<'a, 'js> for Vec<u32> {
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<Self> {
        let l = Items::arg(cx, a, i)?;
        l.0.iter().map(|v| int(*v).and_then(|v| u32::try_from(v).ok()).map_or_else(|| other(cx, *v), Ok)).collect()
    }
}
/// All that is left.
impl<'a, 'js, V: FromJs<'js>> Arg<'a, 'js> for Rest<V> {
    fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<Self> {
        a.v.iter().skip(i).map(|v| V::from_js(cx, val(cx, *v))).collect::<Result<Vec<V>>>().map(Rest)
    }
}
macro_rules! by_value {
    ($($t:ty),*) => {$(
        impl<'a, 'js> Arg<'a, 'js> for $t {
            #[inline]
            fn arg(cx: &'a Ctx<'js>, a: &'a Argv<'a>, i: usize) -> Result<Self> {
                <$t>::from_js(cx, val(cx, a.at(i)))
            }
        }
    )*};
}
by_value!(Buf, Bytes, Value<'js>, Function<'js>, super::js::View<'js>, Vec<f64>, Vec<String>, Vec<Value<'js>>);

// ---------------------------------------------------------------- results

pub trait Ret<'js> {
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw>;
}
#[inline]
pub fn made(v: Raw) -> Result<Raw> {
    // SAFETY: only looks at the tag.
    if unsafe { qjs::JS_IsException(v) } { Err(Error::Exception) } else { Ok(v) }
}
impl<'js> Ret<'js> for () {
    #[inline]
    fn ret(self, _: &Ctx<'js>) -> Result<Raw> {
        Ok(qjs::JS_UNDEFINED)
    }
}
impl<'js> Ret<'js> for bool {
    #[inline]
    fn ret(self, _: &Ctx<'js>) -> Result<Raw> {
        Ok(if self { qjs::JS_TRUE } else { qjs::JS_FALSE })
    }
}
impl<'js> Ret<'js> for i32 {
    #[inline]
    fn ret(self, _: &Ctx<'js>) -> Result<Raw> {
        Ok(qjs::JS_MKVAL(qjs::JS_TAG_INT, self))
    }
}
impl<'js> Ret<'js> for f64 {
    #[inline]
    fn ret(self, _: &Ctx<'js>) -> Result<Raw> {
        Ok(qjs::JS_NewFloat64(self))
    }
}
impl<'js> Ret<'js> for u32 {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        if self <= i32::MAX as u32 { (self as i32).ret(cx) } else { (self as f64).ret(cx) }
    }
}
impl<'js> Ret<'js> for usize {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        (self as f64).ret(cx)
    }
}
impl<'js> Ret<'js> for &str {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        // SAFETY: the engine copies the text.
        made(unsafe { qjs::JS_NewStringLen(cx.as_raw().as_ptr(), self.as_ptr() as *const _, self.len() as _) })
    }
}
impl<'js> Ret<'js> for String {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        self.as_str().ret(cx)
    }
}
impl<'js> Ret<'js> for Value<'js> {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        // SAFETY: the new reference goes to the engine.
        Ok(unsafe { qjs::JS_DupValue(cx.as_raw().as_ptr(), self.as_raw()) })
    }
}
impl<'js> Ret<'js> for Buf {
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        ArrayBuffer::new(cx.clone(), self.0)?.ret(cx)
    }
}
impl<'js> Ret<'js> for ArrayBuffer<'js> {
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        self.into_value().ret(cx)
    }
}
impl<'js, R: Ret<'js>> Ret<'js> for Option<R> {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        self.map_or(Ok(qjs::JS_UNDEFINED), |v| v.ret(cx))
    }
}
impl<'js, R: Ret<'js>> Ret<'js> for Nul<R> {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        self.0.map_or(Ok(qjs::JS_NULL), |v| v.ret(cx))
    }
}
impl<'js, R: Ret<'js>> Ret<'js> for Result<R> {
    #[inline]
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        self?.ret(cx)
    }
}
impl<'js, R: Ret<'js>> Ret<'js> for Vec<R> {
    fn ret(self, cx: &Ctx<'js>) -> Result<Raw> {
        let c = cx.as_raw().as_ptr();
        let mut l: Vec<Raw> = Vec::with_capacity(self.len());
        for v in self {
            match v.ret(cx) {
                Ok(v) => l.push(v),
                Err(e) => {
                    // SAFETY: nobody else has these references.
                    l.into_iter().for_each(|v| unsafe { qjs::JS_FreeValue(c, v) });
                    return Err(e);
                }
            }
        }
        // SAFETY: the array takes the references over.
        made(unsafe { qjs::JS_NewArrayFrom(c, l.len() as c_int, l.as_ptr()) })
    }
}
/// A value that is already one of the engine's.
pub struct Js(pub Raw);
/// Makes a value for the script from something borrowed.
#[inline]
pub fn js<'js>(cx: &Ctx<'js>, v: impl Ret<'js>) -> Result<Js> {
    v.ret(cx).map(Js)
}
impl<'js> Ret<'js> for Js {
    #[inline]
    fn ret(self, _: &Ctx<'js>) -> Result<Raw> {
        made(self.0)
    }
}
