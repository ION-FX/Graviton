//! Connects `WebAssembly` in scripts (`js/wasm.js`) with the interpreter in `crate::wasm`.
use super::host::Host;
use super::js::call;
use crate::json::Json;
use crate::obj;
use crate::wasm::{self, Env, Extern, FuncType, GlobalType, Kind, Limits, Memory, Module, Store, TableType, Trap, EXTERNREF, F32, F64, FUNCREF, I32, I64, V128};
use rquickjs::function::Args;
use rquickjs::{ArrayBuffer, Coerced, Ctx, Error, FromJs, Function, IntoJs, Persistent, Result, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// What a document has made with `WebAssembly`.
#[derive(Default)]
pub struct Wasm {
    pub store: Store,
    /// Functions of scripts that modules import.
    hosts: RefCell<HashMap<u32, Persistent<Function<'static>>>>,
    /// The buffers through which scripts see memories.
    buffers: RefCell<HashMap<u32, Persistent<ArrayBuffer<'static>>>>,
    /// Values of scripts that modules hold, and the free places among them.
    refs: RefCell<(Vec<Option<Persistent<Value<'static>>>>, Vec<u32>)>,
    /// How many of them survived the last look, and how many calls are running.
    kept: Cell<usize>,
    depth: Cell<u32>,
}

/// Shares the bytes of a memory with an `ArrayBuffer`.
struct Shown(Rc<wasm::Block>, usize);
// SAFETY: the bytes stay where they are for as long as the block exists.
unsafe impl rquickjs::ArrayBufferSource for Shown {
    fn as_ptr(&self) -> *mut u8 {
        self.0.ptr
    }
    fn len(&self) -> usize {
        self.1
    }
}

struct Run<'a, 'js>(&'a Ctx<'js>, &'a Host);

impl Env for Run<'_, '_> {
    fn host(&mut self, f: u32, t: &FuncType, v: &mut [u64]) -> std::result::Result<(), Trap> {
        let (cx, h) = (self.0, self.1);
        let mut go = || -> Result<()> {
            if t.params.iter().chain(&t.results).any(|&ty| ty == V128) {
                return Err(fail(cx, h, "TypeError", "type incompatibility when transforming from/to JS"));
            }
            let f = h.wasm.hosts.borrow().get(&f).cloned().ok_or(Error::Unknown)?.restore(cx)?;
            let mut a = Args::new(cx.clone(), t.params.len());
            for (v, t) in v.iter().zip(&t.params) {
                a.push_arg(to_js(cx, h, *v, *t)?)?;
            }
            let r: Value = f.call_arg(a)?;
            match &t.results[..] {
                [] => {}
                [t] => v[0] = from_js(cx, h, r, *t)?,
                l => {
                    let r = call::<_, Vec<Value>>(cx, h, "wasmList", (r, l.len())).ok_or(Error::Unknown)?;
                    if r.len() != l.len() {
                        return Err(fail(cx, h, "TypeError", "multi-return length mismatch"));
                    }
                    for (i, (r, t)) in r.into_iter().zip(l).enumerate() {
                        v[i] = from_js(cx, h, r, *t)?;
                    }
                }
            }
            Ok(())
        };
        go().map_err(|_| Trap::Thrown)
    }
    fn grew(&mut self, m: &Memory) {
        self.1.wasm.let_go(self.0, m.id);
    }
    fn stopped(&mut self) -> bool {
        self.1.stop.load(std::sync::atomic::Ordering::Relaxed) || self.1.deadline.get().is_some_and(|d| std::time::Instant::now() > d)
    }
}

impl Wasm {
    /// The page keeps nothing of the script engine from here on.
    pub fn clear(&self) {
        self.hosts.borrow_mut().clear();
        self.buffers.borrow_mut().clear();
        self.refs.borrow_mut().0.clear();
    }
    /// Empties the buffer that shows a memory which is somewhere else now.
    fn let_go(&self, cx: &Ctx, m: u32) {
        if let Some(mut b) = self.buffers.borrow_mut().remove(&m).and_then(|b| b.restore(cx).ok()) {
            b.detach();
        }
    }
    fn keep<'js>(&self, cx: &Ctx<'js>, v: Value<'js>) -> u64 {
        let mut r = self.refs.borrow_mut();
        let v = Some(Persistent::save(cx, v));
        let i = if let Some(i) = r.1.pop() {
            r.0[i as usize] = v;
            i as usize
        } else {
            r.0.push(v);
            r.0.len() - 1
        };
        i as u64 + 1
    }
    /// Drops values that no table and no global has. Only right while no module runs.
    fn sweep(&self) {
        let n = self.refs.borrow().0.len() - self.refs.borrow().1.len();
        if self.depth.get() > 0 || n < self.kept.get() * 2 + 500 {
            return;
        }
        let mut used = vec![false; self.refs.borrow().0.len() + 1];
        for t in self.store.tables.borrow().iter().filter(|t| t.ty == EXTERNREF) {
            t.items.borrow().iter().for_each(|v| used[*v as usize] = true);
        }
        for g in self.store.globals.borrow().iter().filter(|g| g.ty.ty == EXTERNREF) {
            used[g.v.get() as usize] = true;
        }
        let old: Vec<_> = {
            let (refs, free) = &mut *self.refs.borrow_mut();
            let old = refs.iter_mut().zip(&used[1..]).filter(|x| !x.1).map(|x| x.0.take()).collect();
            *free = (0..refs.len() as u32).filter(|i| refs[*i as usize].is_none()).collect();
            self.kept.set(refs.len() - free.len());
            old
        };
        drop(old);
    }
}

/// An error of the kind `name`, thrown.
fn fail(cx: &Ctx, h: &Host, name: &str, text: &str) -> Error {
    match call::<_, Value>(cx, h, "wasmError", (name, text)) {
        Some(e) => cx.throw(e),
        None => Error::Unknown,
    }
}
fn trap(cx: &Ctx, h: &Host, t: Trap) -> Error {
    match t {
        Trap::Thrown => Error::Exception,
        Trap::Error(m) => fail(cx, h, "RuntimeError", m),
        Trap::Range(m) => fail(cx, h, "RangeError", m),
        Trap::Stop => fail(cx, h, "RuntimeError", "interrupted"),
    }
}

fn to_js<'js>(cx: &Ctx<'js>, h: &Host, v: u64, ty: u8) -> Result<Value<'js>> {
    if ty == V128 {
        // Per WebAssembly JS API, v128 cannot be converted to a JavaScript value.
        return Err(fail(cx, h, "TypeError", "type incompatibility when transforming from/to JS"));
    }
    Ok(match ty {
        I32 => Value::new_int(cx.clone(), v as i32),
        F32 => Value::new_number(cx.clone(), f32::from_bits(v as u32) as f64),
        F64 => Value::new_number(cx.clone(), f64::from_bits(v)),
        I64 => rquickjs::BigInt::from_i64(cx.clone(), v as i64)?.into_value(),
        _ if v == 0 => Value::new_null(cx.clone()),
        FUNCREF => call(cx, h, "wasmFn", (v as u32 - 1,)).ok_or(Error::Unknown)?,
        _ => h.wasm.refs.borrow().0[v as usize - 1].clone().ok_or(Error::Unknown)?.restore(cx)?,
    })
}
fn from_js<'js>(cx: &Ctx<'js>, h: &Host, v: Value<'js>, ty: u8) -> Result<u64> {
    if ty == V128 {
        return Err(fail(cx, h, "TypeError", "type incompatibility when transforming from/to JS"));
    }
    Ok(match ty {
        I32 => match v.as_int() {
            Some(i) => i as u32 as u64,
            None => Coerced::<i32>::from_js(cx, v)?.0 as u32 as u64,
        },
        F32 => (Coerced::<f64>::from_js(cx, v)?.0 as f32).to_bits() as u64,
        F64 => Coerced::<f64>::from_js(cx, v)?.0.to_bits(),
        I64 => {
            let mut r = 0i64;
            // SAFETY: a value of this context; what goes wrong is left as its exception.
            if unsafe { rquickjs::qjs::JS_ToBigInt64(cx.as_raw().as_ptr(), &mut r, v.as_raw()) } != 0 {
                return Err(Error::Exception);
            }
            r as u64
        }
        FUNCREF if v.is_null() => 0,
        FUNCREF => match call::<_, i32>(cx, h, "wasmFnId", (v,)) {
            // Script says which function it is: it has to be one that is there.
            Some(i) if i >= 0 && h.wasm.store.func(i as u32).is_some() => i as u64 + 1,
            _ => return Err(fail(cx, h, "TypeError", "function-typed object expected")),
        },
        _ if v.is_null() => 0,
        _ => h.wasm.keep(cx, v),
    })
}

