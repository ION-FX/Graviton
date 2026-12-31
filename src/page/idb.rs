//! The page's end of its databases (`crate::idb`): values and keys of scripts become bytes and back, and
//! what `js/idb.js` wants is collected and sent in one go when the script is done.
use super::bind::{self, made, Raw};
use super::host::Host;
use super::js::{self, call, prims, Buf, S};
use super::{worlds, Msg};
use crate::apart::wire::Wire;
use crate::idb::key::{self, Tok};
use crate::idb::talk::{self, Defs, Event, Find, Index, Op, Range, Store, ALL};
use crate::idb::value::{self, Found, Path};
use crate::idb::Client;
use rquickjs::{qjs, Ctx, Error, IntoJs, Object, Result, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// So much is collected before it is sent.
const BATCH: usize = 64 << 10;
/// Buffers from here on are stored for themselves, and sent in parts.
const LARGE: usize = 64 << 10;
const PART: usize = 1 << 20;
/// When there is so much on its way, the script waits a little.
const AHEAD: u64 = 64 << 20;
/// Objects in objects.
const DEEP: usize = 3000;

/// Where the databases are.
enum To {
    Here(Client),
    There(crate::apart::inside::Databases),
}
struct Open {
    to: To,
    ops: Vec<u8>,
    /// Bytes that have been sent and are not worked off yet.
    ahead: Arc<(Mutex<u64>, Condvar)>,
    /// Bytes of answers that nobody has been told about yet.
    seen: u64,
    rooms: HashMap<u32, Vec<u8>>,
    last: u32,
}
/// What a document or worker has of all this; nothing until it asks for databases.
#[derive(Default)]
pub struct Idb {
    open: RefCell<Option<Open>>,
    /// The value that `pack` has made, and its large buffers.
    packed: RefCell<Option<(Vec<u8>, Vec<Own>)>>,
    /// There are transactions that only the running script can use: a bit for each world that has some.
    fresh: Cell<u64>,
    /// Events are being handed out, which ends with sending what came of it.
    busy: Cell<bool>,
    /// Transactions that are under way.
    live: RefCell<HashSet<u32>>,
    /// Requests for what scripts must not see, see `secret.rs`.
    secret: RefCell<HashSet<u32>>,
}
impl Idb {
    pub fn close(&self) {
        self.open.borrow_mut().take();
        self.packed.borrow_mut().take();
        self.fresh.set(0);
        self.live.borrow_mut().clear();
        self.secret.borrow_mut().clear();
    }
    /// Whether something would be lost if the page went now.
    pub fn is_busy(&self) -> bool {
        !self.live.borrow().is_empty()
    }
    fn op(&self, op: Op) {
        match op {
            Op::Begin { n, .. } => drop(self.live.borrow_mut().insert(n)),
            Op::Abort(n) => drop(self.live.borrow_mut().remove(&n)),
            _ => {}
        }
        let mut o = self.open.borrow_mut();
        let Some(o) = o.as_mut() else { return };
        op.put(&mut o.ops);
        if o.ops.len() > BATCH {
            o.send();
        }
    }
}
impl Open {
    fn send(&mut self) {
        if self.ops.is_empty() {
            return;
        }
        let b = std::mem::take(&mut self.ops);
        let (n, more) = &*self.ahead;
        let mut n = n.lock().unwrap();
        *n += b.len() as u64;
        // Not for long: what is ahead could be waiting for something that this very script does later.
        if *n > AHEAD {
            n = more.wait_timeout_while(n, Duration::from_millis(200), |n| *n > AHEAD).unwrap().0;
        }
        drop(n);
        match &self.to {
            To::Here(c) => c.send(b),
            To::There(d) => d.send(b),
        }
    }
}

/// False if this page may not store anything.
fn start(h: &Host) -> bool {
    if h.idb.open.borrow().is_some() {
        return true;
    }
    let (origin, lasts) = js::store(h, 1);
    // Only the user's own files share what is stored without an origin.
    if !lasts || origin == "null" && h.site().scheme != "file" {
        return false;
    }
    let ahead = Arc::new((Mutex::new(0u64), Condvar::new()));
    let (d, a) = (h.doc.borrow(), ahead.clone());
    let (tx, gen) = (d.tx.clone(), d.gen);
    let hear = move |b: Vec<u8>| {
        let Some((done, rest)) = b.split_first_chunk::<8>() else { return };
        let done = u64::from_le_bytes(*done);
        if done > 0 {
            let mut n = a.0.lock().unwrap();
            *n = n.saturating_sub(done);
            a.1.notify_all();
        }
        if !rest.is_empty() {
            let _ = tx.send(Msg::Idb { gen, data: rest.to_vec() });
        }
    };
    let to = match crate::apart::inside::me() {
        Some(me) => To::There(me.databases(origin, Box::new(hear))),
        None => To::Here(crate::apart::outside::databases(&origin, Default::default(), Box::new(hear))),
    };
    *h.idb.open.borrow_mut() = Some(Open { to, ops: vec![], ahead, seen: 0, rooms: HashMap::new(), last: 0 });
    true
}

/// A script has come to its end, with its microtasks: transactions that it has just made and not used
/// are over, and what it wants is sent.
pub fn rest(cx: &Ctx, h: &Host) {
    let fresh = h.idb.fresh.take();
    for w in (0..u64::BITS).filter(|w| fresh >> w & 1 != 0) {
        call::<_, ()>(&h.worlds.at(cx, w), h, "idbRest", ());
    }
    if !h.idb.busy.get() {
        if let Some(o) = h.idb.open.borrow_mut().as_mut() {
            o.send();
        }
    }
}

/// Something has come from the databases; nothing if it was only time to go on.
pub fn came(cx: &Ctx, h: &Host, data: Vec<u8>) {
    let l = match read(cx, h, &data) {
        Ok(l) => l,
        Err(e) => return h.log("error", js::error_text(cx, e)),
    };
    let n = data.len() as u64;
    drop(data);
    if let Some(o) = h.idb.open.borrow_mut().as_mut() {
        o.seen += n;
        if o.seen > 1 << 20 {
            Op::Seen(std::mem::take(&mut o.seen)).put(&mut o.ops);
        }
    }
    h.idb.busy.set(true);
    h.arm();
    for (cx, l) in l {
        call::<_, ()>(&cx, h, "idb", (l,));
    }
    h.idb.busy.set(false);
}
/// Events as a list for each world that has asked for something: what it is, of whom, and two more things for each.
fn read<'js>(main: &Ctx<'js>, h: &Host, mut b: &[u8]) -> Result<Vec<(Ctx<'js>, Vec<Value<'js>>)>> {
    let mut all: Vec<(Ctx, Vec<Value>)> = vec![];
    while let Some(e) = (!b.is_empty()).then(|| Event::get(&mut b)).flatten() {
        let cx = &whose(&e).map_or_else(|| main.clone(), |n| h.worlds.whose(main, n));
        let none = || Value::new_undefined(cx.clone());
        let when = |v: Option<u64>| v.map_or_else(|| Value::new_null(cx.clone()), |v| Value::new_number(cx.clone(), v as f64));
        match &e {
            Event::Upgrade { n, .. } => drop(h.idb.live.borrow_mut().insert(*n)),
            Event::Done(n) | Event::Aborted { tx: n, .. } => drop(h.idb.live.borrow_mut().remove(n)),
            _ => {}
        }
        let (what, n, x, y) = match e {
            Event::Opened { n, version, defs } => ("open", n, (version as f64).into_js(cx)?, stores(cx, defs)?),
            Event::Upgrade { n, old, new, defs } => ("upgrade", n, vec![old as f64, new as f64].into_js(cx)?, stores(cx, defs)?),
            Event::Blocked { n, old, new } => ("blocked", n, (old as f64).into_js(cx)?, when(new)),
            Event::Version { conn, old, new } => ("version", conn, (old as f64).into_js(cx)?, when(new)),
            Event::Deleted { n, old } => ("deleted", n, (old as f64).into_js(cx)?, none()),
            Event::Listed { n, all } => ("listed", n, all.into_iter().map(|(k, v)| Ok(vec![unkey(cx, &k)?, (v as f64).into_js(cx)?])).collect::<Result<Vec<_>>>()?.into_js(cx)?, none()),
            Event::Usage { n, used, most } => ("usage", n, (used as f64).into_js(cx)?, (most as f64).into_js(cx)?),
            Event::Failed { n, name, text } => ("failed", n, name.into_js(cx)?, text.into_js(cx)?),
            Event::Done(n) => ("done", n, none(), none()),
            Event::Aborted { tx, name, text } => ("aborted", tx, name.into_js(cx)?, text.into_js(cx)?),
            Event::Key { req, key } => ("key", req, Buf(key).into_js(cx)?, none()),
            Event::Got { req, items, .. } if h.idb.secret.borrow_mut().remove(&req) => ("count", req, secret(h, &items).unwrap_or(0).into_js(cx)?, none()),
            Event::Got { req, more, items } => {
                let (mut i, mut far, mut bad) = (&items[..], vec![], false);
                let mut o = h.idb.open.borrow_mut();
                while let Some(x) = (!i.is_empty()).then(|| talk::item(&mut i)).flatten() {
                    // They have not been asked for in the right way.
                    bad |= x.value.first() == Some(&SECRET);
                    for no in x.far {
                        far.push(Buf(o.as_mut().and_then(|o| o.rooms.remove(&no)).unwrap_or_default()).into_js(cx)?);
                    }
                }
                drop(o);
                if bad {
                    return Err(Error::Unknown);
                }
                (if more { "some" } else { "got" }, req, Buf(items).into_js(cx)?, if far.is_empty() { none() } else { far.into_js(cx)? })
            }
            Event::Count { req, n } => ("count", req, (n as f64).into_js(cx)?, none()),
            Event::Fine(n) => ("fine", n, none(), none()),
            Event::Room { no, len } => {
                h.idb.open.borrow_mut().iter_mut().for_each(|o| drop(o.rooms.insert(no, Vec::with_capacity(len as usize))));
                continue;
            }
            Event::Part { no, bytes } => {
                h.idb.open.borrow_mut().as_mut().and_then(|o| o.rooms.get_mut(&no)).into_iter().for_each(|r| r.extend_from_slice(&bytes));
                continue;
            }
            Event::Closed(n) => ("closed", n, none(), none()),
        };
        let four = [what.into_js(cx)?, n.into_js(cx)?, x, y];
        match all.iter_mut().find(|(c, _)| c.as_raw() == cx.as_raw()) {
            Some((_, l)) => l.extend(four),
            None => all.push((cx.clone(), four.into())),
        }
    }
    Ok(all)
}
/// What a value begins with that no script gets, instead of `value::VERSION`.
const SECRET: u8 = 0xfe;
/// An answer of another site that was put away, and the number that script gets for it.
fn secret(h: &Host, mut items: &[u8]) -> Option<u32> {
    let x = talk::item(&mut items)?;
    let mut v = x.value.strip_prefix(&[SECRET])?;
    let far = x.far.first().and_then(|no| h.idb.open.borrow_mut().as_mut()?.rooms.remove(no));
    let r = match value::next(&mut v)? {
        value::Tok::Bytes(b) => super::secret::unpack(b),
        value::Tok::Far(..) => super::secret::unpack(&far?),
        _ => None,
    };
    r.map(|r| h.secrets.keep(Arc::new(r)))
}
/// Puts one away. The engine has its bytes in a buffer that no script gets.
fn put_secret(cx: &Ctx, h: &Host, tx: u32, req: u32, store: u32, no: u32) -> Result<()> {
    let b = super::secret::pack(&*h.secrets.get(no).ok_or(Error::Unknown)?);
    let c = cx.as_raw().as_ptr();
    let mut o = vec![SECRET];
    let mut far = vec![];
    if b.len() > LARGE {
        o.push(value::FAR);
        value::size(&mut o, 0);
        value::size(&mut o, b.len() as u64);
        far.push(Own::new(c, unsafe { qjs::JS_NewArrayBufferCopy(c, b.as_ptr(), b.len() as _) })?);
    } else {
        o.push(value::BYTES);
        value::size(&mut o, b.len() as u64);
        o.extend(b);
    }
    *h.idb.packed.borrow_mut() = Some((o, far));
    put(h, tx, req, store, true, None);
    Ok(())
}
/// The number that an event is about, which its world has given out. Parts of values belong to one that follows.
fn whose(e: &Event) -> Option<u32> {
    Some(match *e {
        Event::Opened { n, .. } | Event::Upgrade { n, .. } | Event::Blocked { n, .. } | Event::Deleted { n, .. } => n,
        Event::Listed { n, .. } | Event::Usage { n, .. } | Event::Failed { n, .. } => n,
        Event::Done(n) | Event::Fine(n) | Event::Closed(n) => n,
        Event::Version { conn, .. } => conn,
        Event::Aborted { tx, .. } => tx,
        Event::Key { req, .. } | Event::Got { req, .. } | Event::Count { req, .. } => req,
        Event::Room { .. } | Event::Part { .. } => return None,
    })
}
fn stores<'js>(cx: &Ctx<'js>, d: Defs) -> Result<Value<'js>> {
    let path = |p: Path| match p {
        Path::None => Ok(Value::new_null(cx.clone())),
        Path::One(p) => p.into_js(cx),
        Path::Many(l) => l.into_js(cx),
    };
    let mut l = vec![];
    for s in d.stores {
        let mut xs = vec![];
        for x in s.indexes {
            let o = Object::new(cx.clone())?;
            o.set("id", x.id)?;
            o.set("name", unkey(cx, &x.name)?)?;
            o.set("path", path(x.path)?)?;
            o.set("unique", x.unique)?;
            o.set("many", x.many)?;
            xs.push(o);
        }
        let o = Object::new(cx.clone())?;
        o.set("id", s.id)?;
        o.set("name", unkey(cx, &s.name)?)?;
        o.set("path", path(s.path)?)?;
        o.set("auto", s.auto)?;
        o.set("xs", xs)?;
        l.push(o);
    }
    let o = Object::new(cx.clone())?;
    o.set("next", d.next)?;
    o.set("stores", l)?;
    Ok(o.into_value())
}

