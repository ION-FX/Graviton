//! Tests for WebAssembly SIMD. Self-contained smoke tests plus, when the converted official
//! SIMD spec JSON is available in the dev tree, the full official SIMD conformance suite in both
//! JIT and interpreter modes.
use super::*;
use crate::json::{parse, Json};
use std::collections::HashMap;

fn hex_u64(s: &str) -> u64 {
    u64::from_str_radix(s, 16).unwrap_or(0)
}

fn b64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

struct TestEnv;
impl Env for TestEnv {
    fn host(&mut self, _: u32, _: &FuncType, _: &mut [u64]) -> Result<(), Trap> {
        Err(Trap::Error("unexpected host call"))
    }
    fn grew(&mut self, _: &Memory) {}
    fn stopped(&mut self) -> bool {
        false
    }
}

type Inst = Rc<Instance>;

fn get_export(s: &Store, inst: &Inst, name: &str) -> Option<Extern> {
    let e = inst.module.exports.iter().find(|e| e.name == name)?;
    Some(s.export(inst, e))
}

fn link_and_start(s: &Store, reg: &HashMap<(String, String), Extern>, bytes: Vec<u8>, interp: bool) -> Result<Inst, Trap> {
    let m = Rc::new(Module::new(bytes).map_err(|_| Trap::Error("compile"))?);
    let mut ext = Vec::with_capacity(m.imports.len());
    for im in &m.imports {
        ext.push(reg.get(&(im.module.clone(), im.name.clone())).cloned().ok_or(Trap::Error("import"))?);
    }
    let id = s.link(&m, ext).map_err(|e| e.err().unwrap_or(Trap::Error("link")))?;
    let inst = s.insts.borrow()[id as usize].clone();
    inst.force_interp.set(interp);
    if let Some(f) = m.start {
        s.call(&mut TestEnv, inst.funcs[f as usize], &mut vec![])?;
    }
    Ok(inst)
}

fn run_act(s: &Store, cur: &Option<Inst>, mods: &HashMap<String, Inst>, a: &Json) -> Result<(Vec<u64>, Vec<u8>), Trap> {
    let inst = match a.get("who").and_then(Json::as_str) {
        Some(who) => mods.get(who).cloned().ok_or(Trap::Error("unknown module"))?,
        None => cur.clone().ok_or(Trap::Error("no current module"))?,
    };
    let name = a.s("name");
    let e = inst.module.exports.iter().find(|e| e.name == name).ok_or(Trap::Error("unknown export"))?;
    if a.s("do") == "get" {
        if e.kind != 3 {
            return Err(Trap::Error("not a global"));
        }
        let g = &inst.globals[e.at as usize];
        let ty = g.ty.ty;
        let v = if ty == V128 { vec![g.v.get(), g.v2.get()] } else { vec![g.v.get()] };
        return Ok((v, vec![ty]));
    }
    if e.kind != 0 {
        return Err(Trap::Error("not a function"));
    }
    let f = inst.funcs[e.at as usize];
    let t = s.type_of(f).clone();
    let mut v = Vec::new();
    for a in a.get("args").map(Json::as_arr).unwrap_or(&[]) {
        let arr = a.as_arr();
        let ty = arr.first().and_then(Json::as_f64).unwrap_or(0.) as u8;
        v.push(hex_u64(arr.get(1).and_then(Json::as_str).unwrap_or("0")));
        if ty == V128 {
            v.push(hex_u64(arr.get(2).and_then(Json::as_str).unwrap_or("0")));
        }
    }
    s.call(&mut TestEnv, f, &mut v)?;
    Ok((v, t.results.to_vec()))
}

