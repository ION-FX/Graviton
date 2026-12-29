//! Checks a function and translates it for the interpreter.
//!
//! WebAssembly works on a stack. Its height is known at every place, so each value gets a fixed
//! slot in the frame of the function: first the locals, then the stack. While translating, a value
//! can also stand for a local or a constant that has not been copied to its slot yet, which saves
//! most copies. Where paths meet, everything is in its slot.
use super::module::{err, FuncType, Module, Reader, Res};
use super::ops::ops;
use super::*;

/// One step: three slots and a constant, an offset or a target. For branches `a` is the first slot
/// that is not needed any more where they lead.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Op {
    pub k: K,
    pub a: u16,
    pub b: u16,
    pub c: u16,
    pub x: u64,
}

macro_rules! names { (
    int { $($i:ident $ic:ident $_a:literal $_b:ident $_c:ident ($_d:ident, $_e:ident) $_f:expr;)* }
    cmp { $($c:ident $cc:ident $cb:ident $cbc:ident $_g:literal $_h:ident $_i:tt $_j:ident;)* }
    cmp64 { $($d:ident $dc:ident $_k:literal $_l:ident $_m:tt $_n:ident $_o:ident;)* }
    flt { $($f:ident $_p:literal $_q:ident $_r:ident ($_s:ident, $_t:ident) $_u:expr;)* }
    fcmp { $($g:ident $_v:literal $_w:ident $_x:ident $_y:tt;)* }
    un { $($u:ident $_z:literal $_a1:ident $_a2:ident $_a3:ident ($_a4:ident) $_a5:expr;)* }
    same { $($_b1:literal $_b2:ident $_b3:ident;)* }
    div { $($v:ident $_c1:literal $_c2:ident $_c3:ident ($_c4:ident, $_c5:ident) $_c6:expr;)* }
    trunc { $($t:ident $_d1:literal $_d2:ident $_d3:ident $_d4:ident ($_d5:ident) $_d6:expr, $_d7:expr;)* }
    load { $($l:ident $_e1:literal $_e2:ident $_e3:ident $_e4:ident;)* }
    store { $($s:ident $_f1:literal $_f2:ident $_f3:ident;)* }
    other { $($o:ident)* }
    simd { $($_sd:ident)* }
) => {
    #[derive(Clone, Copy, PartialEq, Debug)]
    #[repr(u16)]
    pub enum K { $($i, $ic,)* $($c, $cc, $cb, $cbc,)* $($d, $dc,)* $($f,)* $($g,)* $($u,)* $($v,)* $($t,)* $($l,)* $($s,)* $($o,)* $($_sd,)* }
} }
ops!(names);

/// What a plain operation takes and gives.
enum Plain {
    /// Both operands have this type; with a constant as the second one there is another operation.
    Two { k: K, with: Option<K>, ty: u8, out: u8 },
    One { k: K, ty: u8, out: u8 },
    Same { ty: u8, out: u8 },
    Load { k: K, out: u8, size: u32 },
    Store { k: K, ty: u8, size: u32 },
}

macro_rules! tables { (
    int { $($i:ident $ic:ident $in:literal $it:ident $_c:ident ($_d:ident, $_e:ident) $_f:expr;)* }
    cmp { $($c:ident $cc:ident $cb:ident $cbc:ident $cn:literal $_h:ident $_i:tt $cv:ident;)* }
    cmp64 { $($d:ident $dc:ident $dn:literal $_l:ident $_m:tt $dv:ident $dvc:ident;)* }
    flt { $($f:ident $fn:literal $ft:ident $_r:ident ($_s:ident, $_t:ident) $_u:expr;)* }
    fcmp { $($g:ident $gn:literal $gt:ident $_x:ident $_y:tt;)* }
    un { $($u:ident $un:literal $ut:ident $uo:ident $_a3:ident ($_a4:ident) $_a5:expr;)* }
    same { $($sn:literal $sa:ident $so:ident;)* }
    div { $($v:ident $vn:literal $vt:ident $_c3:ident ($_c4:ident, $_c5:ident) $_c6:expr;)* }
    trunc { $($t:ident $tn:literal $tt:ident $to:ident $_d4:ident ($_d5:ident) $_d6:expr, $_d7:expr;)* }
    load { $($l:ident $ln:literal $lo:ident $lm:ident $_e4:ident;)* }
    store { $($s:ident $wn:literal $wt:ident $wm:ident;)* }
    other { $($_o:ident)* }
    simd { $($_sd:ident)* }
) => {
    fn plain(op: u32) -> Option<Plain> {
        Some(match op {
            $($in => Plain::Two { k: K::$i, with: Some(K::$ic), ty: $it, out: $it },)*
            $($cn => Plain::Two { k: K::$c, with: Some(K::$cc), ty: I32, out: I32 },)*
            $($dn => Plain::Two { k: K::$d, with: Some(K::$dc), ty: I64, out: I32 },)*
            $($fn => Plain::Two { k: K::$f, with: None, ty: $ft, out: $ft },)*
            $($gn => Plain::Two { k: K::$g, with: None, ty: $gt, out: I32 },)*
            $($vn => Plain::Two { k: K::$v, with: None, ty: $vt, out: $vt },)*
            $($un => Plain::One { k: K::$u, ty: $ut, out: $uo },)*
            $($tn => Plain::One { k: K::$t, ty: $tt, out: $to },)*
            $($sn => Plain::Same { ty: $sa, out: $so },)*
            $($ln => Plain::Load { k: K::$l, out: $lo, size: std::mem::size_of::<$lm>() as u32 },)*
            $($wn => Plain::Store { k: K::$s, ty: $wt, size: std::mem::size_of::<$wm>() as u32 },)*
            _ => return None,
        })
    }
    /// The comparison that is true when this one is not.
    fn opposite(k: K) -> Option<K> {
        Some(match k {
            $(K::$c => K::$cv,)*
            $(K::$cc => with_constant(K::$cv),)*
            $(K::$d => K::$dv, K::$dc => K::$dvc,)*
            _ => return None,
        })
    }
    fn with_constant(k: K) -> K {
        match k { $(K::$c => K::$cc,)* _ => k }
    }
    /// The same comparison together with a branch.
    fn branch(k: K) -> Option<K> {
        Some(match k { $(K::$c => K::$cb, K::$cc => K::$cbc,)* _ => return None })
    }
} }
ops!(tables);

pub struct Code {
    pub ops: Box<[Op]>,
    /// Slots (64-bit words) the frame needs, and how many words are parameters and all locals.
    pub frame: u32,
    pub params: u32,
    pub locals: u32,
    /// Targets of `br_table`.
    pub targets: Box<[u32]>,
    /// 16-byte masks of `i8x16.shuffle`, referred to by `Op::x`.
    pub shuffles: Box<[[u8; 16]]>,
}

#[derive(Clone, Copy, PartialEq)]
enum At {
    /// In its own slot.
    Own,
    Local(u16),
    Const(u64),
}

#[derive(PartialEq)]
enum What {
    Func,
    Block,
    Loop,
    If,
    Else,
}
struct Ctl {
    what: What,
    params: Vec<u8>,
    results: Vec<u8>,
    /// Height of the stack below the parameters.
    height: usize,
    start: usize,
    /// Operations and entries of `targets` that lead to the end.
    ends: Vec<usize>,
    end_targets: Vec<usize>,
    /// The branch around the first half of an `if`.
    other: Option<usize>,
    /// Never reached, so there is no code for it.
    dead: bool,
    /// After a jump: whatever is taken from the stack is there.
    any: bool,
}

