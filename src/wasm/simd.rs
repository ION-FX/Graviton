//! WebAssembly SIMD 1.0: exact semantics of the `v128` instructions, shared by the interpreter
//! and the JIT (which calls this through `Store::step` for anything it does not inline).
//!
//! A `v128` value in a frame is two consecutive 64-bit words: `V(lo, hi)`. Lanes are numbered from
//! the low end, so byte lane `i` is bits `8*i .. 8*i+8` of word `i / 8`.
use super::compile::{Code, Op, K};
use super::run::{Trap, BOUNDS};
use super::*;

#[derive(Clone, Copy, Debug)]
pub struct V(pub u64, pub u64);

pub fn handles(k: K) -> bool {
    (K::V128Load as u16..=K::GlobalSetV as u16).contains(&(k as u16))
}

#[inline]
fn u8s(v: V) -> [u8; 16] {
    let w = [v.0, v.1];
    std::array::from_fn(|i| (w[i / 8] >> (8 * (i % 8))) as u8)
}
#[inline]
fn v_u8(a: [u8; 16]) -> V {
    let (mut lo, mut hi) = (0u64, 0u64);
    for i in 0..8 { lo |= (a[i] as u64) << (8 * i); }
    for i in 0..8 { hi |= (a[i + 8] as u64) << (8 * i); }
    V(lo, hi)
}
#[inline]
fn u16s(v: V) -> [u16; 8] {
    let w = [v.0, v.1];
    std::array::from_fn(|i| (w[i / 4] >> (16 * (i % 4))) as u16)
}
#[inline]
fn v_u16(a: [u16; 8]) -> V {
    let (mut lo, mut hi) = (0u64, 0u64);
    for i in 0..4 { lo |= (a[i] as u64) << (16 * i); }
    for i in 0..4 { hi |= (a[i + 4] as u64) << (16 * i); }
    V(lo, hi)
}
#[inline]
fn u32s(v: V) -> [u32; 4] {
    [(v.0 & 0xffff_ffff) as u32, (v.0 >> 32) as u32, (v.1 & 0xffff_ffff) as u32, (v.1 >> 32) as u32]
}
#[inline]
fn v_u32(a: [u32; 4]) -> V {
    V(a[0] as u64 | ((a[1] as u64) << 32), a[2] as u64 | ((a[3] as u64) << 32))
}
#[inline]
fn u64s(v: V) -> [u64; 2] {
    [v.0, v.1]
}
#[inline]
fn v_u64(a: [u64; 2]) -> V {
    V(a[0], a[1])
}
#[inline]
fn i8s(v: V) -> [i8; 16] { u8s(v).map(|x| x as i8) }
#[inline]
fn i16s(v: V) -> [i16; 8] { u16s(v).map(|x| x as i16) }
#[inline]
fn i32s(v: V) -> [i32; 4] { u32s(v).map(|x| x as i32) }
#[inline]
fn i64s(v: V) -> [i64; 2] { u64s(v).map(|x| x as i64) }
#[inline]
fn f32s(v: V) -> [f32; 4] { u32s(v).map(f32::from_bits) }
#[inline]
fn f64s(v: V) -> [f64; 2] { u64s(v).map(f64::from_bits) }

#[inline]
fn sat_i8(x: i32) -> i8 { x.clamp(-128, 127) as i8 }
#[inline]
fn sat_u8(x: i32) -> u8 { x.clamp(0, 255) as u8 }
#[inline]
fn sat_i16(x: i32) -> i16 { x.clamp(-32768, 32767) as i16 }
#[inline]
fn sat_u16(x: i32) -> u16 { x.clamp(0, 65535) as u16 }

#[inline]
fn wasm_min_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() { a + b } else if a == b { f32::from_bits(a.to_bits() | b.to_bits()) } else { a.min(b) }
}
#[inline]
fn wasm_max_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() { a + b } else if a == b { f32::from_bits(a.to_bits() & b.to_bits()) } else { a.max(b) }
}
#[inline]
fn wasm_min_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { a + b } else if a == b { f64::from_bits(a.to_bits() | b.to_bits()) } else { a.min(b) }
}
#[inline]
fn wasm_max_f64(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { a + b } else if a == b { f64::from_bits(a.to_bits() & b.to_bits()) } else { a.max(b) }
}

#[inline]
unsafe fn read_v(fp: *mut u64, s: u16) -> V {
    V(*fp.add(s as usize), *fp.add(s as usize + 1))
}
#[inline]
unsafe fn write_v(fp: *mut u64, s: u16, v: V) {
    *fp.add(s as usize) = v.0;
    *fp.add(s as usize + 1) = v.1;
}
#[inline]
unsafe fn load_bytes(p: *const u8) -> V {
    let lo = u64::from_le((p as *const u64).read_unaligned());
    let hi = u64::from_le((p.add(8) as *const u64).read_unaligned());
    V(lo, hi)
}
#[inline]
unsafe fn store_bytes(p: *mut u8, v: V) {
    (p as *mut u64).write_unaligned(v.0.to_le());
    (p.add(8) as *mut u64).write_unaligned(v.1.to_le());
}
/// The place in memory of `size` bytes. An address has 32 bits, whatever else is in its slot, and
/// no sum may wrap around: either would lead to a place before the memory.
#[inline]
fn place(mem: *mut u8, len: u64, addr: u32, off: u64, size: u64) -> Result<*mut u8, Trap> {
    let a = (addr as u64).checked_add(off).ok_or(BOUNDS)?;
    if a.checked_add(size).is_none_or(|end| end > len) { Err(BOUNDS) } else { Ok(unsafe { mem.add(a as usize) }) }
}