// ---------------------------------------------------------------- values of the engine

/// A reference that is given back.
struct Own(*mut qjs::JSContext, Raw);
impl Own {
    fn new(c: *mut qjs::JSContext, v: Raw) -> Result<Own> {
        made(v).map(|v| Own(c, v))
    }
    /// SAFETY of all of these: contexts are alive as long as something of the page runs, and values during the calls.
    fn again(c: *mut qjs::JSContext, v: Raw) -> Own {
        Own(c, unsafe { qjs::JS_DupValue(c, v) })
    }
    fn give(self) -> Raw {
        let v = self.1;
        std::mem::forget(self);
        v
    }
}
impl Drop for Own {
    fn drop(&mut self) {
        unsafe { qjs::JS_FreeValue(self.0, self.1) }
    }
}
fn is_object(v: Raw) -> bool {
    unsafe { qjs::JS_IsObject(v) }
}
/// The bytes of an `ArrayBuffer`, until a script runs again: it can give the buffer away, and then they are freed.
/// A script can run in every call into the engine that reads a property, converts or calls something, and even in one
/// that only fails, as making the error may call the page's `Error.prepareStackTrace`. So they are copied before.
fn bytes<'a>(c: *mut qjs::JSContext, v: Raw) -> Option<&'a [u8]> {
    unsafe {
        if !qjs::JS_IsArrayBuffer(v) {
            return None;
        }
        let mut n = 0;
        let p = qjs::JS_GetArrayBuffer(c, &mut n, v);
        if p.is_null() {
            // An empty one, or one that has been given away.
            qjs::JS_FreeValue(c, qjs::JS_GetException(c));
            return Some(&[]);
        }
        Some(std::slice::from_raw_parts(p, n as usize))
    }
}
/// Whether a buffer has been given to somebody else.
fn gone(c: *mut qjs::JSContext, v: Raw) -> bool {
    unsafe {
        let d = Own(c, qjs::JS_GetPropertyStr(c, v, c"detached".as_ptr()));
        qjs::JS_IsBool(d.1) && qjs::JS_VALUE_GET_BOOL(d.1)
    }
}
/// Reads a text: as UTF-8, or as units if it is no Unicode.
fn read_text<R>(c: *mut qjs::JSContext, v: Raw, go: impl FnOnce(std::result::Result<&str, &[u16]>) -> R) -> Result<R> {
    unsafe {
        let mut n = 0;
        let p = qjs::JS_ToCStringLen2(c, &mut n, v, false);
        if p.is_null() {
            return Err(Error::Exception);
        }
        let s = std::str::from_utf8(std::slice::from_raw_parts(p as *const u8, n as usize));
        if let Ok(s) = s {
            let r = go(Ok(s));
            qjs::JS_FreeCString(c, p);
            return Ok(r);
        }
        qjs::JS_FreeCString(c, p);
        let p = qjs::JS_ToCStringLenUTF16(c, &mut n, v);
        if p.is_null() {
            return Err(Error::Exception);
        }
        let r = go(Err(std::slice::from_raw_parts(p, n as usize)));
        qjs::JS_FreeCStringUTF16(c, p);
        Ok(r)
    }
}
fn is_text(v: Raw) -> bool {
    matches!(unsafe { qjs::JS_VALUE_GET_NORM_TAG(v) }, qjs::JS_TAG_STRING | qjs::JS_TAG_STRING_ROPE)
}
/// The part of its buffer that a view shows: the buffer, its first byte, how many, and how many each element has.
fn view(c: *mut qjs::JSContext, v: Raw) -> Result<(Own, usize, usize, usize)> {
    unsafe {
        if qjs::JS_IsDataView(v) {
            let get = |k: &std::ffi::CStr| Own::new(c, qjs::JS_GetPropertyStr(c, v, k.as_ptr()));
            let n = |v: Own| {
                let mut n = 0.;
                if qjs::JS_ToFloat64(c, &mut n, v.1) < 0 { Err(Error::Exception) } else { Ok(n as usize) }
            };
            return Ok((get(c"buffer")?, n(get(c"byteOffset")?)?, n(get(c"byteLength")?)?, 1));
        }
        let (mut at, mut n, mut size) = (0, 0, 0);
        let b = Own::new(c, qjs::JS_GetTypedArrayBuffer(c, v, &mut at, &mut n, &mut size))?;
        Ok((b, at as usize, n as usize, size as usize))
    }
}

