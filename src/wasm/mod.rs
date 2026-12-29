//! WebAssembly: reads modules, checks them, and runs them.
//!
//! A module's functions are checked when it is read, and translated when they are called for the
//! first time (`compile.rs`), into operations for an interpreter (`run.rs`) and from those into
//! machine code where there is some for the computer (`jit.rs`). Everything a page makes lives in its `Store` until the page is gone.
//! Supported is the standard as of version 2 together with WebAssembly SIMD.

mod compile;
#[cfg(all(target_arch = "x86_64", any(target_os = "linux", windows)))]
mod jit;
#[cfg(not(all(target_arch = "x86_64", any(target_os = "linux", windows))))]
mod jit {
    //! Other computers use the interpreter.
    pub struct Native;
    impl Native {
        pub fn new(_: usize) -> Option<Native> {
            None
        }
        pub fn run(&self, _: &super::Store, _: &mut dyn super::Env, _: &super::Instance, _: usize, _: *mut u64, _: *mut u64) -> Result<(), super::Trap> {
            unreachable!()
        }
    }
}
mod module;
mod ops;
mod run;
mod simd;
#[cfg(test)]
mod simd_tests;
pub use module::{Export, FuncType, GlobalType, Kind, Limits, Module, TableType};
pub use run::{Env, Trap};

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

pub const I32: u8 = 0x7f;
pub const I64: u8 = 0x7e;
pub const F32: u8 = 0x7d;
pub const F64: u8 = 0x7c;
pub const V128: u8 = 0x7b;
pub const FUNCREF: u8 = 0x70;
pub const EXTERNREF: u8 = 0x6f;

pub const PAGE: usize = 65536;
/// The most memory and table entries this program gives out.
const MAX_PAGES: u32 = 32768;
const MAX_TABLE: u32 = 10_000_000;

/// The bytes of a memory. Scripts keep it alive through the `ArrayBuffer` that shows it.
pub struct Block {
    pub ptr: *mut u8,
    cap: usize,
}
impl Block {
    fn new(cap: usize) -> Option<Rc<Block>> {
        if cap == 0 {
            return Some(Rc::new(Block { ptr: 16 as *mut u8, cap }));
        }
        // SAFETY: the size is not zero.
        let ptr = unsafe { std::alloc::alloc_zeroed(Self::layout(cap)) };
        (!ptr.is_null()).then(|| Rc::new(Block { ptr, cap }))
    }
    fn layout(cap: usize) -> std::alloc::Layout {
        std::alloc::Layout::from_size_align(cap, 16).expect("a sane size")
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        if self.cap > 0 {
            // SAFETY: allocated in `new` with this layout.
            unsafe { std::alloc::dealloc(self.ptr, Self::layout(self.cap)) }
        }
    }
}

pub struct Memory {
    pub id: u32,
    pub block: RefCell<Rc<Block>>,
    pages: Cell<u32>,
    max: Option<u32>,
}
impl Memory {
    pub fn len(&self) -> usize {
        self.pages.get() as usize * PAGE
    }
    /// Makes it larger and returns the size before. Whoever shows the old bytes has to let go.
    pub fn grow(&self, by: u32) -> Option<u32> {
        let old = self.pages.get();
        let new = old.checked_add(by).filter(|n| *n <= self.max.unwrap_or(MAX_PAGES).min(MAX_PAGES))?;
        let (from, to) = (old as usize * PAGE, new as usize * PAGE);
        let mut b = self.block.borrow_mut();
        if to > b.cap {
            // Memory that is never touched costs nothing, so there may be room for more.
            let roomy = (from * 2).min(self.max.unwrap_or(MAX_PAGES).min(MAX_PAGES) as usize * PAGE);
            let n = Block::new(to.max(roomy)).or_else(|| Block::new(to))?;
            // SAFETY: both have at least `from` bytes and do not overlap.
            unsafe { std::ptr::copy_nonoverlapping(b.ptr, n.ptr, from) };
            *b = n;
        }
        self.pages.set(new);
        Some(old)
    }
}

pub struct Table {
    pub id: u32,
    pub ty: u8,
    pub max: Option<u32>,
    /// 0 is null, and otherwise one more than the number of a function or a script's value.
    pub items: RefCell<Vec<u64>>,
}
impl Table {
    pub fn grow(&self, by: u32, v: u64) -> Option<u32> {
        let mut t = self.items.borrow_mut();
        let old = t.len() as u32;
        let new = old.checked_add(by).filter(|n| *n <= self.max.unwrap_or(MAX_TABLE).min(MAX_TABLE))?;
        t.resize(new as usize, v);
        Some(old)
    }
}

pub struct Global {
    pub id: u32,
    pub ty: GlobalType,
    pub v: Cell<u64>,
    /// Upper half of a `v128` global.
    pub v2: Cell<u64>,
}