fn match_one(w: &[u64], ty: u8, spec: &Json) -> bool {
    if let Some(e) = spec.get("e") {
        return e.as_arr().iter().any(|alt| match_one(w, ty, alt));
    }
    match ty {
        I32 => (w[0] as u32) as u64 == hex_u64(spec.s("a")),
        I64 => w[0] == hex_u64(spec.s("a")),
        F32 => {
            if spec.b("n") {
                f32::from_bits(w[0] as u32).is_nan()
            } else {
                (w[0] as u32) == hex_u64(spec.s("a")) as u32
            }
        }
        F64 => {
            if spec.b("n") {
                f64::from_bits(w[0]).is_nan()
            } else {
                w[0] == hex_u64(spec.s("a"))
            }
        }
        V128 => {
            let lo = hex_u64(spec.s("lo")).to_le_bytes();
            let hi = hex_u64(spec.s("hi")).to_le_bytes();
            let mut exp = [0u8; 16];
            exp[..8].copy_from_slice(&lo);
            exp[8..].copy_from_slice(&hi);
            let mut act = [0u8; 16];
            act[..8].copy_from_slice(&w[0].to_le_bytes());
            act[8..].copy_from_slice(&w[1].to_le_bytes());
            let width = spec.n("w") as usize;
            let tags = spec.s("tags").as_bytes();
            let n = 16 / width;
            for i in 0..n {
                let (a, b) = (&act[i * width..(i + 1) * width], &exp[i * width..(i + 1) * width]);
                let ok = match tags[i] {
                    b'x' => a == b,
                    b'c' => {
                        if width == 4 {
                            u32::from_le_bytes(a.try_into().unwrap()) & 0x7fff_ffff == 0x7fc0_0000
                        } else {
                            u64::from_le_bytes(a.try_into().unwrap()) & 0x7fff_ffff_ffff_ffff == 0x7ff8_0000_0000_0000
                        }
                    }
                    _ => {
                        if width == 4 {
                            f32::from_le_bytes(a.try_into().unwrap()).is_nan()
                        } else {
                            f64::from_le_bytes(a.try_into().unwrap()).is_nan()
                        }
                    }
                };
                if !ok {
                    return false;
                }
            }
            true
        }
        _ => false,
    }
}

fn match_all(v: &[u64], types: &[u8], want: &[Json]) -> bool {
    if types.len() != want.len() {
        return false;
    }
    let mut off = 0usize;
    for (i, t) in types.iter().enumerate() {
        let w = if *t == V128 { 2 } else { 1 };
        if off + w > v.len() || !match_one(&v[off..off + w], *t, &want[i]) {
            return false;
        }
        off += w;
    }
    true
}

fn run_official_spec(interp: bool) {
    let path = std::env::var("SIMD_SPEC_JSON").unwrap_or_else(|_| "/home/vm/.local/share/graviton-dev/work/wasmsimd/simd_spec.json".into());
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("skipping official SIMD spec suite (not found at {path})");
        return;
    };
    let only = std::env::var("SIMD_SPEC_ONLY").unwrap_or_default();
    let root = parse(&text).expect("parse simd_spec.json");
    let mut ok = 0u32;
    let mut bad = 0u32;
    let mut notes = Vec::new();
    let mut file_bad: HashMap<String, u32> = HashMap::new();
    for f in root.as_arr() {
        let fa = f.as_arr();
        let fname = fa[0].as_str().unwrap_or("").to_string();
        if !only.is_empty() && !fname.contains(&only) {
            continue;
        }
        let s = Store::default();
        let mut reg: HashMap<(String, String), Extern> = HashMap::new();
        let mut mods: HashMap<String, Inst> = HashMap::new();
        let mut cur: Option<Inst> = None;
        for c in fa[1].as_arr() {
            let line = c.n("line") as u32;
            let kind = c.s("k");
            let mut fail = false;
            let mut why = String::new();
            match kind {
                "module" => {
                    let bytes = b64(c.s("b"));
                    if c.b("def") {
                        if Module::new(bytes).is_err() {
                            fail = true;
                            why = "module definition failed to compile".into();
                        }
                    } else {
                        match link_and_start(&s, &reg, bytes, interp) {
                            Ok(inst) => {
                                if let Some(n) = c.get("name").and_then(Json::as_str) {
                                    mods.insert(n.to_string(), inst.clone());
                                }
                                cur = Some(inst);
                            }
                            Err(t) => {
                                fail = true;
                                why = format!("module instantiate failed: {t:?}");
                            }
                        }
                    }
                }
                "lost" => {
                    cur = None;
                }
                "register" => {
                    let src = match c.get("who").and_then(Json::as_str) {
                        Some(w) => mods.get(w).cloned(),
                        None => cur.clone(),
                    };
                    if let Some(inst) = src {
                        for e in &inst.module.exports {
                            if let Some(x) = get_export(&s, &inst, &e.name) {
                                reg.insert((c.s("as").to_string(), e.name.clone()), x);
                            }
                        }
                    } else {
                        fail = true;
                        why = "register without module".into();
                    }
                }
                "act" => {
                    if let Err(t) = run_act(&s, &cur, &mods, c.get("act").unwrap()) {
                        fail = true;
                        why = format!("act trapped: {t:?}");
                    }
                }
                "return" => match run_act(&s, &cur, &mods, c.get("act").unwrap()) {
                    Ok((v, types)) => {
                        if !match_all(&v, &types, c.get("want").map(Json::as_arr).unwrap_or(&[])) {
                            fail = true;
                            why = format!("return mismatch got {v:x?} types {types:?}");
                        }
                    }
                    Err(t) => {
                        fail = true;
                        why = format!("return trapped: {t:?}");
                    }
                },
                "trap" => match run_act(&s, &cur, &mods, c.get("act").unwrap()) {
                    Ok(_) => {
                        fail = true;
                        why = "expected trap, returned".into();
                    }
                    Err(_) => {}
                },
                "badstart" => match link_and_start(&s, &reg, b64(c.s("b")), interp) {
                    Ok(_) => {
                        fail = true;
                        why = "expected start trap, instantiated".into();
                    }
                    Err(_) => {}
                },
                "invalid" => {
                    if Module::new(b64(c.s("b"))).is_ok() {
                        fail = true;
                        why = format!("expected invalid ({}) module accepted", c.s("text"));
                    }
                }
                "unlink" => {
                    let bytes = b64(c.s("b"));
                    match Module::new(bytes) {
                        Err(e) => {
                            fail = true;
                            why = format!("unlinkable module failed validation: {e}");
                        }
                        Ok(m) => {
                            let mr = Rc::new(m);
                            let mut ext = Vec::new();
                            let mut missing = false;
                            for im in &mr.imports {
                                if let Some(x) = reg.get(&(im.module.clone(), im.name.clone())) {
                                    ext.push(x.clone());
                                } else {
                                    missing = true;
                                }
                            }
                            if missing {
                                continue;
                            }
                            match s.link(&mr, ext) {
                                Ok(id) => {
                                    let inst = s.insts.borrow()[id as usize].clone();
                                    inst.force_interp.set(interp);
                                    let r = if let Some(st) = mr.start { s.call(&mut TestEnv, inst.funcs[st as usize], &mut vec![]) } else { Ok(()) };
                                    if r.is_ok() {
                                        fail = true;
                                        why = "expected unlinkable, linked".into();
                                    }
                                }
                                Err(_) => {}
                            }
                        }
                    }
                }
                _ => {}
            }
            if fail {
                bad += 1;
                *file_bad.entry(fname.clone()).or_insert(0) += 1;
                if notes.len() < 60 {
                    notes.push(format!("{fname}:{line} {kind}: {why}"));
                }
            } else {
                ok += 1;
            }
        }
    }
    let mut fb: Vec<_> = file_bad.into_iter().collect();
    fb.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    eprintln!("official SIMD spec (interp={interp}): {ok} ok, {bad} bad; worst files: {fb:?}");
    for n in &notes {
        eprintln!("  NOTE {n}");
    }
    assert_eq!(bad, 0, "official SIMD spec failures (interp={interp})");
}