// ---------------------------------------------------------------- keys

fn is_int(v: &Own, n: i32) -> bool {
    // SAFETY: only looks at the value.
    unsafe { qjs::JS_VALUE_GET_NORM_TAG(v.1) == qjs::JS_TAG_INT && qjs::JS_VALUE_GET_INT(v.1) == n }
}
/// Whether this is a list of another window, which comes as a proxy. `help` says so, as it cannot be seen from here.
fn far_list(c: *mut qjs::JSContext, v: Raw, help: Raw) -> Result<bool> {
    // SAFETY: both values are alive, as they come from the caller.
    unsafe { Ok(qjs::JS_IsProxy(v) && is_int(&Own::new(c, qjs::JS_Call(c, help, qjs::JS_UNDEFINED, 1, [v].as_mut_ptr()))?, 1)) }
}
/// Writes a key. False if the value is none.
fn write_key(c: *mut qjs::JSContext, v: Raw, help: Raw, o: &mut Vec<u8>, around: &mut Vec<*mut std::ffi::c_void>) -> Result<bool> {
    unsafe {
        let mut number = |tag| {
            let mut n = 0.;
            if qjs::JS_ToFloat64(c, &mut n, v) < 0 {
                return Err(Error::Exception);
            }
            if !n.is_nan() {
                key::number(o, tag, n);
            }
            Ok(!n.is_nan())
        };
        match qjs::JS_VALUE_GET_NORM_TAG(v) {
            qjs::JS_TAG_INT | qjs::JS_TAG_FLOAT64 => return number(key::NUMBER),
            qjs::JS_TAG_OBJECT if qjs::JS_IsDate(v) => return number(key::DATE),
            qjs::JS_TAG_OBJECT => {}
            _ if is_text(v) => {
                read_text(c, v, |t| match t {
                    Ok(s) => key::text(o, s.encode_utf16()),
                    Err(u) => key::text(o, u.iter().copied()),
                })?;
                return Ok(true);
            }
            _ => return Ok(false),
        }
        if let Some(b) = bytes(c, v) {
            key::bytes(o, b);
            return Ok(!b.is_empty() || !gone(c, v));
        }
        if qjs::JS_IsDataView(v) || qjs::JS_GetTypedArrayType(v) >= 0 {
            let Ok((b, at, n, _)) = view(c, v) else {
                qjs::JS_FreeValue(c, qjs::JS_GetException(c));
                return Ok(false);
            };
            // Of a `DataView` these are what its getters say, which the page can replace.
            let Some(b) = bytes(c, b.1).and_then(|b| b.get(at..at.checked_add(n)?)) else { return Ok(false) };
            key::bytes(o, b);
            return Ok(true);
        }
        let p = qjs::JS_VALUE_GET_PTR(v);
        if !qjs::JS_IsArray(v) && !far_list(c, v, help)? || around.contains(&p) || around.len() >= key::DEEP {
            return Ok(false);
        }
        around.push(p);
        o.push(key::LIST);
        let mut n = 0;
        if qjs::JS_GetLength(c, v, &mut n) < 0 {
            return Err(Error::Exception);
        }
        for i in 0..n {
            let a = qjs::JS_ValueToAtom(c, qjs::JS_NewFloat64(i as f64));
            let has = qjs::JS_GetOwnProperty(c, std::ptr::null_mut(), v, a);
            let x = if has > 0 { qjs::JS_GetProperty(c, v, a) } else { qjs::JS_UNDEFINED };
            qjs::JS_FreeAtom(c, a);
            if has < 0 {
                return Err(Error::Exception);
            }
            let x = Own::new(c, x)?;
            if !write_key(c, x.1, help, o, around)? {
                return Ok(false);
            }
        }
        o.push(0);
        around.pop();
        Ok(true)
    }
}
fn key_of(cx: &Ctx, v: &Value, help: &Value) -> Result<Option<Vec<u8>>> {
    let mut o = vec![];
    Ok(write_key(cx.as_raw().as_ptr(), v.as_raw(), help.as_raw(), &mut o, &mut vec![])?.then_some(o))
}
fn unkey<'js>(cx: &Ctx<'js>, b: &[u8]) -> Result<Value<'js>> {
    fn go(c: *mut qjs::JSContext, i: &mut &[u8]) -> Result<Option<Own>> {
        let v = unsafe {
            match key::next(i).ok_or(Error::Unknown)? {
                Tok::End => return Ok(None),
                Tok::Number(n) => qjs::JS_NewFloat64(n),
                Tok::Date(n) => qjs::JS_NewDate(c, n),
                Tok::Text(t) => qjs::JS_NewStringUTF16(c, t.as_ptr(), t.len() as _),
                Tok::Bytes(b) => qjs::JS_NewArrayBufferCopy(c, b.as_ptr(), b.len() as _),
                Tok::List => {
                    let l = Own::new(c, qjs::JS_NewArray(c))?;
                    let mut n = 0;
                    while let Some(v) = go(c, i)? {
                        if qjs::JS_DefinePropertyValueUint32(c, l.1, n, v.give(), qjs::JS_PROP_C_W_E as i32) < 0 {
                            return Err(Error::Exception);
                        }
                        n += 1;
                    }
                    return Ok(Some(l));
                }
            }
        };
        Own::new(c, v).map(Some)
    }
    let v = go(cx.as_raw().as_ptr(), &mut { b })?.ok_or(Error::Unknown)?;
    // Numbers without a fraction look like all others in scripts.
    Ok(unsafe { Value::from_raw(cx.clone(), v.give()) })
}

