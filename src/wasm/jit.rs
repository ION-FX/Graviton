//! Machine code for x86-64 on Linux and Windows, made from the operations of the interpreter.
//!
//! A function is translated when it is called for the first time. Its slots stay where the
//! interpreter has them, relative to `rbx`; between two labels the ones in use are kept in
//! registers. What is rare goes to `Store::step`, so there is only one version of its meaning.
//!
//! `rbx`: the frame, `r12` and `r13`: the memory and its length, `r14`: the `Ctx`; `rax`, `rcx`
//! and `rdx` are for calculating, and the rest (`POOL`) holds slots. A trap leaves all functions
//! at once by going back to the stack pointer that `enter` has noted.
use super::compile::{Code, Op, K};
use super::run::{Trap, BOUNDS, DEEP, DIV, OVER, UNREACHABLE};
use super::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Pages of the system that can be written or run.
#[cfg(target_os = "linux")]
mod pages {
    use std::ffi::c_void;
    extern "C" {
        fn mmap(at: *mut c_void, n: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
        fn munmap(at: *mut c_void, n: usize) -> i32;
        fn mprotect(at: *mut c_void, n: usize, prot: i32) -> i32;
    }
    const READ_WRITE: i32 = 3;
    const READ_EXEC: i32 = 5;
    const PRIVATE_ANONYMOUS: i32 = 0x22;

    pub fn new(n: usize) -> Option<*mut u8> {
        // SAFETY: asks for new pages.
        let at = unsafe { mmap(std::ptr::null_mut(), n, READ_WRITE, PRIVATE_ANONYMOUS, -1, 0) };
        (at as isize != -1).then_some(at.cast())
    }
    /// # Safety
    /// They are from `new`, and nothing in them runs while they can be written.
    pub unsafe fn set(at: *mut u8, n: usize, run: bool) -> bool {
        mprotect(at.cast(), n, if run { READ_EXEC } else { READ_WRITE }) == 0
    }
    /// # Safety
    /// They are from `new` and not used any more.
    pub unsafe fn free(at: *mut u8, n: usize) {
        munmap(at.cast(), n);
    }
}
#[cfg(windows)]
mod pages {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(at: *mut c_void, n: usize, how: u32, prot: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, n: usize, how: u32) -> i32;
        fn VirtualProtect(at: *mut c_void, n: usize, prot: u32, old: *mut u32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn FlushInstructionCache(process: *mut c_void, at: *const c_void, n: usize) -> i32;
    }
    const RESERVE_COMMIT: u32 = 0x3000;
    const RELEASE: u32 = 0x8000;
    const READ_WRITE: u32 = 4;
    const READ_EXEC: u32 = 0x20;

    pub fn new(n: usize) -> Option<*mut u8> {
        // SAFETY: asks for new pages.
        let at = unsafe { VirtualAlloc(std::ptr::null_mut(), n, RESERVE_COMMIT, READ_WRITE) };
        (!at.is_null()).then_some(at.cast())
    }
    /// # Safety
    /// They are from `new`, and nothing in them runs while they can be written.
    pub unsafe fn set(at: *mut u8, n: usize, run: bool) -> bool {
        let ok = VirtualProtect(at.cast(), n, if run { READ_EXEC } else { READ_WRITE }, &mut 0) != 0;
        if ok && run {
            FlushInstructionCache(GetCurrentProcess(), at.cast(), n);
        }
        ok
    }
    /// # Safety
    /// They are from `new` and not used any more.
    pub unsafe fn free(at: *mut u8, _n: usize) {
        VirtualFree(at.cast(), 0, RELEASE);
    }
}

/// A piece of memory for code. It can be written or run, but never both.
struct Chunk {
    at: *mut u8,
    size: usize,
    used: usize,
}
impl Chunk {
    fn new(size: usize) -> Option<Chunk> {
        Some(Chunk { at: pages::new(size)?, size, used: 0 })
    }
    fn add(&mut self, code: &[u8]) -> Option<usize> {
        let at = self.at.wrapping_add(self.used);
        // SAFETY: the pages are our own, there is room, and nothing in them runs meanwhile: only
        // this thread knows them, and it is here.
        unsafe {
            if !pages::set(self.at, self.size, false) {
                return None;
            }
            std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
            if !pages::set(self.at, self.size, true) {
                return None;
            }
        }
        self.used = (self.used + code.len() + 15) & !15;
        Some(at as usize)
    }
}
impl Drop for Chunk {
    fn drop(&mut self) {
        // SAFETY: from `new`, and the instance whose code this is has gone.
        unsafe { pages::free(self.at, self.size) };
    }
}

/// The machine code of an instance.
pub struct Native {
    chunks: RefCell<Vec<Chunk>>,
    /// Where each function starts, or `lazy`, which translates it.
    starts: Box<[Cell<usize>]>,
    lazy: usize,
    enter: usize,
    leave: usize,
    /// Looks whether the code should stop.
    pause: usize,
    /// A function that does nothing.
    nothing: usize,
    /// Whether the CPU has SSE4.1.
    sse41: bool,
}

/// What running code and the functions it calls share. The first fields have fixed places.
#[repr(C)]
struct Ctx {
    mem: *mut u8,
    len: u64,
    /// The stack pointer to return to.
    out: usize,
    /// The ends of the slots and of the stack.
    end: usize,
    low: usize,
    budget: u32,
    /// The size of the frame that calls a function of the page.
    frame: u32,
    trap: Trap,
    store: *const Store,
    env: *mut dyn Env,
    inst: *const Instance,
}
const LEN: i32 = 8;
const OUT: i32 = 16;
const END: i32 = 24;
const LOW: i32 = 32;
const BUDGET: i32 = 40;
const FRAME: i32 = 44;
const TURNS: u32 = 1 << 20;
/// Room for the return addresses of calls.
const CALLS: usize = 640 << 10;

/// How code ends. `TRAP` means that `Ctx::trap` says it.
const TRAP: u32 = 6;
const HOWS: [Trap; 5] = [BOUNDS, DIV, OVER, UNREACHABLE, DEEP];
const BOUNDS_: u8 = 1;
const DIV_: u8 = 2;
const OVER_: u8 = 3;
const UNREACHABLE_: u8 = 4;
const DEEP_: u8 = 5;

impl Ctx {
    /// The memory may have grown.
    fn look(&mut self) {
        // SAFETY: the instance outlives the call.
        if let Some(m) = unsafe { &*self.inst }.mems.first() {
            (self.mem, self.len) = (m.block.borrow().ptr, m.len() as u64);
        }
    }
    /// Runs something that must not panic into machine code.
    fn guard<R>(&mut self, bad: R, f: impl FnOnce(&mut Ctx) -> Result<R, Trap>) -> R {
        match catch_unwind(AssertUnwindSafe(|| f(self))) {
            Ok(Ok(v)) => return v,
            Ok(Err(t)) => self.trap = t,
            Err(_) => self.trap = Trap::Error("internal error"),
        }
        bad
    }
}
// SAFETY of these: they are only called by the code below, with the `Ctx` of the running call, an
// operation of the running function and its frame.
unsafe extern "sysv64" fn step(cx: *mut Ctx, op: *const Op, fp: *mut u64, code: *const Code) -> u32 {
    (*cx).guard(TRAP, |cx| {
        (*cx.store).step(&mut *cx.env, &*cx.inst, &*code, &*op, fp)?;
        cx.look();
        Ok(0)
    })
}
unsafe extern "sysv64" fn import(cx: *mut Ctx, op: *const Op, fp: *mut u64, _code: *const Code) -> u32 {
    (*cx).guard(TRAP, |cx| {
        let f = (&(*cx.inst).funcs)[(*op).x as usize];
        (*cx.store).call_out(&mut *cx.env, f, fp.add((*op).a as usize), fp.add(cx.frame as usize))?;
        cx.look();
        Ok(0)
    })
}
/// Returns what to call, which is `nothing` if it is done already, or 0.
unsafe extern "sysv64" fn indirect(cx: *mut Ctx, op: *const Op, fp: *mut u64, _code: *const Code) -> usize {
    (*cx).guard(0, |cx| {
        let (s, i, o) = (&*cx.store, &*cx.inst, &*op);
        let f = s.pick(i, o, *fp.add(o.b as usize) as u32)?;
        let n = i.native().expect("it is running");
        if let Some((Func::Own { inst, at }, _)) = s.func(f) {
            if std::ptr::eq(Rc::as_ptr(&s.insts.borrow()[inst as usize]), i) {
                return n.start(i, at as usize);
            }
        }
        s.call_out(&mut *cx.env, f, fp.add(o.a as usize), fp.add(cx.frame as usize))?;
        cx.look();
        Ok(n.nothing)
    })
}
unsafe extern "sysv64" fn translate(cx: *mut Ctx, f: u32) -> usize {
    (*cx).guard(0, |cx| {
        let i = &*cx.inst;
        i.native().expect("it is running").start(i, f as usize)
    })
}
unsafe extern "sysv64" fn pause(cx: *mut Ctx) -> u32 {
    (*cx).guard(TRAP, |cx| {
        cx.budget = TURNS;
        if (*cx.env).stopped() { Err(Trap::Stop) } else { Ok(0) }
    })
}

impl Native {
    pub fn new(functions: usize) -> Option<Native> {
        let mut a = Asm(vec![]);
        // enter(ctx, fp, code, function) keeps what belongs to the caller.
        for r in [5, 3, 12, 13, 14, 15] {
            a.push(r);
        }
        a.ri(true, 5, RSP, 8);
        a.mov(true, CTX, 7);
        a.mov(true, FP, 6);
        a.rm(0, true, &[0x8b], MEM, CTX, 0);
        a.rm(0, true, &[0x8b], SIZE, CTX, LEN);
        a.rm(0, true, &[0x89], RSP, CTX, OUT);
        a.mov(false, RAX, RCX);
        a.rr(0, false, &[0xff], 2, RDX);
        a.imm(RAX, 0);
        // Traps come here with their number in `eax`.
        let leave = a.0.len();
        a.rm(0, true, &[0x8b], RSP, CTX, OUT);
        a.ri(true, 0, RSP, 8);
        for r in [15, 14, 13, 12, 3, 5] {
            a.pop(r);
        }
        a.0.push(0xc3);
        // lazy: the number of the function is in `eax`.
        a.align();
        let lazy = a.0.len();
        a.ri(true, 5, RSP, 8);
        a.mov(false, 6, RAX);
        a.helper(translate as *const () as usize);
        a.ri(true, 0, RSP, 8);
        a.rr(0, true, &[0x85], RAX, RAX);
        a.0.extend([0x75, 0x05 + 5]);
        a.0.push(0xb8);
        a.d(TRAP as i32);
        a.0.push(0xe9);
        let at = a.0.len();
        a.d(leave as i32 - (at as i32 + 4));
        a.rr(0, false, &[0xff], 4, RAX);
        a.align();
        let wait = a.0.len();
        a.ri(true, 5, RSP, 8);
        a.helper(pause as *const () as usize);
        a.ri(true, 0, RSP, 8);
        a.rr(0, false, &[0x85], RAX, RAX);
        a.0.extend([0x0f, 0x85]);
        let at = a.0.len();
        a.d(leave as i32 - (at as i32 + 4));
        let nothing = a.0.len();
        a.0.push(0xc3);
        let mut c = Chunk::new(64 << 10)?;
        let at = c.add(&a.0)?;
        Some(Native { chunks: RefCell::new(vec![c]), starts: vec![Cell::new(at + lazy); functions].into(), lazy: at + lazy, enter: at, leave: at + leave, pause: at + wait, nothing: at + nothing, sse41: std::arch::is_x86_feature_detected!("sse4.1") })
    }