pub fn module(h: &Host, b: Vec<u8>) -> std::result::Result<u32, String> {
    let m = Module::new(b)?;
    let mut l = h.wasm.store.modules.borrow_mut();
    l.push(Rc::new(m));
    Ok(l.len() as u32 - 1)
}

const KINDS: [&str; 4] = ["function", "table", "memory", "global"];

/// What a module imports and exports, as JSON.
pub fn parts(h: &Host, m: u32) -> String {
    let m = h.wasm.store.modules.borrow()[m as usize].clone();
    let imports: Vec<Json> = m.imports.iter().map(|i| {
        let (k, ty, mutable) = match &i.kind {
            Kind::Func(_) => (0, 0, false),
            Kind::Table(_) => (1, 0, false),
            Kind::Memory(_) => (2, 0, false),
            Kind::Global(g) => (3, g.ty, g.mutable),
        };
        obj! {"module": i.module.clone(), "name": i.name.clone(), "kind": KINDS[k], "ty": ty as f64, "mutable": mutable}
    }).collect();
    let exports: Vec<Json> = m.exports.iter().map(|e| obj! {"name": e.name.clone(), "kind": KINDS[e.kind as usize]}).collect();
    obj! {"imports": imports, "exports": exports, "start": m.start.is_some()}.to_string()
}
/// What a module was made of, for a copy of it in another thread.
pub fn code(h: &Host, m: u32) -> Vec<u8> {
    h.wasm.store.modules.borrow()[m as usize].bytes.clone()
}
pub fn customs(h: &Host, m: u32, name: &str) -> Vec<Vec<u8>> {
    let m = h.wasm.store.modules.borrow()[m as usize].clone();
    m.customs.iter().filter(|c| c.0 == name).map(|c| m.bytes[c.1.clone()].to_vec()).collect()
}