// ---------------------------------------------------------------- values

struct Packer {
    c: *mut qjs::JSContext,
    o: Vec<u8>,
    /// Objects that have been written, with their numbers. They stay alive until all is done, as another one could
    /// get the same address.
    seen: HashMap<*mut std::ffi::c_void, (u32, Own)>,
    count: u32,
    plain: *mut std::ffi::c_void,
    /// Tells what other objects are, or that they cannot be stored.
    help: Raw,
    far: Vec<Own>,
    deep: usize,
}
impl Packer {
    fn text(&mut self, v: Raw) -> Result<()> {
        let o = &mut self.o;
        read_text(self.c, v, |t| match t {
            Ok(s) => word(o, s),
            Err(u) => {
                o.push(value::WIDE);
                value::size(o, u.len() as u64);
                u.iter().for_each(|u| o.extend(u.to_le_bytes()));
            }
        })
    }
    fn begin(&mut self, tag: u8) {
        self.o.push(tag);
        self.count += 1;
    }
    /// `open`: the way to where a new key is going to be, from here.
    fn value(&mut self, v: Raw, open: &[&str]) -> Result<()> {
        unsafe {
            match qjs::JS_VALUE_GET_NORM_TAG(v) {
                qjs::JS_TAG_INT => {
                    self.o.push(value::INT);
                    value::size(&mut self.o, value::zig(qjs::JS_VALUE_GET_INT(v)));
                }
                qjs::JS_TAG_FLOAT64 => {
                    self.o.push(value::NUM);
                    let n = qjs::JS_VALUE_GET_FLOAT64(v);
                    self.o.extend(if n.is_nan() { f64::NAN } else { n }.to_le_bytes());
                }
                qjs::JS_TAG_BOOL => self.o.push(if qjs::JS_VALUE_GET_BOOL(v) { value::TRUE } else { value::FALSE }),
                qjs::JS_TAG_NULL => self.o.push(value::NULL),
                qjs::JS_TAG_UNDEFINED => self.o.push(value::UNDEFINED),
                qjs::JS_TAG_OBJECT => return self.object(v, open),
                _ if is_text(v) => return self.text(v),
                _ => {
                    self.count += 1;
                    return self.other(v, false);
                }
            }
        }
        Ok(())
    }
    fn object(&mut self, v: Raw, open: &[&str]) -> Result<()> {
        let c = self.c;
        unsafe {
            let p = qjs::JS_VALUE_GET_PTR(v);
            if let Some((n, _)) = self.seen.get(&p) {
                self.o.push(value::AGAIN);
                value::size(&mut self.o, *n as u64);
                return Ok(());
            }
            self.seen.insert(p, (self.count, Own::again(c, v)));
            if self.deep >= DEEP {
                qjs::JS_ThrowRangeError(c, c"The value has too many objects in objects".as_ptr());
                return Err(Error::Exception);
            }
            self.deep += 1;
            // 1 is a usual object, but it could have a class that a script made, or one of ours.
            let plain = qjs::JS_GetClassID(v) == 1 && {
                let p = Own::new(c, qjs::JS_GetPrototype(c, v))?;
                qjs::JS_IsNull(p.1) || qjs::JS_VALUE_GET_PTR(p.1) == self.plain
            };
            if plain {
                self.begin(value::OBJECT);
                self.members(v, None, open)?;
            } else if qjs::JS_IsArray(v) {
                let mut n = 0;
                if qjs::JS_GetLength(c, v, &mut n) < 0 {
                    return Err(Error::Exception);
                }
                self.members(v, Some(n as u32), open)?;
            } else if qjs::JS_IsDate(v) {
                self.begin(value::DATE);
                let mut n = 0.;
                if qjs::JS_ToFloat64(c, &mut n, v) < 0 {
                    return Err(Error::Exception);
                }
                self.o.extend(n.to_le_bytes());
            } else if let Some(b) = bytes(c, v).filter(|b| !b.is_empty() || !gone(c, v)) {
                if b.len() > LARGE {
                    self.begin(value::FAR);
                    value::size(&mut self.o, self.far.len() as u64);
                    value::size(&mut self.o, b.len() as u64);
                    self.far.push(Own::again(c, v));
                } else {
                    self.begin(value::BYTES);
                    value::size(&mut self.o, b.len() as u64);
                    self.o.extend(b);
                }
            } else if qjs::JS_IsDataView(v) || qjs::JS_GetTypedArrayType(v) >= 0 {
                let kind = if qjs::JS_IsDataView(v) { 12 } else { qjs::JS_GetTypedArrayType(v) as u8 };
                let (b, at, n, size) = view(c, v)?;
                self.begin(value::VIEW);
                self.o.push(kind);
                value::size(&mut self.o, at as u64);
                value::size(&mut self.o, (n / size.max(1)) as u64);
                self.value(b.1, &[])?;
            } else if qjs::JS_IsProxy(v) {
                // A list or record of another window is one like any other. The script throws for all other proxies.
                let kind = Own::new(c, qjs::JS_Call(c, self.help, qjs::JS_UNDEFINED, 2, [v, qjs::JS_TRUE].as_mut_ptr()))?;
                if is_int(&kind, 1) {
                    let mut n = 0;
                    if qjs::JS_GetLength(c, v, &mut n) < 0 {
                        return Err(Error::Exception);
                    }
                    self.members(v, Some(n as u32), open)?;
                } else {
                    self.begin(value::OBJECT);
                    self.members(v, None, open)?;
                }
            } else {
                self.count += 1;
                self.other(v, qjs::JS_IsArrayBuffer(v))?;
            }
            self.deep -= 1;
        }
        Ok(())
    }
    /// The properties of an object, or everything of a list with this length.
    fn members(&mut self, v: Raw, len: Option<u32>, open: &[&str]) -> Result<()> {
        let (c, mut tab, mut n) = (self.c, std::ptr::null_mut(), 0);
        struct Tab(*mut qjs::JSContext, *mut qjs::JSPropertyEnum, u32);
        impl Drop for Tab {
            fn drop(&mut self) {
                unsafe { qjs::JS_FreePropertyEnum(self.0, self.1, self.2) }
            }
        }
        unsafe {
            if qjs::JS_GetOwnPropertyNames(c, &mut tab, &mut n, v, (qjs::JS_GPN_STRING_MASK | qjs::JS_GPN_ENUM_ONLY) as i32) < 0 {
                return Err(Error::Exception);
            }
            let tab = Tab(c, tab, n);
            let names = if n == 0 { &[][..] } else { std::slice::from_raw_parts(tab.1, n as usize) };
            // Names that are numbers are marked with the highest bit, and come first and in order.
            let number = |a: qjs::JSAtom| (a >> 31 == 1).then_some(a & 0x7fff_ffff);
            let mut at = 0;
            if let Some(len) = len {
                let dense = names.iter().take_while(|e| number(e.atom).is_some_and(|n| n < len)).count();
                if len as usize > dense * 4 + 100 {
                    self.begin(value::SPARSE);
                    value::size(&mut self.o, len as u64);
                } else {
                    self.begin(value::LIST);
                    value::size(&mut self.o, len as u64);
                    let mut i = 0;
                    for e in &names[..dense] {
                        while Some(i) < number(e.atom) {
                            self.o.push(value::HOLE);
                            i += 1;
                        }
                        let x = Own::new(c, qjs::JS_GetProperty(c, v, e.atom))?;
                        self.value(x.1, &[])?;
                        i += 1;
                    }
                    self.o.extend((i..len).map(|_| value::HOLE));
                    at = dense;
                }
            }
            let mut found = false;
            for e in &names[at..] {
                let mut n = 0;
                let p = qjs::JS_AtomToCStringLen(c, &mut n, e.atom);
                if p.is_null() {
                    return Err(Error::Exception);
                }
                let s = std::str::from_utf8(std::slice::from_raw_parts(p as *const u8, n as usize));
                let hit = !open.is_empty() && s == Ok(open[0]);
                match s {
                    Ok(s) => word(&mut self.o, s),
                    Err(_) => {
                        let v = Own::new(c, qjs::JS_AtomToString(c, e.atom))?;
                        self.text(v.1)?;
                    }
                }
                qjs::JS_FreeCString(c, p);
                let x = Own::new(c, qjs::JS_GetProperty(c, v, e.atom))?;
                found |= hit;
                if hit && open.len() == 1 && qjs::JS_IsUndefined(x.1) {
                    self.open(&[]);
                } else {
                    self.value(x.1, if hit { &open[1..] } else { &[] })?;
                }
            }
            if let (false, Some((name, rest))) = (found, open.split_first()) {
                word(&mut self.o, name);
                self.open(rest);
            }
        }
        self.o.push(value::END);
        Ok(())
    }
    /// A place for a key that has yet to be made, and the objects around it.
    fn open(&mut self, way: &[&str]) {
        match way.split_first() {
            None => {
                self.o.push(value::NUM);
                self.o.extend(value::OPEN.to_le_bytes());
            }
            Some((name, rest)) => {
                self.begin(value::OBJECT);
                word(&mut self.o, name);
                self.open(rest);
                self.o.push(value::END);
            }
        }
    }
    /// Something with a name and values. The script says which.
    /// `bad`: it is known that it cannot be stored.
    fn other(&mut self, v: Raw, bad: bool) -> Result<()> {
        let c = self.c;
        let l = unsafe { Own::new(c, qjs::JS_Call(c, self.help, qjs::JS_UNDEFINED, 2, [v, if bad { qjs::JS_TRUE } else { qjs::JS_FALSE }].as_mut_ptr()))? };
        if !is_object(l.1) {
            // An object of a class: only what is in it counts.
            self.o.push(value::OBJECT);
            return self.members(v, None, &[]);
        }
        self.o.push(value::OTHER);
        let mut n = 0;
        unsafe {
            if qjs::JS_GetLength(c, l.1, &mut n) < 0 {
                return Err(Error::Exception);
            }
            for i in 0..n {
                let x = Own::new(c, qjs::JS_GetPropertyInt64(c, l.1, i))?;
                self.value(x.1, &[])?;
            }
        }
        self.o.push(value::END);
        Ok(())
    }
}
fn word(o: &mut Vec<u8>, s: &str) {
    o.push(value::TEXT);
    value::size(o, s.len() as u64);
    o.extend(s.as_bytes());
}
/// Copies a value for the next `put`. `open`: where it gets a new key, if there is none.
fn pack<'js>(cx: &Ctx<'js>, h: &Host, v: &Value<'js>, help: &Value<'js>, open: Option<String>) -> Result<()> {
    let c = cx.as_raw().as_ptr();
    let plain = unsafe {
        let p = Own(c, qjs::JS_GetClassProto(c, 1));
        qjs::JS_VALUE_GET_PTR(p.1)
    };
    let mut p = Packer { c, o: vec![value::VERSION], seen: HashMap::new(), count: 0, plain, help: help.as_raw(), far: vec![], deep: 0 };
    let way: Vec<&str> = open.iter().flat_map(|o| o.split('.')).collect();
    p.value(v.as_raw(), &way)?;
    *h.idb.packed.borrow_mut() = Some((p.o, p.far));
    Ok(())
}

