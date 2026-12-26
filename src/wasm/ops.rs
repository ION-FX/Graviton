//! The operations of the interpreter. `ops!` hands the list to a macro, so that names, encodings,
//! types and meaning are written down once.
//!
//! `int`: two operands of a type, the second of which can be a constant; `cmp`: comparisons, which
//! can also be combined with a branch, and their opposites; `cmp64`, `flt`, `fcmp`, `un`: as they
//! are; `fail`: those that can trap; `load` and `store`: how memory is read and written.

macro_rules! ops { ($cb:ident $($dollar:tt)?) => { $cb! { $($dollar)?
    int {
        I32Add I32AddC 0x6a I32 u32 (a, b) a.wrapping_add(b);
        I32Sub I32SubC 0x6b I32 u32 (a, b) a.wrapping_sub(b);
        I32Mul I32MulC 0x6c I32 u32 (a, b) a.wrapping_mul(b);
        I32And I32AndC 0x71 I32 u32 (a, b) a & b;
        I32Or I32OrC 0x72 I32 u32 (a, b) a | b;
        I32Xor I32XorC 0x73 I32 u32 (a, b) a ^ b;
        I32Shl I32ShlC 0x74 I32 u32 (a, b) a.wrapping_shl(b);
        I32ShrS I32ShrSC 0x75 I32 i32 (a, b) a.wrapping_shr(b as u32);
        I32ShrU I32ShrUC 0x76 I32 u32 (a, b) a.wrapping_shr(b);
        I32Rotl I32RotlC 0x77 I32 u32 (a, b) a.rotate_left(b & 31);
        I32Rotr I32RotrC 0x78 I32 u32 (a, b) a.rotate_right(b & 31);
        I64Add I64AddC 0x7c I64 u64 (a, b) a.wrapping_add(b);
        I64Sub I64SubC 0x7d I64 u64 (a, b) a.wrapping_sub(b);
        I64Mul I64MulC 0x7e I64 u64 (a, b) a.wrapping_mul(b);
        I64And I64AndC 0x83 I64 u64 (a, b) a & b;
        I64Or I64OrC 0x84 I64 u64 (a, b) a | b;
        I64Xor I64XorC 0x85 I64 u64 (a, b) a ^ b;
        I64Shl I64ShlC 0x86 I64 u64 (a, b) a.wrapping_shl(b as u32);
        I64ShrS I64ShrSC 0x87 I64 i64 (a, b) a.wrapping_shr(b as u32);
        I64ShrU I64ShrUC 0x88 I64 u64 (a, b) a.wrapping_shr(b as u32);
        I64Rotl I64RotlC 0x89 I64 u64 (a, b) a.rotate_left(b as u32 & 63);
        I64Rotr I64RotrC 0x8a I64 u64 (a, b) a.rotate_right(b as u32 & 63);
    }
    cmp {
        I32Eq I32EqC BrEq BrEqC 0x46 u32 == I32Ne;
        I32Ne I32NeC BrNe BrNeC 0x47 u32 != I32Eq;
        I32LtS I32LtSC BrLtS BrLtSC 0x48 i32 < I32GeS;
        I32LtU I32LtUC BrLtU BrLtUC 0x49 u32 < I32GeU;
        I32GtS I32GtSC BrGtS BrGtSC 0x4a i32 > I32LeS;
        I32GtU I32GtUC BrGtU BrGtUC 0x4b u32 > I32LeU;
        I32LeS I32LeSC BrLeS BrLeSC 0x4c i32 <= I32GtS;
        I32LeU I32LeUC BrLeU BrLeUC 0x4d u32 <= I32GtU;
        I32GeS I32GeSC BrGeS BrGeSC 0x4e i32 >= I32LtS;
        I32GeU I32GeUC BrGeU BrGeUC 0x4f u32 >= I32LtU;
    }
    cmp64 {
        I64Eq I64EqC 0x51 u64 == I64Ne I64NeC;
        I64Ne I64NeC 0x52 u64 != I64Eq I64EqC;
        I64LtS I64LtSC 0x53 i64 < I64GeS I64GeSC;
        I64LtU I64LtUC 0x54 u64 < I64GeU I64GeUC;
        I64GtS I64GtSC 0x55 i64 > I64LeS I64LeSC;
        I64GtU I64GtUC 0x56 u64 > I64LeU I64LeUC;
        I64LeS I64LeSC 0x57 i64 <= I64GtS I64GtSC;
        I64LeU I64LeUC 0x58 u64 <= I64GtU I64GtUC;
        I64GeS I64GeSC 0x59 i64 >= I64LtS I64LtSC;
        I64GeU I64GeUC 0x5a u64 >= I64LtU I64LtUC;
    }
    flt {
        F32Add 0x92 F32 f32 (a, b) a + b;
        F32Sub 0x93 F32 f32 (a, b) a - b;
        F32Mul 0x94 F32 f32 (a, b) a * b;
        F32Div 0x95 F32 f32 (a, b) a / b;
        F32Min 0x96 F32 f32 (a, b) if a.is_nan() || b.is_nan() { a + b } else if a == b { f32::from_bits(a.to_bits() | b.to_bits()) } else { a.min(b) };
        F32Max 0x97 F32 f32 (a, b) if a.is_nan() || b.is_nan() { a + b } else if a == b { f32::from_bits(a.to_bits() & b.to_bits()) } else { a.max(b) };
        F32Copysign 0x98 F32 f32 (a, b) a.copysign(b);
        F64Add 0xa0 F64 f64 (a, b) a + b;
        F64Sub 0xa1 F64 f64 (a, b) a - b;
        F64Mul 0xa2 F64 f64 (a, b) a * b;
        F64Div 0xa3 F64 f64 (a, b) a / b;
        F64Min 0xa4 F64 f64 (a, b) if a.is_nan() || b.is_nan() { a + b } else if a == b { f64::from_bits(a.to_bits() | b.to_bits()) } else { a.min(b) };
        F64Max 0xa5 F64 f64 (a, b) if a.is_nan() || b.is_nan() { a + b } else if a == b { f64::from_bits(a.to_bits() & b.to_bits()) } else { a.max(b) };
        F64Copysign 0xa6 F64 f64 (a, b) a.copysign(b);
    }
    fcmp {
        F32Eq 0x5b F32 f32 ==; F32Ne 0x5c F32 f32 !=; F32Lt 0x5d F32 f32 <; F32Gt 0x5e F32 f32 >; F32Le 0x5f F32 f32 <=; F32Ge 0x60 F32 f32 >=;
        F64Eq 0x61 F64 f64 ==; F64Ne 0x62 F64 f64 !=; F64Lt 0x63 F64 f64 <; F64Gt 0x64 F64 f64 >; F64Le 0x65 F64 f64 <=; F64Ge 0x66 F64 f64 >=;
    }
    un {
        I32Eqz 0x45 I32 I32 u32 (a) a == 0;
        I64Eqz 0x50 I64 I32 u64 (a) a == 0;
        I32Clz 0x67 I32 I32 u32 (a) a.leading_zeros();
        I32Ctz 0x68 I32 I32 u32 (a) a.trailing_zeros();
        I32Popcnt 0x69 I32 I32 u32 (a) a.count_ones();
        I64Clz 0x79 I64 I64 u64 (a) a.leading_zeros() as u64;
        I64Ctz 0x7a I64 I64 u64 (a) a.trailing_zeros() as u64;
        I64Popcnt 0x7b I64 I64 u64 (a) a.count_ones() as u64;
        F32Abs 0x8b F32 F32 f32 (a) a.abs();
        F32Neg 0x8c F32 F32 f32 (a) -a;
        F32Ceil 0x8d F32 F32 f32 (a) a.ceil();
        F32Floor 0x8e F32 F32 f32 (a) a.floor();
        F32Trunc 0x8f F32 F32 f32 (a) a.trunc();
        F32Nearest 0x90 F32 F32 f32 (a) a.round_ties_even();
        F32Sqrt 0x91 F32 F32 f32 (a) a.sqrt();
        F64Abs 0x99 F64 F64 f64 (a) a.abs();
        F64Neg 0x9a F64 F64 f64 (a) -a;
        F64Ceil 0x9b F64 F64 f64 (a) a.ceil();
        F64Floor 0x9c F64 F64 f64 (a) a.floor();
        F64Trunc 0x9d F64 F64 f64 (a) a.trunc();
        F64Nearest 0x9e F64 F64 f64 (a) a.round_ties_even();
        F64Sqrt 0x9f F64 F64 f64 (a) a.sqrt();
        I32WrapI64 0xa7 I64 I32 u64 (a) a as u32;
        I64ExtendI32S 0xac I32 I64 i32 (a) a as i64;
        I64ExtendI32U 0xad I32 I64 u32 (a) a as u64;
        F32ConvertI32S 0xb2 I32 F32 i32 (a) a as f32;
        F32ConvertI32U 0xb3 I32 F32 u32 (a) a as f32;
        F32ConvertI64S 0xb4 I64 F32 i64 (a) a as f32;
        F32ConvertI64U 0xb5 I64 F32 u64 (a) a as f32;
        F32DemoteF64 0xb6 F64 F32 f64 (a) a as f32;
        F64ConvertI32S 0xb7 I32 F64 i32 (a) a as f64;
        F64ConvertI32U 0xb8 I32 F64 u32 (a) a as f64;
        F64ConvertI64S 0xb9 I64 F64 i64 (a) a as f64;
        F64ConvertI64U 0xba I64 F64 u64 (a) a as f64;
        F64PromoteF32 0xbb F32 F64 f32 (a) a as f64;
        I32Extend8S 0xc0 I32 I32 u32 (a) a as i8 as i32;
        I32Extend16S 0xc1 I32 I32 u32 (a) a as i16 as i32;
        I64Extend8S 0xc2 I64 I64 u64 (a) a as i8 as i64;
        I64Extend16S 0xc3 I64 I64 u64 (a) a as i16 as i64;
        I64Extend32S 0xc4 I64 I64 u64 (a) a as i32 as i64;
        I32TruncSatF32S 0x100 F32 I32 f32 (a) a as i32;
        I32TruncSatF32U 0x101 F32 I32 f32 (a) a as u32;
        I32TruncSatF64S 0x102 F64 I32 f64 (a) a as i32;
        I32TruncSatF64U 0x103 F64 I32 f64 (a) a as u32;
        I64TruncSatF32S 0x104 F32 I64 f32 (a) a as i64;
        I64TruncSatF32U 0x105 F32 I64 f32 (a) a as u64;
        I64TruncSatF64S 0x106 F64 I64 f64 (a) a as i64;
        I64TruncSatF64U 0x107 F64 I64 f64 (a) a as u64;
    }
    // The bits stay as they are; only the type changes.
    same { 0xbc F32 I32; 0xbd F64 I64; 0xbe I32 F32; 0xbf I64 F64; }
    div {
        I32DivS 0x6d I32 i32 (a, b) if b == 0 { Err(DIV) } else { a.checked_div(b).ok_or(OVER) };
        I32DivU 0x6e I32 u32 (a, b) a.checked_div(b).ok_or(DIV);
        I32RemS 0x6f I32 i32 (a, b) if b == 0 { Err(DIV) } else { Ok(a.wrapping_rem(b)) };
        I32RemU 0x70 I32 u32 (a, b) a.checked_rem(b).ok_or(DIV);
        I64DivS 0x7f I64 i64 (a, b) if b == 0 { Err(DIV) } else { a.checked_div(b).ok_or(OVER) };
        I64DivU 0x80 I64 u64 (a, b) a.checked_div(b).ok_or(DIV);
        I64RemS 0x81 I64 i64 (a, b) if b == 0 { Err(DIV) } else { Ok(a.wrapping_rem(b)) };
        I64RemU 0x82 I64 u64 (a, b) a.checked_rem(b).ok_or(DIV);
    }
    trunc {
        I32TruncF32S 0xa8 F32 I32 f32 (a) a >= -2147483648.0 && a < 2147483648.0, a as i32;
        I32TruncF32U 0xa9 F32 I32 f32 (a) a > -1.0 && a < 4294967296.0, a as u32;
        I32TruncF64S 0xaa F64 I32 f64 (a) a > -2147483649.0 && a < 2147483648.0, a as i32;
        I32TruncF64U 0xab F64 I32 f64 (a) a > -1.0 && a < 4294967296.0, a as u32;
        I64TruncF32S 0xae F32 I64 f32 (a) a >= -9223372036854775808.0 && a < 9223372036854775808.0, a as i64;
        I64TruncF32U 0xaf F32 I64 f32 (a) a > -1.0 && a < 18446744073709551616.0, a as u64;
        I64TruncF64S 0xb0 F64 I64 f64 (a) a >= -9223372036854775808.0 && a < 9223372036854775808.0, a as i64;
        I64TruncF64U 0xb1 F64 I64 f64 (a) a > -1.0 && a < 18446744073709551616.0, a as u64;
    }
    load {
        I32Load 0x28 I32 u32 u32; I64Load 0x29 I64 u64 u64; F32Load 0x2a F32 u32 u32; F64Load 0x2b F64 u64 u64;
        I32Load8S 0x2c I32 i8 i32; I32Load8U 0x2d I32 u8 u32; I32Load16S 0x2e I32 i16 i32; I32Load16U 0x2f I32 u16 u32;
        I64Load8S 0x30 I64 i8 i64; I64Load8U 0x31 I64 u8 u64; I64Load16S 0x32 I64 i16 i64; I64Load16U 0x33 I64 u16 u64;
        I64Load32S 0x34 I64 i32 i64; I64Load32U 0x35 I64 u32 u64;
    }
    store {
        I32Store 0x36 I32 u32; I64Store 0x37 I64 u64; F32Store 0x38 F32 u32; F64Store 0x39 F64 u64;
        I32Store8 0x3a I32 u8; I32Store16 0x3b I32 u16; I64Store8 0x3c I64 u8; I64Store16 0x3d I64 u16; I64Store32 0x3e I64 u32;
    }
    // Written out in `run.rs`.
    other {
        Unreachable Const Copy Br BrIf BrUnless BrTable Return Call CallImport CallIndirect Select
        GlobalGet GlobalSet MemorySize MemoryGrow MemoryCopy MemoryFill MemoryInit DataDrop
        TableGet TableSet TableSize TableGrow TableFill TableCopy TableInit ElemDrop RefFunc
    }
    simd {
        V128Load V128Load8x8S V128Load8x8U V128Load16x4S V128Load16x4U V128Load32x2S V128Load32x2U V128Load8Splat
        V128Load16Splat V128Load32Splat V128Load64Splat V128Store I8X16Shuffle I8X16Swizzle I8X16Splat
        I16X8Splat I32X4Splat I64X2Splat F32X4Splat F64X2Splat I8X16ExtractLaneS I8X16ExtractLaneU I8X16ReplaceLane
        I16X8ExtractLaneS I16X8ExtractLaneU I16X8ReplaceLane I32X4ExtractLane I32X4ReplaceLane I64X2ExtractLane I64X2ReplaceLane F32X4ExtractLane
        F32X4ReplaceLane F64X2ExtractLane F64X2ReplaceLane I8X16Eq I8X16Ne I8X16LtS I8X16LtU I8X16GtS
        I8X16GtU I8X16LeS I8X16LeU I8X16GeS I8X16GeU I16X8Eq I16X8Ne I16X8LtS
        I16X8LtU I16X8GtS I16X8GtU I16X8LeS I16X8LeU I16X8GeS I16X8GeU I32X4Eq
        I32X4Ne I32X4LtS I32X4LtU I32X4GtS I32X4GtU I32X4LeS I32X4LeU I32X4GeS
        I32X4GeU F32X4Eq F32X4Ne F32X4Lt F32X4Gt F32X4Le F32X4Ge F64X2Eq
        F64X2Ne F64X2Lt F64X2Gt F64X2Le F64X2Ge V128Not V128And V128Andnot
        V128Or V128Xor V128Bitselect V128AnyTrue V128Load8Lane V128Load16Lane V128Load32Lane V128Load64Lane
        V128Store8Lane V128Store16Lane V128Store32Lane V128Store64Lane V128Load32Zero V128Load64Zero F32X4DemoteF64x2Zero F64X2PromoteLowF32x4
        I8X16Abs I8X16Neg I8X16Popcnt I8X16AllTrue I8X16Bitmask I8X16NarrowI16x8S I8X16NarrowI16x8U F32X4Ceil
        F32X4Floor F32X4Trunc F32X4Nearest I8X16Shl I8X16ShrS I8X16ShrU I8X16Add I8X16AddSatS
        I8X16AddSatU I8X16Sub I8X16SubSatS I8X16SubSatU F64X2Ceil F64X2Floor I8X16MinS I8X16MinU
        I8X16MaxS I8X16MaxU F64X2Trunc I8X16AvgrU I16X8ExtaddPairwiseI8x16S I16X8ExtaddPairwiseI8x16U I32X4ExtaddPairwiseI16x8S I32X4ExtaddPairwiseI16x8U
        I16X8Abs I16X8Neg I16X8Q15mulrSatS I16X8AllTrue I16X8Bitmask I16X8NarrowI32x4S I16X8NarrowI32x4U I16X8ExtendLowI8x16S
        I16X8ExtendHighI8x16S I16X8ExtendLowI8x16U I16X8ExtendHighI8x16U I16X8Shl I16X8ShrS I16X8ShrU I16X8Add I16X8AddSatS
        I16X8AddSatU I16X8Sub I16X8SubSatS I16X8SubSatU F64X2Nearest I16X8Mul I16X8MinS I16X8MinU
        I16X8MaxS I16X8MaxU I16X8AvgrU I16X8ExtmulLowI8x16S I16X8ExtmulHighI8x16S I16X8ExtmulLowI8x16U I16X8ExtmulHighI8x16U I32X4Abs
        I32X4Neg I32X4AllTrue I32X4Bitmask I32X4ExtendLowI16x8S I32X4ExtendHighI16x8S I32X4ExtendLowI16x8U I32X4ExtendHighI16x8U I32X4Shl
        I32X4ShrS I32X4ShrU I32X4Add I32X4Sub I32X4Mul I32X4MinS I32X4MinU I32X4MaxS
        I32X4MaxU I32X4DotI16x8S I32X4ExtmulLowI16x8S I32X4ExtmulHighI16x8S I32X4ExtmulLowI16x8U I32X4ExtmulHighI16x8U I64X2Abs I64X2Neg
        I64X2AllTrue I64X2Bitmask I64X2ExtendLowI32x4S I64X2ExtendHighI32x4S I64X2ExtendLowI32x4U I64X2ExtendHighI32x4U I64X2Shl I64X2ShrS
        I64X2ShrU I64X2Add I64X2Sub I64X2Mul I64X2Eq I64X2Ne I64X2LtS I64X2GtS
        I64X2LeS I64X2GeS I64X2ExtmulLowI32x4S I64X2ExtmulHighI32x4S I64X2ExtmulLowI32x4U I64X2ExtmulHighI32x4U F32X4Abs F32X4Neg
        F32X4Sqrt F32X4Add F32X4Sub F32X4Mul F32X4Div F32X4Min F32X4Max F32X4Pmin
        F32X4Pmax F64X2Abs F64X2Neg F64X2Sqrt F64X2Add F64X2Sub F64X2Mul F64X2Div
        F64X2Min F64X2Max F64X2Pmin F64X2Pmax I32X4TruncSatF32x4S I32X4TruncSatF32x4U F32X4ConvertI32x4S F32X4ConvertI32x4U
        I32X4TruncSatF64x2SZero I32X4TruncSatF64x2UZero F64X2ConvertLowI32x4S F64X2ConvertLowI32x4U SelectV GlobalGetV GlobalSetV
    }
} } }
pub(super) use ops;
