//! The interpreter.
use super::compile::{Code, Op, K};
use super::ops::ops;
use super::*;

/// Why code stopped: a `RuntimeError`, a `RangeError`, an exception that a script has thrown, or
/// because the page is going away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trap {
    Error(&'static str),
    Range(&'static str),
    Thrown,
    Stop,
}
pub const BOUNDS: Trap = Trap::Error("memory access out of bounds");
pub const TABLE: Trap = Trap::Error("table index is out of bounds");
pub const DIV: Trap = Trap::Error("divide by zero");
pub const OVER: Trap = Trap::Error("divide result unrepresentable");
const FLOAT: Trap = Trap::Error("float unrepresentable in integer range");
pub const UNREACHABLE: Trap = Trap::Error("unreachable");
const SIGNATURE: Trap = Trap::Error("null function or function signature mismatch");
pub const DEEP: Trap = Trap::Range("Maximum call stack size exceeded");

/// What the interpreter needs from the page.
pub trait Env {
    /// Calls a function of the page. `v` has the arguments and takes the results.
    fn host(&mut self, f: u32, t: &FuncType, v: &mut [u64]) -> Result<(), Trap>;
    /// The bytes of a memory are somewhere else now.
    fn grew(&mut self, m: &Memory);
    /// Whether it should not go on. Asked now and then.
    fn stopped(&mut self) -> bool;
}

/// Values are kept as 64 bits, whatever their type.
trait Slot {
    fn get(v: u64) -> Self;
    fn put(self) -> u64;
}
macro_rules! slots { ($($t:ty, $v:ident => $get:expr, $put:expr;)*) => { $(impl Slot for $t {
    #[inline(always)]
    fn get($v: u64) -> $t { $get }
    #[inline(always)]
    fn put(self) -> u64 { let $v = self; $put }
})* } }
slots! {
    u32, v => v as u32, v as u64;
    i32, v => v as i32, v as u32 as u64;
    u64, v => v, v;
    i64, v => v as i64, v as u64;
    f32, v => f32::from_bits(v as u32), v.to_bits() as u64;
    f64, v => f64::from_bits(v), v.to_bits();
    bool, v => v != 0, v as u64;
}

/// Where the frames of running functions are. It does not move, so frames can be pointed at.
#[derive(Default)]
pub struct Stack {
    v: std::cell::OnceCell<Box<[Cell<u64>]>>,
    top: Cell<usize>,
    /// How far down the stack of the thread may go, noted by the first of nested calls, or 0.
    pub low: Cell<usize>,
}
const SLOTS: usize = 1 << 20;
const DEPTH: usize = 40_000;
impl Stack {
    fn base(&self) -> *mut u64 {
        // The system hands out zeros page by page, so what is not used costs nothing.
        self.v.get_or_init(|| vec![0u64; SLOTS].into_iter().map(Cell::new).collect()).as_ptr() as *mut u64
    }
}

struct Frame {
    code: *const Code,
    ip: *const Op,
    fp: *mut u64,
    inst: *const Instance,
}

impl Store {
    /// Calls a function. `v` has the arguments and gets the results.
    pub fn call(&self, env: &mut dyn Env, f: u32, v: &mut Vec<u64>) -> Result<(), Trap> {
        let t = self.type_of(f);
        let param_words = t.params.iter().map(|t| if *t == V128 { 2 } else { 1 }).sum::<usize>();
        let result_words = t.results.iter().map(|t| if *t == V128 { 2 } else { 1 }).sum::<usize>();
        match self.func(f).ok_or(SIGNATURE)?.0 {
            Func::Host => {
                v.resize(param_words.max(result_words), 0);
                env.host(f, &t, v)?;
            }
            Func::Own { inst, at } => {
                let top = self.stack.top.get();
                if top + param_words.max(result_words) >= SLOTS {
                    return Err(DEEP);
                }
                let inst = self.insts.borrow()[inst as usize].clone();
                // SAFETY: there is room, as just checked.
                let fp = unsafe { self.stack.base().add(top) };
                unsafe { std::ptr::copy_nonoverlapping(v.as_ptr(), fp, param_words.min(v.len())) };
                let r = self.start(env, &inst, at as usize, fp);
                self.stack.top.set(top);
                r?;
                v.resize(result_words, 0);
                unsafe { std::ptr::copy_nonoverlapping(fp, v.as_mut_ptr(), result_words) };
            }
        }
        v.truncate(result_words);
        Ok(())
    }
    fn start(&self, env: &mut dyn Env, inst: &Instance, at: usize, fp: *mut u64) -> Result<(), Trap> {
        match inst.native() {
            // SAFETY: one past the last slot.
            Some(n) => n.run(self, env, inst, at, fp, unsafe { self.stack.base().add(SLOTS) }),
            None => self.run(env, inst, at, fp),
        }
    }
    /// The function that `call_indirect` means.
    pub fn pick(&self, i: &Instance, o: &Op, at: u32) -> Result<u32, Trap> {
        let f = *i.tables[o.c as usize].items.borrow().get(at as usize).ok_or(TABLE)?;
        if f == 0 || self.funcs.borrow()[f as usize - 1].1 != i.types[o.x as usize] {
            return Err(SIGNATURE);
        }
        Ok(f as u32 - 1)
    }
    /// Calls a function of the page or of another instance. `args` has room for the results, and
    /// from `free` on the slots are not used.
    pub fn call_out(&self, env: &mut dyn Env, f: u32, args: *mut u64, free: *mut u64) -> Result<(), Trap> {
        let (what, t) = self.func(f).ok_or(SIGNATURE)?;
        if let Func::Own { inst, at } = what {
            let inst = self.insts.borrow()[inst as usize].clone();
            return self.start(env, &inst, at as usize, args);
        }
        let t = self.types.borrow()[t as usize].clone();
        self.stack.top.set((free as usize - self.stack.base() as usize) / 8);
        // SAFETY: the translator has reserved these slots.
        let v = unsafe { std::slice::from_raw_parts_mut(args, t.params.len().max(t.results.len())) };
        env.host(f, &t, v)
    }
}

// `$S` is a dollar sign, for the macros inside.
macro_rules! run { ($S:tt
    int { $($i:ident $ic:ident $_a1:literal $_a2:ident $it:ident ($ia:ident, $ib:ident) $ie:expr;)* }
    cmp { $($c:ident $cc:ident $cb:ident $cbc:ident $_b1:literal $ct:ident $co:tt $_b2:ident;)* }
    cmp64 { $($d:ident $dc:ident $_c1:literal $dt:ident $do:tt $_c2:ident $_c3:ident;)* }
    flt { $($f:ident $_d1:literal $_d2:ident $ft:ident ($fa:ident, $fb:ident) $fe:expr;)* }
    fcmp { $($g:ident $_e1:literal $_e2:ident $gt:ident $go:tt;)* }
    un { $($u:ident $_f1:literal $_f2:ident $_f3:ident $ut:ident ($ua:ident) $ue:expr;)* }
    same { $($_g1:literal $_g2:ident $_g3:ident;)* }
    div { $($v:ident $_h1:literal $_h2:ident $vt:ident ($va:ident, $vb:ident) $ve:expr;)* }
    trunc { $($t:ident $_i1:literal $_i2:ident $_i3:ident $tt:ident ($ta:ident) $tc:expr, $te:expr;)* }
    load { $($l:ident $_j1:literal $_j2:ident $lm:ident $lt:ident;)* }
    store { $($s:ident $_k1:literal $_k2:ident $sm:ident;)* }
    other { $($_o:ident)* }
    simd { $($_sd:ident)* }
) => {
    impl Store {
        /// Does one of the operations that are rare or only look at slots. They have to be in the frame.
        #[cold]
        pub fn step(&self, env: &mut dyn Env, inst: &Instance, code: &Code, o: &Op, fp: *mut u64) -> Result<(), Trap> {
            let Op { k, a, b, c, x } = *o;
            let (mem, len) = inst.mems.first().map_or((std::ptr::null_mut(), 0), |m| (m.block.borrow().ptr, m.len() as u64));
            if self.simd_step(inst, o, fp, code, mem, len)? {
                return Ok(());
            }
            // SAFETY: as in `run`.
            macro_rules! r { ($S t:ty, $S n:expr) => { <$S t as Slot>::get(unsafe { *fp.add($S n as usize) }) } }
            macro_rules! w { ($S n:expr, $S v:expr) => {{ let v = Slot::put($S v); unsafe { *fp.add($S n as usize) = v } }} }
            macro_rules! place { ($S addr:expr, $S off:expr, $S size:expr) => {{
                let a = $S addr as u64 + $S off;
                if a + $S size as u64 > len {
                    return Err(BOUNDS);
                }
                unsafe { mem.add(a as usize) }
            }} }
            match k {
                $(K::$f => { let ($fa, $fb) = (r!($ft, b), r!($ft, c)); w!(a, $fe) })*
                $(K::$u => { let $ua = r!($ut, b); w!(a, $ue) })*
                $(K::$t => { let $ta = r!($tt, b); if !($tc) { return Err(FLOAT) } w!(a, $te) })*
                $(K::$l => { let p = place!(r!(u32, b), x, size_of::<$lm>()); w!(a, $lm::from_le(unsafe { (p as *const $lm).read_unaligned() }) as $lt) })*
                $(K::$s => { let p = place!(r!(u32, b), x, size_of::<$sm>()); let v = (r!(u64, c) as $sm).to_le(); unsafe { (p as *mut $sm).write_unaligned(v) } })*
                K::MemoryGrow => {
                    let m = &inst.mems[0];
                    let old = m.grow(r!(u32, b));
                    if old.is_some() {
                        env.grew(m);
                            }
                    w!(a, old.map_or(-1, |n| n as i32))
                }
            K::MemoryCopy => {
                    let n = r!(u32, c);
                    let (to, from) = (place!(r!(u32, a), 0, n), place!(r!(u32, b), 0, n));
                    unsafe { std::ptr::copy(from, to, n as usize) }
                }
            K::MemoryFill => {
                    let n = r!(u32, c);
                    let to = place!(r!(u32, a), 0, n);
                    let v = r!(u32, b) as u8;
                    unsafe { std::ptr::write_bytes(to, v, n as usize) }
                }
            K::MemoryInit => inst.memory_init(x as usize, r!(u32, a), r!(u32, b), r!(u32, c))?,
            K::DataDrop => inst.dropped.borrow_mut()[x as usize] = true,
            K::TableGet => {
                    let v = *inst.tables[c as usize].items.borrow().get(r!(u32, b) as usize).ok_or(TABLE)?;
                    w!(a, v)
                }
            K::TableSet => *inst.tables[a as usize].items.borrow_mut().get_mut(r!(u32, b) as usize).ok_or(TABLE)? = r!(u64, c),
            K::TableSize => w!(a, inst.tables[x as usize].items.borrow().len() as u32),
            K::TableGrow => w!(a, inst.tables[x as usize].grow(r!(u32, c), r!(u64, b)).map_or(-1, |n| n as i32)),
            K::TableFill => {
                    let (at, n) = (r!(u32, a) as usize, r!(u32, c) as usize);
                    inst.tables[x as usize].items.borrow_mut().get_mut(at..at + n).ok_or(TABLE)?.fill(r!(u64, b))
                }
            K::TableCopy => {
                    let i = inst;
                    let (to, from, n) = (r!(u32, a) as usize, r!(u32, b) as usize, r!(u32, c) as usize);
                    let v = i.tables[(x as u32) as usize].items.borrow().get(from..from + n).ok_or(TABLE)?.to_vec();
                    i.tables[(x >> 32) as usize].items.borrow_mut().get_mut(to..to + n).ok_or(TABLE)?.copy_from_slice(&v)
                }
            K::TableInit => inst.table_init((x >> 32) as usize, (x as u32) as usize, r!(u32, a), r!(u32, b), r!(u32, c))?,
            K::ElemDrop => inst.elems.borrow_mut()[x as usize] = vec![],
            K::RefFunc => w!(a, inst.funcs[x as usize] as u64 + 1),
                _ => unreachable!("{k:?} is done where it is met"),
            }
            Ok(())
        }

        /// Runs a function whose arguments are at `fp`, where its results will be.
        ///
        /// What makes the pointers safe: the translator only names slots below `Code::frame`, for
        /// which there is a check on every call, and only targets inside the function. Functions
        /// and instances stay as long as the store. Every access to a memory is checked against
        /// its length, which is read again after anything that could have changed it.
        fn run(&self, env: &mut dyn Env, inst: &Instance, at: usize, fp: *mut u64) -> Result<(), Trap> {
            let end = unsafe { self.stack.base().add(SLOTS) };
            let mut frames: Vec<Frame> = Vec::new();
            let mut inst: *const Instance = inst;
            let mut code: *const Code = unsafe { &*inst }.module.code(at);
            let mut fp = fp;
            let (mut ip, mut mem, mut len): (*const Op, *mut u8, u64);
            let mut budget = 1u32 << 20;
            macro_rules! look { () => { match unsafe { &*inst }.mems.first() {
                Some(m) => (mem, len) = (m.block.borrow().ptr, m.len() as u64),
                None => (mem, len) = (std::ptr::null_mut(), 0),
            } } }
            macro_rules! begin { () => {{
                let c = unsafe { &*code };
                if (end as usize - fp as usize) / 8 <= c.frame as usize || frames.len() > DEPTH {
                    return Err(DEEP);
                }
                for i in c.params..c.locals {
                    unsafe { *fp.add(i as usize) = 0 };
                }
                ip = c.ops.as_ptr();
            }} }
            macro_rules! r { ($S t:ty, $S n:expr) => { <$S t as Slot>::get(unsafe { *fp.add($S n as usize) }) } }
            macro_rules! w { ($S n:expr, $S v:expr) => {{ let v = Slot::put($S v); unsafe { *fp.add($S n as usize) = v } }} }
            macro_rules! jump { ($S to:expr) => {{
                let to = unsafe { (*code).ops.as_ptr().add($S to as usize) };
                if to < ip {
                    budget -= 1;
                    if budget == 0 {
                        budget = 1 << 20;
                        if env.stopped() {
                            return Err(Trap::Stop);
                        }
                    }
                }
                ip = to;
            }} }
            // The place in memory of `size` bytes.
            macro_rules! place { ($S addr:expr, $S off:expr, $S size:expr) => {{
                let a = $S addr as u64 + $S off;
                if a + $S size as u64 > len {
                    return Err(BOUNDS);
                }
                unsafe { mem.add(a as usize) }
            }} }
            macro_rules! call { ($S f:expr, $S base:expr) => {{
                let f: (Option<(u32, u32)>, u32) = {
                    let l = self.funcs.borrow();
                    let (f, t) = &l[$S f as usize];
                    (if let Func::Own { inst, at } = f { Some((*inst, *at)) } else { None }, *t)
                };
                let args = unsafe { fp.add($S base as usize) };
                if let Some((i, at)) = f.0 {
                    frames.push(Frame { code, ip, fp, inst });
                    inst = Rc::as_ptr(&self.insts.borrow()[i as usize]);
                    code = unsafe { &*inst }.module.code(at as usize);
                    fp = args;
                    look!();
                    begin!();
                } else {
                    let t = self.types.borrow()[f.1 as usize].clone();
                    self.stack.top.set((fp as usize - self.stack.base() as usize) / 8 + unsafe { &*code }.frame as usize);
                    let v = unsafe { std::slice::from_raw_parts_mut(args, t.params.len().max(t.results.len())) };
                    env.host($S f, &t, v)?;
                    look!();
                }
            }} }
            look!();
            begin!();
            loop {
                let Op { k, a, b, c, x } = unsafe { *ip };
                ip = unsafe { ip.add(1) };
                match k {
                    $(K::$i => { let ($ia, $ib) = (r!($it, b), r!($it, c)); w!(a, $ie) })*
                    $(K::$ic => { let ($ia, $ib) = (r!($it, b), <$it as Slot>::get(x)); w!(a, $ie) })*
                    $(K::$c => w!(a, r!($ct, b) $co r!($ct, c)),)*
                    $(K::$cc => w!(a, r!($ct, b) $co x as $ct),)*
                    $(K::$cb => if r!($ct, b) $co r!($ct, c) { jump!(x >> 32) },)*
                    $(K::$cbc => if r!($ct, b) $co x as $ct { jump!(x >> 32) },)*
                    $(K::$d => w!(a, r!($dt, b) $do r!($dt, c)),)*
                    $(K::$dc => w!(a, r!($dt, b) $do x as $dt),)*
                    $(K::$f => { let ($fa, $fb) = (r!($ft, b), r!($ft, c)); w!(a, $fe) })*
                    $(K::$g => w!(a, r!($gt, b) $go r!($gt, c)),)*
                    $(K::$u => { let $ua = r!($ut, b); w!(a, $ue) })*
                    $(K::$v => { let ($va, $vb) = (r!($vt, b), r!($vt, c)); let v: Result<$vt, Trap> = $ve; w!(a, v?) })*
                    $(K::$t => { let $ta = r!($tt, b); if !($tc) { return Err(FLOAT) } w!(a, $te) })*
                    $(K::$l => { let p = place!(r!(u32, b), x, size_of::<$lm>()); w!(a, $lm::from_le(unsafe { (p as *const $lm).read_unaligned() }) as $lt) })*
                    $(K::$s => { let p = place!(r!(u32, b), x, size_of::<$sm>()); let v = (r!(u64, c) as $sm).to_le(); unsafe { (p as *mut $sm).write_unaligned(v) } })*
                    K::Const => w!(a, x),
                    K::Copy => w!(a, r!(u64, b)),
                    K::Br => jump!(x >> 32),
                    K::BrIf => if r!(u32, b) != 0 { jump!(x >> 32) },
                    K::BrUnless => if r!(u32, b) == 0 { jump!(x >> 32) },
                    K::BrTable => {
                        let i = (r!(u32, b) as u64).min(x >> 32);
                        let to = unsafe { &*code }.targets[(x as u32) as usize + i as usize];
                        jump!(to)
                    }
                    K::Return => {
                        for i in 0..c {
                            w!(i, r!(u64, b + i));
                        }
                        let Some(f) = frames.pop() else { return Ok(()) };
                        let other = f.inst != inst;
                        (code, ip, fp, inst) = (f.code, f.ip, f.fp, f.inst);
                        if other {
                            look!();
                        }
                    }
                    K::Call => {
                        frames.push(Frame { code, ip, fp, inst });
                        code = unsafe { &*inst }.module.code(x as usize);
                        fp = unsafe { fp.add(a as usize) };
                        begin!();
                    }
                    K::CallImport => {
                        let f = unsafe { &*inst }.funcs[x as usize];
                        call!(f, a)
                    }
                    K::CallIndirect => {
                        let f = self.pick(unsafe { &*inst }, &Op { k, a, b, c, x }, r!(u32, b))?;
                        call!(f, a)
                    }
                    K::Select => w!(a, if r!(u32, x) != 0 { r!(u64, b) } else { r!(u64, c) }),
                    K::GlobalGet => w!(a, unsafe { &*inst }.globals[x as usize].v.get()),
                    K::GlobalSet => unsafe { &*inst }.globals[x as usize].v.set(r!(u64, b)),
                    K::MemorySize => w!(a, (len / PAGE as u64) as u32),
                    K::Unreachable => return Err(UNREACHABLE),
                    _ => {
                        self.step(env, unsafe { &*inst }, unsafe { &*code }, &Op { k, a, b, c, x }, fp)?;
                        look!();
                    }
                }
            }
        }
    }
} }
ops!(run $);