/// A script's function as import number `i` of a module.
pub fn host<'js>(cx: &Ctx<'js>, h: &Host, m: u32, i: u32, f: Function<'js>) -> u32 {
    let w = &h.wasm;
    let m = w.store.modules.borrow()[m as usize].clone();
    // The number is from script, so there may be no such import.
    let Some(&Kind::Func(t)) = m.imports.get(i as usize).map(|i| &i.kind) else { return 0 };
    let id = w.store.host(&m.types[t as usize]);
    w.hosts.borrow_mut().insert(id, Persistent::save(cx, f));
    id
}

/// Makes an instance: its number, or why the imports do not fit.
pub fn link<'js>(cx: &Ctx<'js>, h: &Host, m: u32, imports: Vec<u32>) -> Result<Value<'js>> {
    let s = &h.wasm.store;
    let m = s.modules.borrow()[m as usize].clone();
    // The list is made by script from what the page gives it. There has to be a number for every
    // import, or what comes after the imports would get their numbers, and each has to be the
    // number of something. Whether a function is one and of the right type, `Store::link` says.
    let l: Option<Vec<Extern>> = if imports.len() != m.imports.len() {
        None
    } else {
        imports.into_iter().zip(&m.imports).map(|(id, i)| Some(match i.kind {
            Kind::Func(_) => Extern::Func(id),
            Kind::Table(_) => Extern::Table(s.tables.borrow().get(id as usize)?.clone()),
            Kind::Memory(_) => Extern::Memory(s.mems.borrow().get(id as usize)?.clone()),
            Kind::Global(_) => Extern::Global(s.globals.borrow().get(id as usize)?.clone()),
        })).collect()
    };
    let Some(l) = l else { return String::from("the imports are not those of the module").into_js(cx) };
    match s.link(&m, l) {
        Ok(id) => id.into_js(cx),
        Err(Ok(why)) => why.into_js(cx),
        Err(Err(t)) => Err(trap(cx, h, t)),
    }
}
/// The numbers of what an instance exports, in the order of its module's list.
pub fn exports(h: &Host, i: u32) -> Vec<u32> {
    let s = &h.wasm.store;
    let i = s.insts.borrow()[i as usize].clone();
    i.module.exports.iter().map(|e| match s.export(&i, e) {
        Extern::Func(f) => f,
        Extern::Table(t) => t.id,
        Extern::Memory(m) => m.id,
        Extern::Global(g) => g.id,
    }).collect()
}
pub fn start(cx: &Ctx, h: &Host, i: u32) -> Result<()> {
    let i = h.wasm.store.insts.borrow()[i as usize].clone();
    let Some(f) = i.module.start else { return Ok(()) };
    run(cx, h, i.funcs[f as usize], vec![]).map(|_| ())
}
fn run(cx: &Ctx, h: &Host, f: u32, mut v: Vec<u64>) -> Result<Vec<u64>> {
    let w = &h.wasm;
    w.depth.set(w.depth.get() + 1);
    let r = w.store.call(&mut Run(cx, h), f, &mut v);
    w.depth.set(w.depth.get() - 1);
    r.map(|_| v).map_err(|t| trap(cx, h, t))
}
pub fn call_func<'js>(cx: &Ctx<'js>, h: &Host, f: u32, a: Vec<Value<'js>>) -> Result<Value<'js>> {
    let t = h.wasm.store.type_of(f);
    let mut a = a.into_iter();
    let mut v = Vec::with_capacity(t.params.len());
    for t in &t.params {
        v.push(from_js(cx, h, a.next().unwrap_or(Value::new_undefined(cx.clone())), *t)?);
    }
    let v = run(cx, h, f, v)?;
    let r = match &t.results[..] {
        [] => Value::new_undefined(cx.clone()),
        [t] => to_js(cx, h, v[0], *t)?,
        l => l.iter().zip(v).map(|(t, v)| to_js(cx, h, v, *t)).collect::<Result<Vec<_>>>()?.into_js(cx)?,
    };
    h.wasm.sweep();
    Ok(r)
}
/// The number of a function in its module, and how many parameters it has.
pub fn about(h: &Host, f: u32) -> Vec<u32> {
    let s = &h.wasm.store;
    let n = match s.func(f) {
        Some((wasm::Func::Own { inst, at }, _)) => at + s.insts.borrow()[inst as usize].module.imported,
        _ => f,
    };
    vec![n, s.type_of(f).params.len() as u32]
}