#[test]
fn official_simd_spec_jit() {
    run_official_spec(false);
}

#[test]
fn official_simd_spec_interp() {
    run_official_spec(true);
}

#[test]
fn simd_composite_values() {
    let bytes: Vec<u8> = vec![0,97,115,109,1,0,0,0,1,46,7,96,2,123,127,1,123,96,2,123,123,2,123,123,96,3,123,123,127,1,123,96,2,127,123,1,123,96,1,123,1,123,96,2,123,127,3,123,127,123,96,2,123,127,1,127,3,8,7,1,2,3,0,4,5,6,6,22,1,123,1,253,12,1,0,0,0,2,0,0,0,3,0,0,0,4,0,0,0,11,7,51,7,4,115,119,97,112,0,0,3,115,101,108,0,1,3,98,108,107,0,2,5,108,111,111,112,115,0,3,4,103,108,111,98,0,4,3,109,118,105,0,5,7,99,97,108,108,109,118,105,0,6,10,160,1,7,6,0,32,1,32,0,11,9,0,32,0,32,1,32,2,27,11,30,0,2,123,32,1,32,0,13,0,26,253,12,255,255,255,255,254,255,255,255,253,255,255,255,252,255,255,255,11,11,43,1,1,123,32,0,33,2,2,64,3,64,32,1,65,0,76,13,1,32,2,65,3,253,17,253,174,1,33,2,32,1,65,1,107,33,1,12,0,11,11,32,2,11,13,0,32,0,36,0,35,0,35,0,253,174,1,11,32,0,32,0,32,1,65,7,106,32,0,253,12,5,0,0,0,5,0,0,0,5,0,0,0,5,0,0,0,253,174,1,11,19,1,1,123,32,0,32,1,16,5,33,2,26,26,32,2,253,27,2,11];
    for interp in [false, true] {
        let s = Store::default();
        let m = Rc::new(Module::new(bytes.clone()).expect("module compiles"));
        let id = s.link(&m, vec![]).unwrap();
        let inst = s.insts.borrow()[id as usize].clone();
        inst.force_interp.set(interp);
        let find = |name: &str| -> u32 {
            let e = m.exports.iter().find(|e| e.name == name).unwrap();
            match s.export(&inst, e) { Extern::Func(f) => f, _ => unreachable!() }
        };
        // values from i32x4 lanes
        let v = |a: i32, b: i32, c: i32, d: i32| -> Vec<u64> {
            let mut bytes = [0u8; 16];
            bytes[0..4].copy_from_slice(&a.to_le_bytes());
            bytes[4..8].copy_from_slice(&b.to_le_bytes());
            bytes[8..12].copy_from_slice(&c.to_le_bytes());
            bytes[12..16].copy_from_slice(&d.to_le_bytes());
            vec![u64::from_le_bytes(bytes[0..8].try_into().unwrap()), u64::from_le_bytes(bytes[8..16].try_into().unwrap())]
        };
        let cat = |mut a: Vec<u64>, b: Vec<u64>| { a.extend(b); a };

        let va = v(10, 20, 30, 40);
        let vb = v(-1, 5, 100, -7);
        let mut r = cat(va.clone(), vb.clone());
        s.call(&mut TestEnv, find("swap"), &mut r).unwrap();
        assert_eq!(r, cat(vb.clone(), va.clone()), "swap interp={interp}");

        let mut r = cat(va.clone(), vb.clone());
        r.push(0);
        s.call(&mut TestEnv, find("sel"), &mut r).unwrap();
        assert_eq!(r, vb, "select false");

        let mut r = cat(va.clone(), vb.clone());
        r.push(1);
        s.call(&mut TestEnv, find("sel"), &mut r).unwrap();
        assert_eq!(r, va, "select true");

        for cond in [0u64, 1, 7] {
            let mut r = vec![cond];
            r.extend(va.clone());
            s.call(&mut TestEnv, find("blk"), &mut r).unwrap();
            let want = if cond != 0 { va.clone() } else { v(-1, -2, -3, -4) };
            assert_eq!(r, want, "blk cond={cond}");
        }

        let mut r = va.clone();
        r.push(5);
        s.call(&mut TestEnv, find("loops"), &mut r).unwrap();
        assert_eq!(r, v(25, 35, 45, 55), "loops");

        let mut r = vb.clone();
        s.call(&mut TestEnv, find("glob"), &mut r).unwrap();
        assert_eq!(r, v(-2, 10, 200, -14), "glob");

        let mut r = va.clone();
        r.push(11);
        s.call(&mut TestEnv, find("callmvi"), &mut r).unwrap();
        assert_eq!(r, vec![35], "callmvi");
    }
}