/// A function of an instance, or one that belongs to scripts.
#[derive(Clone)]
pub enum Func {
    Own { inst: u32, at: u32 },
    Host,
}

pub struct Instance {
    pub module: Rc<Module>,
    /// Numbers in the store: of functions, and what the types of the module are there.
    pub funcs: Vec<u32>,
    types: Vec<u32>,
    pub mems: Vec<Rc<Memory>>,
    pub tables: Vec<Rc<Table>>,
    pub globals: Vec<Rc<Global>>,
    elems: RefCell<Vec<Vec<u64>>>,
    dropped: RefCell<Vec<bool>>,
    native: OnceCell<Option<jit::Native>>,
    /// Tests can force interpretation for this instance.
    pub force_interp: Cell<bool>,
}

#[derive(Clone)]
pub enum Extern {
    Func(u32),
    Table(Rc<Table>),
    Memory(Rc<Memory>),
    Global(Rc<Global>),
}

#[derive(Default)]
pub struct Store {
    pub modules: RefCell<Vec<Rc<Module>>>,
    /// Functions with the number of their type.
    funcs: RefCell<Vec<(Func, u32)>>,
    types: RefCell<Vec<Rc<FuncType>>>,
    pub insts: RefCell<Vec<Rc<Instance>>>,
    pub mems: RefCell<Vec<Rc<Memory>>>,
    pub tables: RefCell<Vec<Rc<Table>>>,
    pub globals: RefCell<Vec<Rc<Global>>>,
    stack: run::Stack,
}

impl Store {
    fn type_id(&self, t: &Rc<FuncType>) -> u32 {
        let mut l = self.types.borrow_mut();
        l.iter().position(|x| x == t).unwrap_or_else(|| {
            l.push(t.clone());
            l.len() - 1
        }) as u32
    }
    fn add_func(&self, f: Func, t: &Rc<FuncType>) -> u32 {
        let t = self.type_id(t);
        self.funcs.borrow_mut().push((f, t));
        self.funcs.borrow().len() as u32 - 1
    }
    pub fn host(&self, t: &Rc<FuncType>) -> u32 {
        self.add_func(Func::Host, t)
    }
    pub fn type_of(&self, f: u32) -> Rc<FuncType> {
        self.types.borrow()[self.funcs.borrow()[f as usize].1 as usize].clone()
    }
    pub fn func(&self, f: u32) -> Option<(Func, u32)> {
        self.funcs.borrow().get(f as usize).cloned()
    }
    pub fn memory(&self, l: Limits) -> Option<Rc<Memory>> {
        if l.min > MAX_PAGES {
            return None;
        }
        let mut v = self.mems.borrow_mut();
        let m = Rc::new(Memory { id: v.len() as u32, block: RefCell::new(Block::new(l.min as usize * PAGE)?), pages: Cell::new(l.min), max: l.max });
        v.push(m.clone());
        Some(m)
    }
    pub fn table(&self, t: TableType, v: u64) -> Option<Rc<Table>> {
        if t.limits.min > MAX_TABLE {
            return None;
        }
        let mut l = self.tables.borrow_mut();
        let t = Rc::new(Table { id: l.len() as u32, ty: t.ty, max: t.limits.max, items: RefCell::new(vec![v; t.limits.min as usize]) });
        l.push(t.clone());
        Some(t)
    }
    pub fn global(&self, ty: GlobalType, v: u64) -> Rc<Global> {
        let mut l = self.globals.borrow_mut();
        let g = Rc::new(Global { id: l.len() as u32, ty, v: Cell::new(v), v2: Cell::new(0) });
        l.push(g.clone());
        g
    }