fn limits(min: f64, max: f64) -> Limits {
    Limits { min: min as u32, max: (max >= 0.).then_some(max as u32) }
}
pub fn memory(h: &Host, min: f64, max: f64) -> i32 {
    h.wasm.store.memory(limits(min, max)).map_or(-1, |m| m.id as i32)
}
pub fn buffer<'js>(cx: &Ctx<'js>, h: &Host, m: u32) -> Result<ArrayBuffer<'js>> {
    let w = &h.wasm;
    if let Some(b) = w.buffers.borrow().get(&m) {
        return b.clone().restore(cx);
    }
    let x = w.store.mems.borrow()[m as usize].clone();
    let block = x.block.borrow().clone();
    let b = ArrayBuffer::from_source(cx.clone(), Shown(block, x.len()))?;
    w.buffers.borrow_mut().insert(m, Persistent::save(cx, b.clone()));
    Ok(b)
}
pub fn grow(cx: &Ctx, h: &Host, m: u32, by: f64) -> i32 {
    let m = h.wasm.store.mems.borrow()[m as usize].clone();
    let old = m.grow(by as u32);
    if old.is_some() {
        h.wasm.let_go(cx, m.id);
    }
    old.map_or(-1, |n| n as i32)
}

pub fn table<'js>(cx: &Ctx<'js>, h: &Host, ty: u32, min: f64, max: f64, v: Value<'js>) -> Result<i32> {
    let v = from_js(cx, h, v, ty as u8)?;
    Ok(h.wasm.store.table(TableType { ty: ty as u8, limits: limits(min, max) }, v).map_or(-1, |t| t.id as i32))
}
pub fn table_len(h: &Host, t: u32) -> u32 {
    h.wasm.store.tables.borrow()[t as usize].items.borrow().len() as u32
}
pub fn table_get<'js>(cx: &Ctx<'js>, h: &Host, t: u32, i: u32) -> Result<Value<'js>> {
    let t = h.wasm.store.tables.borrow()[t as usize].clone();
    let v = t.items.borrow().get(i as usize).copied();
    to_js(cx, h, v.ok_or_else(|| fail(cx, h, "RangeError", "invalid address in table"))?, t.ty)
}
pub fn table_set<'js>(cx: &Ctx<'js>, h: &Host, t: u32, i: u32, v: Value<'js>) -> Result<()> {
    let t = h.wasm.store.tables.borrow()[t as usize].clone();
    let v = from_js(cx, h, v, t.ty)?;
    *t.items.borrow_mut().get_mut(i as usize).ok_or_else(|| fail(cx, h, "RangeError", "invalid address in table"))? = v;
    Ok(())
}
pub fn table_grow<'js>(cx: &Ctx<'js>, h: &Host, t: u32, by: f64, v: Value<'js>) -> Result<i32> {
    let t = h.wasm.store.tables.borrow()[t as usize].clone();
    let v = from_js(cx, h, v, t.ty)?;
    Ok(t.grow(by as u32, v).map_or(-1, |n| n as i32))
}