struct Reader<'a> {
    c: *mut qjs::JSContext,
    i: &'a [u8],
    all: Vec<Own>,
    far: &'a [Raw],
    /// Makes what only the script knows.
    help: Raw,
}
impl Reader<'_> {
    fn keep(&mut self, v: Own) -> Own {
        self.all.push(Own::again(self.c, v.1));
        v
    }
    fn value(&mut self) -> Result<Option<Own>> {
        let c = self.c;
        // What we have written is good. If it is not, nothing is better than half of it.
        let t = value::next(&mut self.i).ok_or(Error::Unknown)?;
        let v = unsafe {
            match t {
                value::Tok::End => return Ok(None),
                value::Tok::Undefined | value::Tok::Hole => qjs::JS_UNDEFINED,
                value::Tok::Null => qjs::JS_NULL,
                value::Tok::Bool(b) => if b { qjs::JS_TRUE } else { qjs::JS_FALSE },
                value::Tok::Int(n) => qjs::JS_MKVAL(qjs::JS_TAG_INT, n),
                value::Tok::Num(n) => qjs::JS_NewFloat64(n),
                value::Tok::Text(s) => qjs::JS_NewStringLen(c, s.as_ptr() as *const _, s.len() as _),
                value::Tok::Wide(b) => wide(c, b),
                value::Tok::Again(n) => return self.all.get(n).map(|v| Some(Own::again(c, v.1))).ok_or(Error::Unknown),
                value::Tok::Date(n) => return Own::new(c, qjs::JS_NewDate(c, n)).map(|v| Some(self.keep(v))),
                value::Tok::Bytes(b) => return Own::new(c, qjs::JS_NewArrayBufferCopy(c, b.as_ptr(), b.len() as _)).map(|v| Some(self.keep(v))),
                value::Tok::Far(n, _) => {
                    let v = Own::again(c, *self.far.get(n).ok_or(Error::Unknown)?);
                    return Ok(Some(self.keep(v)));
                }
                value::Tok::Object => {
                    let o = Own::new(c, qjs::JS_NewObject(c))?;
                    let o = self.keep(o);
                    return self.members(o.1).map(|_| Some(o));
                }
                value::Tok::List(n) | value::Tok::Sparse(n) => {
                    let o = Own::new(c, qjs::JS_NewArray(c))?;
                    let o = self.keep(o);
                    let mut have = 0;
                    if let value::Tok::List(_) = t {
                        for i in 0..n {
                            if self.i.first() == Some(&value::HOLE) {
                                self.i = &self.i[1..];
                                continue;
                            }
                            let v = self.value()?.ok_or(Error::Unknown)?;
                            if qjs::JS_DefinePropertyValueUint32(c, o.1, i as u32, v.give(), qjs::JS_PROP_C_W_E as i32) < 0 {
                                return Err(Error::Exception);
                            }
                            have = i + 1;
                        }
                    }
                    if have < n && qjs::JS_SetLength(c, o.1, n as i64) < 0 {
                        return Err(Error::Exception);
                    }
                    return self.members(o.1).map(|_| Some(o));
                }
                value::Tok::View(kind, at, n) => {
                    let place = self.all.len();
                    self.all.push(Own(c, qjs::JS_UNDEFINED));
                    let b = self.value()?.ok_or(Error::Unknown)?;
                    let mut l = [b.1, qjs::JS_NewFloat64(at as f64), qjs::JS_NewFloat64(n as f64)];
                    let v = if kind < 12 {
                        Own::new(c, qjs::JS_NewTypedArray(c, 3, l.as_mut_ptr(), kind as _))?
                    } else {
                        let l = Own::new(c, qjs::JS_NewArrayFrom(c, 3, [Own::again(c, l[0]).give(), l[1], l[2]].as_ptr()))?;
                        self.ask("view", l.1, qjs::JS_UNDEFINED)?
                    };
                    self.all[place] = Own::again(c, v.1);
                    return Ok(Some(v));
                }
                value::Tok::Other => return self.other().map(Some),
            }
        };
        Own::new(c, v).map(Some)
    }
    fn members(&mut self, o: Raw) -> Result<()> {
        let c = self.c;
        unsafe {
            loop {
                let a = match value::next(&mut self.i).ok_or(Error::Unknown)? {
                    value::Tok::End => return Ok(()),
                    value::Tok::Text(s) => qjs::JS_NewAtomLen(c, s.as_ptr() as *const _, s.len() as _),
                    value::Tok::Wide(b) => qjs::JS_ValueToAtom(c, Own::new(c, wide(c, b))?.1),
                    _ => return Err(Error::Unknown),
                };
                let r = self.value().and_then(|v| v.ok_or(Error::Unknown)).map(|v| qjs::JS_DefinePropertyValue(c, o, a, v.give(), qjs::JS_PROP_C_W_E as i32));
                qjs::JS_FreeAtom(c, a);
                if r? < 0 {
                    return Err(Error::Exception);
                }
            }
        }
    }
    fn ask(&self, name: &str, l: Raw, of: Raw) -> Result<Own> {
        let c = self.c;
        unsafe {
            let n = Own::new(c, qjs::JS_NewStringLen(c, name.as_ptr() as *const _, name.len() as _))?;
            Own::new(c, qjs::JS_Call(c, self.help, qjs::JS_UNDEFINED, 3, [n.1, l, of].as_mut_ptr()))
        }
    }
    fn other(&mut self) -> Result<Own> {
        let c = self.c;
        let place = self.all.len();
        self.all.push(Own(c, qjs::JS_UNDEFINED));
        let value::Tok::Text(name) = value::next(&mut self.i).ok_or(Error::Unknown)? else { return Err(Error::Unknown) };
        let name = name.to_string();
        // Those that can have themselves in them have to be there before.
        let first = if matches!(name.as_str(), "map" | "set") { Some(self.ask(&name, qjs::JS_NULL, qjs::JS_UNDEFINED)?) } else { None };
        if let Some(f) = &first {
            self.all[place] = Own::again(c, f.1);
        }
        let l = unsafe { Own::new(c, qjs::JS_NewArray(c))? };
        let mut n = 0;
        while let Some(v) = self.value()? {
            if unsafe { qjs::JS_DefinePropertyValueUint32(c, l.1, n, v.give(), qjs::JS_PROP_C_W_E as i32) } < 0 {
                return Err(Error::Exception);
            }
            n += 1;
        }
        let v = self.ask(&name, l.1, first.as_ref().map_or(qjs::JS_UNDEFINED, |f| f.1))?;
        self.all[place] = Own::again(c, v.1);
        Ok(v)
    }
}
fn wide(c: *mut qjs::JSContext, b: &[u8]) -> Raw {
    let u: Vec<u16> = value::units(b).collect();
    unsafe { qjs::JS_NewStringUTF16(c, u.as_ptr(), u.len() as _) }
}
fn unpack<'js>(cx: &Ctx<'js>, b: &[u8], far: &[Raw], help: Raw) -> Result<Value<'js>> {
    let i = b.strip_prefix(&[value::VERSION]).ok_or(Error::Unknown)?;
    let v = Reader { c: cx.as_raw().as_ptr(), i, all: vec![], far, help }.value()?.ok_or(Error::Unknown)?;
    Ok(unsafe { Value::from_raw(cx.clone(), v.give()) })
}