impl Store {
    /// Executes a SIMD operation (or `select`/global access on a `v128`). Returns `true` if handled.
    pub fn simd_step(&self, inst: &Instance, o: &Op, fp: *mut u64, code: &Code, mem: *mut u8, len: u64) -> Result<bool, Trap> {
        let k = o.k;
        if !handles(k) { return Ok(false); }
        // SAFETY: all slots named by a checked operation are inside the current frame.
        unsafe {
            match k {
                K::SelectV => {
                    // The condition is an i32, as for `Select`.
                    let yes = *fp.add(o.x as usize) as u32 != 0;
                    let v = if yes { read_v(fp, o.b) } else { read_v(fp, o.c) };
                    write_v(fp, o.a, v);
                    return Ok(true);
                }
                K::GlobalGetV => {
                    let g = &inst.globals[o.x as usize];
                    write_v(fp, o.a, V(g.v.get(), g.v2.get()));
                    return Ok(true);
                }
                K::GlobalSetV => {
                    let v = read_v(fp, o.b);
                    inst.globals[o.x as usize].v.set(v.0);
                    inst.globals[o.x as usize].v2.set(v.1);
                    return Ok(true);
                }
                _ => {}
            }

            match k {

                K::I8X16ExtractLaneS => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = i8s(a)[lane] as u32 as u64; return Ok(true); },
                K::I8X16ExtractLaneU => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = u8s(a)[lane] as u64; return Ok(true); },
                K::I16X8ExtractLaneS => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = i16s(a)[lane] as u32 as u64; return Ok(true); },
                K::I16X8ExtractLaneU => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = u16s(a)[lane] as u64; return Ok(true); },
                K::I32X4ExtractLane => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = u32s(a)[lane] as u64; return Ok(true); },
                K::I64X2ExtractLane => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = u64s(a)[lane]; return Ok(true); },
                K::F32X4ExtractLane => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = u32s(a)[lane] as u64; return Ok(true); },
                K::F64X2ExtractLane => { let a = read_v(fp, o.b); let lane = o.x as usize; *fp.add(o.a as usize) = u64s(a)[lane]; return Ok(true); },
                _ => {}
            }
            match k {
                K::V128AnyTrue => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = if a.0 != 0 || a.1 != 0 { 1u64 } else { 0 }; return Ok(true); },
                K::I8X16AllTrue => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = if i8s(a).iter().all(|&x| x != 0) { 1 } else { 0 }; return Ok(true); },
                K::I8X16Bitmask => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = u8s(a).iter().enumerate().fold(0u32, |m, (i, &x)| m | (((x >> 7) as u32) << i)) as u64; return Ok(true); },
                K::I16X8AllTrue => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = if i16s(a).iter().all(|&x| x != 0) { 1 } else { 0 }; return Ok(true); },
                K::I16X8Bitmask => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = u16s(a).iter().enumerate().fold(0u32, |m, (i, &x)| m | (((x >> 15) as u32) << i)) as u64; return Ok(true); },
                K::I32X4AllTrue => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = if i32s(a).iter().all(|&x| x != 0) { 1 } else { 0 }; return Ok(true); },
                K::I32X4Bitmask => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = u32s(a).iter().enumerate().fold(0u32, |m, (i, &x)| m | (((x >> 31) as u32) << i)) as u64; return Ok(true); },
                K::I64X2AllTrue => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = if i64s(a).iter().all(|&x| x != 0) { 1 } else { 0 }; return Ok(true); },
                K::I64X2Bitmask => { let a = read_v(fp, o.b); *fp.add(o.a as usize) = u64s(a).iter().enumerate().fold(0u32, |m, (i, &x)| m | (((x >> 63) as u32) << i)) as u64; return Ok(true); },
                _ => {}
            }
            match k {
                K::V128Load => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 16)?; write_v(fp, o.a, load_bytes(p)); return Ok(true); }
                K::V128Load8x8S => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let mut b = [0u8; 16]; for i in 0..8 { b[2*i..2*i+2].copy_from_slice(&((p.add(i).read() as i8 as i16)).to_le_bytes()); } load_bytes(b.as_ptr()) }); return Ok(true); }
                K::V128Load8x8U => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let mut b = [0u8; 16]; for i in 0..8 { b[2*i] = p.add(i).read(); } load_bytes(b.as_ptr()) }); return Ok(true); }
                K::V128Load16x4S => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let mut b = [0u8; 16]; for i in 0..4 { let v = u16::from_le((p.add(2*i) as *const u16).read_unaligned()) as i16 as i32; b[4*i..4*i+4].copy_from_slice(&v.to_le_bytes()); } load_bytes(b.as_ptr()) }); return Ok(true); }
                K::V128Load16x4U => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let mut b = [0u8; 16]; for i in 0..4 { let v = u16::from_le((p.add(2*i) as *const u16).read_unaligned()); b[4*i..4*i+4].copy_from_slice(&(v as u32).to_le_bytes()); } load_bytes(b.as_ptr()) }); return Ok(true); }
                K::V128Load32x2S => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let mut b = [0u8; 16]; for i in 0..2 { let v = u32::from_le((p.add(4*i) as *const u32).read_unaligned()) as i32 as i64; b[8*i..8*i+8].copy_from_slice(&v.to_le_bytes()); } load_bytes(b.as_ptr()) }); return Ok(true); }
                K::V128Load32x2U => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let mut b = [0u8; 16]; for i in 0..2 { let v = u32::from_le((p.add(4*i) as *const u32).read_unaligned()); b[8*i..8*i+8].copy_from_slice(&(v as u64).to_le_bytes()); } load_bytes(b.as_ptr()) }); return Ok(true); }
                K::V128Load8Splat => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 1)?; write_v(fp, o.a, V(p.read() as u64 * 0x0101_0101_0101_0101, p.read() as u64 * 0x0101_0101_0101_0101)); return Ok(true); }
                K::V128Load16Splat => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 2)?; write_v(fp, o.a, { let v = u16::from_le((p as *const u16).read_unaligned()) as u64 * 0x0001_0001_0001_0001; V(v, v) }); return Ok(true); }
                K::V128Load32Splat => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 4)?; write_v(fp, o.a, { let v = u32::from_le((p as *const u32).read_unaligned()) as u64; V(v | (v << 32), v | (v << 32)) }); return Ok(true); }
                K::V128Load64Splat => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let v = u64::from_le((p as *const u64).read_unaligned()); V(v, v) }); return Ok(true); }
                K::V128Load32Zero => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 4)?; write_v(fp, o.a, { let v = u32::from_le((p as *const u32).read_unaligned()) as u64; V(v, 0) }); return Ok(true); }
                K::V128Load64Zero => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; write_v(fp, o.a, { let v = u64::from_le((p as *const u64).read_unaligned()); V(v, 0) }); return Ok(true); }
                K::V128Load8Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 1)?; let a = read_v(fp, o.c); let lane = (o.x >> 32) as usize; write_v(fp, o.a, { let mut x = u8s(a); x[lane] = p.read(); v_u8(x) }); return Ok(true); }
                K::V128Load16Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 2)?; let a = read_v(fp, o.c); let lane = (o.x >> 32) as usize; write_v(fp, o.a, { let mut x = u16s(a); x[lane] = u16::from_le((p as *const u16).read_unaligned()); v_u16(x) }); return Ok(true); }
                K::V128Load32Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 4)?; let a = read_v(fp, o.c); let lane = (o.x >> 32) as usize; write_v(fp, o.a, { let mut x = u32s(a); x[lane] = u32::from_le((p as *const u32).read_unaligned()); v_u32(x) }); return Ok(true); }
                K::V128Load64Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; let a = read_v(fp, o.c); let lane = (o.x >> 32) as usize; write_v(fp, o.a, { let mut x = u64s(a); x[lane] = u64::from_le((p as *const u64).read_unaligned()); v_u64(x) }); return Ok(true); }
                K::V128Store => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 16)?; store_bytes(p, read_v(fp, o.c)); return Ok(true); }
                K::V128Store8Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 1)?; let v = read_v(fp, o.c); let lane = (o.x >> 32) as usize; p.write(u8s(v)[lane]); return Ok(true); }
                K::V128Store16Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 2)?; let v = read_v(fp, o.c); let lane = (o.x >> 32) as usize; (p as *mut u16).write_unaligned(u16s(v)[lane].to_le()); return Ok(true); }
                K::V128Store32Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 4)?; let v = read_v(fp, o.c); let lane = (o.x >> 32) as usize; (p as *mut u32).write_unaligned(u32s(v)[lane].to_le()); return Ok(true); }
                K::V128Store64Lane => { let p = place(mem, len, *fp.add(o.b as usize) as u32, (o.x as u32) as u64, 8)?; let v = read_v(fp, o.c); let lane = (o.x >> 32) as usize; (p as *mut u64).write_unaligned(u64s(v)[lane].to_le()); return Ok(true); }
                _ => {}
            }
            match k {
                K::I8X16Splat => { write_v(fp, o.a, { let x = (*fp.add(o.b as usize)) as u8; let b = x as u64 * 0x0101_0101_0101_0101; V(b, b) }); return Ok(true); }
                K::I16X8Splat => { write_v(fp, o.a, { let x = (*fp.add(o.b as usize)) as u16 as u64; let b = x * 0x0001_0001_0001_0001; V(b, b) }); return Ok(true); }
                K::I32X4Splat => { write_v(fp, o.a, { let x = (*fp.add(o.b as usize)) as u32 as u64; let b = x | (x << 32); V(b, b) }); return Ok(true); }
                K::I64X2Splat => { write_v(fp, o.a, { let x = *fp.add(o.b as usize); V(x, x) }); return Ok(true); }
                K::F32X4Splat => { write_v(fp, o.a, { let x = (*fp.add(o.b as usize)) as u32 as u64; let b = x | (x << 32); V(b, b) }); return Ok(true); }
                K::F64X2Splat => { write_v(fp, o.a, { let x = *fp.add(o.b as usize); V(x, x) }); return Ok(true); }
                K::I8X16ReplaceLane => { let a = read_v(fp, o.b); let lane = o.x as usize; write_v(fp, o.a, { let mut x = u8s(a); x[lane] = (*fp.add(o.c as usize)) as u8; v_u8(x) }); return Ok(true); }
                K::I16X8ReplaceLane => { let a = read_v(fp, o.b); let lane = o.x as usize; write_v(fp, o.a, { let mut x = u16s(a); x[lane] = (*fp.add(o.c as usize)) as u16; v_u16(x) }); return Ok(true); }
                K::I32X4ReplaceLane => { let a = read_v(fp, o.b); let lane = o.x as usize; write_v(fp, o.a, { let mut x = u32s(a); x[lane] = (*fp.add(o.c as usize)) as u32; v_u32(x) }); return Ok(true); }
                K::I64X2ReplaceLane => { let a = read_v(fp, o.b); let lane = o.x as usize; write_v(fp, o.a, { let mut x = u64s(a); x[lane] = *fp.add(o.c as usize); v_u64(x) }); return Ok(true); }
                K::F32X4ReplaceLane => { let a = read_v(fp, o.b); let lane = o.x as usize; write_v(fp, o.a, { let mut x = u32s(a); x[lane] = (*fp.add(o.c as usize)) as u32; v_u32(x) }); return Ok(true); }
                K::F64X2ReplaceLane => { let a = read_v(fp, o.b); let lane = o.x as usize; write_v(fp, o.a, { let mut x = u64s(a); x[lane] = *fp.add(o.c as usize); v_u64(x) }); return Ok(true); }
                _ => {}
            }

            if k == K::V128Bitselect {
                let (a, b, m) = (read_v(fp, o.b), read_v(fp, o.c), read_v(fp, o.x as u16));
                write_v(fp, o.a, V((a.0 & m.0) | (b.0 & !m.0), (a.1 & m.1) | (b.1 & !m.1)));
                return Ok(true);
            }
            if k == K::I8X16Shuffle {
                let idx = code.shuffles[o.x as usize];
                let (xa, yb) = (u8s(read_v(fp, o.b)), u8s(read_v(fp, o.c)));
                write_v(fp, o.a, v_u8(std::array::from_fn(|i| if idx[i] < 16 { xa[idx[i] as usize] } else { yb[(idx[i] - 16) as usize] })));
                return Ok(true);
            }

            let a = read_v(fp, o.b);
            let c_word = *fp.add(o.c as usize);
            match k {

                K::I8X16Shl => { write_v(fp, o.a, { let x = u8s(a); let s = (c_word as u32) & 7; v_u8(std::array::from_fn(|i| x[i].wrapping_shl(s))) }); return Ok(true); }
                K::I8X16ShrS => { write_v(fp, o.a, { let x = i8s(a); let s = (c_word as u32) & 7; v_u8(std::array::from_fn(|i| x[i].wrapping_shr(s) as u8)) }); return Ok(true); }
                K::I8X16ShrU => { write_v(fp, o.a, { let x = u8s(a); let s = (c_word as u32) & 7; v_u8(std::array::from_fn(|i| x[i].wrapping_shr(s))) }); return Ok(true); }
                K::I16X8Shl => { write_v(fp, o.a, { let x = u16s(a); let s = (c_word as u32) & 15; v_u16(std::array::from_fn(|i| x[i].wrapping_shl(s))) }); return Ok(true); }
                K::I16X8ShrS => { write_v(fp, o.a, { let x = i16s(a); let s = (c_word as u32) & 15; v_u16(std::array::from_fn(|i| x[i].wrapping_shr(s) as u16)) }); return Ok(true); }
                K::I16X8ShrU => { write_v(fp, o.a, { let x = u16s(a); let s = (c_word as u32) & 15; v_u16(std::array::from_fn(|i| x[i].wrapping_shr(s))) }); return Ok(true); }
                K::I32X4Shl => { write_v(fp, o.a, { let x = u32s(a); let s = (c_word as u32) & 31; v_u32(std::array::from_fn(|i| x[i].wrapping_shl(s))) }); return Ok(true); }
                K::I32X4ShrS => { write_v(fp, o.a, { let x = i32s(a); let s = (c_word as u32) & 31; v_u32(std::array::from_fn(|i| x[i].wrapping_shr(s) as u32)) }); return Ok(true); }
                K::I32X4ShrU => { write_v(fp, o.a, { let x = u32s(a); let s = (c_word as u32) & 31; v_u32(std::array::from_fn(|i| x[i].wrapping_shr(s))) }); return Ok(true); }
                K::I64X2Shl => { write_v(fp, o.a, { let x = u64s(a); let s = (c_word as u32) & 63; v_u64(std::array::from_fn(|i| x[i].wrapping_shl(s))) }); return Ok(true); }
                K::I64X2ShrS => { write_v(fp, o.a, { let x = i64s(a); let s = (c_word as u32) & 63; v_u64(std::array::from_fn(|i| x[i].wrapping_shr(s) as u64)) }); return Ok(true); }
                K::I64X2ShrU => { write_v(fp, o.a, { let x = u64s(a); let s = (c_word as u32) & 63; v_u64(std::array::from_fn(|i| x[i].wrapping_shr(s))) }); return Ok(true); }
                _ => {}
            }

            let b = read_v(fp, o.c);
            let res: V = match k {
                K::I8X16Swizzle => { let (xa, idx) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if idx[i] < 16 { xa[idx[i] as usize] } else { 0 })) },
                K::I8X16Eq => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if xa[i] == yb[i] { 255 as u8 } else { 0 })) },
                K::I8X16Ne => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if xa[i] != yb[i] { 255 as u8 } else { 0 })) },
                K::I8X16LtS => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if (xa[i] as i8) < (yb[i] as i8) { 255 as u8 } else { 0 })) },
                K::I8X16LtU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if xa[i] < yb[i] { 255 as u8 } else { 0 })) },
                K::I8X16GtS => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if (xa[i] as i8) > (yb[i] as i8) { 255 as u8 } else { 0 })) },
                K::I8X16GtU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if xa[i] > yb[i] { 255 as u8 } else { 0 })) },
                K::I8X16LeS => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if (xa[i] as i8) <= (yb[i] as i8) { 255 as u8 } else { 0 })) },
                K::I8X16LeU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if xa[i] <= yb[i] { 255 as u8 } else { 0 })) },
                K::I8X16GeS => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if (xa[i] as i8) >= (yb[i] as i8) { 255 as u8 } else { 0 })) },
                K::I8X16GeU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| if xa[i] >= yb[i] { 255 as u8 } else { 0 })) },
                K::I16X8Eq => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if xa[i] == yb[i] { 65535 as u16 } else { 0 })) },
                K::I16X8Ne => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if xa[i] != yb[i] { 65535 as u16 } else { 0 })) },
                K::I16X8LtS => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if (xa[i] as i16) < (yb[i] as i16) { 65535 as u16 } else { 0 })) },
                K::I16X8LtU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if xa[i] < yb[i] { 65535 as u16 } else { 0 })) },
                K::I16X8GtS => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if (xa[i] as i16) > (yb[i] as i16) { 65535 as u16 } else { 0 })) },
                K::I16X8GtU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if xa[i] > yb[i] { 65535 as u16 } else { 0 })) },
                K::I16X8LeS => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if (xa[i] as i16) <= (yb[i] as i16) { 65535 as u16 } else { 0 })) },
                K::I16X8LeU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if xa[i] <= yb[i] { 65535 as u16 } else { 0 })) },
                K::I16X8GeS => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if (xa[i] as i16) >= (yb[i] as i16) { 65535 as u16 } else { 0 })) },
                K::I16X8GeU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| if xa[i] >= yb[i] { 65535 as u16 } else { 0 })) },
                K::I32X4Eq => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if xa[i] == yb[i] { 4294967295 as u32 } else { 0 })) },
                K::I32X4Ne => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if xa[i] != yb[i] { 4294967295 as u32 } else { 0 })) },
                K::I32X4LtS => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if (xa[i] as i32) < (yb[i] as i32) { 4294967295 as u32 } else { 0 })) },
                K::I32X4LtU => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if xa[i] < yb[i] { 4294967295 as u32 } else { 0 })) },
                K::I32X4GtS => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if (xa[i] as i32) > (yb[i] as i32) { 4294967295 as u32 } else { 0 })) },
                K::I32X4GtU => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if xa[i] > yb[i] { 4294967295 as u32 } else { 0 })) },
                K::I32X4LeS => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if (xa[i] as i32) <= (yb[i] as i32) { 4294967295 as u32 } else { 0 })) },
                K::I32X4LeU => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if xa[i] <= yb[i] { 4294967295 as u32 } else { 0 })) },
                K::I32X4GeS => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if (xa[i] as i32) >= (yb[i] as i32) { 4294967295 as u32 } else { 0 })) },
                K::I32X4GeU => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| if xa[i] >= yb[i] { 4294967295 as u32 } else { 0 })) },
                K::F32X4Eq => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| if xa[i] == yb[i] { 0xffffffffu32 } else { 0 })) },
                K::F32X4Ne => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| if xa[i] != yb[i] { 0xffffffffu32 } else { 0 })) },
                K::F32X4Lt => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| if xa[i] < yb[i] { 0xffffffffu32 } else { 0 })) },
                K::F32X4Gt => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| if xa[i] > yb[i] { 0xffffffffu32 } else { 0 })) },
                K::F32X4Le => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| if xa[i] <= yb[i] { 0xffffffffu32 } else { 0 })) },
                K::F32X4Ge => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| if xa[i] >= yb[i] { 0xffffffffu32 } else { 0 })) },
                K::F64X2Eq => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| if xa[i] == yb[i] { 0xffffffffffffffffu64 } else { 0 })) },
                K::F64X2Ne => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| if xa[i] != yb[i] { 0xffffffffffffffffu64 } else { 0 })) },
                K::F64X2Lt => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| if xa[i] < yb[i] { 0xffffffffffffffffu64 } else { 0 })) },
                K::F64X2Gt => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| if xa[i] > yb[i] { 0xffffffffffffffffu64 } else { 0 })) },
                K::F64X2Le => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| if xa[i] <= yb[i] { 0xffffffffffffffffu64 } else { 0 })) },
                K::F64X2Ge => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| if xa[i] >= yb[i] { 0xffffffffffffffffu64 } else { 0 })) },
                K::V128Not => V(!a.0, !a.1),
                K::V128And => V(a.0 & b.0, a.1 & b.1),
                K::V128Andnot => V(a.0 & !b.0, a.1 & !b.1),
                K::V128Or => V(a.0 | b.0, a.1 | b.1),
                K::V128Xor => V(a.0 ^ b.0, a.1 ^ b.1),
                K::F32X4DemoteF64x2Zero => { let x = f64s(a); v_u32([(x[0] as f32).to_bits(), (x[1] as f32).to_bits(), 0, 0]) },
                K::F64X2PromoteLowF32x4 => { let x = f32s(a); v_u64([(x[0] as f64).to_bits(), (x[1] as f64).to_bits()]) },
                K::I8X16Abs => v_u8(u8s(a).map(|x| (x as i8).wrapping_abs() as u8)),
                K::I8X16Neg => v_u8(u8s(a).map(|x| (x as i8).wrapping_neg() as u8)),
                K::I8X16Popcnt => v_u8(u8s(a).map(|x| x.count_ones() as u8)),
                K::I8X16NarrowI16x8S => { let (xa, yb) = (i16s(a), i16s(b)); v_u8(std::array::from_fn(|i| if i < 8 { sat_i8(xa[i] as i32) as u8 } else { sat_i8(yb[i-8] as i32) as u8 })) },
                K::I8X16NarrowI16x8U => { let (xa, yb) = (i16s(a), i16s(b)); v_u8(std::array::from_fn(|i| if i < 8 { sat_u8(xa[i] as i32) } else { sat_u8(yb[i-8] as i32) })) },
                K::F32X4Ceil => v_u32(f32s(a).map(|x: f32| x.ceil().to_bits())),
                K::F32X4Floor => v_u32(f32s(a).map(|x: f32| x.floor().to_bits())),
                K::F32X4Trunc => v_u32(f32s(a).map(|x: f32| x.trunc().to_bits())),
                K::F32X4Nearest => v_u32(f32s(a).map(|x: f32| x.round_ties_even().to_bits())),
                K::I8X16Add => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| (xa[i] as i8).wrapping_add(yb[i] as i8) as u8)) },
                K::I8X16AddSatS => { let (xa, yb) = (i8s(a), i8s(b)); v_u8(std::array::from_fn(|i| xa[i].saturating_add(yb[i]) as u8)) },
                K::I8X16AddSatU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| xa[i].saturating_add(yb[i]))) },
                K::I8X16Sub => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| (xa[i] as i8).wrapping_sub(yb[i] as i8) as u8)) },
                K::I8X16SubSatS => { let (xa, yb) = (i8s(a), i8s(b)); v_u8(std::array::from_fn(|i| xa[i].saturating_sub(yb[i]) as u8)) },
                K::I8X16SubSatU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| xa[i].saturating_sub(yb[i]))) },
                K::F64X2Ceil => v_u64(f64s(a).map(|x: f64| x.ceil().to_bits())),
                K::F64X2Floor => v_u64(f64s(a).map(|x: f64| x.floor().to_bits())),
                K::I8X16MinS => { let (xa, yb) = (i8s(a), i8s(b)); v_u8(std::array::from_fn(|i| xa[i].min(yb[i]) as u8)) },
                K::I8X16MinU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| xa[i].min(yb[i]))) },
                K::I8X16MaxS => { let (xa, yb) = (i8s(a), i8s(b)); v_u8(std::array::from_fn(|i| xa[i].max(yb[i]) as u8)) },
                K::I8X16MaxU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| xa[i].max(yb[i]))) },
                K::F64X2Trunc => v_u64(f64s(a).map(|x: f64| x.trunc().to_bits())),
                K::I8X16AvgrU => { let (xa, yb) = (u8s(a), u8s(b)); v_u8(std::array::from_fn(|i| ((xa[i] as u32 + yb[i] as u32 + 1) >> 1) as u8)) },
                K::I16X8ExtaddPairwiseI8x16S => { let x = i8s(a); v_u16(std::array::from_fn(|i| (x[2*i] as i16).wrapping_add(x[2*i+1] as i16) as u16)) },
                K::I16X8ExtaddPairwiseI8x16U => { let x = u8s(a); v_u16(std::array::from_fn(|i| (x[2*i] as u16).wrapping_add(x[2*i+1] as u16))) },
                K::I32X4ExtaddPairwiseI16x8S => { let x = i16s(a); v_u32(std::array::from_fn(|i| (x[2*i] as i32).wrapping_add(x[2*i+1] as i32) as u32)) },
                K::I32X4ExtaddPairwiseI16x8U => { let x = u16s(a); v_u32(std::array::from_fn(|i| (x[2*i] as u32).wrapping_add(x[2*i+1] as u32))) },
                K::I16X8Abs => v_u16(u16s(a).map(|x| (x as i16).wrapping_abs() as u16)),
                K::I16X8Neg => v_u16(u16s(a).map(|x| (x as i16).wrapping_neg() as u16)),
                K::I16X8Q15mulrSatS => { let (xa, yb) = (i16s(a), i16s(b)); v_u16(std::array::from_fn(|i| sat_i16(((xa[i] as i32) * (yb[i] as i32) + 0x4000) >> 15) as u16)) },
                K::I16X8NarrowI32x4S => { let (xa, yb) = (i32s(a), i32s(b)); v_u16(std::array::from_fn(|i| if i < 4 { sat_i16(xa[i]) as u16 } else { sat_i16(yb[i-4]) as u16 })) },
                K::I16X8NarrowI32x4U => { let (xa, yb) = (i32s(a), i32s(b)); v_u16(std::array::from_fn(|i| if i < 4 { sat_u16(xa[i]) } else { sat_u16(yb[i-4]) })) },
                K::I16X8ExtendLowI8x16S => { let x = i8s(a); v_u16(std::array::from_fn(|i| (x[i+0] as i16) as u16)) },
                K::I16X8ExtendHighI8x16S => { let x = i8s(a); v_u16(std::array::from_fn(|i| (x[i+8] as i16) as u16)) },
                K::I16X8ExtendLowI8x16U => { let x = u8s(a); v_u16(std::array::from_fn(|i| (x[i+0] as u8) as u16)) },
                K::I16X8ExtendHighI8x16U => { let x = u8s(a); v_u16(std::array::from_fn(|i| (x[i+8] as u8) as u16)) },
                K::I16X8Add => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| (xa[i] as i16).wrapping_add(yb[i] as i16) as u16)) },
                K::I16X8AddSatS => { let (xa, yb) = (i16s(a), i16s(b)); v_u16(std::array::from_fn(|i| xa[i].saturating_add(yb[i]) as u16)) },
                K::I16X8AddSatU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| xa[i].saturating_add(yb[i]))) },
                K::I16X8Sub => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| (xa[i] as i16).wrapping_sub(yb[i] as i16) as u16)) },
                K::I16X8SubSatS => { let (xa, yb) = (i16s(a), i16s(b)); v_u16(std::array::from_fn(|i| xa[i].saturating_sub(yb[i]) as u16)) },
                K::I16X8SubSatU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| xa[i].saturating_sub(yb[i]))) },
                K::F64X2Nearest => v_u64(f64s(a).map(|x: f64| x.round_ties_even().to_bits())),
                K::I16X8Mul => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| xa[i].wrapping_mul(yb[i]))) },
                K::I16X8MinS => { let (xa, yb) = (i16s(a), i16s(b)); v_u16(std::array::from_fn(|i| xa[i].min(yb[i]) as u16)) },
                K::I16X8MinU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| xa[i].min(yb[i]))) },
                K::I16X8MaxS => { let (xa, yb) = (i16s(a), i16s(b)); v_u16(std::array::from_fn(|i| xa[i].max(yb[i]) as u16)) },
                K::I16X8MaxU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| xa[i].max(yb[i]))) },
                K::I16X8AvgrU => { let (xa, yb) = (u16s(a), u16s(b)); v_u16(std::array::from_fn(|i| ((xa[i] as u32 + yb[i] as u32 + 1) >> 1) as u16)) },
                K::I16X8ExtmulLowI8x16S => { let (xa, yb) = (i8s(a), i8s(b)); v_u16(std::array::from_fn(|i| ((xa[i+0] as i16) * (yb[i+0] as i16)) as _)) },
                K::I16X8ExtmulHighI8x16S => { let (xa, yb) = (i8s(a), i8s(b)); v_u16(std::array::from_fn(|i| ((xa[i+8] as i16) * (yb[i+8] as i16)) as _)) },
                K::I16X8ExtmulLowI8x16U => { let (xa, yb) = (u8s(a), u8s(b)); v_u16(std::array::from_fn(|i| ((xa[i+0] as u16) * (yb[i+0] as u16)) as _)) },
                K::I16X8ExtmulHighI8x16U => { let (xa, yb) = (u8s(a), u8s(b)); v_u16(std::array::from_fn(|i| ((xa[i+8] as u16) * (yb[i+8] as u16)) as _)) },
                K::I32X4Abs => v_u32(u32s(a).map(|x| (x as i32).wrapping_abs() as u32)),
                K::I32X4Neg => v_u32(u32s(a).map(|x| (x as i32).wrapping_neg() as u32)),
                K::I32X4ExtendLowI16x8S => { let x = i16s(a); v_u32(std::array::from_fn(|i| (x[i+0] as i16) as u32)) },
                K::I32X4ExtendHighI16x8S => { let x = i16s(a); v_u32(std::array::from_fn(|i| (x[i+4] as i16) as u32)) },
                K::I32X4ExtendLowI16x8U => { let x = u16s(a); v_u32(std::array::from_fn(|i| (x[i+0] as u16) as u32)) },
                K::I32X4ExtendHighI16x8U => { let x = u16s(a); v_u32(std::array::from_fn(|i| (x[i+4] as u16) as u32)) },
                K::I32X4Add => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| (xa[i] as i32).wrapping_add(yb[i] as i32) as u32)) },
                K::I32X4Sub => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| (xa[i] as i32).wrapping_sub(yb[i] as i32) as u32)) },
                K::I32X4Mul => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| xa[i].wrapping_mul(yb[i]))) },
                K::I32X4MinS => { let (xa, yb) = (i32s(a), i32s(b)); v_u32(std::array::from_fn(|i| xa[i].min(yb[i]) as u32)) },
                K::I32X4MinU => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| xa[i].min(yb[i]))) },
                K::I32X4MaxS => { let (xa, yb) = (i32s(a), i32s(b)); v_u32(std::array::from_fn(|i| xa[i].max(yb[i]) as u32)) },
                K::I32X4MaxU => { let (xa, yb) = (u32s(a), u32s(b)); v_u32(std::array::from_fn(|i| xa[i].max(yb[i]))) },
                K::I32X4DotI16x8S => { let (xa, yb) = (i16s(a), i16s(b)); v_u32(std::array::from_fn(|i| ((xa[2*i] as i32) * (yb[2*i] as i32)).wrapping_add((xa[2*i+1] as i32) * (yb[2*i+1] as i32)) as u32)) },
                K::I32X4ExtmulLowI16x8S => { let (xa, yb) = (i16s(a), i16s(b)); v_u32(std::array::from_fn(|i| ((xa[i+0] as i32) * (yb[i+0] as i32)) as _)) },
                K::I32X4ExtmulHighI16x8S => { let (xa, yb) = (i16s(a), i16s(b)); v_u32(std::array::from_fn(|i| ((xa[i+4] as i32) * (yb[i+4] as i32)) as _)) },
                K::I32X4ExtmulLowI16x8U => { let (xa, yb) = (u16s(a), u16s(b)); v_u32(std::array::from_fn(|i| ((xa[i+0] as u32) * (yb[i+0] as u32)) as _)) },
                K::I32X4ExtmulHighI16x8U => { let (xa, yb) = (u16s(a), u16s(b)); v_u32(std::array::from_fn(|i| ((xa[i+4] as u32) * (yb[i+4] as u32)) as _)) },
                K::I64X2Abs => v_u64(u64s(a).map(|x| (x as i64).wrapping_abs() as u64)),
                K::I64X2Neg => v_u64(u64s(a).map(|x| (x as i64).wrapping_neg() as u64)),
                K::I64X2ExtendLowI32x4S => { let x = i32s(a); v_u64(std::array::from_fn(|i| (x[i+0] as i32) as u64)) },
                K::I64X2ExtendHighI32x4S => { let x = i32s(a); v_u64(std::array::from_fn(|i| (x[i+2] as i32) as u64)) },
                K::I64X2ExtendLowI32x4U => { let x = u32s(a); v_u64(std::array::from_fn(|i| (x[i+0] as u32) as u64)) },
                K::I64X2ExtendHighI32x4U => { let x = u32s(a); v_u64(std::array::from_fn(|i| (x[i+2] as u32) as u64)) },
                K::I64X2Add => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| (xa[i] as i64).wrapping_add(yb[i] as i64) as u64)) },
                K::I64X2Sub => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| (xa[i] as i64).wrapping_sub(yb[i] as i64) as u64)) },
                K::I64X2Mul => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| xa[i].wrapping_mul(yb[i]))) },
                K::I64X2Eq => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| if xa[i] == yb[i] { 18446744073709551615 as u64 } else { 0 })) },
                K::I64X2Ne => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| if xa[i] != yb[i] { 18446744073709551615 as u64 } else { 0 })) },
                K::I64X2LtS => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| if (xa[i] as i64) < (yb[i] as i64) { 18446744073709551615 as u64 } else { 0 })) },
                K::I64X2GtS => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| if (xa[i] as i64) > (yb[i] as i64) { 18446744073709551615 as u64 } else { 0 })) },
                K::I64X2LeS => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| if (xa[i] as i64) <= (yb[i] as i64) { 18446744073709551615 as u64 } else { 0 })) },
                K::I64X2GeS => { let (xa, yb) = (u64s(a), u64s(b)); v_u64(std::array::from_fn(|i| if (xa[i] as i64) >= (yb[i] as i64) { 18446744073709551615 as u64 } else { 0 })) },
                K::I64X2ExtmulLowI32x4S => { let (xa, yb) = (i32s(a), i32s(b)); v_u64(std::array::from_fn(|i| ((xa[i+0] as i64) * (yb[i+0] as i64)) as _)) },
                K::I64X2ExtmulHighI32x4S => { let (xa, yb) = (i32s(a), i32s(b)); v_u64(std::array::from_fn(|i| ((xa[i+2] as i64) * (yb[i+2] as i64)) as _)) },
                K::I64X2ExtmulLowI32x4U => { let (xa, yb) = (u32s(a), u32s(b)); v_u64(std::array::from_fn(|i| ((xa[i+0] as u64) * (yb[i+0] as u64)) as _)) },
                K::I64X2ExtmulHighI32x4U => { let (xa, yb) = (u32s(a), u32s(b)); v_u64(std::array::from_fn(|i| ((xa[i+2] as u64) * (yb[i+2] as u64)) as _)) },
                K::F32X4Abs => v_u32(u32s(a).map(|x| x & 0x7fffffffu32)),
                K::F32X4Neg => v_u32(u32s(a).map(|x| x ^ 0x80000000u32)),
                K::F32X4Sqrt => v_u32(f32s(a).map(|x: f32| x.sqrt().to_bits())),
                K::F32X4Add => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| (xa[i] + yb[i]).to_bits())) },
                K::F32X4Sub => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| (xa[i] - yb[i]).to_bits())) },
                K::F32X4Mul => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| (xa[i] * yb[i]).to_bits())) },
                K::F32X4Div => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| (xa[i] / yb[i]).to_bits())) },
                K::F32X4Min => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| wasm_min_f32(xa[i], yb[i]).to_bits())) },
                K::F32X4Max => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| wasm_max_f32(xa[i], yb[i]).to_bits())) },
                K::F32X4Pmin => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| (if yb[i] < xa[i] { yb[i] } else { xa[i] }).to_bits())) },
                K::F32X4Pmax => { let (xa, yb) = (f32s(a), f32s(b)); v_u32(std::array::from_fn(|i| (if xa[i] < yb[i] { yb[i] } else { xa[i] }).to_bits())) },
                K::F64X2Abs => v_u64(u64s(a).map(|x| x & 0x7fffffffffffffffu64)),
                K::F64X2Neg => v_u64(u64s(a).map(|x| x ^ 0x8000000000000000u64)),
                K::F64X2Sqrt => v_u64(f64s(a).map(|x: f64| x.sqrt().to_bits())),
                K::F64X2Add => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| (xa[i] + yb[i]).to_bits())) },
                K::F64X2Sub => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| (xa[i] - yb[i]).to_bits())) },
                K::F64X2Mul => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| (xa[i] * yb[i]).to_bits())) },
                K::F64X2Div => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| (xa[i] / yb[i]).to_bits())) },
                K::F64X2Min => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| wasm_min_f64(xa[i], yb[i]).to_bits())) },
                K::F64X2Max => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| wasm_max_f64(xa[i], yb[i]).to_bits())) },
                K::F64X2Pmin => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| (if yb[i] < xa[i] { yb[i] } else { xa[i] }).to_bits())) },
                K::F64X2Pmax => { let (xa, yb) = (f64s(a), f64s(b)); v_u64(std::array::from_fn(|i| (if xa[i] < yb[i] { yb[i] } else { xa[i] }).to_bits())) },
                K::I32X4TruncSatF32x4S => { let x = f32s(a); v_u32(std::array::from_fn(|i| (x[i] as i32) as u32)) },
                K::I32X4TruncSatF32x4U => { let x = f32s(a); v_u32(std::array::from_fn(|i| x[i] as u32)) },
                K::F32X4ConvertI32x4S => { let x = i32s(a); v_u32(std::array::from_fn(|i| (x[i] as f32).to_bits())) },
                K::F32X4ConvertI32x4U => { let x = u32s(a); v_u32(std::array::from_fn(|i| (x[i] as f32).to_bits())) },
                K::I32X4TruncSatF64x2SZero => { let x = f64s(a); v_u32([(x[0] as i32) as u32, (x[1] as i32) as u32, 0, 0]) },
                K::I32X4TruncSatF64x2UZero => { let x = f64s(a); v_u32([x[0] as u32, x[1] as u32, 0, 0]) },
                K::F64X2ConvertLowI32x4S => { let x = i32s(a); v_u64([(x[0] as f64).to_bits(), (x[1] as f64).to_bits()]) },
                K::F64X2ConvertLowI32x4U => { let x = u32s(a); v_u64([(x[0] as f64).to_bits(), (x[1] as f64).to_bits()]) },
                _ => unreachable!("SIMD op {:?} not in exec", k),
            };
            write_v(fp, o.a, res);
        }
        Ok(true)
    }
}