    /// Puts a module together with its imports. `Err(Ok(…))` is a mismatch, `Err(Err(…))` a trap.
    pub fn link(&self, m: &Rc<Module>, imports: Vec<Extern>) -> Result<u32, Result<String, Trap>> {
        // One for each import. With fewer, what comes after them would get their numbers: calls
        // of an import would reach a function of another type.
        if imports.len() != m.imports.len() {
            return Err(Ok(format!("the module has {} imports, but {} were given", m.imports.len(), imports.len())));
        }
        let bad = |i: usize, why: &str| Err(Ok(format!("Import #{i} \"{}\" \"{}\": {why}", m.imports[i].module, m.imports[i].name)));
        let fits = |have: (u32, Option<u32>), want: &Limits| have.0 >= want.min && want.max.is_none_or(|w| have.1.is_some_and(|h| h <= w));
        let (mut funcs, mut mems, mut tables, mut globals) = (vec![], vec![], vec![], vec![]);
        for (i, (x, want)) in imports.into_iter().zip(&m.imports).enumerate() {
            match (x, &want.kind) {
                (Extern::Func(f), Kind::Func(t)) => {
                    if self.func(f).is_none() || self.type_of(f) != m.types[*t as usize] {
                        return bad(i, "imported function does not match the expected type");
                    }
                    funcs.push(f);
                }
                (Extern::Memory(x), Kind::Memory(l)) => {
                    if !fits((x.pages.get(), x.max), l) {
                        return bad(i, "memory import has a size that does not fit");
                    }
                    mems.push(x);
                }
                (Extern::Table(x), Kind::Table(t)) => {
                    if x.ty != t.ty || !fits((x.items.borrow().len() as u32, x.max), &t.limits) {
                        return bad(i, "table import has a type or a size that does not fit");
                    }
                    tables.push(x);
                }
                (Extern::Global(x), Kind::Global(t)) => {
                    if x.ty != *t {
                        return bad(i, "imported global does not match the expected type or mutability");
                    }
                    globals.push(x);
                }
                _ => return bad(i, "is of another kind"),
            }
        }
        let id = self.insts.borrow().len() as u32;
        for at in 0..m.bodies.len() as u32 {
            funcs.push(self.add_func(Func::Own { inst: id, at }, &m.types[m.funcs[m.imported as usize + at as usize] as usize]));
        }
        const FULL: &str = "out of memory";
        for t in &m.tables[tables.len()..] {
            tables.push(self.table(t.0, 0).ok_or(Err(Trap::Range(FULL)))?);
        }
        for l in &m.mems[mems.len()..] {
            mems.push(self.memory(*l).ok_or(Err(Trap::Range(FULL)))?);
        }
        for (i, g) in m.globals.iter().enumerate().skip(globals.len()) {
            let v = m.constant(m.inits[i - (m.globals.len() - m.inits.len())], &globals, &funcs);
            let gl = self.global(*g, v as u64);
            gl.v2.set((v >> 64) as u64);
            globals.push(gl);
        }
        for (t, d) in tables.iter().rev().zip(m.tables.iter().rev()) {
            if let Some(at) = d.1 {
                let v = m.constant(at, &globals, &funcs) as u64;
                t.items.borrow_mut().fill(v);
            }
        }
        let elems = m.elems.iter().map(|e| e.items.iter().map(|x| m.constant(*x, &globals, &funcs) as u64).collect()).collect();
        let types = m.types.iter().map(|t| self.type_id(t)).collect();
        let inst = Rc::new(Instance { module: m.clone(), funcs, types, mems, tables, globals, elems: RefCell::new(elems), dropped: RefCell::new(vec![false; m.datas.len()]), native: OnceCell::new(), force_interp: Cell::new(false) });
        self.insts.borrow_mut().push(inst.clone());
        // What is written before a segment does not fit stays written.
        for (i, e) in m.elems.iter().enumerate() {
            if let Some((t, at)) = e.active {
                let at = m.constant(at, &inst.globals, &inst.funcs) as u32;
                let n = inst.elems.borrow()[i].len() as u32;
                inst.table_init(t as usize, i, at, 0, n).map_err(Err)?;
            }
            if e.active.is_some() || e.declared {
                inst.elems.borrow_mut()[i] = vec![];
            }
        }
        for (i, d) in m.datas.iter().enumerate() {
            if let Some(at) = d.active {
                let at = m.constant(at, &inst.globals, &inst.funcs) as u32;
                inst.memory_init(i, at, 0, d.bytes.len() as u32).map_err(Err)?;
                inst.dropped.borrow_mut()[i] = true;
            }
        }
        Ok(id)
    }

    /// What an export stands for.
    pub fn export(&self, inst: &Instance, e: &Export) -> Extern {
        let i = e.at as usize;
        match e.kind {
            0 => Extern::Func(inst.funcs[i]),
            1 => Extern::Table(inst.tables[i].clone()),
            2 => Extern::Memory(inst.mems[i].clone()),
            _ => Extern::Global(inst.globals[i].clone()),
        }
    }
}

