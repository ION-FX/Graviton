//! OpenGL ES on Windows, for `webgl`: the functions of EGL that it needs, made of those of the graphics driver there
//! (`opengl32.dll` and WGL). All drivers of the last ten years have OpenGL ES 3 in them as well
//! (`WGL_EXT_create_context_es2_profile`). Without a driver, as on some servers, there is no WebGL.
//!
//! The driver is in the process of the tab, which is locked in (`apart::cage`). A large part of it is in the kernel,
//! though, where no lock helps, and a page cannot always be locked in. So only contexts that do not read or write beyond
//! a buffer are made, whatever a page draws (`WGL_ARB_create_context_robustness`); a driver without them does not get to
//! see a page.
use super::webgl::{EglConfig, EglContext, EglDisplay, EglSurface};
use crate::media::av::Dl;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::{mpsc, Mutex, OnceLock};

type P = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PixelFormat {
    size: u16,
    version: u16,
    flags: u32,
    kind: u8,
    color: u8,
    channels: [u8; 6],
    alpha: [u8; 2],
    accum: [u8; 5],
    depth: u8,
    stencil: u8,
    aux: u8,
    layer: u8,
    reserved: u8,
    masks: [u32; 3],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Msg {
    hwnd: P,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    at: Point,
    private: u32,
}
#[link(name = "user32")]
extern "system" {
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: P, menu: P, inst: P, param: P) -> P;
    fn DestroyWindow(hwnd: P) -> i32;
    fn GetDC(hwnd: P) -> P;
    fn GetMessageW(m: *mut Msg, hwnd: P, min: u32, max: u32) -> i32;
    fn DispatchMessageW(m: *const Msg) -> isize;
}
#[link(name = "gdi32")]
extern "system" {
    fn ChoosePixelFormat(dc: P, f: *const PixelFormat) -> i32;
    fn SetPixelFormat(dc: P, n: i32, f: *const PixelFormat) -> i32;
}

type MakeCurrent = unsafe extern "system" fn(P, P) -> i32;
type OfContext = unsafe extern "system" fn(P) -> i32;
type GetProc = unsafe extern "system" fn(*const c_char) -> P;
type Choose = unsafe extern "system" fn(P, *const i32, *const f32, u32, *mut i32, *mut u32) -> i32;
type CreateContext = unsafe extern "system" fn(P, P, *const i32) -> P;
type CreatePbuffer = unsafe extern "system" fn(P, i32, i32, i32, *const i32) -> P;
type DcOf = unsafe extern "system" fn(P) -> P;
type Names = unsafe extern "system" fn(P) -> *const c_char;
/// What `opengl32.dll` and the driver have for this.
struct Wgl {
    lib: Dl,
    /// Of a window that nobody sees, for the screen whose driver is asked.
    dc: P,
    make_current: MakeCurrent,
    delete_context: OfContext,
    get_proc: GetProc,
    choose: Choose,
    create_context: CreateContext,
    create_pbuffer: CreatePbuffer,
    pbuffer_dc: DcOf,
    release_dc: MakeCurrent,
    destroy_pbuffer: OfContext,
}
// SAFETY: functions and the window's drawing context, which stay for good. Whoever uses that has `ONE`.
unsafe impl Send for Wgl {}
unsafe impl Sync for Wgl {}
static WGL: OnceLock<Wgl> = OnceLock::new();
/// Pages draw in threads of their own, but only one of them makes, chooses or takes away something at a time. If two use
/// the window's drawing context, Windows finds no colours in it and looks for them forever.
static ONE: Mutex<()> = Mutex::new(());

/// What stands for `EglSurface`.
struct Surface {
    pbuffer: P,
    dc: P,
}

/// Finds out what the driver can do, and has `make` do the rest while there is a context for it. The thread and its
/// window stay if that has worked: others need them.
pub fn start<T: Send + 'static>(make: impl FnOnce(EglDisplay) -> Option<T> + Send + 'static) -> Option<T> {
    if crate::apart::inside::me().is_some_and(|m| !m.draws()) {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().name("webgl".into()).stack_size(4 << 20).spawn(move || {
        // SAFETY: the window belongs to this thread, and gets its messages for as long as it is there.
        unsafe {
            let class: Vec<u16> = "Static\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 1, 1, null_mut(), null_mut(), null_mut(), null_mut());
            if hwnd.is_null() {
                return;
            }
            let Some(t) = open(GetDC(hwnd)).and_then(|_| with_context(make)) else {
                DestroyWindow(hwnd);
                return;
            };
            if tx.send(t).is_err() {
                return;
            }
            let mut m: Msg = std::mem::zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&m);
            }
        }
    }).ok()?;
    rx.recv().ok()
}

