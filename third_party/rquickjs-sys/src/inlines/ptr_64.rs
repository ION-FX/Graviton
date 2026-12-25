// The layout of values, see JS_TAG_SHIFT in quickjs.h.
const JS_TAG_SHIFT: u32 = 48;
const JS_FLOAT64_TAG_ADDEND: u64 = (JS_TAG_FLOAT64 as u64) << JS_TAG_SHIFT;

#[inline]
pub unsafe fn JS_VALUE_GET_TAG(v: JSValue) -> i32 {
    (v as i64 >> JS_TAG_SHIFT) as i32
}

#[inline]
pub unsafe fn JS_VALUE_GET_NORM_TAG(v: JSValue) -> i32 {
    let tag = JS_VALUE_GET_TAG(v);
    if JS_TAG_IS_FLOAT64(tag) {
        JS_TAG_FLOAT64
    } else {
        tag
    }
}

#[inline]
pub unsafe fn JS_VALUE_GET_INT(v: JSValue) -> i32 {
    v as i32
}

#[inline]
pub unsafe fn JS_VALUE_GET_BOOL(v: JSValue) -> bool {
    v as i32 != 0
}

#[inline]
pub unsafe fn JS_VALUE_GET_FLOAT64(v: JSValue) -> f64 {
    f64::from_bits(v.wrapping_sub(JS_FLOAT64_TAG_ADDEND))
}

#[inline]
pub unsafe fn JS_VALUE_GET_PTR(v: JSValue) -> *mut c_void {
    (v & ((1 << JS_TAG_SHIFT) - 1)) as usize as *mut c_void
}

#[inline]
pub const fn JS_MKVAL(tag: i32, val: i32) -> JSValue {
    ((tag as u64) << JS_TAG_SHIFT) | val as u32 as u64
}

#[inline]
pub fn JS_MKPTR(tag: i32, ptr: *mut c_void) -> JSValue {
    ((tag as u64) << JS_TAG_SHIFT) | ptr as usize as u64
}

#[inline]
pub unsafe fn JS_TAG_IS_FLOAT64(tag: i32) -> bool {
    (tag.wrapping_sub(JS_TAG_FIRST)) as u32 >= (JS_TAG_FLOAT64 - JS_TAG_FIRST) as u32
}

pub const JS_NAN: JSValue = 0x7ff8000000000000 + JS_FLOAT64_TAG_ADDEND;

#[inline]
pub fn __JS_NewFloat64(d: f64) -> JSValue {
    if d.is_nan() {
        return JS_NAN;
    }
    d.to_bits() + JS_FLOAT64_TAG_ADDEND
}

#[inline]
pub unsafe fn JS_VALUE_IS_NAN(v: JSValue) -> bool {
    v == JS_NAN
}