impl Instance {
    /// Its machine code, unless the computer or `GRAVITON_LOG=interpret` says otherwise.
    fn native(&self) -> Option<&jit::Native> {
        if self.force_interp.get() { return None; }
        self.native.get_or_init(|| if crate::util::logs("interpret") { None } else { jit::Native::new(self.module.bodies.len()) }).as_ref()
    }
    fn table_init(&self, t: usize, e: usize, to: u32, from: u32, n: u32) -> Result<(), Trap> {
        let l = self.elems.borrow();
        let mut t = self.tables[t].items.borrow_mut();
        let from = l[e].get(from as usize..from as usize + n as usize).ok_or(run::TABLE)?;
        t.get_mut(to as usize..to as usize + n as usize).ok_or(run::TABLE)?.copy_from_slice(from);
        Ok(())
    }
    fn memory_init(&self, d: usize, to: u32, from: u32, n: u32) -> Result<(), Trap> {
        let b = if self.dropped.borrow()[d] { &[][..] } else { &self.module.bytes[self.module.datas[d].bytes.clone()] };
        let from = b.get(from as usize..from as usize + n as usize).ok_or(run::BOUNDS)?;
        let m = &self.mems[0];
        // In 64 bits, so that the sum cannot wrap around where addresses have 32.
        if to as u64 + from.len() as u64 > m.len() as u64 {
            return Err(run::BOUNDS);
        }
        // SAFETY: just checked; the bytes of a module are not in a memory.
        unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), m.block.borrow().ptr.add(to as usize), from.len()) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Alone;
    impl Env for Alone {
        fn host(&mut self, _: u32, _: &FuncType, _: &mut [u64]) -> Result<(), Trap> {
            Ok(())
        }
        fn grew(&mut self, _: &Memory) {}
        fn stopped(&mut self) -> bool {
            false
        }
    }

    /// Two instances that call each other through a table without end must not use up the stack of the thread.
    #[test]
    fn endless_calls_between_instances() {
        // (import "" "" (table 2 funcref)) (func (param i32) (result i32) (call_indirect (local.get 0) (i32.const OTHER)))
        let module = |other: u8| {
            let mut b = b"\0asm\x01\0\0\0\x01\x06\x01\x60\x01\x7f\x01\x7f\x02\x07\x01\0\0\x01\x70\0\x02\x03\x02\x01\0\x07\x05\x01\x01f\0\0\x0a\x0b\x01\x09\0\x20\0\x41".to_vec();
            b.extend([other, 0x11, 0, 0, 0x0b]);
            Rc::new(Module::new(b).ok().unwrap())
        };
        std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
            let s = Store::default();
            let t = s.table(TableType { ty: 0x70, limits: Limits { min: 2, max: None } }, 0).unwrap();
            for i in 0..2 {
                let id = s.link(&module(1 - i), vec![Extern::Table(t.clone())]).ok().unwrap();
                let inst = s.insts.borrow()[id as usize].clone();
                t.items.borrow_mut()[i as usize] = inst.funcs[0] as u64 + 1;
            }
            for _ in 0..2 {
                assert!(matches!(s.call(&mut Alone, 0, &mut vec![5]), Err(Trap::Range(_))));
            }
        }).unwrap().join().unwrap();
    }

    /// An instance needs something for each import of its module, and of the type that the module
    /// says: with fewer, what comes after the imports would get their numbers.
    #[test]
    fn link_wants_every_import() {
        // (import "" "" (func (result i64))) (func (result i32) (i32.const 1))
        let b = b"\0asm\x01\0\0\0\x01\x09\x02\x60\0\x01\x7e\x60\0\x01\x7f\x02\x05\x01\0\0\0\0\x03\x02\x01\x01\x0a\x06\x01\x04\0\x41\x01\x0b".to_vec();
        let m = Rc::new(Module::new(b).ok().unwrap());
        let s = Store::default();
        assert!(matches!(s.link(&m, vec![]), Err(Ok(_))));
        // A function of another type, and the number of none.
        let other = s.host(&m.types[1]);
        assert!(matches!(s.link(&m, vec![Extern::Func(other)]), Err(Ok(_))));
        assert!(matches!(s.link(&m, vec![Extern::Func(1000)]), Err(Ok(_))));
        let right = s.host(&m.types[0]);
        assert!(matches!(s.link(&m, vec![Extern::Func(right), Extern::Func(right)]), Err(Ok(_))));
        let id = s.link(&m, vec![Extern::Func(right)]).ok().unwrap();
        assert_eq!(s.insts.borrow()[id as usize].funcs[0], right);
    }

    /// An operation has 16 bits for the number of its table. A number that does not fit must not
    /// become that of another table, which may hold references of the other type.
    #[test]
    fn table_number_does_not_wrap() {
        // (table 0 externref), 65536 times (table 0 funcref), and
        // (func (result funcref) (table.get TABLE (i32.const 0)))
        let module = |table: &[u8]| {
            let mut b = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x70\x03\x02\x01\0\x04\x86\x80\x0c\x81\x80\x04\x6f\0\0".to_vec();
            for _ in 0..65536 {
                b.extend([0x70u8, 0, 0]);
            }
            b.extend([0x0a, 7 + table.len() as u8, 1, 5 + table.len() as u8, 0, 0x41, 0, 0x25]);
            b.extend(table);
            b.push(0x0b);
            Module::new(b)
        };
        assert!(module(&[1u8][..]).is_ok());
        // Number 65536, which is table 0 in 16 bits.
        assert!(module(&[0x80u8, 0x80, 4][..]).is_err());
    }
}