/// Asks the driver for its functions, which takes a context of the old kind.
unsafe fn open(dc: P) -> Option<()> {
    let lib = Dl::system("opengl32.dll")?;
    macro_rules! of {
        ($p:expr => $t:ty) => {{
            let p: P = $p;
            if missing(p) { return None }
            std::mem::transmute::<P, $t>(p)
        }};
    }
    let create = of!(lib.get(c"wglCreateContext") => DcOf);
    let make_current = of!(lib.get(c"wglMakeCurrent") => MakeCurrent);
    let delete_context = of!(lib.get(c"wglDeleteContext") => OfContext);
    let get_proc = of!(lib.get(c"wglGetProcAddress") => GetProc);
    // For a window, with OpenGL and two pictures.
    let f = PixelFormat { size: size_of::<PixelFormat>() as u16, version: 1, flags: 4 | 0x20 | 1, color: 32, depth: 24, stencil: 8, ..Default::default() };
    let n = ChoosePixelFormat(dc, &f);
    if n == 0 || SetPixelFormat(dc, n, &f) == 0 {
        return None;
    }
    let old = create(dc);
    if old.is_null() {
        return None;
    }
    let found = (|| {
        if make_current(dc, old) == 0 {
            return None;
        }
        let names = of!(get_proc(c"wglGetExtensionsStringARB".as_ptr()) => Names);
        let names = names(dc);
        let names = if names.is_null() { "".into() } else { CStr::from_ptr(names).to_string_lossy().into_owned() };
        let has = |n: &str| names.split(' ').any(|e| e == n);
        if !["WGL_ARB_pixel_format", "WGL_ARB_pbuffer", "WGL_ARB_create_context_robustness", "WGL_EXT_create_context_es2_profile"].into_iter().all(has) {
            return None;
        }
        Some(Wgl {
            dc,
            make_current,
            delete_context,
            get_proc,
            choose: of!(get_proc(c"wglChoosePixelFormatARB".as_ptr()) => Choose),
            create_context: of!(get_proc(c"wglCreateContextAttribsARB".as_ptr()) => CreateContext),
            create_pbuffer: of!(get_proc(c"wglCreatePbufferARB".as_ptr()) => CreatePbuffer),
            pbuffer_dc: of!(get_proc(c"wglGetPbufferDCARB".as_ptr()) => DcOf),
            release_dc: of!(get_proc(c"wglReleasePbufferDCARB".as_ptr()) => MakeCurrent),
            destroy_pbuffer: of!(get_proc(c"wglDestroyPbufferARB".as_ptr()) => OfContext),
            lib,
        })
    })();
    make_current(null_mut(), null_mut());
    delete_context(old);
    WGL.set(found?).ok()
}
/// The driver says so with small numbers, too.
fn missing(p: P) -> bool {
    matches!(p as isize, -1..=3)
}

/// Does something with a context like those of pages: a driver may have other functions for other kinds.
unsafe fn with_context<T>(f: impl FnOnce(EglDisplay) -> Option<T>) -> Option<T> {
    let (mut cfg, mut n) = (null_mut(), 0);
    if choose_config(null_mut(), [0x3025, 24, 0x3026, 8, 0x3038].as_ptr(), &mut cfg, 1, &mut n) == 0 || n < 1 {
        return None;
    }
    let s = create_surface(null_mut(), cfg, [0x3057, 1, 0x3056, 1, 0x3038].as_ptr());
    if s.is_null() {
        return None;
    }
    let c = create_context(null_mut(), cfg, null_mut(), [0x3098, 3, 0x30BF, 1, 0x3038].as_ptr());
    let t = if !c.is_null() && make_current(null_mut(), s, s, c) != 0 { f(null_mut()) } else { None };
    make_current(null_mut(), null_mut(), null_mut(), null_mut());
    if !c.is_null() {
        destroy_context(null_mut(), c);
    }
    destroy_surface(null_mut(), s);
    t
}

// ---------------------------------------------------------------- what EGL calls them

/// The value of an attribute in a list that ends with `EGL_NONE`.
unsafe fn attr(mut l: *const i32, name: i32) -> Option<i32> {
    while *l != 0x3038 {
        if *l == name {
            return Some(*l.add(1));
        }
        l = l.add(2);
    }
    None
}

/// Functions by name: the oldest are in the library, the others the driver has.
pub unsafe extern "C" fn get_proc(name: *const c_char) -> P {
    let Some(w) = WGL.get() else { return null_mut() };
    let p = w.lib.get(CStr::from_ptr(name));
    let p = if p.is_null() { (w.get_proc)(name) } else { p };
    if missing(p) { null_mut() } else { p }
}

