#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(clippy::unreadable_literal)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::upper_case_acronyms)]
#![allow(clippy::uninlined_format_args)]
#![no_std]

use ::core::ptr;

/// Common error message for converting between C `size_t` and Rust `usize`;
pub const SIZE_T_ERROR: &str =
    "conversion between C type 'size_t' and Rust type 'usize' overflowed.";

#[cfg(not(target_pointer_width = "64"))]
compile_error!("the bindings of this copy are for 64-bit systems");

include!("bindings.rs");
include!("inlines/ptr_64.rs");
include!("inlines/common.rs");

// Changes of the engine, see ../README.md.
pub const JS_EVAL_FLAG_NO_RESOLVE: u32 = 256;
/// The bytecode outlives the runtime, so that it does not have to be copied.
pub const JS_READ_OBJ_STATIC: u32 = 1 << 4;
pub const JS_READ_OBJ_INNER_NAMES: u32 = 1 << 5;
pub type JSZoneNameFunc = Option<unsafe extern "C" fn(t: f64, buf: *mut u8, size: usize) -> bool>;
pub type JSZoneOffsetFunc = Option<unsafe extern "C" fn(t: f64, minutes: *mut i32) -> bool>;
pub type JSSourcePackFunc = Option<unsafe extern "C" fn(from: *const u8, from_len: usize, to: *mut u8, size: usize) -> usize>;
pub type JSSourceUnpackFunc = Option<unsafe extern "C" fn(from: *const u8, from_len: usize, to: *mut u8, len: usize) -> bool>;
extern "C" {
    pub fn JS_SetZoneFunctions(name: JSZoneNameFunc, offset: JSZoneOffsetFunc);
    pub fn JS_SetSourcePacker(rt: *mut JSRuntime, pack: JSSourcePackFunc, unpack: JSSourceUnpackFunc);
    pub fn JS_PackSources(rt: *mut JSRuntime, max: usize) -> bool;
    pub fn JS_GetUnpackedSize(rt: *mut JSRuntime) -> usize;
    pub fn JS_RestFunctions(rt: *mut JSRuntime);
    pub fn JS_GetSourceSize(rt: *mut JSRuntime) -> usize;
    pub fn JS_GetCodeSize(rt: *mut JSRuntime) -> usize;
    pub fn JS_TrimHeap(rt: *mut JSRuntime);
    pub fn JS_GetHeapUse(used: *mut usize, kept: *mut usize);
    pub fn JS_GetHeapParts(rt: *mut JSRuntime, parts: *mut [usize; 2]);
    pub fn JS_HostIsPlain() -> bool;
    pub fn JS_HostSize(size_idx: u32) -> usize;
    pub fn JS_HostTake(size_idx: u32, count: u32, first: *mut *mut u8) -> u32;
    pub fn JS_HostGive(first: *mut u8, count: u32);
    pub fn JS_HostLarge(size: usize, zero: bool) -> *mut u8;
    pub fn JS_HostFreeLarge(p: *mut u8);
    pub fn JS_HostResize(p: *mut u8, size: usize) -> *mut u8;
    pub fn JS_HostTrim();
    pub fn JS_SetImportFunction(ctx: *mut JSContext, func: JSValue);
    pub fn JS_SetEvalFunction(ctx: *mut JSContext, func: JSValue);
    pub fn JS_ListProperties(ctx: *mut JSContext, obj: JSValue, ctor: bool) -> c_int;
    pub fn JS_GuardProperties(ctx: *mut JSContext, obj: JSValue, guard: c_int) -> c_int;
    pub fn JS_SetErrorsQuiet(ctx: *mut JSContext, quiet: bool);
    pub fn JS_SetPlaces(ctx: *mut JSContext, func: JSValue);
    pub fn JS_GivePlaces(ctx: *mut JSContext, obj: JSValue, late: JSValue);
    pub fn JS_ApplyForPage(ctx: *mut JSContext, this: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue;
    pub fn JS_ConstructForPage(ctx: *mut JSContext, this: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue;
    pub fn JS_GetForPage(ctx: *mut JSContext, this: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue;
    pub fn JS_HasForPage(ctx: *mut JSContext, this: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue;
    pub fn JS_GetForAsker(ctx: *mut JSContext, this: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue;
    pub fn JS_HasForAsker(ctx: *mut JSContext, this: JSValue, argc: c_int, argv: *mut JSValue) -> JSValue;
    pub fn JS_SetBrowserFunctions(ctx: *mut JSContext, obj: JSValue, tab: *const JSCFunctionListEntry, len: c_int) -> c_int;
    pub fn JS_ShowOwnFrames(rt: *mut JSRuntime);
    pub fn JS_SetScriptStart(ctx: *mut JSContext, filename: *const ::core::ffi::c_char, line: c_int, col: c_int, injected: bool) -> c_int;
    pub fn JS_IsRunning(ctx: *mut JSContext) -> bool;
    pub fn JS_KeepFirst(ctx: *mut JSContext, count: c_int, tab: *mut JSValue) -> c_int;
    pub fn JS_SetFunctionCalls(func: JSValue, how: c_int);
    pub fn JS_IsOwnProxy(ctx: *mut JSContext, val: JSValue) -> bool;
    pub fn JS_PropertyKinds(ctx: *mut JSContext, obj: JSValue) -> c_int;
    pub fn JS_PlainPart(ctx: *mut JSContext, obj: JSValue, most: f64) -> JSValue;
    pub fn JS_ReadsQuietly(ctx: *mut JSContext, obj: JSValue, prop: JSValue) -> bool;
    pub fn JS_CalledOn(ctx: *mut JSContext) -> JSValue;
    pub fn JS_NewPlainOrder(ctx: *mut JSContext, places: *const u8) -> JSValue;
    pub fn JS_SetBrands(ctx: *mut JSContext, a: JSValue, b: JSValue, c: JSValue, func: JSValue);
    pub fn JS_InnerName(ctx: *mut JSContext, name: JSValue) -> JSValue;
    pub fn JS_DefineKept(ctx: *mut JSContext, obj: JSValue, name: JSValue, setter: JSValue) -> c_int;
    pub fn JS_SetFunctionLength(ctx: *mut JSContext, func: JSValue, length: c_int) -> c_int;
    pub fn JS_NewListFrom(ctx: *mut JSContext, proto: JSValue, count: c_int, values: *const JSValue) -> JSValue;
}
/// What `JS_GuardProperties` looks at.
pub const JS_GUARD_ARGS: c_int = 1;
pub const JS_GUARD_GLOBAL: c_int = 2;
pub const JS_GUARD_THIS: c_int = 3;
pub const JS_GUARD_BRAND: c_int = 4;
pub const JS_CALLS_NONE: c_int = 1;
pub const JS_CALLS_REJECT: c_int = 2;