// ---------------------------------------------------------------- what scripts call

fn path_of(v: &Value) -> Result<Path> {
    if v.is_null() || v.is_undefined() {
        Ok(Path::None)
    } else if v.is_array() {
        v.get::<Vec<S>>().map(|l| Path::Many(l.into_iter().map(|s| s.0).collect()))
    } else {
        v.get::<S>().map(|s| Path::One(s.0))
    }
}
fn buf(v: &Value) -> Option<Vec<u8>> {
    bytes(v.ctx().as_raw().as_ptr(), v.as_raw()).map(<[u8]>::to_vec)
}
// What the numbers of a question mean.
const BACK: u32 = 1;
const ONCE: u32 = 2;
const VALUES: u32 = 4;
const EVERYTHING: u32 = 8;
const LOWER_OPEN: u32 = 16;
const UPPER_OPEN: u32 = 32;

fn above(mut k: Vec<u8>) -> Vec<u8> {
    k.extend(ALL);
    k
}
fn range(lower: &Value, upper: &Value, how: u32) -> Range {
    Range {
        lo: buf(lower).map_or(vec![], |k| if how & LOWER_OPEN != 0 { above(k) } else { k }),
        hi: buf(upper).map_or(ALL.to_vec(), |k| if how & UPPER_OPEN == 0 { above(k) } else { k }),
    }
}
/// Where a cursor is, and where it should go at least: keys of the index or store, and of the store.
type Step<'js> = Vec<Value<'js>>;
fn step(r: &mut Range, how: u32, l: &Step) {
    let k: Vec<Option<Vec<u8>>> = l.iter().map(buf).collect();
    let both = |i: usize, once: bool| k.get(i)?.clone().map(|mut a| {
        if let (false, Some(Some(b))) = (once, k.get(i + 1)) {
            a.extend(b);
        }
        a
    });
    let (here, to) = (both(0, how & ONCE != 0), both(2, false));
    if how & BACK == 0 {
        here.map(above).into_iter().chain(to).for_each(|k| r.lo = std::mem::take(&mut r.lo).max(k));
    } else {
        here.into_iter().chain(to.map(above)).for_each(|k| r.hi = std::mem::take(&mut r.hi).min(k));
    }
}