const LEFT: &str = "type mismatch: values remaining on stack at end of block";
/// Any type, in code that is never reached.
const ANY: u8 = 0;

struct Gen<'a> {
    m: &'a Module,
    r: Reader<'a>,
    locals: Vec<u8>,
    /// Physical 64-bit word slot of each local's first word.
    local_base: Vec<u16>,
    local_words: usize,
    st: Vec<(At, u8)>,
    /// Physical word slot of stack height `i` (`slot_at[0] == local_words`).
    slot_at: Vec<usize>,
    most_words: usize,
    shuffles: Vec<[u8; 16]>,
    ctl: Vec<Ctl>,
    ops: Vec<Op>,
    targets: Vec<u32>,
    most: usize,
    /// The last operation, if all it did was to put a value on top of the stack.
    last: Option<usize>,
}

/// Number of 64-bit words a value of type `ty` occupies on the frame.
#[inline]
fn words(ty: u8) -> usize {
    if ty == V128 { 2 } else { 1 }
}

pub fn compile(m: &Module, i: usize) -> Res<Code> {
    let t = m.types[m.funcs[m.imported as usize + i] as usize].clone();
    let b = m.bodies[i].clone();
    let mut r = Reader { b: &m.bytes, at: b.start, end: b.end };
    let mut locals = t.params.to_vec();
    let param_words = t.params.iter().map(|t| words(*t)).sum::<usize>();
    for _ in 0..r.u32()? {
        let n = r.u32()? as usize;
        let ty = r.value_type()?;
        if locals.len() + n > 50_000 {
            return err("too many locals");
        }
        locals.extend(std::iter::repeat_n(ty, n));
    }
    if locals.iter().map(|t| words(*t)).sum::<usize>() > 60_000 {
        return err("too many locals");
    }
    let mut local_base = Vec::with_capacity(locals.len());
    let mut w = 0usize;
    for ty in &locals {
        local_base.push(w as u16);
        w += words(*ty);
    }
    let local_words = w;
    let mut g = Gen { m, r, locals, local_base, local_words, st: vec![], slot_at: vec![local_words], most_words: local_words, shuffles: vec![], ctl: vec![], ops: vec![], targets: vec![], most: 0, last: None };
    g.ctl.push(Ctl { what: What::Func, params: vec![], results: t.results.to_vec(), height: 0, start: 0, ends: vec![], end_targets: vec![], other: None, dead: false, any: false });
    while !g.ctl.is_empty() {
        g.instruction()?;
    }
    if g.r.at != g.r.end {
        return err("operators remaining after end of function");
    }
    let frame = g.most_words.max(local_words + g.most + 1) + 4;
    if frame > u16::MAX as usize {
        return err("function too large");
    }
    Ok(Code { ops: g.ops.into(), frame: frame as u32, params: param_words as u32, locals: local_words as u32, targets: g.targets.into(), shuffles: g.shuffles.into() })
}