    fn place(&self, code: &[u8]) -> Option<usize> {
        let mut l = self.chunks.borrow_mut();
        let c = l.last()?;
        if c.used + code.len() > c.size {
            let size = (c.size * 2).min(1 << 20).max((code.len() + 4095) & !4095);
            l.push(Chunk::new(size)?);
        }
        l.last_mut()?.add(code)
    }

    /// The code of a function.
    fn start(&self, inst: &Instance, f: usize) -> Result<usize, Trap> {
        let s = self.starts[f].get();
        if s != self.lazy {
            return Ok(s);
        }
        let s = Jit::new(self, inst, inst.module.code(f)).make().and_then(|c| self.place(&c)).ok_or(Trap::Range("out of memory"))?;
        self.starts[f].set(s);
        Ok(s)
    }

    /// Runs a function whose arguments are at `fp`, where its results will be. `end` is where the
    /// slots end.
    pub fn run(&self, store: &Store, env: &mut dyn Env, inst: &Instance, f: usize, fp: *mut u64, end: *mut u64) -> Result<(), Trap> {
        let here = 0u8;
        // SAFETY: only the lifetime changes, and the pointer is not used after this call.
        let env = unsafe { std::mem::transmute::<*mut (dyn Env + '_), *mut (dyn Env + 'static)>(env) };
        // Instances that call each other get here again each time, with no script between that would notice.
        let (here, outer) = (&raw const here as usize, store.stack.low.get());
        if outer == 0 {
            store.stack.low.set(here - 4 * CALLS);
        }
        let low = (here - CALLS).max(store.stack.low.get());
        let mut cx = Ctx { mem: std::ptr::null_mut(), len: 0, out: 0, end: end as usize, low, budget: TURNS, frame: 0, trap: Trap::Stop, store, env, inst };
        cx.look();
        // SAFETY: that is what `new` has put there.
        let how = unsafe {
            let enter: unsafe extern "sysv64" fn(*mut Ctx, *mut u64, usize, u32) -> u32 = std::mem::transmute(self.enter);
            enter(&raw mut cx, fp, self.starts[f].get(), f as u32)
        };
        store.stack.low.set(outer);
        match how {
            0 => Ok(()),
            n => Err(HOWS.get(n as usize - 1).copied().unwrap_or(cx.trap)),
        }
    }
}

// ---------------------------------------------------------------- instructions

const RAX: u8 = 0;
const RCX: u8 = 1;
const RDX: u8 = 2;
const FP: u8 = 3;
const RSP: u8 = 4;
const MEM: u8 = 12;
const SIZE: u8 = 13;
const CTX: u8 = 14;
/// Registers that hold slots.
const POOL: [u8; 8] = [6, 7, 8, 9, 10, 11, 5, 15];

struct Asm(Vec<u8>);
impl Asm {
    fn d(&mut self, v: i32) {
        self.0.extend(v.to_le_bytes());
    }
    fn align(&mut self) {
        while self.0.len() % 16 != 0 {
            self.0.push(0xcc);
        }
    }
    fn push(&mut self, r: u8) {
        if r > 7 {
            self.0.push(0x41);
        }
        self.0.push(0x50 | r & 7);
    }
    fn pop(&mut self, r: u8) {
        if r > 7 {
            self.0.push(0x41);
        }
        self.0.push(0x58 | r & 7);
    }
    fn start(&mut self, pre: u8, rex: u8, op: &[u8]) {
        if pre != 0 {
            self.0.push(pre);
        }
        if rex != 0x40 {
            self.0.push(rex);
        }
        self.0.extend(op);
    }
    /// An instruction with two registers. `w`: 64 bits wide.
    fn rr(&mut self, pre: u8, w: bool, op: &[u8], reg: u8, rm: u8) {
        self.start(pre, 0x40 | (w as u8) << 3 | (reg >> 3) << 2 | rm >> 3, op);
        self.0.push(0xc0 | (reg & 7) << 3 | rm & 7);
    }
    fn offset(&mut self, reg: u8, rm: u8, sib: Option<u8>, disp: i32) {
        let near = (-128..128).contains(&disp);
        self.0.push(if near { 0x40 } else { 0x80 } | (reg & 7) << 3 | rm & 7);
        self.0.extend(sib);
        if near { self.0.push(disp as u8) } else { self.d(disp) }
    }
    /// An instruction with a register and `[base + disp]`; the base is not `rsp` or `r12`.
    fn rm(&mut self, pre: u8, w: bool, op: &[u8], reg: u8, base: u8, disp: i32) {
        self.start(pre, 0x40 | (w as u8) << 3 | (reg >> 3) << 2 | base >> 3, op);
        self.offset(reg, base, None, disp);
    }
    /// With `[r12 + rax + disp]`, a place in the memory of the page.
    fn mem(&mut self, pre: u8, w: bool, op: &[u8], reg: u8, disp: i32) {
        self.start(pre, 0x41 | (w as u8) << 3 | (reg >> 3) << 2, op);
        self.offset(reg, 4, Some(0x04), disp);
    }
    /// Arithmetic with a constant: 0 add, 1 or, 4 and, 5 sub, 6 xor, 7 cmp.
    fn ri(&mut self, w: bool, what: u8, r: u8, v: i32) {
        let near = (-128..128).contains(&v);
        self.rr(0, w, &[if near { 0x83 } else { 0x81 }], what, r);
        if near { self.0.push(v as u8) } else { self.d(v) }
    }
    fn mov(&mut self, w: bool, to: u8, from: u8) {
        if to != from || !w {
            self.rr(0, w, &[0x8b], to, from);
        }
    }
    /// Loads a constant. Changes the flags if it is 0.
    fn imm(&mut self, r: u8, v: u64) {
        if v == 0 {
            self.rr(0, false, &[0x33], r, r);
        } else if v <= u32::MAX as u64 {
            self.start(0, 0x40 | r >> 3, &[0xb8 | r & 7]);
            self.d(v as u32 as i32);
        } else if v as i64 == v as i32 as i64 {
            self.rr(0, true, &[0xc7], 0, r);
            self.d(v as i32);
        } else {
            self.start(0, 0x48 | r >> 3, &[0xb8 | r & 7]);
            self.0.extend(v.to_le_bytes());
        }
    }
    /// Calls one of the functions above with the `Ctx`.
    fn helper(&mut self, f: usize) {
        self.mov(true, 7, CTX);
        self.imm(RAX, f as u64);
        self.rr(0, false, &[0xff], 2, RAX);
    }
}

// Conditions as in `jcc`, `setcc` and `cmovcc`.
const BELOW: u8 = 2;
const NOT_BELOW: u8 = 3;
const EQUAL: u8 = 4;
const NOT_EQUAL: u8 = 5;
const ABOVE: u8 = 7;
const PARITY: u8 = 10;
const NO_PARITY: u8 = 11;

/// A comparison: the condition, whether it is one of 64 bits, with a constant, and with a branch.
struct Test {
    cc: u8,
    w: bool,
    with: bool,
    jumps: bool,
}
macro_rules! tests { ($($a:ident $b:ident $c:ident $d:ident $e:ident $f:ident $cc:literal;)*) => {
    fn test(k: K) -> Option<Test> {
        let (cc, w, with, jumps) = match k {
            $(K::$a => ($cc, false, false, false), K::$b => ($cc, false, true, false), K::$c => ($cc, false, false, true), K::$d => ($cc, false, true, true),
            K::$e => ($cc, true, false, false), K::$f => ($cc, true, true, false),)*
            _ => return None,
        };
        Some(Test { cc, w, with, jumps })
    }
} }
tests! {
    I32Eq I32EqC BrEq BrEqC I64Eq I64EqC 4;
    I32Ne I32NeC BrNe BrNeC I64Ne I64NeC 5;
    I32LtS I32LtSC BrLtS BrLtSC I64LtS I64LtSC 12;
    I32LtU I32LtUC BrLtU BrLtUC I64LtU I64LtUC 2;
    I32GtS I32GtSC BrGtS BrGtSC I64GtS I64GtSC 15;
    I32GtU I32GtUC BrGtU BrGtUC I64GtU I64GtUC 7;
    I32LeS I32LeSC BrLeS BrLeSC I64LeS I64LeSC 14;
    I32LeU I32LeUC BrLeU BrLeUC I64LeU I64LeUC 6;
    I32GeS I32GeSC BrGeS BrGeSC I64GeS I64GeSC 13;
    I32GeU I32GeUC BrGeU BrGeUC I64GeU I64GeUC 3;
}

#[derive(Clone, Copy, PartialEq)]
enum Int {
    /// The operation, whether the order of the operands matters, and its number for `ri`.
    Alu(u8, bool, u8),
    Mul,
    /// Its number in the group of shifts.
    Shift(u8),
}
fn int(k: K) -> Option<(Int, bool, bool)> {
    use Int::*;
    const ADD: Int = Alu(0x03, false, 0);
    const SUB: Int = Alu(0x2b, true, 5);
    const AND: Int = Alu(0x23, false, 4);
    const OR: Int = Alu(0x0b, false, 1);
    const XOR: Int = Alu(0x33, false, 6);
    macro_rules! list { ($($a:ident $b:ident $c:ident $d:ident $e:expr;)*) => { match k {
        $(K::$a => ($e, false, false), K::$b => ($e, false, true), K::$c => ($e, true, false), K::$d => ($e, true, true),)*
        _ => return None,
    } } }
    Some(list! {
        I32Add I32AddC I64Add I64AddC ADD;
        I32Sub I32SubC I64Sub I64SubC SUB;
        I32Mul I32MulC I64Mul I64MulC Mul;
        I32And I32AndC I64And I64AndC AND;
        I32Or I32OrC I64Or I64OrC OR;
        I32Xor I32XorC I64Xor I64XorC XOR;
        I32Shl I32ShlC I64Shl I64ShlC Shift(4);
        I32ShrS I32ShrSC I64ShrS I64ShrSC Shift(7);
        I32ShrU I32ShrUC I64ShrU I64ShrUC Shift(5);
        I32Rotl I32RotlC I64Rotl I64RotlC Shift(0);
        I32Rotr I32RotrC I64Rotr I64RotrC Shift(1);
    })
}
/// How memory is read: the instruction, whether it makes 64 bits, and the size.
fn load(k: K) -> Option<(&'static [u8], bool, i32)> {
    Some(match k {
        K::I32Load | K::F32Load | K::I64Load32U => (&[0x8b], false, 4),
        K::I64Load | K::F64Load => (&[0x8b], true, 8),
        K::I32Load8U | K::I64Load8U => (&[0x0f, 0xb6], false, 1),
        K::I32Load16U | K::I64Load16U => (&[0x0f, 0xb7], false, 2),
        K::I32Load8S => (&[0x0f, 0xbe], false, 1),
        K::I32Load16S => (&[0x0f, 0xbf], false, 2),
        K::I64Load8S => (&[0x0f, 0xbe], true, 1),
        K::I64Load16S => (&[0x0f, 0xbf], true, 2),
        K::I64Load32S => (&[0x63], true, 4),
        _ => return None,
    })
}
/// How it is written: a prefix, the instruction, whether it takes 64 bits, and the size.
fn store(k: K) -> Option<(u8, u8, bool, i32)> {
    Some(match k {
        K::I32Store | K::F32Store | K::I64Store32 => (0, 0x89, false, 4),
        K::I64Store | K::F64Store => (0, 0x89, true, 8),
        K::I32Store8 | K::I64Store8 => (0, 0x88, false, 1),
        K::I32Store16 | K::I64Store16 => (0x66, 0x89, false, 2),
        _ => return None,
    })
}
/// Floating point with two operands: the instruction and whether it is of 64 bits.
fn float(k: K) -> Option<(u8, bool)> {
    Some(match k {
        K::F32Add => (0x58, false),
        K::F32Mul => (0x59, false),
        K::F32Sub => (0x5c, false),
        K::F32Div => (0x5e, false),
        K::F64Add => (0x58, true),
        K::F64Mul => (0x59, true),
        K::F64Sub => (0x5c, true),
        K::F64Div => (0x5e, true),
        _ => return None,
    })
}
/// Comparisons of floating point numbers: whether the operands change places, the condition, and
/// whether they are of 64 bits. If one is not a number, the conditions here are not met.
fn float_test(k: K) -> Option<(bool, u8, bool)> {
    Some(match k {
        K::F32Lt => (true, ABOVE, false),
        K::F32Gt => (false, ABOVE, false),
        K::F32Le => (true, NOT_BELOW, false),
        K::F32Ge => (false, NOT_BELOW, false),
        K::F64Lt => (true, ABOVE, true),
        K::F64Gt => (false, ABOVE, true),
        K::F64Le => (true, NOT_BELOW, true),
        K::F64Ge => (false, NOT_BELOW, true),
        K::F32Eq => (false, EQUAL, false),
        K::F32Ne => (false, NOT_EQUAL, false),
        K::F64Eq => (false, EQUAL, true),
        K::F64Ne => (false, NOT_EQUAL, true),
        _ => return None,
    })
}
/// Whole numbers with a sign to floating point: the source and the result have 64 bits.
fn convert(k: K) -> Option<(bool, bool)> {
    Some(match k {
        K::F32ConvertI32S => (false, false),
        K::F32ConvertI64S => (true, false),
        K::F64ConvertI32S => (false, true),
        K::F64ConvertI64S => (true, true),
        _ => return None,
    })
}

// ---------------------------------------------------------------- translation

const NONE: u32 = u32::MAX;

struct Jit<'a> {
    a: Asm,
    n: &'a Native,
    inst: &'a Instance,
    code: &'a Code,
    /// For places that code jumps to: the slots from here on are not needed any more.
    labels: Vec<u32>,
    /// Where the code of an operation starts.
    at: Vec<u32>,
    /// Offsets to fill in, with the operation they lead to.
    jumps: Vec<(usize, usize)>,
    /// Entries of jump tables, which are relative to the start of the table.
    tables: Vec<(usize, usize, usize)>,
    /// Conditional jumps back, which count the turns first.
    turns: Vec<(usize, usize)>,
    traps: Vec<(usize, u8)>,
    /// Which slot a register of the pool holds, whether the frame has another value, and when it
    /// was used last.
    held: [u32; 8],
    dirty: [bool; 8],
    used: [u32; 8],
    clock: u32,
    /// Registers that the current operation needs.
    pinned: [bool; 8],
    /// The memory behind the address in this slot has been checked up to here.
    checked: Option<(u16, i64)>,
}