/// A question or two that need no answer from the script's side.
pub fn tell(h: &Host, what: &str, n: u32, sure: bool) {
    h.idb.op(match what {
        "close" => Op::Close(n),
        "told" => Op::Told(n),
        "commit" => Op::Commit { tx: n, sure },
        "abort" => Op::Abort(n),
        "list" => Op::List(n),
        "usage" => Op::Usage(n),
        _ => return,
    });
}
pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> Result<()> {
    prims! { o, cx, h;
        iStart | | start(&h);
        // The next thing to do is about what is there already.
        iSoon | | { let d = h.doc.borrow(); let _ = d.tx.send(Msg::Idb { gen: d.gen, data: vec![] }); };
        iFresh |c: Ctx<'js>| h.idb.fresh.set(h.idb.fresh.get() | 1 << worlds::number(&c));
        iTell |what: S, n: u32, sure: bool| tell(&h, &what.0, n, sure);
        iOpen |n: u32, name: Value<'js>, v: Value<'js>| if let Some(name) = buf(&name) { h.idb.op(Op::Open { n, name, version: v.as_number().map(|v| v as u64) }) };
        // Those of the browser itself, see `key::hidden`.
        iOpenOwn |n: u32, name: S, version: u32| h.idb.op(Op::Open { n, name: key::hidden(&name.0), version: Some(version as u64) });
        iPutSecret |c: Ctx<'js>, tx: u32, req: u32, store: u32, no: u32| put_secret(&c, &h, tx, req, store, no);
        iGetSecret |tx: u32, req: u32, store: u32, key: Value<'js>| {
            h.idb.secret.borrow_mut().insert(req);
            h.idb.op(Op::Get { tx, req, find: Find { store, index: 0, range: range(&key, &key, 0), skip: 0, back: false, once: false, values: true, most: 1, enough: 64 << 10, whole: false } });
        };
        iDelete |n: u32, name: Value<'js>| if let Some(name) = buf(&name) { h.idb.op(Op::Delete { n, name }) };
        iBegin |n: u32, conn: u32, write: bool, strict: bool, stores: Vec<u32>| h.idb.op(Op::Begin { n, conn, write, strict, stores });
        iKey |c: Ctx<'js>, v: Value<'js>, help: Value<'js>| key_of(&c, &v, &help).map(|k| k.map(Buf));
        iUnkey |c: Ctx<'js>, v: Value<'js>| buf(&v).map(|b| unkey(&c, &b)).transpose();
        // Copies: reading the second one can run a script if it has been given away, and that could free the first.
        iCmp |a: Value<'js>, b: Value<'js>| buf(&a).cmp(&buf(&b)) as i32;
        iAddStore |tx: u32, id: u32, name: Value<'js>, path: Value<'js>, auto: bool| path_of(&path).map(|path| h.idb.op(Op::AddStore(tx, Store { id, name: buf(&name).unwrap_or_default(), path, auto, indexes: vec![] })));
        iAddIndex |tx: u32, store: u32, id: u32, name: Value<'js>, path: Value<'js>, unique: bool, many: bool| path_of(&path).map(|path| h.idb.op(Op::AddIndex(tx, store, Index { id, name: buf(&name).unwrap_or_default(), path, unique, many })));
        iDrop |tx: u32, id: u32, index: bool| h.idb.op(if index { Op::DropIndex(tx, id) } else { Op::DropStore(tx, id) });
        iName |tx: u32, id: u32, index: bool, name: Value<'js>| { let name = buf(&name).unwrap_or_default(); h.idb.op(if index { Op::NameIndex(tx, id, name) } else { Op::NameStore(tx, id, name) }) };
        iPack |c: Ctx<'js>, v: Value<'js>, help: Value<'js>, open: Value<'js>| pack(&c, &h, &v, &help, if open.is_string() { Some(open.get::<S>()?.0) } else { None });
        // The key of what was packed: itself, 1 if there is nothing, 2 if it is no key, 3 if one will be made.
        iFind |c: Ctx<'js>, path: Value<'js>| {
            let path = path_of(&path)?;
            match h.idb.packed.borrow().as_ref().map_or(Found::Nothing, |p| value::find(&p.0, &path)) {
                Found::Key(k) => Buf(k).into_js(&c),
                Found::Nothing => 1.into_js(&c),
                Found::Bad => 2.into_js(&c),
                Found::Open => 3.into_js(&c),
            }
        };
        iPut |tx: u32, req: u32, store: u32, add: bool, key: Value<'js>| put(&h, tx, req, store, add, buf(&key));
        iGet |tx: u32, req: u32, store: u32, index: u32, lower: Value<'js>, upper: Value<'js>, how: u32, most: u32, skip: u32, at: Value<'js>| {
            let mut range = range(&lower, &upper, how);
            if at.is_array() {
                step(&mut range, how, &at.get()?);
            }
            let enough = if how & EVERYTHING != 0 { 512 << 10 } else { 64 << 10 };
            h.idb.op(Op::Get { tx, req, find: Find { store, index, range, skip, back: how & BACK != 0, once: how & ONCE != 0, values: how & VALUES != 0, most, enough, whole: how & EVERYTHING != 0 } });
            Ok::<_, Error>(())
        };
        iCount |tx: u32, req: u32, store: u32, index: u32, lower: Value<'js>, upper: Value<'js>, how: u32| h.idb.op(Op::Count { tx, req, store, index, range: range(&lower, &upper, how) });
        iRemove |tx: u32, req: u32, store: u32, lower: Value<'js>, upper: Value<'js>, how: u32| h.idb.op(Op::Remove { tx, req, store, range: range(&lower, &upper, how) });
        iClear |tx: u32, req: u32, store: u32| h.idb.op(Op::Clear { tx, req, store });
        // Where the things of an answer begin, each with the number of the first of its large buffers.
        iItems |b: Value<'js>| {
            let (all, mut l, mut far) = (bytes(b.ctx().as_raw().as_ptr(), b.as_raw()).unwrap_or(&[]), vec![], 0);
            let mut i = all;
            while !i.is_empty() {
                l.extend([(all.len() - i.len()) as f64, far as f64]);
                let Some(x) = talk::item(&mut i) else { break };
                far += x.far.len();
            }
            l
        };
        // A key as it is stored: 0 that of one of them, 1 that in the store.
        iRaw |c: Ctx<'js>, b: Value<'js>, at: u32, what: u32| {
            let i = bytes(c.as_raw().as_ptr(), b.as_raw()).and_then(|b| talk::item(&mut b.get(at as usize..)?)).ok_or(Error::Unknown)?;
            Ok::<_, Error>(Buf(if what == 0 { i.key } else { i.prime }.to_vec()))
        };
        // One of them: 0 its key, 1 its key in the store, 2 the value.
        iRead |c: Ctx<'js>, b: Value<'js>, at: u32, what: u32, far: Value<'js>, first: u32, help: Value<'js>| {
            // Scripts of the page run while a value is made, and before that if `far` has getters. The page can get hold of
            // this buffer (its state hangs on a symbol that can be listed) and give it away, which frees the bytes. So what
            // is needed of it is copied before anything else is done.
            let (part, n) = {
                let i = bytes(c.as_raw().as_ptr(), b.as_raw()).and_then(|b| talk::item(&mut b.get(at as usize..)?)).ok_or(Error::Unknown)?;
                (match what { 0 => i.key, 1 => i.prime, _ => i.value }.to_vec(), i.far.len())
            };
            match what {
                0 | 1 => unkey(&c, &part),
                _ => {
                    let far: Vec<Value> = if n == 0 { vec![] } else { far.get()? };
                    let far: Vec<Raw> = far.iter().skip(first as usize).take(n).map(|v| v.as_raw()).collect();
                    unpack(&c, &part, &far, help.as_raw())
                }
            }
        };
        // The same with all of them.
        iAll |c: Ctx<'js>, b: Value<'js>, what: u32, far: Value<'js>, help: Value<'js>| {
            // A copy, for the same reason as in `iRead`, and it is made before `far` is read.
            let all = buf(&b).unwrap_or_default();
            let mut i = &all[..];
            let far: Vec<Value> = if far.is_array() { far.get()? } else { vec![] };
            let (mut l, mut n) = (vec![], 0);
            while !i.is_empty() {
                let x = talk::item(&mut i).ok_or(Error::Unknown)?;
                l.push(match what {
                    0 => unkey(&c, x.key)?,
                    1 => unkey(&c, x.prime)?,
                    _ => {
                        let far: Vec<Raw> = far.iter().skip(n).take(x.far.len()).map(|v| v.as_raw()).collect();
                        n += x.far.len();
                        unpack(&c, x.value, &far, help.as_raw())?
                    }
                });
            }
            l.into_js(&c)
        };
    }
    Ok(())
}
/// Stores what was packed.
fn put(h: &Host, tx: u32, req: u32, store: u32, add: bool, key: Option<Vec<u8>>) {
    let Some((value, buffers)) = h.idb.packed.borrow_mut().take() else { return };
    let mut far = vec![];
    for b in &buffers {
        let no = {
            let mut o = h.idb.open.borrow_mut();
            let Some(o) = o.as_mut() else { return };
            o.last = o.last.wrapping_add(1);
            o.last
        };
        let b = bytes(b.0, b.1).unwrap_or(&[]);
        h.idb.op(Op::Room { tx, no, len: b.len() as u32 });
        b.chunks(PART).for_each(|c| h.idb.op(Op::Part { tx, no, bytes: c.to_vec() }));
        far.push(no);
    }
    h.idb.op(Op::Put { tx, req, store, add, key, value, far });
}