impl Gen<'_> {
    fn slot(&self, at: usize) -> u16 {
        self.slot_at.get(at).copied().unwrap_or(self.local_words + at) as u16
    }
    fn emit(&mut self, k: K, a: u16, b: u16, c: u16, x: u64) -> usize {
        self.last = None;
        self.ops.push(Op { k, a, b, c, x });
        self.ops.len() - 1
    }
    /// An operation whose only effect is the value on top of the stack.
    fn give(&mut self, k: K, b: u16, c: u16, x: u64, ty: u8) {
        let i = self.emit(k, self.slot(self.st.len()), b, c, x);
        self.last = Some(i);
        self.push(At::Own, ty);
    }
    fn push(&mut self, at: At, ty: u8) {
        let prev = self.slot_at[self.st.len()];
        self.st.push((at, ty));
        let next = prev + words(ty);
        if self.slot_at.len() <= self.st.len() {
            self.slot_at.push(next);
        } else {
            self.slot_at[self.st.len()] = next;
        }
        self.most_words = self.most_words.max(next);
        self.most = self.most.max(self.st.len());
    }
    fn dead(&self) -> bool {
        self.ctl.last().is_some_and(|c| c.dead)
    }
    /// Takes the top of the stack, which has to have this type.
    fn pop(&mut self, want: u8) -> Res<(At, u8)> {
        let c = self.ctl.last().unwrap();
        if self.st.len() == c.height {
            return if c.any { Ok((At::Own, want)) } else { err("type mismatch: nothing on the stack") };
        }
        let v = self.st.pop().unwrap();
        if v.1 != want && want != ANY && v.1 != ANY {
            return err("type mismatch");
        }
        Ok(v)
    }
    /// The slot where a value that was at height `at` can be read.
    fn read(&mut self, v: At, at: usize) -> u16 {
        match v {
            At::Own => self.slot(at),
            At::Local(l) => l,
            At::Const(x) => {
                let s = self.slot(at);
                self.emit(K::Const, s, 0, 0, x);
                s
            }
        }
    }
    fn put(&mut self, v: At, at: usize, to: u16, ty: u8) {
        let wide = ty == V128;
        match v {
            At::Own if self.slot(at) == to => {}
            At::Own => {
                let s = self.slot(at);
                _ = self.emit(K::Copy, to, s, 0, 0);
                if wide { _ = self.emit(K::Copy, to.wrapping_add(1), s.wrapping_add(1), 0, 0); }
            }
            At::Local(l) => {
                _ = self.emit(K::Copy, to, l, 0, 0);
                if wide { _ = self.emit(K::Copy, to.wrapping_add(1), l.wrapping_add(1), 0, 0); }
            }
            At::Const(x) => {
                _ = self.emit(K::Const, to, 0, 0, x);
                if wide { _ = self.emit(K::Const, to.wrapping_add(1), 0, 0, 0); }
            }
        }
        self.most_words = self.most_words.max(to as usize + if wide { 2 } else { 1 });
    }
    /// Puts the values from a height on into their slots.
    fn settle(&mut self, from: usize) {
        for i in from..self.st.len() {
            if self.st[i].0 != At::Own {
                self.put(self.st[i].0, i, self.slot(i), self.st[i].1);
                self.st[i].0 = At::Own;
            }
        }
        self.most = self.most.max(self.st.len());
        self.most_words = self.most_words.max(self.slot_at[self.st.len()]);
    }
    /// The rest of the block is never reached.
    fn stop(&mut self) {
        let c = self.ctl.last_mut().unwrap();
        (c.dead, c.any) = (true, true);
        self.st.truncate(c.height);
        self.last = None;
    }
    fn types(&mut self, l: &[u8]) -> Res<()> {
        l.iter().rev().try_for_each(|t| self.pop(*t).map(|_| ()))
    }
    fn give_all(&mut self, l: &[u8]) {
        l.iter().for_each(|t| self.push(At::Own, *t));
    }

    fn block_type(&mut self) -> Res<(Vec<u8>, Vec<u8>)> {
        let mut peek = self.r;
        match peek.byte()? {
            0x40 => {
                self.r = peek;
                Ok((vec![], vec![]))
            }
            I32 | I64 | F32 | F64 | V128 | FUNCREF | EXTERNREF => {
                self.r = peek;
                Ok((vec![], vec![self.m.bytes_at(peek.at - 1)]))
            }
            _ => {
                let i = self.r.i33()?;
                let t = usize::try_from(i).ok().and_then(|i| self.m.types.get(i)).ok_or("unknown type")?;
                Ok((t.params.to_vec(), t.results.to_vec()))
            }
        }
    }
    fn enter(&mut self, what: What, other: Option<usize>, t: (Vec<u8>, Vec<u8>)) -> Res<()> {
        self.types(&t.0)?;
        let height = self.st.len();
        self.give_all(&t.0);
        self.last = None;
        let dead = self.dead();
        self.ctl.push(Ctl { what, params: t.0, results: t.1, height, start: self.ops.len(), ends: vec![], end_targets: vec![], other, dead, any: false });
        Ok(())
    }

    /// Takes a condition off the stack. If a comparison made it just now, that is taken back and
    /// becomes part of the branch, which is returned; it is taken if the condition is `on`.
    fn condition(&mut self, on: bool) -> Res<Op> {
        let (v, _) = self.pop(I32)?;
        let at = self.st.len();
        if let (Some(i), At::Own) = (self.last, v) {
            let o = self.ops[i];
            if o.a == self.slot(at) && i + 1 == self.ops.len() {
                let k = if on { Some(o.k) } else { opposite(o.k) };
                if let Some(k) = k.and_then(branch) {
                    self.ops.pop();
                    self.last = None;
                    return Ok(Op { k, ..o });
                }
                if o.k == K::I32Eqz {
                    self.ops.pop();
                    self.last = None;
                    return Ok(Op { k: if on { K::BrUnless } else { K::BrIf }, a: 0, b: o.b, c: 0, x: 0 });
                }
            }
        }
        let b = self.read(v, at);
        Ok(Op { k: if on { K::BrIf } else { K::BrUnless }, a: 0, b, c: 0, x: 0 })
    }
    /// A branch leads to its target in the upper half of `x`; the lower half can be a constant.
    fn aim(&mut self, i: usize, to: usize) {
        self.ops[i].x = self.ops[i].x & 0xffff_ffff | (to as u64) << 32;
    }

    fn label(&self, depth: u32) -> Res<usize> {
        (self.ctl.len() - 1).checked_sub(depth as usize).ok_or("unknown label".into())
    }
    fn label_types(&self, l: usize) -> Vec<u8> {
        let c = &self.ctl[l];
        if c.what == What::Loop { c.params.clone() } else { c.results.clone() }
    }
    /// Whether the values for a label already are where it expects them.
    fn in_place(&self, l: usize, n: usize) -> bool {
        l > 0 && (n == 0 || self.st.len() - n == self.ctl[l].height && self.st[self.st.len() - n..].iter().all(|v| v.0 == At::Own))
    }
    fn lead(&mut self, i: usize, l: usize) {
        if self.ctl[l].what == What::Loop {
            self.aim(i, self.ctl[l].start);
        } else {
            self.ctl[l].ends.push(i);
        }
    }
    /// Moves the values for a label and goes there.
    fn go(&mut self, l: usize, n: usize) {
        let from = self.st.len() - n;
        if l == 0 {
            if n == 1 && self.st[from].1 != V128 {
                let b = self.read(self.st[from].0, from);
                self.emit(K::Return, 0, b, 1, 0);
            } else {
                // Move values to their stack slots without changing `st`, which `br_table`
                // consults again between building stubs.
                for i in from..self.st.len() {
                    let ty = self.st[i].1;
                    self.put(self.st[i].0, i, self.slot(i), ty);
                }
                let b = self.slot(from);
                let count = self.slot(self.st.len()) - b;
                self.emit(K::Return, 0, b, count, 0);
            }
            return;
        }
        // The values go where the code behind the label reads them: from its height on, each as
        // wide as its type. What is under them on the stack now may be wider or narrower, so the
        // slots of those heights are not the ones.
        let mut to = self.slot(self.ctl[l].height);
        for i in 0..n {
            let (v, ty) = self.st[from + i];
            self.put(v, from + i, to, ty);
            to = to.wrapping_add(words(ty) as u16);
        }
        let i = self.emit(K::Br, to, 0, 0, 0);
        self.lead(i, l);
    }

    fn memory(&self) -> Res<()> {
        if self.m.mems.is_empty() { err("unknown memory") } else { Ok(()) }
    }
    fn table(&mut self) -> Res<(u16, u8)> {
        let i = self.r.u32()?;
        let ty = self.m.tables.get(i as usize).ok_or("unknown table")?.0.ty;
        // An operation has 16 bits for its table. A number that does not fit must not turn into
        // that of another table, which may hold values of the other type.
        Ok((u16::try_from(i).map_err(|_| "too many tables")?, ty))
    }
    /// Takes values off the stack and returns the slots they can be read from.
    fn take<const N: usize>(&mut self, t: [u8; N]) -> Res<[u16; N]> {
        let mut v = [(At::Own, 0); N];
        for i in (0..N).rev() {
            v[i] = (self.pop(t[i])?.0, self.st.len());
        }
        // Constants go to the slots of the values themselves, which nobody else uses.
        self.most = self.most.max(self.st.len() + N);
        while self.slot_at.len() <= self.st.len() + N {
            let l = *self.slot_at.last().unwrap();
            self.slot_at.push(l + 2);
        }
        self.most_words = self.most_words.max(self.slot_at[self.st.len() + N]);
        Ok(v.map(|(a, at)| self.read(a, at)))
    }

    fn instruction(&mut self) -> Res<()> {
        let mut op = self.r.byte()? as u32;
        if op == 0xfc {
            op = 0x100 + self.r.u32()?.min(255);
        }
        // Code that is never reached is checked, but leaves nothing behind.
        let (dead, n) = (self.dead(), self.ops.len());
        let r = self.translate(op);
        if dead && self.dead() {
            self.ops.truncate(n);
            self.last = None;
        }
        r
    }

    fn translate(&mut self, op: u32) -> Res<()> {
        if let Some(p) = plain(op) {
            return self.plain(p);
        }
        match op {
            0x00 => {
                self.emit(K::Unreachable, 0, 0, 0, 0);
                self.stop();
            }
            0x01 => {}
            0x02 | 0x03 => {
                let t = self.block_type()?;
                self.settle(0);
                self.enter(if op == 2 { What::Block } else { What::Loop }, None, t)?;
            }
            0x04 => {
                let t = self.block_type()?;
                let o = self.condition(false)?;
                self.settle(0);
                let i = self.emit(o.k, self.slot(self.st.len()), o.b, o.c, o.x);
                self.enter(What::If, Some(i), t)?;
            }
            0x05 => {
                let c = self.ctl.last().unwrap();
                if c.what != What::If {
                    return err("else without if");
                }
                let (l, results) = (self.ctl.len() - 1, c.results.clone());
                self.finish(&results)?;
                let live = !self.dead();
                if live {
                    let i = self.emit(K::Br, self.slot(self.st.len()), 0, 0, 0);
                    self.ctl[l].ends.push(i);
                }
                self.last = None;
                let to = self.ops.len();
                let below = l > 0 && self.ctl[l - 1].dead;
                let c = &mut self.ctl[l];
                (c.what, c.dead, c.any) = (What::Else, below, false);
                let (i, params, height) = (c.other.take(), c.params.clone(), c.height);
                if let Some(i) = i.filter(|_| !below) {
                    self.aim(i, to);
                }
                self.st.truncate(height);
                self.give_all(&params);
            }
            0x0b => {
                let c = self.ctl.last().unwrap();
                let results = c.results.clone();
                if c.what == What::If && c.params != c.results {
                    return err("type mismatch: if without else has to keep the types");
                }
                if c.what == What::Func {
                    let dead = self.dead();
                    let n = results.len();
                    self.types_stay(&results)?;
                    if self.st.len() != n {
                        return err(LEFT);
                    }
                    if !dead {
                        self.go(0, n);
                    }
                    self.ctl.pop();
                    return Ok(());
                }
                self.finish(&results)?;
                let c = self.ctl.pop().unwrap();
                self.last = None;
                let below = self.dead();
                let to = self.ops.len();
                if !below {
                    for i in c.ends.iter().copied().chain(c.other) {
                        self.aim(i, to);
                    }
                    for i in c.end_targets {
                        self.targets[i] = to as u32;
                    }
                }
                self.st.truncate(c.height);
                self.give_all(&results);
            }
            0x0c => {
                let d = self.r.u32()?;
                let l = self.label(d)?;
                let t = self.label_types(l);
                self.types_stay(&t)?;
                if !self.dead() {
                    self.go(l, t.len());
                }
                self.stop();
            }
            0x0d => {
                let d = self.r.u32()?;
                let l = self.label(d)?;
                let t = self.label_types(l);
                let (n, under) = (t.len(), self.st.len().saturating_sub(1));
                // If the values are at the right height, they can go to their slots for good.
                if l > 0 && (n == 0 || under == self.ctl[l].height + n) {
                    let o = self.condition(true)?;
                    self.types_stay(&t)?;
                    self.name(&t);
                    if self.dead() {
                        return Ok(());
                    }
                    self.settle(under - n);
                    let i = self.emit(o.k, self.slot(self.ctl[l].height + n), o.b, o.c, o.x);
                    self.lead(i, l);
                    return Ok(());
                }
                // Otherwise they move only if the branch is taken: go around that if it is not.
                let o = self.condition(false)?;
                self.types_stay(&t)?;
                self.name(&t);
                if self.dead() {
                    return Ok(());
                }
                let i = self.emit(o.k, self.slot(self.st.len()), o.b, o.c, o.x);
                self.go(l, n);
                self.aim(i, self.ops.len());
                self.last = None;
            }
            0x0e => self.br_table()?,
            0x0f => {
                let t = self.ctl[0].results.clone();
                self.types_stay(&t)?;
                if !self.dead() {
                    self.go(0, t.len());
                }
                self.stop();
            }
            0x10 => {
                let f = self.r.u32()?;
                let t = self.m.type_of(f)?.clone();
                self.call(&t, |g, base| {
                    if f < g.m.imported { g.emit(K::CallImport, base, 0, 0, f as u64) } else { g.emit(K::Call, base, 0, 0, (f - g.m.imported) as u64) };
                })?;
            }
            0x11 => {
                let ty = self.r.u32()?;
                let t = self.m.types.get(ty as usize).ok_or("unknown type")?.clone();
                let (tab, rt) = self.table()?;
                if rt != FUNCREF {
                    return err("type mismatch: a table of functions is needed");
                }
                let (v, _) = self.pop(I32)?;
                let at = self.st.len();
                // The number of the function has to survive the arguments going to their slots.
                self.most = self.most.max(at + 1);
                let b = self.read(v, at);
                self.call(&t, |g, base| _ = g.emit(K::CallIndirect, base, b, tab, ty as u64))?;
            }
            0x1a => _ = self.pop(ANY)?,
            0x1b | 0x1c => {
                let mut want = ANY;
                if op == 0x1c {
                    if self.r.u32()? != 1 {
                        return err("invalid result arity");
                    }
                    want = self.r.value_type()?;
                }
                let at = self.st.len();
                self.most = self.most.max(at);
                let (c, _) = self.pop(I32)?;
                let c = (c, self.st.len());
                let b = self.pop(want)?;
                let b = (b, self.st.len());
                let a = self.pop(if want == ANY { b.0 .1 } else { want })?;
                let a = (a, self.st.len());
                let ty = if want != ANY { want } else if a.0 .1 != ANY { a.0 .1 } else { b.0 .1 };
                if want == ANY && matches!(ty, FUNCREF | EXTERNREF) {
                    return err("type mismatch: select without a type cannot take references");
                }
                let (a, b, c) = (self.read(a.0 .0, a.1), self.read(b.0 .0, b.1), self.read(c.0, c.1));
                let k = if ty == V128 { K::SelectV } else { K::Select };
                self.give(k, a, b, c as u64, ty);
            }
            0x20 => {
                let (i, t) = self.local()?;
                self.push(At::Local(i), t);
            }
            0x21 | 0x22 => {
                let (i, t) = self.local()?;
                let (v, _) = self.pop(t)?;
                let at = self.st.len();
                let last = self.last;
                // Who still means the old value gets a copy of it.
                for j in 0..at {
                    if self.st[j].0 == At::Local(i) {
                        self.put(At::Local(i), j, self.slot(j), t);
                        self.st[j].0 = At::Own;
                    }
                }
                match last {
                    Some(l) if v == At::Own && l + 1 == self.ops.len() && self.ops[l].a == self.slot(at) => {
                        self.ops[l].a = i;
                        self.last = None;
                    }
                    _ if v == At::Local(i) => {}
                    _ => self.put(v, at, i, t),
                }
                if op == 0x22 {
                    self.push(At::Local(i), t);
                }
            }
            0x23 | 0x24 => {
                let i = self.r.u32()?;
                let g = *self.m.globals.get(i as usize).ok_or("unknown global")?;
                if op == 0x23 {
                    if g.ty == V128 {
                        self.give(K::GlobalGetV, 0, 0, i as u64, V128);
                    } else {
                        self.give(K::GlobalGet, 0, 0, i as u64, g.ty);
                    }
                } else if !g.mutable {
                    return err("global is immutable");
                } else if g.ty == V128 {
                    let [v] = self.take([g.ty])?;
                    self.emit(K::GlobalSetV, 0, v, 0, i as u64);
                } else {
                    let [v] = self.take([g.ty])?;
                    self.emit(K::GlobalSet, 0, v, 0, i as u64);
                }
            }
            0x25 => {
                let (t, ty) = self.table()?;
                let [i] = self.take([I32])?;
                self.give(K::TableGet, i, t, 0, ty);
            }
            0x26 => {
                let (t, ty) = self.table()?;
                let [i, v] = self.take([I32, ty])?;
                self.emit(K::TableSet, t, i, v, 0);
            }
            0x3f | 0x40 => {
                self.memory()?;
                if self.r.byte()? != 0 {
                    return err("zero byte expected");
                }
                if op == 0x3f {
                    self.give(K::MemorySize, 0, 0, 0, I32);
                } else {
                    let [n] = self.take([I32])?;
                    self.give(K::MemoryGrow, n, 0, 0, I32);
                }
            }
            0x41 => {
                let v = self.r.i32()?;
                self.push(At::Const(v as u32 as u64), I32);
            }
            0x42 => {
                let v = self.r.i64()?;
                self.push(At::Const(v as u64), I64);
            }
            0x43 => {
                let v = u32::from_le_bytes(self.r.fixed()?);
                self.push(At::Const(v as u64), F32);
            }
            0x44 => {
                let v = u64::from_le_bytes(self.r.fixed()?);
                self.push(At::Const(v), F64);
            }
            0xd0 => {
                let t = self.r.ref_type()?;
                self.push(At::Const(0), t);
            }
            0xd1 => {
                let (v, t) = self.pop(ANY)?;
                if !matches!(t, FUNCREF | EXTERNREF | ANY) {
                    return err("type mismatch: a reference is needed");
                }
                let b = self.read(v, self.st.len());
                self.give(K::I64Eqz, b, 0, 0, I32);
            }
            0xd2 => {
                let f = self.r.u32()?;
                self.m.type_of(f)?;
                if !self.m.named.get(f as usize).is_some_and(|n| *n) {
                    return err("undeclared function reference");
                }
                self.give(K::RefFunc, 0, 0, f as u64, FUNCREF);
            }
            0x108 => {
                let d = self.r.u32()?;
                if self.r.byte()? != 0 {
                    return err("zero byte expected");
                }
                self.memory()?;
                self.segment(d)?;
                let [a, b, c] = self.take([I32, I32, I32])?;
                self.emit(K::MemoryInit, a, b, c, d as u64);
            }
            0x109 => {
                let d = self.r.u32()?;
                self.segment(d)?;
                self.emit(K::DataDrop, 0, 0, 0, d as u64);
            }
            0x10a | 0x10b => {
                for _ in 0..if op == 0x10a { 2 } else { 1 } {
                    if self.r.byte()? != 0 {
                        return err("zero byte expected");
                    }
                }
                self.memory()?;
                let [a, b, c] = self.take([I32, I32, I32])?;
                self.emit(if op == 0x10a { K::MemoryCopy } else { K::MemoryFill }, a, b, c, 0);
            }
            0x10c => {
                let e = self.r.u32()?;
                let (t, ty) = self.table()?;
                match self.m.elems.get(e as usize) {
                    None => return err("unknown elem segment"),
                    Some(e) if e.ty != ty => return err("type mismatch"),
                    _ => {}
                }
                let [a, b, c] = self.take([I32, I32, I32])?;
                self.emit(K::TableInit, a, b, c, (t as u64) << 32 | e as u64);
            }
            0x10d => {
                let e = self.r.u32()?;
                if e as usize >= self.m.elems.len() {
                    return err("unknown elem segment");
                }
                self.emit(K::ElemDrop, 0, 0, 0, e as u64);
            }
            0x10e => {
                let ((to, a), (from, b)) = (self.table()?, self.table()?);
                if a != b {
                    return err("type mismatch");
                }
                let [a, b, c] = self.take([I32, I32, I32])?;
                self.emit(K::TableCopy, a, b, c, (to as u64) << 32 | from as u64);
            }
            0x10f => {
                let (t, ty) = self.table()?;
                let [v, n] = self.take([ty, I32])?;
                self.give(K::TableGrow, v, n, t as u64, I32);
            }
            0x110 => {
                let (t, _) = self.table()?;
                self.give(K::TableSize, 0, 0, t as u64, I32);
            }
            0x111 => {
                let (t, ty) = self.table()?;
                let [a, v, n] = self.take([I32, ty, I32])?;
                self.emit(K::TableFill, a, v, n, t as u64);
            }
            0xfd => {
                let sub = self.r.u32()?;
                self.simd_instr(sub)?;
            }
            _ => return Err(format!("illegal opcode {op:#x}")),
        }
        Ok(())
    }

    /// Like `types`, but the values stay.
    fn types_stay(&mut self, l: &[u8]) -> Res<()> {
        let st = self.st.clone();
        self.types(l)?;
        let (h, n) = (self.st.len(), st.len());
        self.st = st;
        if h + l.len() > n {
            // What is missing may be anything.
            let c = self.ctl.last().unwrap().height;
            let more = h + l.len() - n;
            self.st.splice(c..c, std::iter::repeat_n((At::Own, ANY), more));
            self.slot_at.truncate(1);
            for (_, t) in &self.st {
                let next = self.slot_at.last().copied().unwrap_or(self.local_words) + words(*t);
                self.slot_at.push(next);
            }
        }
        Ok(())
    }
    /// From here on the values on top have these types, even if anything was fine before.
    fn name(&mut self, l: &[u8]) {
        let n = self.st.len() - l.len();
        self.st[n..].iter_mut().zip(l).for_each(|(v, t)| v.1 = *t);
    }
    /// The end of a block: exactly its results have to be there.
    fn finish(&mut self, results: &[u8]) -> Res<()> {
        self.types_stay(results)?;
        let h = self.ctl.last().unwrap().height;
        if self.st.len() != h + results.len() {
            return err(LEFT);
        }
        if !self.dead() {
            self.settle(h);
        }
        Ok(())
    }
    fn local(&mut self) -> Res<(u16, u8)> {
        let i = self.r.u32()?;
        self.locals.get(i as usize).map(|t| (self.local_base[i as usize], *t)).ok_or("unknown local".into())
    }
    fn segment(&self, d: u32) -> Res<()> {
        match self.m.data_count {
            None => err("data count section required"),
            Some(n) if d >= n => err("unknown data segment"),
            _ => Ok(()),
        }
    }

    fn call(&mut self, t: &FuncType, go: impl FnOnce(&mut Self, u16)) -> Res<()> {
        let n = t.params.len();
        self.types_stay(&t.params)?;
        let from = self.st.len() - n;
        self.settle(from);
        go(self, self.slot(from));
        self.st.truncate(from);
        self.give_all(&t.results);
        self.last = None;
        Ok(())
    }

    fn br_table(&mut self) -> Res<()> {
        let n = self.r.u32()? as usize;
        if n > self.r.end - self.r.at {
            return err("length out of bounds");
        }
        let labels = (0..=n).map(|_| self.r.u32().and_then(|d| self.label(d))).collect::<Res<Vec<_>>>()?;
        let (v, _) = self.pop(I32)?;
        let at = self.st.len();
        self.most = self.most.max(at + 1);
        let b = self.read(v, at);
        let arity = self.label_types(labels[n]).len();
        for &l in &labels {
            let t = self.label_types(l);
            if t.len() != arity {
                return err("type mismatch: labels with different numbers of values");
            }
            self.types_stay(&t)?;
        }
        if self.dead() {
            self.stop();
            return Ok(());
        }
        let first = self.targets.len();
        self.targets.resize(first + n + 1, 0);
        self.emit(K::BrTable, self.slot(self.st.len()), b, 0, (n as u64) << 32 | first as u64);
        let mut stubs: Vec<(usize, u32)> = vec![];
        for (i, &l) in labels.iter().enumerate() {
            if self.in_place(l, arity) {
                if self.ctl[l].what == What::Loop {
                    self.targets[first + i] = self.ctl[l].start as u32;
                } else {
                    self.ctl[l].end_targets.push(first + i);
                }
                continue;
            }
            // Where values have to move, or the function ends, there is a bit of code first.
            let to = match stubs.iter().find(|s| s.0 == l) {
                Some(s) => s.1,
                None => {
                    let to = self.ops.len() as u32;
                    self.go(l, arity);
                    stubs.push((l, to));
                    to
                }
            };
            self.targets[first + i] = to;
        }
        self.stop();
        Ok(())
    }

    fn plain(&mut self, p: Plain) -> Res<()> {
        match p {
            Plain::Two { k, with, ty, out } => {
                let (mut b, _) = self.pop(ty)?;
                let at = self.st.len();
                let (mut a, _) = self.pop(ty)?;
                let mut places = (self.st.len(), at);
                if matches!(a, At::Const(_)) && !matches!(b, At::Const(_)) {
                    // The constant goes second if the order does not matter.
                    if matches!(k, K::I32Add | K::I32Mul | K::I32And | K::I32Or | K::I32Xor | K::I64Add | K::I64Mul | K::I64And | K::I64Or | K::I64Xor | K::I32Eq | K::I32Ne | K::I64Eq | K::I64Ne) {
                        (a, b) = (b, a);
                        places = (places.1, places.0);
                    }
                }
                self.most = self.most.max(self.st.len() + 2);
                if let (At::Const(x), Some(w)) = (b, with) {
                    let a = self.read(a, places.0);
                    self.give(w, a, 0, x, out);
                } else {
                    let (a, b) = (self.read(a, places.0), self.read(b, places.1));
                    self.give(k, a, b, 0, out);
                }
            }
            Plain::One { k, ty, out } => {
                let before = self.last;
                let (v, _) = self.pop(ty)?;
                let at = self.st.len();
                if let (K::I32Eqz, Some(i), At::Own) = (k, before, v) {
                    // Not (a < b) is (a >= b).
                    if let Some(o) = opposite(self.ops[i].k).filter(|_| self.ops[i].a == self.slot(at) && i + 1 == self.ops.len()) {
                        self.ops[i].k = o;
                        self.push(At::Own, I32);
                        return Ok(());
                    }
                }
                self.most = self.most.max(at + 1);
                let b = self.read(v, at);
                self.give(k, b, 0, 0, out);
            }
            Plain::Same { ty, out } => {
                let (v, _) = self.pop(ty)?;
                self.push(v, out);
            }
            Plain::Load { k, out, size } => {
                let x = self.offset(size)?;
                let [b] = self.take([I32])?;
                self.give(k, b, 0, x, out);
            }
            Plain::Store { k, ty, size } => {
                let x = self.offset(size)?;
                let [b, c] = self.take([I32, ty])?;
                self.emit(k, 0, b, c, x);
            }
        }
        Ok(())
    }

    fn simd_memarg(&mut self, nat: u32) -> Res<u64> {
        let align = self.r.u32()?;
        let off = self.r.u32()? as u64;
        self.memory()?;
        if align > nat.trailing_zeros() {
            return err("alignment must not be larger than natural");
        }
        Ok(off)
    }

    fn simd_instr(&mut self, sub: u32) -> Res<()> {
        let Some((k, sh)) = simd_shape(sub) else { return Err(format!("unsupported SIMD opcode {sub:#x}")) };
        match sh {
            SShape::Load(nat) => {
                let x = self.simd_memarg(nat)?;
                let [b] = self.take([I32])?;
                self.give(k, b, 0, x, V128);
            }
            SShape::Store(nat) => {
                let x = self.simd_memarg(nat)?;
                let [b, c] = self.take([I32, V128])?;
                self.emit(k, 0, b, c, x);
            }
            SShape::LoadLane(nat, n) => {
                let x = self.simd_memarg(nat)?;
                let lane = self.r.byte()?;
                if lane >= n { return err("invalid lane index"); }
                let [b, c] = self.take([I32, V128])?;
                self.give(k, b, c, x | (lane as u64) << 32, V128);
            }
            SShape::StoreLane(nat, n) => {
                let x = self.simd_memarg(nat)?;
                let lane = self.r.byte()?;
                if lane >= n { return err("invalid lane index"); }
                let [b, c] = self.take([I32, V128])?;
                self.emit(k, 0, b, c, x | (lane as u64) << 32);
            }
            SShape::Extract(ty, n) => {
                let lane = self.r.byte()?;
                if lane >= n { return err("invalid lane index"); }
                let [b] = self.take([V128])?;
                self.give(k, b, 0, lane as u64, ty);
            }
            SShape::Replace(ty, n) => {
                let lane = self.r.byte()?;
                if lane >= n { return err("invalid lane index"); }
                let [b, c] = self.take([V128, ty])?;
                self.give(k, b, c, lane as u64, V128);
            }
            SShape::Shuffle => {
                let b = self.r.fixed::<16>()?;
                if b.iter().any(|&v| v >= 32) { return err("invalid lane index"); }
                let idx = match self.shuffles.iter().position(|s| *s == b) {
                    Some(i) => i,
                    None => {
                        self.shuffles.push(b);
                        self.shuffles.len() - 1
                    }
                };
                let [a, c] = self.take([V128, V128])?;
                self.give(k, a, c, idx as u64, V128);
            }
            SShape::Const => {
                let b = self.r.fixed::<16>()?;
                let lo = u64::from_le_bytes(b[..8].try_into().unwrap());
                let hi = u64::from_le_bytes(b[8..].try_into().unwrap());
                let s = self.slot(self.st.len());
                self.emit(K::Const, s, 0, 0, lo);
                self.emit(K::Const, s.wrapping_add(1), 0, 0, hi);
                self.last = None;
                self.push(At::Own, V128);
            }
            SShape::Splat(ty) => {
                let [b] = self.take([ty])?;
                self.give(k, b, 0, 0, V128);
            }
            SShape::Shift => {
                let [b, c] = self.take([V128, I32])?;
                self.give(k, b, c, 0, V128);
            }
            SShape::TestBits => {
                let [b] = self.take([V128])?;
                self.give(k, b, 0, 0, I32);
            }
            SShape::Bitselect => {
                let [a, b, m] = self.take([V128, V128, V128])?;
                self.give(k, a, b, m as u64, V128);
            }
            SShape::Un => {
                let [b] = self.take([V128])?;
                self.give(k, b, 0, 0, V128);
            }
            SShape::Bin => {
                let [a, b] = self.take([V128, V128])?;
                self.give(k, a, b, 0, V128);
            }
        }
        Ok(())
    }

    fn offset(&mut self, size: u32) -> Res<u64> {
        let align = self.r.u32()?;
        let x = self.r.u32()? as u64;
        self.memory()?;
        if align >= 32 {
            return err("malformed memop flags");
        }
        if 1 << align > size { err("alignment must not be larger than natural") } else { Ok(x) }
    }
}