pub unsafe extern "C" fn choose_config(_: EglDisplay, attrs: *const i32, to: *mut EglConfig, _: i32, n: *mut i32) -> u32 {
    let Some(w) = WGL.get() else { return 0 };
    let (depth, stencil) = (attr(attrs, 0x3025).unwrap_or(0), attr(attrs, 0x3026).unwrap_or(0));
    let l = [
        0x202D, 1, // WGL_DRAW_TO_PBUFFER_ARB
        0x2010, 1, // WGL_SUPPORT_OPENGL_ARB
        0x2011, 1, // WGL_DOUBLE_BUFFER_ARB: OpenGL ES draws into and reads the one in the back
        0x2003, 0x2027, // WGL_ACCELERATION_ARB = FULL_ACCELERATION
        0x2013, 0x202B, // WGL_PIXEL_TYPE_ARB = TYPE_RGBA
        0x2015, 8, 0x2017, 8, 0x2019, 8, 0x201B, 8, // RGBA 8-bit
        0x2022, depth, 0x2023, stencil, 0,
    ];
    let (mut f, mut found) = (0, 0);
    let _one = ONE.lock();
    let ok = (w.choose)(w.dc, l.as_ptr(), null(), 1, &mut f, &mut found) != 0 && found > 0 && f > 0;
    *n = ok as i32;
    *to = f as usize as EglConfig;
    ok as u32
}

pub unsafe extern "C" fn create_surface(_: EglDisplay, cfg: EglConfig, attrs: *const i32) -> EglSurface {
    let Some(w) = WGL.get() else { return null_mut() };
    let _one = ONE.lock();
    let pbuffer = (w.create_pbuffer)(w.dc, cfg as usize as i32, attr(attrs, 0x3057).unwrap_or(1), attr(attrs, 0x3056).unwrap_or(1), [0].as_ptr());
    if pbuffer.is_null() {
        return null_mut();
    }
    let dc = (w.pbuffer_dc)(pbuffer);
    if dc.is_null() {
        (w.destroy_pbuffer)(pbuffer);
        return null_mut();
    }
    Box::into_raw(Box::new(Surface { pbuffer, dc })).cast()
}

pub unsafe extern "C" fn destroy_surface(_: EglDisplay, s: EglSurface) -> u32 {
    let Some(w) = WGL.get().filter(|_| !s.is_null()) else { return 0 };
    let s = Box::from_raw(s.cast::<Surface>());
    let _one = ONE.lock();
    (w.release_dc)(s.pbuffer, s.dc);
    (w.destroy_pbuffer)(s.pbuffer) as u32
}

pub unsafe extern "C" fn create_context(d: EglDisplay, cfg: EglConfig, _: EglContext, attrs: *const i32) -> EglContext {
    let Some(w) = WGL.get() else { return null_mut() };
    // EGL 1.5 and its extension have different names for this.
    if attr(attrs, 0x30BF).or(attr(attrs, 0x31B2)) != Some(1) {
        return null_mut();
    }
    // It has to be made for something with the same kind of pixels.
    let s = create_surface(d, cfg, [0x3057, 1, 0x3056, 1, 0x3038].as_ptr());
    if s.is_null() {
        return null_mut();
    }
    let l = [
        0x2091, attr(attrs, 0x3098).unwrap_or(3), 0x2092, 0, // WGL_CONTEXT_MAJOR_VERSION_ARB, MINOR
        0x9126, 4, // WGL_CONTEXT_PROFILE_MASK_ARB = ES2_PROFILE_BIT
        0x2094, 4, // WGL_CONTEXT_FLAGS_ARB = ROBUST_ACCESS_BIT
        0,
    ];
    let c = {
        let _one = ONE.lock();
        (w.create_context)((*s.cast::<Surface>()).dc, null_mut(), l.as_ptr())
    };
    destroy_surface(d, s);
    c
}

pub unsafe extern "C" fn destroy_context(_: EglDisplay, c: EglContext) -> u32 {
    let Some(w) = WGL.get() else { return 0 };
    let _one = ONE.lock();
    (w.delete_context)(c) as u32
}

pub unsafe extern "C" fn make_current(_: EglDisplay, s: EglSurface, _: EglSurface, c: EglContext) -> u32 {
    let Some(w) = WGL.get() else { return 0 };
    let _one = ONE.lock();
    if s.is_null() || c.is_null() {
        return (w.make_current)(null_mut(), null_mut()) as u32;
    }
    (w.make_current)((*s.cast::<Surface>()).dc, c) as u32
}