impl<'a> Jit<'a> {
    fn new(n: &'a Native, inst: &'a Instance, code: &'a Code) -> Jit<'a> {
        let mut labels = vec![NONE; code.ops.len() + 1];
        let mut mark = |to: u32, live: u16| {
            let l = &mut labels[to as usize];
            *l = if *l == NONE { live as u32 } else { (*l).max(live as u32) };
        };
        for o in &code.ops {
            if matches!(o.k, K::Br | K::BrIf | K::BrUnless) || test(o.k).is_some_and(|t| t.jumps) {
                mark((o.x >> 32) as u32, o.a);
            } else if o.k == K::BrTable {
                let from = o.x as u32 as usize;
                code.targets[from..=from + (o.x >> 32) as usize].iter().for_each(|t| mark(*t, o.a));
            }
        }
        Jit { a: Asm(Vec::with_capacity(code.ops.len() * 12 + 64)), n, inst, code, labels, at: Vec::with_capacity(code.ops.len() + 1), jumps: vec![], tables: vec![], turns: vec![], traps: vec![], held: [NONE; 8], dirty: [false; 8], used: [0; 8], clock: 0, pinned: [false; 8], checked: None }
    }

    fn slot(s: u16) -> i32 {
        s as i32 * 8
    }
    fn find(&self, s: u16) -> Option<usize> {
        self.held.iter().position(|h| *h == s as u32)
    }
    fn spill(&mut self, i: usize) {
        if std::mem::take(&mut self.dirty[i]) {
            self.a.rm(0, true, &[0x89], POOL[i], FP, Self::slot(self.held[i] as u16));
        }
    }
    /// A register for a slot, whatever is in it.
    fn room(&mut self, s: u16) -> usize {
        let i = self.find(s).unwrap_or_else(|| {
            let i = (0..8).filter(|i| !self.pinned[*i]).min_by_key(|i| if self.held[*i] == NONE { 0 } else { self.used[*i] + 1 }).expect("an operation needs at most three");
            self.spill(i);
            self.held[i] = s as u32;
            i
        });
        self.clock += 1;
        self.used[i] = self.clock;
        self.pinned[i] = true;
        i
    }
    /// The register with the value of a slot.
    fn get(&mut self, s: u16) -> u8 {
        let had = self.find(s).is_some();
        let i = self.room(s);
        if !had {
            self.a.rm(0, true, &[0x8b], POOL[i], FP, Self::slot(s));
        }
        POOL[i]
    }
    /// The register for a new value of a slot.
    fn def(&mut self, s: u16) -> u8 {
        if self.checked.is_some_and(|c| c.0 == s) {
            self.checked = None;
        }
        let i = self.room(s);
        self.dirty[i] = true;
        POOL[i]
    }
    /// Writes slots below `live` back to the frame. Leaves the flags as they are.
    fn flush(&mut self, live: u32) {
        for i in 0..8 {
            if self.held[i] < live {
                self.spill(i);
            }
        }
    }
    fn forget(&mut self) {
        (self.held, self.dirty, self.checked) = ([NONE; 8], [false; 8], None);
    }
    fn drop_slot(&mut self, s: u16) {
        if let Some(i) = self.find(s) {
            (self.held[i], self.dirty[i]) = (NONE, false);
        }
    }

    fn trap_if(&mut self, cc: u8, how: u8) {
        self.a.0.extend([0x0f, 0x80 | cc]);
        self.traps.push((self.a.0.len(), how));
        self.a.d(0);
    }
    fn trap(&mut self, how: u8) {
        self.a.0.push(0xe9);
        self.traps.push((self.a.0.len(), how));
        self.a.d(0);
    }
    fn jump(&mut self, to: usize) {
        self.a.0.push(0xe9);
        self.jumps.push((self.a.0.len(), to));
        self.a.d(0);
    }
    /// Jumps if the flags say so.
    fn jump_if(&mut self, cc: u8, o: &Op, i: usize) {
        self.flush(o.a as u32);
        let to = (o.x >> 32) as usize;
        self.a.0.extend([0x0f, 0x80 | cc]);
        let list = if to <= i { &mut self.turns } else { &mut self.jumps };
        list.push((self.a.0.len(), to));
        self.a.d(0);
    }
    fn count(&mut self) {
        self.a.rm(0, false, &[0x83], 5, CTX, BUDGET);
        self.a.0.push(1);
    }
    fn call(&mut self, at: usize) {
        self.a.imm(RAX, at as u64);
        self.a.rr(0, false, &[0xff], 2, RAX);
    }
    /// Has a function of ours do the operation, for which everything has to be in the frame.
    fn ask(&mut self, o: &Op, f: usize) {
        self.flush(NONE);
        self.forget();
        self.a.imm(6, o as *const Op as u64);
        self.a.mov(true, RDX, FP);
        self.a.imm(1, self.code as *const Code as u64);
        self.a.helper(f);
    }
    fn memory_again(&mut self) {
        self.a.rm(0, true, &[0x8b], MEM, CTX, 0);
        self.a.rm(0, true, &[0x8b], SIZE, CTX, LEN);
    }
    fn step(&mut self, o: &Op) {
        self.ask(o, step as *const () as usize);
        self.a.rr(0, false, &[0x85], RAX, RAX);
        self.trap_if(NOT_EQUAL, TRAP as u8);
        if o.k == K::MemoryGrow {
            self.memory_again();
        }
    }
    /// Checks an address and leaves it in `rax`.
    fn place(&mut self, s: u16, x: u64, size: i32) -> i32 {
        let r = self.get(s);
        self.a.mov(false, RAX, r);
        let end = x as i64 + size as i64;
        if self.checked.is_none_or(|c| c.0 != s || c.1 < end) {
            // lea rcx, [rax + end]
            self.a.rm(0, true, &[0x8d], RCX, RAX, end as i32);
            self.a.rr(0, true, &[0x3b], RCX, SIZE);
            self.trap_if(ABOVE, BOUNDS_);
            self.checked = Some((s, end));
        }
        x as i32
    }
    /// Puts a value into a register for floating point.
    fn xmm(&mut self, x: u8, s: u16, w: bool) {
        match self.find(s) {
            Some(i) => self.a.rr(0x66, w, &[0x0f, 0x6e], x, POOL[i]),
            None => self.a.rm(if w { 0xf2 } else { 0xf3 }, false, &[0x0f, 0x10], x, FP, Self::slot(s)),
        }
    }
    fn from_xmm(&mut self, s: u16, w: bool) {
        let d = self.def(s);
        self.a.rr(0x66, w, &[0x0f, 0x7e], 0, d);
    }
    fn set(&mut self, cc: u8, s: u16) {
        self.a.0.extend([0x0f, 0x90 | cc, 0xc0]);
        let d = self.def(s);
        self.a.rr(0, false, &[0x0f, 0xb6], d, RAX);
    }
    /// Uses the flags: for the branch that follows if it only looks at this, or as a value.
    /// Returns how many operations that were.
    fn condition(&mut self, cc: u8, o: &Op, i: usize) -> usize {
        if let Some(next) = self.code.ops.get(i + 1).filter(|n| matches!(n.k, K::BrIf | K::BrUnless) && n.b == o.a && o.a as u32 >= self.code.locals && self.labels[i + 1] == NONE) {
            self.drop_slot(o.a);
            self.at.push(self.a.0.len() as u32);
            self.jump_if(if next.k == K::BrIf { cc } else { cc ^ 1 }, next, i + 1);
            return 2;
        }
        self.set(cc, o.a);
        1
    }

    fn make(mut self) -> Option<Vec<u8>> {
        let code = self.code;
        self.a.ri(true, 5, RSP, 8);
        self.a.rm(0, true, &[0x8d], RAX, FP, code.frame as i32 * 8);
        self.a.rm(0, true, &[0x3b], RAX, CTX, END);
        self.trap_if(NOT_BELOW, DEEP_);
        self.a.rm(0, true, &[0x3b], RSP, CTX, LOW);
        self.trap_if(BELOW, DEEP_);
        let empty = code.locals - code.params;
        if empty > 0 {
            self.a.imm(RAX, 0);
        }
        if empty > 24 {
            self.a.imm(RCX, empty as u64);
            self.a.rm(0, true, &[0x8d], 7, FP, code.params as i32 * 8);
            self.a.0.extend([0xf3, 0x48, 0xab]);
        } else {
            (code.params..code.locals).for_each(|i| self.a.rm(0, true, &[0x89], RAX, FP, i as i32 * 8));
        }
        let mut i = 0;
        while i < code.ops.len() {
            if self.labels[i] != NONE {
                self.flush(self.labels[i]);
                self.forget();
            }
            self.at.push(self.a.0.len() as u32);
            self.pinned = [false; 8];
            i += self.op(&code.ops[i], i);
            // Offsets have 32 bits; no function comes close to that.
            if self.a.0.len() > 1 << 29 {
                return None;
            }
        }
        // Rare ways out are behind the function.
        for (at, to) in std::mem::take(&mut self.turns) {
            self.patch(at, self.a.0.len());
            self.count();
            self.a.0.extend([0x0f, 0x80 | NOT_EQUAL]);
            self.jumps.push((self.a.0.len(), to));
            self.a.d(0);
            self.call(self.n.pause);
            self.jump(to);
        }
        for how in 1..=TRAP as u8 {
            if !self.traps.iter().any(|t| t.1 == how) {
                continue;
            }
            for k in 0..self.traps.len() {
                if self.traps[k].1 == how {
                    self.patch(self.traps[k].0, self.a.0.len());
                }
            }
            self.a.imm(RAX, how as u64);
            self.a.imm(RCX, self.n.leave as u64);
            self.a.rr(0, false, &[0xff], 4, RCX);
        }
        for (at, to) in std::mem::take(&mut self.jumps) {
            self.patch(at, self.at[to] as usize);
        }
        for (at, table, to) in std::mem::take(&mut self.tables) {
            self.a.0[at..at + 4].copy_from_slice(&(self.at[to] as i32 - table as i32).to_le_bytes());
        }
        Some(self.a.0)
    }
    fn patch(&mut self, at: usize, to: usize) {
        self.a.0[at..at + 4].copy_from_slice(&(to as i32 - (at as i32 + 4)).to_le_bytes());
    }

    fn op(&mut self, o: &Op, i: usize) -> usize {
        if let Some((what, w, with)) = int(o.k) {
            self.int(what, w, with, o);
            return 1;
        }
        if let Some(t) = test(o.k) {
            let b = self.get(o.b);
            if !t.with {
                let c = self.get(o.c);
                self.a.rr(0, t.w, &[0x3b], b, c);
            } else {
                // Next to a target there is room for 32 bits.
                let v = if t.w { o.x as i64 } else { o.x as i32 as i64 };
                if v == 0 && matches!(t.cc, EQUAL | NOT_EQUAL) {
                    self.a.rr(0, t.w, &[0x85], b, b);
                } else if v == v as i32 as i64 {
                    self.a.ri(t.w, 7, b, v as i32);
                } else {
                    self.a.imm(RAX, v as u64);
                    self.a.rr(0, true, &[0x3b], b, RAX);
                }
            }
            if t.jumps {
                self.jump_if(t.cc, o, i);
                return 1;
            }
            return self.condition(t.cc, o, i);
        }
        if let Some((op, w, size)) = load(o.k).filter(|_| o.x < 1 << 30) {
            let at = self.place(o.b, o.x, size);
            let d = self.def(o.a);
            self.a.mem(0, w, op, d, at);
            return 1;
        }
        if let Some((pre, op, w, size)) = store(o.k).filter(|_| o.x < 1 << 30) {
            let c = self.get(o.c);
            let at = self.place(o.b, o.x, size);
            self.a.mem(pre, w, &[op], c, at);
            return 1;
        }
        if let Some((op, w)) = float(o.k) {
            self.xmm(0, o.b, w);
            self.xmm(1, o.c, w);
            self.a.rr(if w { 0xf2 } else { 0xf3 }, false, &[0x0f, op], 0, 1);
            self.from_xmm(o.a, w);
            return 1;
        }
        if let Some((swap, cc, w)) = float_test(o.k) {
            self.xmm(0, o.b, w);
            self.xmm(1, o.c, w);
            let (a, b) = if swap { (1, 0) } else { (0, 1) };
            self.a.rr(if w { 0x66 } else { 0 }, false, &[0x0f, 0x2e], a, b);
            if !matches!(cc, EQUAL | NOT_EQUAL) {
                return self.condition(cc, o, i);
            }
            // Something that is not a number sets the flag for equality, but also that for parity.
            self.a.0.extend([0x0f, 0x90 | if cc == EQUAL { NO_PARITY } else { PARITY }, 0xc0 | RCX]);
            self.a.0.extend([0x0f, 0x90 | cc, 0xc0]);
            self.a.0.extend([if cc == EQUAL { 0x20 } else { 0x08 }, 0xc8]);
            let d = self.def(o.a);
            self.a.rr(0, false, &[0x0f, 0xb6], d, RAX);
            return 1;
        }
        if let Some((from, to)) = convert(o.k) {
            let b = self.get(o.b);
            self.a.rr(0, false, &[0x0f, 0x57], 0, 0);
            self.a.rr(if to { 0xf2 } else { 0xf3 }, from, &[0x0f, 0x2a], 0, b);
            self.from_xmm(o.a, to);
            return 1;
        }
        match o.k {
            K::Const => {
                let d = self.def(o.a);
                self.a.imm(d, o.x);
            }
            K::RefFunc => {
                let d = self.def(o.a);
                self.a.imm(d, self.inst.funcs[o.x as usize] as u64 + 1);
            }
            K::Copy => {
                let b = self.get(o.b);
                let d = self.def(o.a);
                self.a.mov(true, d, b);
            }
            K::I32WrapI64 | K::I64ExtendI32U => {
                let b = self.get(o.b);
                let d = self.def(o.a);
                self.a.mov(false, d, b);
            }
            K::I64ExtendI32S | K::I64Extend32S | K::I32Extend8S | K::I32Extend16S | K::I64Extend8S | K::I64Extend16S => {
                let b = self.get(o.b);
                let d = self.def(o.a);
                let (w, op): (bool, &[u8]) = match o.k {
                    K::I32Extend8S => (false, &[0x0f, 0xbe]),
                    K::I32Extend16S => (false, &[0x0f, 0xbf]),
                    K::I64Extend8S => (true, &[0x0f, 0xbe]),
                    K::I64Extend16S => (true, &[0x0f, 0xbf]),
                    _ => (true, &[0x63]),
                };
                // Bytes of registers above the fourth need the prefix; `eax` does without.
                self.a.mov(false, RAX, b);
                self.a.rr(0, w, op, d, RAX);
            }
            K::I32Eqz | K::I64Eqz => {
                let b = self.get(o.b);
                self.a.rr(0, o.k == K::I64Eqz, &[0x85], b, b);
                return self.condition(EQUAL, o, i);
            }
            K::I32Clz | K::I64Clz | K::I32Ctz | K::I64Ctz => {
                let (w, first) = (matches!(o.k, K::I64Clz | K::I64Ctz), matches!(o.k, K::I32Clz | K::I64Clz));
                let bits = if w { 64 } else { 32 };
                let b = self.get(o.b);
                // Without a bit the result is not defined; the flag tells.
                self.a.imm(RCX, if first { bits * 2 - 1 } else { bits });
                self.a.rr(0, w, &[0x0f, if first { 0xbd } else { 0xbc }], RAX, b);
                self.a.rr(0, w, &[0x0f, 0x40 | EQUAL], RAX, RCX);
                if first {
                    self.a.ri(false, 6, RAX, bits as i32 - 1);
                }
                let d = self.def(o.a);
                self.a.mov(false, d, RAX);
            }
            K::F32Neg | K::F64Neg | K::F32Abs | K::F64Abs => {
                let w = matches!(o.k, K::F64Neg | K::F64Abs);
                let b = self.get(o.b);
                let d = self.def(o.a);
                self.a.mov(w, d, b);
                // Turns the highest bit around, or clears it.
                self.a.rr(0, w, &[0x0f, 0xba], if matches!(o.k, K::F32Neg | K::F64Neg) { 7 } else { 6 }, d);
                self.a.0.push(if w { 63 } else { 31 });
            }
            K::F32Sqrt | K::F64Sqrt | K::F64PromoteF32 | K::F32DemoteF64 => {
                let from = matches!(o.k, K::F64Sqrt | K::F32DemoteF64);
                self.xmm(0, o.b, from);
                self.a.rr(if from { 0xf2 } else { 0xf3 }, false, &[0x0f, if matches!(o.k, K::F32Sqrt | K::F64Sqrt) { 0x51 } else { 0x5a }], 0, 0);
                self.from_xmm(o.a, matches!(o.k, K::F64Sqrt | K::F64PromoteF32));
            }
            K::I32DivS | K::I32DivU | K::I32RemS | K::I32RemU | K::I64DivS | K::I64DivU | K::I64RemS | K::I64RemU => self.divide(o),
            K::Select => {
                let (b, c, x) = (self.get(o.b), self.get(o.c), self.get(o.x as u16));
                self.a.mov(true, RAX, c);
                self.a.rr(0, false, &[0x85], x, x);
                self.a.rr(0, true, &[0x0f, 0x40 | NOT_EQUAL], RAX, b);
                let d = self.def(o.a);
                self.a.mov(true, d, RAX);
            }
            K::GlobalGet => {
                let d = self.def(o.a);
                self.a.imm(RAX, self.inst.globals[o.x as usize].v.as_ptr() as u64);
                self.a.rm(0, true, &[0x8b], d, RAX, 0);
            }
            K::GlobalSet => {
                let b = self.get(o.b);
                self.a.imm(RAX, self.inst.globals[o.x as usize].v.as_ptr() as u64);
                self.a.rm(0, true, &[0x89], b, RAX, 0);
            }
            K::MemorySize => {
                let d = self.def(o.a);
                self.a.mov(true, d, SIZE);
                self.a.rr(0, true, &[0xc1], 5, d);
                self.a.0.push(16);
            }
            K::Br => {
                self.flush(o.a as u32);
                let to = (o.x >> 32) as usize;
                if to <= i {
                    self.count();
                    self.a.0.extend([0x0f, 0x80 | NOT_EQUAL]);
                    self.jumps.push((self.a.0.len(), to));
                    self.a.d(0);
                    self.call(self.n.pause);
                }
                self.jump(to);
                self.forget();
            }
            K::BrIf | K::BrUnless => {
                let b = self.get(o.b);
                self.a.rr(0, false, &[0x85], b, b);
                self.jump_if(if o.k == K::BrIf { NOT_EQUAL } else { EQUAL }, o, i);
            }
            K::BrTable => {
                let from = o.x as u32 as usize;
                let n = (o.x >> 32) as usize;
                let to = &self.code.targets[from..=from + n];
                if to.iter().any(|t| *t as usize <= i) {
                    self.flush(NONE);
                    self.forget();
                    self.count();
                    self.a.0.extend([0x70 | NOT_EQUAL, 0]);
                    let at = self.a.0.len();
                    self.call(self.n.pause);
                    self.a.0[at - 1] = (self.a.0.len() - at) as u8;
                }
                let b = self.get(o.b);
                self.flush(o.a as u32);
                self.a.mov(false, RAX, b);
                self.a.imm(RCX, n as u64);
                self.a.rr(0, false, &[0x3b], RAX, RCX);
                self.a.rr(0, false, &[0x0f, 0x40 | ABOVE], RAX, RCX);
                // lea rcx, [the table]; movsxd rax, [rcx + rax * 4]; add rax, rcx; jmp rax
                self.a.0.extend([0x48, 0x8d, 0x0d, 9, 0, 0, 0, 0x48, 0x63, 0x04, 0x81, 0x48, 0x01, 0xc8, 0xff, 0xe0]);
                let table = self.a.0.len();
                for t in to {
                    self.tables.push((self.a.0.len(), table, *t as usize));
                    self.a.d(0);
                }
                self.forget();
            }
            K::Return => {
                // A single result may still be in a register, and nothing else is needed.
                if o.c == 1 {
                    let b = self.get(o.b);
                    self.a.rm(0, true, &[0x89], b, FP, 0);
                } else {
                    self.flush(o.b as u32 + o.c as u32);
                    if o.b != 0 {
                        for i in 0..o.c {
                            self.a.rm(0, true, &[0x8b], RAX, FP, Self::slot(o.b + i));
                            self.a.rm(0, true, &[0x89], RAX, FP, Self::slot(i));
                        }
                    }
                }
                self.a.ri(true, 0, RSP, 8);
                self.a.0.push(0xc3);
                self.forget();
            }
            K::Call => {
                self.flush(NONE);
                self.forget();
                let start = &self.n.starts[o.x as usize];
                self.a.rm(0, true, &[0x8d], FP, FP, Self::slot(o.a));
                self.a.imm(RAX, o.x);
                if start.get() == self.n.lazy {
                    self.a.imm(RCX, start.as_ptr() as u64);
                    self.a.rm(0, false, &[0xff], 2, RCX, 0);
                } else {
                    self.call(start.get());
                }
                self.a.rm(0, true, &[0x8d], FP, FP, -Self::slot(o.a));
            }
            K::CallImport => {
                self.note_frame();
                self.ask(o, import as *const () as usize);
                self.a.rr(0, false, &[0x85], RAX, RAX);
                self.trap_if(NOT_EQUAL, TRAP as u8);
                self.memory_again();
            }
            K::CallIndirect => {
                self.note_frame();
                self.ask(o, indirect as *const () as usize);
                self.a.rr(0, true, &[0x85], RAX, RAX);
                self.trap_if(EQUAL, TRAP as u8);
                self.memory_again();
                self.a.rm(0, true, &[0x8d], FP, FP, Self::slot(o.a));
                self.a.rr(0, false, &[0xff], 2, RAX);
                self.a.rm(0, true, &[0x8d], FP, FP, -Self::slot(o.a));
            }
            K::Unreachable => {
                self.trap(UNREACHABLE_);
                self.forget();
            }
            _ if self.simd_inline(o) => {}
            _ => self.step(o),
        }
        1
    }

    /// Loads a 128-bit vector from two frame words into `xmm_x` with `movups`.
    fn xmm_v(&mut self, x: u8, s: u16) {
        if let Some(i) = self.find(s) {
            self.spill(i);
        }
        if let Some(i) = self.find(s.wrapping_add(1)) {
            self.spill(i);
        }
        self.a.rm(0, false, &[0x0f, 0x10], x, FP, Self::slot(s));
    }
    /// Stores `xmm_x` to two frame words and forgets any 64-bit copies cached in `POOL`.
    fn store_v(&mut self, s: u16, x: u8) {
        self.drop_slot(s);
        self.drop_slot(s.wrapping_add(1));
        // Both words are new: an address that was checked in either of them is not there any more.
        if self.checked.is_some_and(|c| c.0 == s || c.0 == s.wrapping_add(1)) {
            self.checked = None;
        }
        self.a.rm(0, false, &[0x0f, 0x11], x, FP, Self::slot(s));
    }
    /// Emits inline SSE2/SSE4.1 code for simple SIMD operations; returns false to use `step`.
    fn simd_inline(&mut self, o: &Op) -> bool {
        // All ops below are pure SSE2 and preserve xmm0/xmm1 semantics lane-for-lane.
        let pp = match o.k {
            K::V128And => Some(0xdbu8),
            K::V128Or => Some(0xeb),
            K::V128Xor => Some(0xef),
            K::I8X16Add => Some(0xfc),
            K::I16X8Add => Some(0xfd),
            K::I32X4Add => Some(0xfe),
            K::I64X2Add => Some(0xd4),
            K::I8X16Sub => Some(0xf8),
            K::I16X8Sub => Some(0xf9),
            K::I32X4Sub => Some(0xfa),
            K::I64X2Sub => Some(0xfb),
            _ => None,
        };
        if let Some(op) = pp {
            self.xmm_v(0, o.b);
            self.xmm_v(1, o.c);
            self.a.rr(0x66, false, &[0x0f, op], 0, 1);
            self.store_v(o.a, 0);
            return true;
        }
        let fp = match o.k {
            K::F32X4Add => Some((0u8, 0x58u8)),
            K::F32X4Sub => Some((0, 0x5c)),
            K::F32X4Mul => Some((0, 0x59)),
            K::F32X4Div => Some((0, 0x5e)),
            K::F64X2Add => Some((0x66, 0x58)),
            K::F64X2Sub => Some((0x66, 0x5c)),
            K::F64X2Mul => Some((0x66, 0x59)),
            K::F64X2Div => Some((0x66, 0x5e)),
            _ => None,
        };
        if let Some((pre, op)) = fp {
            self.xmm_v(0, o.b);
            self.xmm_v(1, o.c);
            self.a.rr(pre, false, &[0x0f, op], 0, 1);
            self.store_v(o.a, 0);
            return true;
        }
        match o.k {
            K::V128Load if o.x < 1 << 30 => {
                let at = self.place(o.b, o.x, 16);
                self.a.mem(0, false, &[0x0f, 0x10], 0, at);
                self.drop_slot(o.a);
                self.drop_slot(o.a.wrapping_add(1));
                if self.checked.is_some_and(|c| c.0 == o.a || c.0 == o.a.wrapping_add(1)) {
                    self.checked = None;
                }
                self.a.rm(0, false, &[0x0f, 0x11], 0, FP, Self::slot(o.a));
                true
            }
            K::V128Store if o.x < 1 << 30 => {
                let at = self.place(o.b, o.x, 16);
                self.xmm_v(0, o.c);
                self.a.mem(0, false, &[0x0f, 0x11], 0, at);
                true
            }
            K::V128Andnot => {
                // pandn dst, src computes !dst & src: put b in dst and a in src for a & !b.
                self.xmm_v(0, o.c);
                self.xmm_v(1, o.b);
                self.a.rr(0x66, false, &[0x0f, 0xdf], 0, 1);
                self.store_v(o.a, 0);
                true
            }
            K::V128Not => {
                self.xmm_v(0, o.b);
                self.a.rr(0x66, false, &[0x0f, 0x76], 1, 1);
                self.a.rr(0x66, false, &[0x0f, 0xef], 0, 1);
                self.store_v(o.a, 0);
                true
            }
            K::I32X4Splat => {
                let r = self.get(o.b);
                self.a.rr(0x66, false, &[0x0f, 0x6e], 0, r);
                self.a.rr(0x66, false, &[0x0f, 0x70], 0, 0);
                self.a.0.push(0);
                self.store_v(o.a, 0);
                true
            }
            K::I32X4Mul if self.n.sse41 => {
                self.xmm_v(0, o.b);
                self.xmm_v(1, o.c);
                self.a.rr(0x66, false, &[0x0f, 0x38, 0x40], 0, 1);
                self.store_v(o.a, 0);
                true
            }
            _ => false,
        }
    }
    fn note_frame(&mut self) {
        self.a.rm(0, false, &[0xc7], 0, CTX, FRAME);
        self.a.d(self.code.frame as i32);
    }

    fn int(&mut self, what: Int, w: bool, with: bool, o: &Op) {
        let b = self.get(o.b);
        if with {
            // Constants of 32 bits come without a sign.
            let v = if w { o.x as i64 } else { o.x as i32 as i64 };
            let near = v == v as i32 as i64;
            if !near {
                self.a.imm(RCX, v as u64);
            }
            let d = self.def(o.a);
            match what {
                Int::Shift(n) => {
                    self.a.mov(w, d, b);
                    let by = v as u8 & if w { 63 } else { 31 };
                    self.a.rr(0, w, &[0xc1], n, d);
                    self.a.0.push(by);
                }
                Int::Mul if near => {
                    self.a.rr(0, w, &[0x69], d, b);
                    self.a.d(v as i32);
                }
                Int::Mul => {
                    self.a.mov(w, d, b);
                    self.a.rr(0, w, &[0x0f, 0xaf], d, RCX);
                }
                Int::Alu(op, _, n) => {
                    // In 32 bits the move also makes the upper half zero.
                    if d != b {
                        self.a.mov(w, d, b);
                    }
                    if near { self.a.ri(w, n, d, v as i32) } else { self.a.rr(0, w, &[op], d, RCX) }
                }
            }
            return;
        }
        let c = self.get(o.c);
        if let Int::Shift(n) = what {
            self.a.mov(false, RCX, c);
            let d = self.def(o.a);
            if d != b {
                self.a.mov(w, d, b);
            }
            self.a.rr(0, w, &[0xd3], n, d);
            return;
        }
        let d = self.def(o.a);
        let mut go = |to: u8, from: u8| match what {
            Int::Alu(op, ..) => self.a.rr(0, w, &[op], to, from),
            _ => self.a.rr(0, w, &[0x0f, 0xaf], to, from),
        };
        if d == b {
            go(d, c);
        } else if d != c {
            self.a.mov(w, d, b);
            let mut go = |to: u8, from: u8| match what {
                Int::Alu(op, ..) => self.a.rr(0, w, &[op], to, from),
                _ => self.a.rr(0, w, &[0x0f, 0xaf], to, from),
            };
            go(d, c);
        } else if !matches!(what, Int::Alu(_, true, _)) {
            go(d, b);
        } else {
            // d = b - d
            self.a.mov(w, RAX, b);
            self.a.rr(0, w, &[0x2b], RAX, c);
            self.a.mov(w, d, RAX);
        }
    }

    fn divide(&mut self, o: &Op) {
        let w = matches!(o.k, K::I64DivS | K::I64DivU | K::I64RemS | K::I64RemU);
        let signed = matches!(o.k, K::I32DivS | K::I32RemS | K::I64DivS | K::I64RemS);
        let rest = matches!(o.k, K::I32RemS | K::I32RemU | K::I64RemS | K::I64RemU);
        let (b, c) = (self.get(o.b), self.get(o.c));
        self.a.rr(0, w, &[0x85], c, c);
        self.trap_if(EQUAL, DIV_);
        self.a.mov(w, RAX, b);
        let mut done = None;
        if signed {
            // Dividing the lowest number by -1 does not fit, which the processor does not like.
            self.a.imm(RDX, 0);
            self.a.ri(w, 7, c, -1);
            self.a.0.extend([0x70 | NOT_EQUAL, 0]);
            let at = self.a.0.len();
            if rest {
                self.a.0.extend([0xeb, 0]);
                done = Some(self.a.0.len());
            } else {
                self.a.imm(RCX, if w { 1 << 63 } else { 1 << 31 });
                self.a.rr(0, w, &[0x3b], RAX, RCX);
                self.trap_if(EQUAL, OVER_);
            }
            self.a.0[at - 1] = (self.a.0.len() - at) as u8;
            // cdq, cqo
            if w {
                self.a.0.push(0x48);
            }
            self.a.0.push(0x99);
        } else {
            self.a.imm(RDX, 0);
        }
        self.a.rr(0, w, &[0xf7], if signed { 7 } else { 6 }, c);
        if let Some(at) = done {
            self.a.0[at - 1] = (self.a.0.len() - at) as u8;
        }
        let d = self.def(o.a);
        self.a.mov(w, d, if rest { RDX } else { RAX });
    }
}