pub fn global<'js>(cx: &Ctx<'js>, h: &Host, ty: u32, mutable: bool, v: Value<'js>) -> Result<u32> {
    let v = from_js(cx, h, v, ty as u8)?;
    Ok(h.wasm.store.global(GlobalType { ty: ty as u8, mutable }, v).id)
}
pub fn global_get<'js>(cx: &Ctx<'js>, h: &Host, g: u32) -> Result<Value<'js>> {
    let g = h.wasm.store.globals.borrow()[g as usize].clone();
    if g.ty.ty == V128 {
        return Err(fail(cx, h, "TypeError", "Can't get the value of a v128 WebAssembly.Global"));
    }
    to_js(cx, h, g.v.get(), g.ty.ty)
}
/// Returns whether it can be changed.
pub fn global_set<'js>(cx: &Ctx<'js>, h: &Host, g: u32, v: Value<'js>) -> Result<bool> {
    let g = h.wasm.store.globals.borrow()[g as usize].clone();
    if g.ty.ty == V128 {
        return Err(fail(cx, h, "TypeError", "Can't set the value of a v128 WebAssembly.Global"));
    }
    if g.ty.mutable {
        g.v.set(from_js(cx, h, v, g.ty.ty)?);
    }
    Ok(g.ty.mutable)
}