#[test]
fn br_table_const_operands() {
    let bytes: Vec<u8> = vec![0,97,115,109,1,0,0,0,1,12,2,96,1,127,2,127,127,96,0,2,127,127,3,2,1,0,7,5,1,1,102,0,0,10,25,1,23,0,2,1,65,50,65,51,32,0,14,2,0,1,0,65,51,65,125,11,65,52,106,11];
    for interp in [false, true] {
        let s = Store::default();
        let m = Rc::new(Module::new(bytes.clone()).unwrap());
        let id = s.link(&m, vec![]).unwrap();
        let inst = s.insts.borrow()[id as usize].clone();
        inst.force_interp.set(interp);
        for (x, want) in [(0i64, vec![50, 103]), (1, vec![50, 51]), (2, vec![50, 103]), (-3, vec![50, 103]), (5, vec![50, 103])] {
            let mut v = vec![x as u32 as u64];
            s.call(&mut TestEnv, inst.funcs[0], &mut v).unwrap();
            assert_eq!(v, want, "br_table interp={interp} x={x}");
        }
    }
}

/// A branch out of a block puts its values where the code behind the block reads them, whatever
/// is under them on the stack: a `v128` is two slots wide, and so is one that the block gives.
#[test]
fn branch_values_next_to_v128() {
    let konst = |lo: u8, hi: u8| {
        let mut c: Vec<u8> = vec![0xfd, 0x0c];
        c.extend([lo; 8]);
        c.extend([hi; 8]);
        c
    };
    let mut bodies: Vec<Vec<u8>> = vec![];
    // (block (result i32 i32) (v128.const A) (i32.const 7) (i32.const 9) LEAVE), which is `br 0`,
    // `(br_if 0 (i32.const 1)) unreachable` or `(br_table 0 (i32.const 0))`.
    for leave in [vec![0x0cu8, 0], vec![0x41, 1, 0x0d, 0, 0x00], vec![0x41, 0, 0x0e, 0, 0]] {
        let mut b: Vec<u8> = vec![0, 0x02, 0];
        b.extend(konst(0x11, 0x22));
        b.extend([0x41u8, 7, 0x41, 9]);
        b.extend(leave);
        b.extend([0x0bu8, 0x0b]);
        bodies.push(b);
    }
    // (block (result v128 i32) (i32.const 5) (v128.const B) (i32.const 3) (br 0))
    let mut b: Vec<u8> = vec![0, 0x02, 1, 0x41, 5];
    b.extend(konst(0x33, 0x44));
    b.extend([0x41u8, 3, 0x0c, 0, 0x0b, 0x0b]);
    bodies.push(b);
    // (block (result v128) (i32.const 5) (v128.const B) (br 0))
    let mut b: Vec<u8> = vec![0, 0x02, 0x7b, 0x41, 5];
    b.extend(konst(0x33, 0x44));
    b.extend([0x0cu8, 0, 0x0b, 0x0b]);
    bodies.push(b);
    let mut code: Vec<u8> = vec![bodies.len() as u8];
    for b in &bodies {
        code.push(b.len() as u8);
        code.extend(b);
    }
    // The types [] -> [i32 i32], [] -> [v128 i32] and [] -> [v128], and five functions.
    let mut bytes = b"\0asm\x01\0\0\0\x01\x0f\x03\x60\0\x02\x7f\x7f\x60\0\x02\x7b\x7f\x60\0\x01\x7b\x03\x06\x05\0\0\0\x01\x02\x0a".to_vec();
    bytes.extend([(code.len() & 127) as u8 | 128, (code.len() >> 7) as u8]);
    bytes.extend(code);
    for interp in [false, true] {
        let s = Store::default();
        let m = Rc::new(Module::new(bytes.clone()).expect("module compiles"));
        let id = s.link(&m, vec![]).unwrap();
        let inst = s.insts.borrow()[id as usize].clone();
        inst.force_interp.set(interp);
        let run = |f: usize| {
            let mut v: Vec<u64> = vec![];
            s.call(&mut TestEnv, inst.funcs[f], &mut v).unwrap();
            v
        };
        for f in 0..3 {
            assert_eq!(run(f), vec![7u64, 9], "two i32 over a v128, function {f}, interp={interp}");
        }
        let (lo, hi) = (0x3333_3333_3333_3333u64, 0x4444_4444_4444_4444u64);
        assert_eq!(run(3), vec![lo, hi, 3], "v128 and i32 over an i32, interp={interp}");
        assert_eq!(run(4), vec![lo, hi], "v128 over an i32, interp={interp}");
    }
}

