//! Reading the binary format.
use super::compile::{compile, Code};
use super::*;
use std::cell::OnceCell;
use std::ops::Range;

#[derive(Clone, PartialEq, Debug)]
pub struct FuncType {
    pub params: Box<[u8]>,
    pub results: Box<[u8]>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limits {
    pub min: u32,
    pub max: Option<u32>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TableType {
    pub ty: u8,
    pub limits: Limits,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GlobalType {
    pub ty: u8,
    pub mutable: bool,
}
pub enum Kind {
    Func(u32),
    Table(TableType),
    Memory(Limits),
    Global(GlobalType),
}
pub struct Import {
    pub module: String,
    pub name: String,
    pub kind: Kind,
}
pub struct Export {
    pub name: String,
    pub kind: u8,
    pub at: u32,
}
/// Where a constant expression starts.
pub type Expr = usize;
pub struct Elem {
    pub items: Vec<Expr>,
    pub ty: u8,
    /// The table and the place in it.
    pub active: Option<(u32, Expr)>,
    pub declared: bool,
}
pub struct Data {
    pub active: Option<Expr>,
    pub bytes: Range<usize>,
}

#[derive(Default)]
pub struct Module {
    pub bytes: Vec<u8>,
    pub types: Vec<Rc<FuncType>>,
    pub imports: Vec<Import>,
    /// How many functions are imported; they come first in `funcs`, which has the types of all.
    pub imported: u32,
    pub funcs: Vec<u32>,
    pub tables: Vec<(TableType, Option<Expr>)>,
    pub mems: Vec<Limits>,
    pub globals: Vec<GlobalType>,
    pub inits: Vec<Expr>,
    pub exports: Vec<Export>,
    pub start: Option<u32>,
    pub elems: Vec<Elem>,
    pub datas: Vec<Data>,
    /// How many data segments there are, if the module says it before its code.
    pub data_count: Option<u32>,
    pub bodies: Vec<Range<usize>>,
    /// Functions that may be named in code by `ref.func`.
    pub named: Vec<bool>,
    pub customs: Vec<(String, Range<usize>)>,
    code: Vec<OnceCell<Code>>,
}

pub type Res<T> = Result<T, String>;
pub fn err<T>(s: &str) -> Res<T> {
    Err(s.into())
}

#[derive(Clone, Copy)]
pub struct Reader<'a> {
    pub b: &'a [u8],
    pub at: usize,
    pub end: usize,
}
impl<'a> Reader<'a> {
    pub fn byte(&mut self) -> Res<u8> {
        if self.at >= self.end {
            return err("unexpected end");
        }
        self.at += 1;
        Ok(self.b[self.at - 1])
    }
    fn leb(&mut self, bits: u32, signed: bool) -> Res<u64> {
        let (mut r, mut s) = (0u64, 0);
        loop {
            let b = self.byte()?;
            let left = bits - s;
            r |= (b as u64 & 127) << s;
            if left < 8 {
                if b > 127 {
                    return err("integer representation too long");
                }
                // The bits that do not fit have to repeat the sign.
                let top = b & 127;
                let rest = if signed { top >> (left - 1) } else { top >> left };
                if rest != 0 && !(signed && rest == 127 >> (left - 1)) {
                    return err("integer too large");
                }
            }
            s += 7;
            if b < 128 {
                if signed && b & 64 != 0 && s < 64 {
                    r |= !0 << s;
                }
                return Ok(r);
            }
        }
    }
    pub fn u32(&mut self) -> Res<u32> {
        Ok(self.leb(32, false)? as u32)
    }
    pub fn i32(&mut self) -> Res<i32> {
        Ok(self.leb(32, true)? as i32)
    }
    pub fn i33(&mut self) -> Res<i64> {
        Ok(self.leb(33, true)? as i64)
    }
    pub fn i64(&mut self) -> Res<i64> {
        Ok(self.leb(64, true)? as i64)
    }
    pub fn fixed<const N: usize>(&mut self) -> Res<[u8; N]> {
        let r = self.range(N)?;
        Ok(self.b[r].try_into().unwrap())
    }
    pub fn range(&mut self, n: usize) -> Res<Range<usize>> {
        if n > self.end - self.at {
            return err("unexpected end");
        }
        self.at += n;
        Ok(self.at - n..self.at)
    }
    fn name(&mut self) -> Res<String> {
        let n = self.u32()? as usize;
        let r = self.range(n)?;
        std::str::from_utf8(&self.b[r]).map(String::from).map_err(|_| "malformed UTF-8 encoding".into())
    }
    pub fn value_type(&mut self) -> Res<u8> {
        match self.byte()? {
            t @ (I32 | I64 | F32 | F64 | V128 | FUNCREF | EXTERNREF) => Ok(t),
            _ => err("malformed value type"),
        }
    }
    pub fn ref_type(&mut self) -> Res<u8> {
        match self.byte()? {
            t @ (FUNCREF | EXTERNREF) => Ok(t),
            _ => err("malformed reference type"),
        }
    }
    fn limits(&mut self, most: u32) -> Res<Limits> {
        let flag = self.byte()?;
        if flag > 1 {
            return err(if flag > 7 { "malformed limits flags" } else { "shared and 64-bit memories are not supported" });
        }
        let min = self.u32()?;
        let max = if flag == 1 { Some(self.u32()?) } else { None };
        if max.is_some_and(|m| m < min) {
            return err("size minimum must not be greater than maximum");
        }
        if min > most || max.is_some_and(|m| m > most) {
            return err("memory size must be at most 65536 pages (4GiB)");
        }
        Ok(Limits { min, max })
    }
    fn table(&mut self) -> Res<TableType> {
        Ok(TableType { ty: self.ref_type()?, limits: self.limits(u32::MAX)? })
    }
    fn global(&mut self) -> Res<GlobalType> {
        let ty = self.value_type()?;
        match self.byte()? {
            m @ (0 | 1) => Ok(GlobalType { ty, mutable: m == 1 }),
            _ => err("malformed mutability"),
        }
    }
    /// A list that cannot be longer than what is left.
    fn count(&mut self) -> Res<usize> {
        let n = self.u32()? as usize;
        if n > self.end - self.at { err("length out of bounds") } else { Ok(n) }
    }
}

impl Module {
    pub fn new(bytes: Vec<u8>) -> Res<Module> {
        let mut m = Module::default();
        m.read(&bytes)?;
        m.bytes = bytes;
        m.code = (0..m.bodies.len()).map(|_| OnceCell::new()).collect();
        for i in 0..m.bodies.len() {
            compile(&m, i).map_err(|e| format!("Compiling function #{} failed: {e}", i + m.imported as usize))?;
        }
        Ok(m)
    }

    /// The code of a function that is not imported.
    pub fn code(&self, i: usize) -> &Code {
        self.code[i].get_or_init(|| compile(self, i).expect("checked before"))
    }
    pub fn type_of(&self, f: u32) -> Res<&Rc<FuncType>> {
        self.funcs.get(f as usize).map(|t| &self.types[*t as usize]).ok_or("unknown function".into())
    }

    fn read(&mut self, b: &[u8]) -> Res<()> {
        if b.len() < 4 || b[..4] != *b"\0asm" {
            return err("expected magic word 00 61 73 6d");
        }
        if b.len() < 8 || b[4..8] != [1, 0, 0, 0] {
            return err("expected version 01 00 00 00");
        }
        let mut r = Reader { b, at: 8, end: b.len() };
        // Sections have an order, in which number 12 comes before 10.
        let mut last = 0;
        let mut declared = 0;
        while r.at < r.end {
            let id = r.byte()?;
            let n = r.u32()? as usize;
            if n > r.end - r.at {
                return err("length out of bounds");
            }
            let mut s = Reader { b, at: r.at, end: r.at + n };
            r.at += n;
            if id == 0 {
                let name = s.name()?;
                self.customs.push((name, s.at..s.end));
                continue;
            }
            let place = match id {
                12 => 95,
                1..=9 => id * 10,
                10 | 11 => id * 10,
                _ => return err("malformed section id"),
            };
            if place <= last {
                return err("unexpected content after last section");
            }
            last = place;
            self.section(id, &mut s, &mut declared)?;
            if s.at != s.end {
                return err("section size mismatch");
            }
        }
        if declared != self.bodies.len() {
            return err("function and code section have inconsistent lengths");
        }
        if self.data_count.is_some_and(|n| n as usize != self.datas.len()) {
            return err("data count and data section have inconsistent lengths");
        }
        Ok(())
    }

    fn section(&mut self, id: u8, r: &mut Reader, declared: &mut usize) -> Res<()> {
        if id == 8 {
            let f = r.u32()?;
            let t = self.type_of(f)?;
            if !t.params.is_empty() || !t.results.is_empty() {
                return err("start function must have no parameters and no results");
            }
            self.start = Some(f);
            return Ok(());
        }
        if id == 12 {
            self.data_count = Some(r.u32()?);
            return Ok(());
        }
        for _ in 0..r.count()? {
            match id {
                1 => {
                    if r.byte()? != 0x60 {
                        return err("only plain function types are supported");
                    }
                    let mut list = || -> Res<Box<[u8]>> { (0..r.count()?).map(|_| r.value_type()).collect() };
                    let (params, results) = (list()?, list()?);
                    self.types.push(Rc::new(FuncType { params, results }));
                }
                2 => {
                    let (module, name) = (r.name()?, r.name()?);
                    let kind = match r.byte()? {
                        0 => {
                            let t = self.known_type(r)?;
                            self.funcs.push(t);
                            self.imported += 1;
                            Kind::Func(t)
                        }
                        1 => {
                            let t = r.table()?;
                            self.tables.push((t, None));
                            Kind::Table(t)
                        }
                        2 => {
                            let l = r.limits(65536)?;
                            self.mems.push(l);
                            Kind::Memory(l)
                        }
                        3 => {
                            let g = r.global()?;
                            self.globals.push(g);
                            Kind::Global(g)
                        }
                        _ => return err("malformed import kind"),
                    };
                    self.imports.push(Import { module, name, kind });
                }
                3 => {
                    let t = self.known_type(r)?;
                    self.funcs.push(t);
                    *declared += 1;
                }
                4 => {
                    // With 40 00 in front, the table starts out with a value.
                    if r.b.get(r.at) == Some(&0x40) {
                        r.at += 1;
                        if r.byte()? != 0 {
                            return err("malformed table");
                        }
                        let t = r.table()?;
                        let e = self.expr(r, t.ty)?;
                        self.tables.push((t, Some(e)));
                    } else {
                        let t = r.table()?;
                        self.tables.push((t, None));
                    }
                }
                5 => {
                    let l = r.limits(65536)?;
                    self.mems.push(l);
                }
                6 => {
                    let g = r.global()?;
                    let e = self.expr(r, g.ty)?;
                    self.globals.push(g);
                    self.inits.push(e);
                }
                7 => {
                    let (name, kind, at) = (r.name()?, r.byte()?, r.u32()?);
                    let n = match kind {
                        0 => self.funcs.len(),
                        1 => self.tables.len(),
                        2 => self.mems.len(),
                        3 => self.globals.len(),
                        _ => return err("malformed export kind"),
                    };
                    if at as usize >= n {
                        return err(["unknown function", "unknown table", "unknown memory", "unknown global"][kind as usize]);
                    }
                    if self.exports.iter().any(|e| e.name == name) {
                        return err("duplicate export name");
                    }
                    if kind == 0 {
                        self.name(at);
                    }
                    self.exports.push(Export { name, kind, at });
                }
                9 => self.elem(r)?,
                10 => {
                    let n = r.u32()? as usize;
                    let b = r.range(n)?;
                    self.bodies.push(b);
                }
                _ => {
                    let active = match r.u32()? {
                        0 => Some(0),
                        1 => None,
                        2 => Some(r.u32()?),
                        _ => return err("malformed data segment kind"),
                    };
                    let active = match active {
                        Some(m) if m as usize >= self.mems.len() => return err("unknown memory"),
                        Some(_) => Some(self.expr(r, I32)?),
                        None => None,
                    };
                    let n = r.u32()? as usize;
                    let bytes = r.range(n)?;
                    self.datas.push(Data { active, bytes });
                }
            }
        }
        if self.mems.len() > 1 {
            return err("multiple memories");
        }
        Ok(())
    }

    fn known_type(&self, r: &mut Reader) -> Res<u32> {
        r.u32().and_then(|t| if (t as usize) < self.types.len() { Ok(t) } else { err("unknown type") })
    }
    fn name(&mut self, f: u32) {
        if self.named.len() <= f as usize {
            self.named.resize(f as usize + 1, false);
        }
        self.named[f as usize] = true;
    }

    fn elem(&mut self, r: &mut Reader) -> Res<()> {
        let flags = r.u32()?;
        if flags > 7 {
            return err("malformed elements segment kind");
        }
        let (passive, other, exprs) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
        let active = if passive {
            None
        } else {
            let t = if other { r.u32()? } else { 0 };
            if t as usize >= self.tables.len() {
                return err("unknown table");
            }
            Some((t, self.expr(r, I32)?))
        };
        let ty = match (passive || other, exprs) {
            (false, _) => FUNCREF,
            (true, true) => r.ref_type()?,
            (true, false) => {
                if r.byte()? != 0 {
                    return err("malformed element kind");
                }
                FUNCREF
            }
        };
        if active.is_some_and(|(t, _)| self.tables[t as usize].0.ty != ty) {
            return err("type mismatch");
        }
        let mut items = vec![];
        for _ in 0..r.count()? {
            if exprs {
                items.push(self.expr(r, ty)?);
            } else {
                // Read as an expression later: the number alone, marked by the highest bit.
                let at = r.at;
                let f = r.u32()?;
                self.type_of(f)?;
                self.name(f);
                items.push(at | PLAIN);
            }
        }
        self.elems.push(Elem { items, ty, active, declared: passive && other });
        Ok(())
    }

    /// Checks a constant expression.
    fn expr(&mut self, r: &mut Reader, want: u8) -> Res<Expr> {
        let at = r.at;
        let mut st: Vec<u8> = vec![];
        loop {
            let ty = match r.byte()? {
                0x0b => break,
                0x41 => r.i32().map(|_| I32)?,
                0x42 => r.i64().map(|_| I64)?,
                0x43 => r.fixed::<4>().map(|_| F32)?,
                0x44 => r.fixed::<8>().map(|_| F64)?,
                0x23 => match self.globals.get(r.u32()? as usize) {
                    Some(g) if !g.mutable => g.ty,
                    Some(_) => return err("constant expression required"),
                    None => return err("unknown global"),
                },
                0xd0 => r.ref_type()?,
                0xd2 => {
                    let f = r.u32()?;
                    self.type_of(f)?;
                    self.name(f);
                    FUNCREF
                }
                0xfd => {
                    if r.u32()? != 12 {
                        return err("constant expression required");
                    }
                    r.fixed::<16>()?;
                    V128
                }
                op @ (0x6a..=0x6c | 0x7c..=0x7e) => {
                    let ty = if op < 0x70 { I32 } else { I64 };
                    if st.pop() != Some(ty) || st.pop() != Some(ty) {
                        return err("type mismatch");
                    }
                    ty
                }
                0x00..=0xc4 | 0xd1 | 0xfc => return err("constant expression required"),
                _ => return err("illegal opcode"),
            };
            st.push(ty);
        }
        if st == [want] { Ok(at) } else { err("type mismatch") }
    }

    /// The value of a constant expression that has been checked.
    pub fn constant(&self, at: Expr, globals: &[Rc<Global>], funcs: &[u32]) -> u128 {
        let mut r = Reader { b: &self.bytes, at: at & !PLAIN, end: self.bytes.len() };
        let mut go = || -> Res<u128> {
            if at & PLAIN != 0 {
                return Ok(funcs[r.u32()? as usize] as u128 + 1);
            }
            let mut st: Vec<u128> = vec![];
            loop {
                let v = match r.byte()? {
                    0x41 => r.i32()? as u32 as u128,
                    0x42 => r.i64()? as u64 as u128,
                    0x43 => u32::from_le_bytes(r.fixed()?) as u128,
                    0x44 => u64::from_le_bytes(r.fixed()?) as u128,
                    0x23 => {
                        let g = &globals[r.u32()? as usize];
                        if g.ty.ty == V128 { (g.v.get() as u128) | ((g.v2.get() as u128) << 64) } else { g.v.get() as u128 }
                    }
                    0xd0 => r.byte().map(|_| 0)?,
                    0xd2 => funcs[r.u32()? as usize] as u128 + 1,
                    0xfd => {
                        if r.u32()? != 12 {
                            return Ok(st.pop().unwrap_or(0));
                        }
                        u128::from_le_bytes(r.fixed()?)
                    }
                    op @ (0x6a..=0x6c | 0x7c..=0x7e) => {
                        let (b, a) = (st.pop().unwrap_or(0) as u64, st.pop().unwrap_or(0) as u64);
                        let v = match op {
                            0x6a | 0x7c => a.wrapping_add(b),
                            0x6b | 0x7d => a.wrapping_sub(b),
                            _ => a.wrapping_mul(b),
                        };
                        if op < 0x70 { v as u32 as u128 } else { v as u128 }
                    }
                    _ => return Ok(st.pop().unwrap_or(0)),
                };
                st.push(v);
            }
        };
        go().unwrap_or(0)
    }
}
const PLAIN: usize = 1 << 63;