#[derive(Clone, Copy)]
enum SShape {
    Load(u32),
    Store(u32),
    LoadLane(u32, u8),
    StoreLane(u32, u8),
    Extract(u8, u8),
    Replace(u8, u8),
    Shuffle,
    Const,
    Splat(u8),
    Shift,
    TestBits,
    Bitselect,
    Un,
    Bin,
}

fn simd_shape(sub: u32) -> Option<(K, SShape)> {
    Some(match sub {
        0 => (K::V128Load, SShape::Load(16)),
        1 => (K::V128Load8x8S, SShape::Load(8)),
        2 => (K::V128Load8x8U, SShape::Load(8)),
        3 => (K::V128Load16x4S, SShape::Load(8)),
        4 => (K::V128Load16x4U, SShape::Load(8)),
        5 => (K::V128Load32x2S, SShape::Load(8)),
        6 => (K::V128Load32x2U, SShape::Load(8)),
        7 => (K::V128Load8Splat, SShape::Load(1)),
        8 => (K::V128Load16Splat, SShape::Load(2)),
        9 => (K::V128Load32Splat, SShape::Load(4)),
        10 => (K::V128Load64Splat, SShape::Load(8)),
        11 => (K::V128Store, SShape::Store(16)),
        12 => (K::Const, SShape::Const),
        13 => (K::I8X16Shuffle, SShape::Shuffle),
        14 => (K::I8X16Swizzle, SShape::Bin),
        15 => (K::I8X16Splat, SShape::Splat(I32)),
        16 => (K::I16X8Splat, SShape::Splat(I32)),
        17 => (K::I32X4Splat, SShape::Splat(I32)),
        18 => (K::I64X2Splat, SShape::Splat(I64)),
        19 => (K::F32X4Splat, SShape::Splat(F32)),
        20 => (K::F64X2Splat, SShape::Splat(F64)),
        21 => (K::I8X16ExtractLaneS, SShape::Extract(I32, 16)),
        22 => (K::I8X16ExtractLaneU, SShape::Extract(I32, 16)),
        23 => (K::I8X16ReplaceLane, SShape::Replace(I32, 16)),
        24 => (K::I16X8ExtractLaneS, SShape::Extract(I32, 8)),
        25 => (K::I16X8ExtractLaneU, SShape::Extract(I32, 8)),
        26 => (K::I16X8ReplaceLane, SShape::Replace(I32, 8)),
        27 => (K::I32X4ExtractLane, SShape::Extract(I32, 4)),
        28 => (K::I32X4ReplaceLane, SShape::Replace(I32, 4)),
        29 => (K::I64X2ExtractLane, SShape::Extract(I64, 2)),
        30 => (K::I64X2ReplaceLane, SShape::Replace(I64, 2)),
        31 => (K::F32X4ExtractLane, SShape::Extract(F32, 4)),
        32 => (K::F32X4ReplaceLane, SShape::Replace(F32, 4)),
        33 => (K::F64X2ExtractLane, SShape::Extract(F64, 2)),
        34 => (K::F64X2ReplaceLane, SShape::Replace(F64, 2)),
        35 => (K::I8X16Eq, SShape::Bin),
        36 => (K::I8X16Ne, SShape::Bin),
        37 => (K::I8X16LtS, SShape::Bin),
        38 => (K::I8X16LtU, SShape::Bin),
        39 => (K::I8X16GtS, SShape::Bin),
        40 => (K::I8X16GtU, SShape::Bin),
        41 => (K::I8X16LeS, SShape::Bin),
        42 => (K::I8X16LeU, SShape::Bin),
        43 => (K::I8X16GeS, SShape::Bin),
        44 => (K::I8X16GeU, SShape::Bin),
        45 => (K::I16X8Eq, SShape::Bin),
        46 => (K::I16X8Ne, SShape::Bin),
        47 => (K::I16X8LtS, SShape::Bin),
        48 => (K::I16X8LtU, SShape::Bin),
        49 => (K::I16X8GtS, SShape::Bin),
        50 => (K::I16X8GtU, SShape::Bin),
        51 => (K::I16X8LeS, SShape::Bin),
        52 => (K::I16X8LeU, SShape::Bin),
        53 => (K::I16X8GeS, SShape::Bin),
        54 => (K::I16X8GeU, SShape::Bin),
        55 => (K::I32X4Eq, SShape::Bin),
        56 => (K::I32X4Ne, SShape::Bin),
        57 => (K::I32X4LtS, SShape::Bin),
        58 => (K::I32X4LtU, SShape::Bin),
        59 => (K::I32X4GtS, SShape::Bin),
        60 => (K::I32X4GtU, SShape::Bin),
        61 => (K::I32X4LeS, SShape::Bin),
        62 => (K::I32X4LeU, SShape::Bin),
        63 => (K::I32X4GeS, SShape::Bin),
        64 => (K::I32X4GeU, SShape::Bin),
        65 => (K::F32X4Eq, SShape::Bin),
        66 => (K::F32X4Ne, SShape::Bin),
        67 => (K::F32X4Lt, SShape::Bin),
        68 => (K::F32X4Gt, SShape::Bin),
        69 => (K::F32X4Le, SShape::Bin),
        70 => (K::F32X4Ge, SShape::Bin),
        71 => (K::F64X2Eq, SShape::Bin),
        72 => (K::F64X2Ne, SShape::Bin),
        73 => (K::F64X2Lt, SShape::Bin),
        74 => (K::F64X2Gt, SShape::Bin),
        75 => (K::F64X2Le, SShape::Bin),
        76 => (K::F64X2Ge, SShape::Bin),
        77 => (K::V128Not, SShape::Un),
        78 => (K::V128And, SShape::Bin),
        79 => (K::V128Andnot, SShape::Bin),
        80 => (K::V128Or, SShape::Bin),
        81 => (K::V128Xor, SShape::Bin),
        82 => (K::V128Bitselect, SShape::Bitselect),
        83 => (K::V128AnyTrue, SShape::TestBits),
        84 => (K::V128Load8Lane, SShape::LoadLane(1, 16)),
        85 => (K::V128Load16Lane, SShape::LoadLane(2, 8)),
        86 => (K::V128Load32Lane, SShape::LoadLane(4, 4)),
        87 => (K::V128Load64Lane, SShape::LoadLane(8, 2)),
        88 => (K::V128Store8Lane, SShape::StoreLane(1, 16)),
        89 => (K::V128Store16Lane, SShape::StoreLane(2, 8)),
        90 => (K::V128Store32Lane, SShape::StoreLane(4, 4)),
        91 => (K::V128Store64Lane, SShape::StoreLane(8, 2)),
        92 => (K::V128Load32Zero, SShape::Load(4)),
        93 => (K::V128Load64Zero, SShape::Load(8)),
        94 => (K::F32X4DemoteF64x2Zero, SShape::Un),
        95 => (K::F64X2PromoteLowF32x4, SShape::Un),
        96 => (K::I8X16Abs, SShape::Un),
        97 => (K::I8X16Neg, SShape::Un),
        98 => (K::I8X16Popcnt, SShape::Un),
        99 => (K::I8X16AllTrue, SShape::TestBits),
        100 => (K::I8X16Bitmask, SShape::TestBits),
        101 => (K::I8X16NarrowI16x8S, SShape::Bin),
        102 => (K::I8X16NarrowI16x8U, SShape::Bin),
        103 => (K::F32X4Ceil, SShape::Un),
        104 => (K::F32X4Floor, SShape::Un),
        105 => (K::F32X4Trunc, SShape::Un),
        106 => (K::F32X4Nearest, SShape::Un),
        107 => (K::I8X16Shl, SShape::Shift),
        108 => (K::I8X16ShrS, SShape::Shift),
        109 => (K::I8X16ShrU, SShape::Shift),
        110 => (K::I8X16Add, SShape::Bin),
        111 => (K::I8X16AddSatS, SShape::Bin),
        112 => (K::I8X16AddSatU, SShape::Bin),
        113 => (K::I8X16Sub, SShape::Bin),
        114 => (K::I8X16SubSatS, SShape::Bin),
        115 => (K::I8X16SubSatU, SShape::Bin),
        116 => (K::F64X2Ceil, SShape::Un),
        117 => (K::F64X2Floor, SShape::Un),
        118 => (K::I8X16MinS, SShape::Bin),
        119 => (K::I8X16MinU, SShape::Bin),
        120 => (K::I8X16MaxS, SShape::Bin),
        121 => (K::I8X16MaxU, SShape::Bin),
        122 => (K::F64X2Trunc, SShape::Un),
        123 => (K::I8X16AvgrU, SShape::Bin),
        124 => (K::I16X8ExtaddPairwiseI8x16S, SShape::Un),
        125 => (K::I16X8ExtaddPairwiseI8x16U, SShape::Un),
        126 => (K::I32X4ExtaddPairwiseI16x8S, SShape::Un),
        127 => (K::I32X4ExtaddPairwiseI16x8U, SShape::Un),
        128 => (K::I16X8Abs, SShape::Un),
        129 => (K::I16X8Neg, SShape::Un),
        130 => (K::I16X8Q15mulrSatS, SShape::Bin),
        131 => (K::I16X8AllTrue, SShape::TestBits),
        132 => (K::I16X8Bitmask, SShape::TestBits),
        133 => (K::I16X8NarrowI32x4S, SShape::Bin),
        134 => (K::I16X8NarrowI32x4U, SShape::Bin),
        135 => (K::I16X8ExtendLowI8x16S, SShape::Un),
        136 => (K::I16X8ExtendHighI8x16S, SShape::Un),
        137 => (K::I16X8ExtendLowI8x16U, SShape::Un),
        138 => (K::I16X8ExtendHighI8x16U, SShape::Un),
        139 => (K::I16X8Shl, SShape::Shift),
        140 => (K::I16X8ShrS, SShape::Shift),
        141 => (K::I16X8ShrU, SShape::Shift),
        142 => (K::I16X8Add, SShape::Bin),
        143 => (K::I16X8AddSatS, SShape::Bin),
        144 => (K::I16X8AddSatU, SShape::Bin),
        145 => (K::I16X8Sub, SShape::Bin),
        146 => (K::I16X8SubSatS, SShape::Bin),
        147 => (K::I16X8SubSatU, SShape::Bin),
        148 => (K::F64X2Nearest, SShape::Un),
        149 => (K::I16X8Mul, SShape::Bin),
        150 => (K::I16X8MinS, SShape::Bin),
        151 => (K::I16X8MinU, SShape::Bin),
        152 => (K::I16X8MaxS, SShape::Bin),
        153 => (K::I16X8MaxU, SShape::Bin),
        155 => (K::I16X8AvgrU, SShape::Bin),
        156 => (K::I16X8ExtmulLowI8x16S, SShape::Bin),
        157 => (K::I16X8ExtmulHighI8x16S, SShape::Bin),
        158 => (K::I16X8ExtmulLowI8x16U, SShape::Bin),
        159 => (K::I16X8ExtmulHighI8x16U, SShape::Bin),
        160 => (K::I32X4Abs, SShape::Un),
        161 => (K::I32X4Neg, SShape::Un),
        163 => (K::I32X4AllTrue, SShape::TestBits),
        164 => (K::I32X4Bitmask, SShape::TestBits),
        167 => (K::I32X4ExtendLowI16x8S, SShape::Un),
        168 => (K::I32X4ExtendHighI16x8S, SShape::Un),
        169 => (K::I32X4ExtendLowI16x8U, SShape::Un),
        170 => (K::I32X4ExtendHighI16x8U, SShape::Un),
        171 => (K::I32X4Shl, SShape::Shift),
        172 => (K::I32X4ShrS, SShape::Shift),
        173 => (K::I32X4ShrU, SShape::Shift),
        174 => (K::I32X4Add, SShape::Bin),
        177 => (K::I32X4Sub, SShape::Bin),
        181 => (K::I32X4Mul, SShape::Bin),
        182 => (K::I32X4MinS, SShape::Bin),
        183 => (K::I32X4MinU, SShape::Bin),
        184 => (K::I32X4MaxS, SShape::Bin),
        185 => (K::I32X4MaxU, SShape::Bin),
        186 => (K::I32X4DotI16x8S, SShape::Bin),
        188 => (K::I32X4ExtmulLowI16x8S, SShape::Bin),
        189 => (K::I32X4ExtmulHighI16x8S, SShape::Bin),
        190 => (K::I32X4ExtmulLowI16x8U, SShape::Bin),
        191 => (K::I32X4ExtmulHighI16x8U, SShape::Bin),
        192 => (K::I64X2Abs, SShape::Un),
        193 => (K::I64X2Neg, SShape::Un),
        195 => (K::I64X2AllTrue, SShape::TestBits),
        196 => (K::I64X2Bitmask, SShape::TestBits),
        199 => (K::I64X2ExtendLowI32x4S, SShape::Un),
        200 => (K::I64X2ExtendHighI32x4S, SShape::Un),
        201 => (K::I64X2ExtendLowI32x4U, SShape::Un),
        202 => (K::I64X2ExtendHighI32x4U, SShape::Un),
        203 => (K::I64X2Shl, SShape::Shift),
        204 => (K::I64X2ShrS, SShape::Shift),
        205 => (K::I64X2ShrU, SShape::Shift),
        206 => (K::I64X2Add, SShape::Bin),
        209 => (K::I64X2Sub, SShape::Bin),
        213 => (K::I64X2Mul, SShape::Bin),
        214 => (K::I64X2Eq, SShape::Bin),
        215 => (K::I64X2Ne, SShape::Bin),
        216 => (K::I64X2LtS, SShape::Bin),
        217 => (K::I64X2GtS, SShape::Bin),
        218 => (K::I64X2LeS, SShape::Bin),
        219 => (K::I64X2GeS, SShape::Bin),
        220 => (K::I64X2ExtmulLowI32x4S, SShape::Bin),
        221 => (K::I64X2ExtmulHighI32x4S, SShape::Bin),
        222 => (K::I64X2ExtmulLowI32x4U, SShape::Bin),
        223 => (K::I64X2ExtmulHighI32x4U, SShape::Bin),
        224 => (K::F32X4Abs, SShape::Un),
        225 => (K::F32X4Neg, SShape::Un),
        227 => (K::F32X4Sqrt, SShape::Un),
        228 => (K::F32X4Add, SShape::Bin),
        229 => (K::F32X4Sub, SShape::Bin),
        230 => (K::F32X4Mul, SShape::Bin),
        231 => (K::F32X4Div, SShape::Bin),
        232 => (K::F32X4Min, SShape::Bin),
        233 => (K::F32X4Max, SShape::Bin),
        234 => (K::F32X4Pmin, SShape::Bin),
        235 => (K::F32X4Pmax, SShape::Bin),
        236 => (K::F64X2Abs, SShape::Un),
        237 => (K::F64X2Neg, SShape::Un),
        239 => (K::F64X2Sqrt, SShape::Un),
        240 => (K::F64X2Add, SShape::Bin),
        241 => (K::F64X2Sub, SShape::Bin),
        242 => (K::F64X2Mul, SShape::Bin),
        243 => (K::F64X2Div, SShape::Bin),
        244 => (K::F64X2Min, SShape::Bin),
        245 => (K::F64X2Max, SShape::Bin),
        246 => (K::F64X2Pmin, SShape::Bin),
        247 => (K::F64X2Pmax, SShape::Bin),
        248 => (K::I32X4TruncSatF32x4S, SShape::Un),
        249 => (K::I32X4TruncSatF32x4U, SShape::Un),
        250 => (K::F32X4ConvertI32x4S, SShape::Un),
        251 => (K::F32X4ConvertI32x4U, SShape::Un),
        252 => (K::I32X4TruncSatF64x2SZero, SShape::Un),
        253 => (K::I32X4TruncSatF64x2UZero, SShape::Un),
        254 => (K::F64X2ConvertLowI32x4S, SShape::Un),
        255 => (K::F64X2ConvertLowI32x4U, SShape::Un),
        _ => return None,
    })
}

impl Module {
    fn bytes_at(&self, i: usize) -> u8 {
        self.bytes[i]
    }
}