/// A `v128` operation on memory takes its address as the others do: 32 bits, whatever else is in
/// the slot.
#[test]
fn simd_address_has_32_bits() {
    // (memory 1) (func (param i32) (result v128) (v128.load (local.get 0)))
    // (func (param i32) (result v128) (v128.load8_splat (local.get 0)))
    let bytes = b"\0asm\x01\0\0\0\x01\x06\x01\x60\x01\x7f\x01\x7b\x03\x03\x02\0\0\x05\x03\x01\0\x01\x0a\x13\x02\x08\0\x20\0\xfd\0\0\0\x0b\x08\0\x20\0\xfd\x07\0\0\x0b".to_vec();
    for interp in [false, true] {
        let s = Store::default();
        let m = Rc::new(Module::new(bytes.clone()).expect("module compiles"));
        let id = s.link(&m, vec![]).unwrap();
        let inst = s.insts.borrow()[id as usize].clone();
        inst.force_interp.set(interp);
        // Far behind the end with 32 bits; with all 64 the sum would wrap around to 8 bytes before the memory.
        let mut v: Vec<u64> = vec![0xffff_ffff_ffff_fff8];
        assert_eq!(s.call(&mut TestEnv, inst.funcs[0], &mut v), Err(super::run::BOUNDS), "interp={interp}");
        // The first byte, as for `i32.load8_u`.
        let mut v: Vec<u64> = vec![1 << 32];
        s.call(&mut TestEnv, inst.funcs[1], &mut v).unwrap();
        assert_eq!(v, vec![0u64, 0], "interp={interp}");
    }
}
