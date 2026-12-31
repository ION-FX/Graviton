//! Native WebGL backend: OpenGL ES 3 contexts on EGL pbuffer surfaces, loaded at runtime from
//! the system's `libEGL` and `libGLESv2` (no link-time dependency, like `media/av.rs`), or on
//! Windows from the graphics driver, see `wgl`. Calls
//! run synchronously on the page's JS thread, where the context is made current; finished
//! frames are read back into a `Ctx2d` kept in `h.s.canvases` so layout painting, `drawImage`
//! and `toDataURL` display them like any other canvas image.
use super::bind::{self, T};
use super::canvas2d::Ctx2d;
use super::host::Host;
use super::js::{prims, Buf, Bytes, Nul};
use rquickjs::function::Rest;
use rquickjs::{qjs, Ctx, IntoJs, Object, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
#[cfg(unix)]
use std::ffi::c_int;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::{Rc, Weak};
use std::sync::OnceLock;

#[cfg(unix)]
extern "C" {
    fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// A shared library handle that stays loaded for the process lifetime.
#[cfg(unix)]
struct Lib(*mut c_void);
#[cfg(unix)]
unsafe impl Send for Lib {}
#[cfg(unix)]
unsafe impl Sync for Lib {}
#[cfg(unix)]
impl Lib {
    fn open(names: &[&str]) -> Option<Lib> {
        for n in names {
            let n = CString::new(*n).ok()?;
            // SAFETY: opening a system library loads its initialisers.
            let p = unsafe { dlopen(n.as_ptr(), 2) };
            if !p.is_null() {
                return Some(Lib(p));
            }
        }
        None
    }
    fn sym(&self, name: &CStr) -> *mut c_void {
        // SAFETY: handle is kept open for the whole process.
        unsafe { dlsym(self.0, name.as_ptr()) }
    }
}

pub type EglDisplay = *mut c_void;
pub type EglConfig = *mut c_void;
pub type EglSurface = *mut c_void;
pub type EglContext = *mut c_void;
#[cfg(unix)]
type EglGetPlatformDisplay = unsafe extern "C" fn(u32, *mut c_void, *const i32) -> EglDisplay;
#[cfg(unix)]
type EglGetDisplay = unsafe extern "C" fn(*mut c_void) -> EglDisplay;
#[cfg(unix)]
type EglInitialize = unsafe extern "C" fn(EglDisplay, *mut i32, *mut i32) -> u32;
#[cfg(unix)]
type EglBindApi = unsafe extern "C" fn(u32) -> u32;
type EglChooseConfig = unsafe extern "C" fn(EglDisplay, *const i32, *mut EglConfig, i32, *mut i32) -> u32;
type EglCreatePbufferSurface = unsafe extern "C" fn(EglDisplay, EglConfig, *const i32) -> EglSurface;
type EglDestroySurface = unsafe extern "C" fn(EglDisplay, EglSurface) -> u32;
type EglCreateContext = unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const i32) -> EglContext;
type EglDestroyContext = unsafe extern "C" fn(EglDisplay, EglContext) -> u32;
type EglMakeCurrent = unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> u32;
type EglGetProcAddress = unsafe extern "C" fn(*const c_char) -> *mut c_void;

macro_rules! gl_fns {
    ($($f:ident: fn($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct GlFns { $( $f: unsafe extern "C" fn($($a),*) $(-> $r)?, )* }
        impl GlFns {
            #[allow(non_snake_case)]
            unsafe fn load(lib: impl Fn(&CStr) -> *mut c_void, getp: EglGetProcAddress) -> Option<GlFns> {
                $(let $f = {
                    let nm = CStr::from_bytes_with_nul(concat!(stringify!($f), "\0").as_bytes()).ok()?;
                    let mut p = lib(nm);
                    if p.is_null() { p = getp(nm.as_ptr()); }
                    if p.is_null() { return None; }
                    std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($a),*) $(-> $r)?>(p)
                };)*
                Some(GlFns { $($f),* })
            }
        }
    };
}

gl_fns! {
    glGetError: fn() -> u32;
    glClearBufferfv: fn(u32, i32, *const f32);
    glClearBufferiv: fn(u32, i32, *const i32);
    glClearBufferuiv: fn(u32, i32, *const u32);
    glClearBufferfi: fn(u32, i32, f32, i32);
    glGenSamplers: fn(i32, *mut u32);
    glDeleteSamplers: fn(i32, *const u32);
    glBindSampler: fn(u32, u32);
    glSamplerParameteri: fn(u32, u32, i32);
    glSamplerParameterf: fn(u32, u32, f32);
    glGetSamplerParameterfv: fn(u32, u32, *mut f32);
    glGenQueries: fn(i32, *mut u32);
    glDeleteQueries: fn(i32, *const u32);
    glBeginQuery: fn(u32, u32);
    glEndQuery: fn(u32);
    glGetQueryObjectuiv: fn(u32, u32, *mut u32);
    glFenceSync: fn(u32, u32) -> *mut c_void;
    glDeleteSync: fn(*mut c_void);
    glClientWaitSync: fn(*mut c_void, u32, u64) -> u32;
    glGenTransformFeedbacks: fn(i32, *mut u32);
    glDeleteTransformFeedbacks: fn(i32, *const u32);
    glBindTransformFeedback: fn(u32, u32);
    glBeginTransformFeedback: fn(u32);
    glEndTransformFeedback: fn();
    glPauseTransformFeedback: fn();
    glResumeTransformFeedback: fn();
    glTransformFeedbackVaryings: fn(u32, i32, *const *const c_char, u32);
    glGetTransformFeedbackVarying: fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut u8);
    glGetUniformBlockIndex: fn(u32, *const c_char) -> u32;
    glUniformBlockBinding: fn(u32, u32, u32);
    glGetActiveUniformBlockiv: fn(u32, u32, u32, *mut i32);
    glGetActiveUniformBlockName: fn(u32, u32, i32, *mut i32, *mut u8);
    glGetUniformIndices: fn(u32, i32, *const *const c_char, *mut u32);
    glGetActiveUniformsiv: fn(u32, i32, *const u32, u32, *mut i32);
    glCopyBufferSubData: fn(u32, u32, isize, isize, isize);
    glInvalidateFramebuffer: fn(u32, i32, *const u32);
    glInvalidateSubFramebuffer: fn(u32, i32, *const u32, i32, i32, i32, i32);
    glVertexAttribI4i: fn(u32, i32, i32, i32, i32);
    glVertexAttribI4ui: fn(u32, u32, u32, u32, u32);
    glGetFragDataLocation: fn(u32, *const c_char) -> i32;
    glGetInternalformativ: fn(u32, u32, u32, i32, *mut i32);
    glCompressedTexImage3D: fn(u32, i32, u32, i32, i32, i32, i32, i32, *const c_void);
    glCompressedTexSubImage3D: fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, i32, *const c_void);
    glGetIntegerv: fn(u32, *mut i32);
    glGetFloatv: fn(u32, *mut f32);
    glGetBooleanv: fn(u32, *mut u8);
    glGetString: fn(u32) -> *const u8;
    glGetStringi: fn(u32, u32) -> *const u8;
    glIsEnabled: fn(u32) -> u8;
    glEnable: fn(u32);
    glDisable: fn(u32);
    glViewport: fn(i32, i32, i32, i32);
    glScissor: fn(i32, i32, i32, i32);
    glClear: fn(u32);
    glClearColor: fn(f32, f32, f32, f32);
    glClearDepthf: fn(f32);
    glClearStencil: fn(i32);
    glColorMask: fn(u8, u8, u8, u8);
    glDepthMask: fn(u8);
    glCullFace: fn(u32);
    glFrontFace: fn(u32);
    glLineWidth: fn(f32);
    glHint: fn(u32, u32);
    glPolygonOffset: fn(f32, f32);
    glSampleCoverage: fn(f32, u8);
    glBlendColor: fn(f32, f32, f32, f32);
    glBlendEquation: fn(u32);
    glBlendEquationSeparate: fn(u32, u32);
    glBlendFunc: fn(u32, u32);
    glBlendFuncSeparate: fn(u32, u32, u32, u32);
    glDepthFunc: fn(u32);
    glDepthRangef: fn(f32, f32);
    glStencilFunc: fn(u32, i32, u32);
    glStencilFuncSeparate: fn(u32, u32, i32, u32);
    glStencilMask: fn(u32);
    glStencilMaskSeparate: fn(u32, u32);
    glStencilOp: fn(u32, u32, u32);
    glStencilOpSeparate: fn(u32, u32, u32, u32);
    glPixelStorei: fn(u32, i32);
    glGenBuffers: fn(i32, *mut u32);
    glDeleteBuffers: fn(i32, *const u32);
    glBindBuffer: fn(u32, u32);
    glBufferData: fn(u32, isize, *const c_void, u32);
    glBufferSubData: fn(u32, isize, isize, *const c_void);
    glGetBufferParameteriv: fn(u32, u32, *mut i32);
    glCreateShader: fn(u32) -> u32;
    glDeleteShader: fn(u32);
    glShaderSource: fn(u32, i32, *const *const c_char, *const i32);
    glCompileShader: fn(u32);
    glGetShaderiv: fn(u32, u32, *mut i32);
    glGetShaderInfoLog: fn(u32, i32, *mut i32, *mut u8);
    glCreateProgram: fn() -> u32;
    glDeleteProgram: fn(u32);
    glAttachShader: fn(u32, u32);
    glDetachShader: fn(u32, u32);
    glLinkProgram: fn(u32);
    glUseProgram: fn(u32);
    glValidateProgram: fn(u32);
    glGetProgramiv: fn(u32, u32, *mut i32);
    glGetProgramInfoLog: fn(u32, i32, *mut i32, *mut u8);
    glGetUniformLocation: fn(u32, *const c_char) -> i32;
    glGetAttribLocation: fn(u32, *const c_char) -> i32;
    glBindAttribLocation: fn(u32, u32, *const c_char);
    glGetActiveUniform: fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut u8);
    glGetActiveAttrib: fn(u32, u32, i32, *mut i32, *mut i32, *mut u32, *mut u8);
    glGetUniformfv: fn(u32, i32, *mut f32);
    glGetUniformiv: fn(u32, i32, *mut i32);
    glGenTextures: fn(i32, *mut u32);
    glDeleteTextures: fn(i32, *const u32);
    glBindTexture: fn(u32, u32);
    glActiveTexture: fn(u32);
    glTexImage2D: fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    glTexSubImage2D: fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    glCopyTexImage2D: fn(u32, i32, u32, i32, i32, i32, i32, i32);
    glCopyTexSubImage2D: fn(u32, i32, i32, i32, i32, i32, i32, i32);
    glTexParameteri: fn(u32, u32, i32);
    glTexParameterf: fn(u32, u32, f32);
    glGetTexParameteriv: fn(u32, u32, *mut i32);
    glGenerateMipmap: fn(u32);
    glCompressedTexImage2D: fn(u32, i32, u32, i32, i32, i32, i32, *const c_void);
    glCompressedTexSubImage2D: fn(u32, i32, i32, i32, i32, i32, u32, i32, *const c_void);
    glGenFramebuffers: fn(i32, *mut u32);
    glDeleteFramebuffers: fn(i32, *const u32);
    glBindFramebuffer: fn(u32, u32);
    glCheckFramebufferStatus: fn(u32) -> u32;
    glFramebufferRenderbuffer: fn(u32, u32, u32, u32);
    glFramebufferTexture2D: fn(u32, u32, u32, u32, i32);
    glGetFramebufferAttachmentParameteriv: fn(u32, u32, u32, *mut i32);
    glGenRenderbuffers: fn(i32, *mut u32);
    glDeleteRenderbuffers: fn(i32, *const u32);
    glBindRenderbuffer: fn(u32, u32);
    glRenderbufferStorage: fn(u32, u32, i32, i32);
    glGetRenderbufferParameteriv: fn(u32, u32, *mut i32);
    glEnableVertexAttribArray: fn(u32);
    glDisableVertexAttribArray: fn(u32);
    glVertexAttribPointer: fn(u32, i32, u32, u8, i32, *const c_void);
    glVertexAttrib1f: fn(u32, f32);
    glVertexAttrib2f: fn(u32, f32, f32);
    glVertexAttrib3f: fn(u32, f32, f32, f32);
    glVertexAttrib4f: fn(u32, f32, f32, f32, f32);
    glGetVertexAttribiv: fn(u32, u32, *mut i32);
    glGetVertexAttribfv: fn(u32, u32, *mut f32);
    glGetVertexAttribPointerv: fn(u32, u32, *mut *mut c_void);
    glUniform1f: fn(i32, f32);
    glUniform2f: fn(i32, f32, f32);
    glUniform3f: fn(i32, f32, f32, f32);
    glUniform4f: fn(i32, f32, f32, f32, f32);
    glUniform1i: fn(i32, i32);
    glUniform2i: fn(i32, i32, i32);
    glUniform3i: fn(i32, i32, i32, i32);
    glUniform4i: fn(i32, i32, i32, i32, i32);
    glUniform1fv: fn(i32, i32, *const f32);
    glUniform2fv: fn(i32, i32, *const f32);
    glUniform3fv: fn(i32, i32, *const f32);
    glUniform4fv: fn(i32, i32, *const f32);
    glUniform1iv: fn(i32, i32, *const i32);
    glUniform2iv: fn(i32, i32, *const i32);
    glUniform3iv: fn(i32, i32, *const i32);
    glUniform4iv: fn(i32, i32, *const i32);
    glUniformMatrix2fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix3fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix4fv: fn(i32, i32, u8, *const f32);
    glGetShaderPrecisionFormat: fn(u32, u32, *mut i32, *mut i32);
    glTexImage3D: fn(u32, i32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    glTexSubImage3D: fn(u32, i32, i32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
    glCopyTexSubImage3D: fn(u32, i32, i32, i32, i32, i32, i32, i32, i32);
    glTexStorage2D: fn(u32, i32, u32, i32, i32);
    glTexStorage3D: fn(u32, i32, u32, i32, i32, i32);
    glDrawBuffers: fn(i32, *const u32);
    glDrawRangeElements: fn(u32, u32, u32, i32, u32, *const c_void);
    glRenderbufferStorageMultisample: fn(u32, i32, u32, i32, i32);
    glBlitFramebuffer: fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
    glFramebufferTextureLayer: fn(u32, u32, u32, i32, i32);
    glBindBufferBase: fn(u32, u32, u32);
    glBindBufferRange: fn(u32, u32, u32, isize, isize);
    glVertexAttribIPointer: fn(u32, i32, u32, i32, *const c_void);
    glReadBuffer: fn(u32);
    glMapBufferRange: fn(u32, isize, isize, u32) -> *mut c_void;
    glUnmapBuffer: fn(u32) -> u8;
    glUniform1ui: fn(i32, u32);
    glUniform2ui: fn(i32, u32, u32);
    glUniform3ui: fn(i32, u32, u32, u32);
    glUniform4ui: fn(i32, u32, u32, u32, u32);
    glUniform1uiv: fn(i32, i32, *const u32);
    glUniform2uiv: fn(i32, i32, *const u32);
    glUniform3uiv: fn(i32, i32, *const u32);
    glUniform4uiv: fn(i32, i32, *const u32);
    glUniformMatrix2x3fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix2x4fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix3x2fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix3x4fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix4x2fv: fn(i32, i32, u8, *const f32);
    glUniformMatrix4x3fv: fn(i32, i32, u8, *const f32);
    glDrawArrays: fn(u32, i32, i32);
    glDrawElements: fn(u32, i32, u32, *const c_void);
    glDrawArraysInstanced: fn(u32, i32, i32, i32);
    glDrawElementsInstanced: fn(u32, i32, u32, *const c_void, i32);
    glVertexAttribDivisor: fn(u32, u32);
    glGenVertexArrays: fn(i32, *mut u32);
    glDeleteVertexArrays: fn(i32, *const u32);
    glBindVertexArray: fn(u32);
    glIsVertexArray: fn(u32) -> u8;
    glReadPixels: fn(i32, i32, i32, i32, u32, u32, *mut c_void);
    glGetTexParameterfv: fn(u32, u32, *mut f32);
    glFinish: fn();
    glFlush: fn();
}

struct Egl {
    #[cfg(unix)]
    get_platform_display: Option<EglGetPlatformDisplay>,
    #[cfg(unix)]
    get_display: EglGetDisplay,
    #[cfg(unix)]
    initialize: EglInitialize,
    #[cfg(unix)]
    bind_api: EglBindApi,
    choose_config: EglChooseConfig,
    create_surface: EglCreatePbufferSurface,
    destroy_surface: EglDestroySurface,
    create_context: EglCreateContext,
    destroy_context: EglDestroyContext,
    make_current: EglMakeCurrent,
    get_proc: EglGetProcAddress,
}

struct Backend {
    // Kept so the library handles never close while function pointers are in use.
    #[cfg(unix)]
    _libs: (Lib, Lib),
    dpy: EglDisplay,
    egl: Egl,
    gl: GlFns,
}
// The EGL display may be current on several page threads; each context is current only on its own JS thread.
unsafe impl Send for Backend {}
unsafe impl Sync for Backend {}

#[cfg(unix)]
unsafe fn sym_or_proc<T: Copy>(lib: &Lib, getp: EglGetProcAddress, name: &CStr) -> Option<T> {
    let mut p = lib.sym(name);
    if p.is_null() {
        p = getp(name.as_ptr());
    }
    if p.is_null() { None } else { Some(std::mem::transmute_copy(&p)) }
}

/// Whether there is any here.
#[cfg(windows)]
pub fn works() -> bool {
    backend().is_some()
}
#[cfg(windows)]
fn backend() -> Option<&'static Backend> {
    static B: OnceLock<Option<Backend>> = OnceLock::new();
    B.get_or_init(|| super::wgl::start(|dpy| {
        use super::wgl::*;
        let egl = Egl { choose_config, create_surface, destroy_surface, create_context, destroy_context, make_current, get_proc };
        // SAFETY: there is a context while this runs, and the functions are those of OpenGL ES.
        let gl = unsafe { GlFns::load(|_| null_mut(), egl.get_proc) }?;
        Some(Backend { dpy, egl, gl })
    })).as_ref()
}
#[cfg(unix)]
fn backend() -> Option<&'static Backend> {
    static B: OnceLock<Option<Backend>> = OnceLock::new();
    B.get_or_init(|| unsafe {
        let egl_lib = Lib::open(&["libEGL.so.1", "libEGL.so"])?;
        let gl_lib = Lib::open(&["libGLESv2.so.2", "libGLESv2.so"])?;
        let gp_ptr = egl_lib.sym(c"eglGetProcAddress");
        if gp_ptr.is_null() {
            return None;
        }
        let get_proc: EglGetProcAddress = std::mem::transmute_copy(&gp_ptr);
        macro_rules! el {
            ($name:literal, $t:ty) => {
                sym_or_proc::<$t>(&egl_lib, get_proc, CStr::from_bytes_with_nul(concat!($name, "\0").as_bytes()).unwrap())?
            };
        }
        let egl = Egl {
            get_platform_display: sym_or_proc::<EglGetPlatformDisplay>(&egl_lib, get_proc, c"eglGetPlatformDisplay"),
            get_display: el!("eglGetDisplay", EglGetDisplay),
            initialize: el!("eglInitialize", EglInitialize),
            bind_api: el!("eglBindAPI", EglBindApi),
            choose_config: el!("eglChooseConfig", EglChooseConfig),
            create_surface: el!("eglCreatePbufferSurface", EglCreatePbufferSurface),
            destroy_surface: el!("eglDestroySurface", EglDestroySurface),
            create_context: el!("eglCreateContext", EglCreateContext),
            destroy_context: el!("eglDestroyContext", EglDestroyContext),
            make_current: el!("eglMakeCurrent", EglMakeCurrent),
            get_proc,
        };

        // Prefer an X11/EGL display when a display server exists (hardware GL on desktops),
        // then Mesa's surfaceless platform (headless/CI).
        let mut candidates = Vec::new();
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(gp) = egl.get_platform_display {
                candidates.push(gp(0x31D5, null_mut(), null()));
            }
            candidates.push((egl.get_display)(null_mut()));
        }
        if let Some(gp) = egl.get_platform_display {
            candidates.push(gp(0x31DD, null_mut(), null()));
        }
        for dpy in candidates {
            if dpy.is_null() {
                continue;
            }
            let (mut maj, mut min) = (0, 0);
            if (egl.initialize)(dpy, &mut maj, &mut min) == 0 || (egl.bind_api)(0x30A0) == 0 {
                continue;
            }
            let attrs = cfg_attrs(24, 8, 0);
            let mut cfg = null_mut();
            let mut n = 0;
            if (egl.choose_config)(dpy, attrs.as_ptr(), &mut cfg, 1, &mut n) == 0 || n < 1 {
                continue;
            }
            if let Some(gl) = GlFns::load(|n| gl_lib.sym(n), egl.get_proc) {
                return Some(Backend { _libs: (egl_lib, gl_lib), dpy, egl, gl });
            }
        }
        None
    }).as_ref()
}

fn cfg_attrs(depth: i32, stencil: i32, samples: i32) -> Vec<i32> {
    let mut v = vec![
        0x3033, 1, // EGL_SURFACE_TYPE = PBUFFER
        0x3040, 0x40, // EGL_RENDERABLE_TYPE = OPENGL_ES3
        0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3021, 8, // RGBA 8-bit
        0x3025, depth, 0x3026, stencil,
    ];
    if samples > 0 {
        v.extend([0x3031, samples]);
    }
    v.push(0x3038);
    v
}

const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_DEPTH_BUFFER_BIT: u32 = 0x0100;
const GL_STENCIL_BUFFER_BIT: u32 = 0x0400;
const GL_RGBA: u32 = 0x1908;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_COLOR_CLEAR_VALUE: u32 = 0x0C22;
const GL_SCISSOR_TEST: u32 = 0x0C11;
const GL_FRAMEBUFFER_BINDING: u32 = 0x8CA6;
const GL_NUM_EXTENSIONS: u32 = 0x821D;
const GL_EXTENSIONS: u32 = 0x1F03;

struct WebGl {
    node: u32,
    /// The size of the picture, which is smaller than the canvas if there is no room for all of that.
    w: Cell<i32>,
    h: Cell<i32>,
    /// Of one pixel, since something has to be there. What a page draws goes into `screen`.
    surf: EglSurface,
    ctx: EglContext,
    screen: Screen,
    alpha: bool,
    exts: Vec<String>,
    /// The document it was made for. Its number is the page's to write, and documents follow each other on a thread.
    owner: Weak<Host>,
    /// How many vertex attributes there are, and the vertex arrays (by name) whose switched-on ones all have a buffer.
    attribs: u32,
    fit: RefCell<HashSet<u32>>,
    /// Textures of which a layer has been put on a framebuffer.
    layered: RefCell<HashSet<u32>>,
}

/// What a page draws into while it has bound no framebuffer. For the page that is number 0, but the surface's own always
/// has a transparency, depth and edges with steps, whatever the page asked for.
struct Screen {
    fb: u32,
    color: u32,
    /// How the colour is kept, and depth with stencil if the page wants them: the renderbuffer, its kind and its place.
    kind: u32,
    deep: Option<(u32, u32, u32)>,
    /// Smooth edges: whether they are wanted, and how many samples each pixel has now (0 without them).
    smooth: bool,
    samples: Cell<i32>,
    /// The same picture with one sample for each pixel, for all that reads it. And its renderbuffer.
    flat: u32,
    flat_color: u32,
}

impl Screen {
    unsafe fn new(gl: &GlFns, alpha: bool, depth: bool, stencil: bool, smooth: bool) -> Screen {
        let deep = match (depth, stencil) {
            (true, true) => Some((0x88F0, 0x821A)),
            (true, false) => Some((0x81A6, 0x8D00)),
            (false, true) => Some((0x8D48, 0x8D20)),
            _ => None,
        };
        let s = Screen {
            fb: gen1(gl.glGenFramebuffers),
            color: gen1(gl.glGenRenderbuffers),
            kind: if alpha { 0x8058 } else { 0x8051 },
            deep: deep.map(|(kind, place)| (gen1(gl.glGenRenderbuffers), kind, place)),
            smooth,
            samples: Cell::new(0),
            flat: gen1(gl.glGenFramebuffers),
            flat_color: gen1(gl.glGenRenderbuffers),
        };
        // A renderbuffer is one only once it has been bound.
        let on = |fb: u32, place: u32, rb: u32| {
            (gl.glBindFramebuffer)(GL_FRAMEBUFFER, fb);
            (gl.glBindRenderbuffer)(0x8D41, rb);
            (gl.glFramebufferRenderbuffer)(GL_FRAMEBUFFER, place, 0x8D41, rb);
        };
        on(s.flat, 0x8CE0, s.flat_color);
        on(s.fb, 0x8CE0, s.color);
        if let Some((rb, _, place)) = s.deep {
            on(s.fb, place, rb);
        }
        (gl.glBindRenderbuffer)(0x8D41, 0);
        s
    }
}

thread_local! {
    static CURRENT: Cell<EglContext> = const { Cell::new(null_mut()) };
    static CONTEXTS: RefCell<HashMap<u32, Rc<WebGl>>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
}

impl WebGl {
    fn make_current(&self, b: &Backend) -> bool {
        if CURRENT.get() == self.ctx {
            return true;
        }
        unsafe {
            if (b.egl.make_current)(b.dpy, self.surf, self.surf, self.ctx) != 0 {
                CURRENT.set(self.ctx);
                true
            } else {
                false
            }
        }
    }

    /// Gives the picture of the canvas this size, and empties it. If there is no room it gets smaller.
    fn room(&self, b: &Backend, w: i32, h: i32) {
        let (gl, s) = (&b.gl, &self.screen);
        let most = geti(gl, 0x84E8).clamp(1, 16384);
        let (mut w, mut h) = (w.clamp(1, most), h.clamp(1, most));
        let pixels = |w: i32, h: i32| w as i64 * h as i64;
        while pixels(w, h) > 8192 * 8192 {
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        if (w, h) != (self.w.get(), self.h.get()) {
            let was = [geti(gl, GL_FRAMEBUFFER_BINDING), geti(gl, 0x8CAA), geti(gl, 0x8CA7)].map(|v| v as u32);
            loop {
                let samples = if s.smooth && pixels(w, h) <= 4096 * 4096 { geti(gl, 0x8D57).clamp(0, 4) } else { 0 };
                let store = |rb: u32, kind: u32, samples: i32| unsafe {
                    (gl.glBindRenderbuffer)(0x8D41, rb);
                    if samples > 0 { (gl.glRenderbufferStorageMultisample)(0x8D41, samples, kind, w, h) } else { (gl.glRenderbufferStorage)(0x8D41, kind, w, h) }
                };
                store(s.color, s.kind, samples);
                if let Some((rb, kind, _)) = s.deep {
                    store(rb, kind, samples);
                }
                if samples > 0 {
                    store(s.flat_color, s.kind, 0);
                }
                let whole = |fb: u32| unsafe {
                    (gl.glBindFramebuffer)(GL_FRAMEBUFFER, fb);
                    (gl.glCheckFramebufferStatus)(GL_FRAMEBUFFER) == 0x8CD5
                };
                s.samples.set(samples);
                if (samples == 0 || whole(s.flat)) && whole(s.fb) || (w, h) == (1, 1) {
                    break;
                }
                (w, h) = ((w / 2).max(1), (h / 2).max(1));
            }
            unsafe {
                (gl.glBindFramebuffer)(0x8CA9, was[0]);
                (gl.glBindFramebuffer)(0x8CA8, was[1]);
                (gl.glBindRenderbuffer)(0x8D41, was[2]);
            }
            self.w.set(w);
            self.h.set(h);
        }
        self.wipe(b);
    }

    /// Empties the picture of the canvas, also if the page has said that nothing is to be drawn there.
    fn wipe(&self, b: &Backend) {
        let gl = &b.gl;
        let draw = geti(gl, GL_FRAMEBUFFER_BINDING) as u32;
        unsafe {
            (gl.glBindFramebuffer)(0x8CA9, self.screen.fb);
            let to = geti(gl, 0x8825) as u32;
            (gl.glDrawBuffers)(1, &0x8CE0);
            self.clear_after_present(b);
            (gl.glDrawBuffers)(1, &to);
            (gl.glBindFramebuffer)(0x8CA9, draw);
        }
    }

    /// Does something while the picture of the canvas is what is read from. One with smooth edges is made flat for that.
    fn flat<R>(&self, gl: &GlFns, f: impl FnOnce() -> R) -> R {
        let s = &self.screen;
        let read = geti(gl, 0x8CAA) as u32;
        unsafe {
            (gl.glBindFramebuffer)(0x8CA8, s.fb);
            // The page may have said that nothing is to be read from there.
            let from = geti(gl, 0x0C02) as u32;
            (gl.glReadBuffer)(0x8CE0);
            if s.samples.get() > 0 {
                let (draw, cut) = (geti(gl, GL_FRAMEBUFFER_BINDING) as u32, (gl.glIsEnabled)(GL_SCISSOR_TEST) != 0);
                if cut { (gl.glDisable)(GL_SCISSOR_TEST) }
                (gl.glBindFramebuffer)(0x8CA9, s.flat);
                let (w, h) = (self.w.get(), self.h.get());
                (gl.glBlitFramebuffer)(0, 0, w, h, 0, 0, w, h, GL_COLOR_BUFFER_BIT, 0x2600);
                (gl.glBindFramebuffer)(0x8CA9, draw);
                if cut { (gl.glEnable)(GL_SCISSOR_TEST) }
                (gl.glBindFramebuffer)(0x8CA8, s.flat);
            }
            let r = f();
            (gl.glBindFramebuffer)(0x8CA8, s.fb);
            (gl.glReadBuffer)(from);
            (gl.glBindFramebuffer)(0x8CA8, read);
            r
        }
    }

    /// Something that reads from what the page has bound for that, which can be the canvas.
    fn read<R>(&self, gl: &GlFns, f: impl FnOnce() -> R) -> R {
        if self.screen.samples.get() > 0 && self.on_canvas(gl, 0x8CA8) && geti(gl, 0x0C02) != 0 { self.flat(gl, f) } else { f() }
    }

    /// Whether the canvas is what is bound here: for reading, or else for drawing.
    fn on_canvas(&self, gl: &GlFns, target: u32) -> bool {
        geti(gl, if target == 0x8CA8 { 0x8CAA } else { GL_FRAMEBUFFER_BINDING }) as u32 == self.screen.fb
    }

    /// Something that a page cannot do with the canvas, or asks about it. Then the driver is to see its own number 0
    /// there, about which it knows what is right and what is wrong.
    fn on_surface<R>(&self, gl: &GlFns, target: u32, f: impl FnOnce() -> R) -> R {
        if !self.on_canvas(gl, target) {
            return f();
        }
        let which = if target == 0x8CA8 { 0x8CA8 } else { 0x8CA9 };
        unsafe {
            (gl.glBindFramebuffer)(which, 0);
            let r = f();
            (gl.glBindFramebuffer)(which, self.screen.fb);
            r
        }
    }

    /// How large the picture is that is read from. None if that cannot be told, and as large as can be if the driver
    /// refuses to read from it anyway.
    fn source(&self, b: &Backend) -> Option<(i32, i32)> {
        self.source_of(b).filter(|s| s.0 > 0 && s.1 > 0)
    }
    fn source_of(&self, b: &Backend) -> Option<(i32, i32)> {
        const NEVER: Option<(i32, i32)> = Some((i32::MAX, i32::MAX));
        let gl = &b.gl;
        if self.on_canvas(gl, 0x8CA8) {
            return Some((self.w.get(), self.h.get()));
        }
        let from = geti(gl, 0x0C02) as u32;
        unsafe {
            if from == 0 || (gl.glCheckFramebufferStatus)(0x8CA8) != 0x8CD5 {
                return NEVER;
            }
            let of = |what: u32| { let mut v = 0i32; (gl.glGetFramebufferAttachmentParameteriv)(0x8CA8, from, what, &mut v); v };
            let name = of(0x8CD1) as u32;
            match of(0x8CD0) as u32 {
                0x8D41 => {
                    let was = geti(gl, 0x8CA7) as u32;
                    (gl.glBindRenderbuffer)(0x8D41, name);
                    let of = |what: u32| { let mut v = 0i32; (gl.glGetRenderbufferParameteriv)(0x8D41, what, &mut v); v };
                    let (w, h, samples) = (of(0x8D42), of(0x8D43), of(0x8CAB));
                    (gl.glBindRenderbuffer)(0x8D41, was);
                    if samples > 0 { NEVER } else { Some((w, h)) }
                }
                0x1702 if !self.layered.borrow().contains(&name) => {
                    let ask = (b.egl.get_proc)(c"glGetTexLevelParameteriv".as_ptr());
                    if ask.is_null() || (geti(gl, 0x821B), geti(gl, 0x821C)) < (3, 1) {
                        return None;
                    }
                    let ask = std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32, i32, u32, *mut i32)>(ask);
                    let (level, side) = (of(0x8CD2), of(0x8CD3) as u32);
                    let (kind, bound, at) = if side != 0 { (0x8513, 0x8514, side) } else { (0x0DE1, 0x8069, 0x0DE1) };
                    let was = geti(gl, bound) as u32;
                    (gl.glBindTexture)(kind, name);
                    let size = (geti(gl, bound) as u32 == name).then(|| {
                        let (mut w, mut h) = (0i32, 0i32);
                        ask(at, level, 0x1000, &mut w);
                        ask(at, level, 0x1001, &mut h);
                        (w, h)
                    });
                    (gl.glBindTexture)(kind, was);
                    size
                }
                _ => None,
            }
        }
    }

    /// Copies from what is read into a texture: `f` gets how far from the place that was asked for it goes, and what to
    /// take. What lies outside of the picture is not there. For a level that is `new` it becomes noughts, as the driver
    /// would leave what the memory held before, and else the texture stays as it is there.
    fn copy(&self, b: &Backend, (x, y, w, h): (i32, i32, i32, i32), new: bool, f: impl Fn((i32, i32), (i32, i32, i32, i32))) {
        let gl = &b.gl;
        let size = self.source(b);
        // From where to where of it is inside.
        let within = |at: i32, len: i32, all: i32| {
            let (from, to) = ((at as i64).clamp(0, all as i64), (at as i64 + len as i64).clamp(0, all as i64));
            (from as i32, (to - from).max(0) as i32)
        };
        let most = geti(gl, 0x84E8);
        if w <= 0 || h <= 0 || w > most || h > most || size == Some((i32::MAX, i32::MAX)) {
            // Nothing to copy, or the driver says what is wrong.
            return self.read(gl, || f((0, 0), (x, y, w, h)));
        }
        if let Some((sw, sh)) = size {
            let ((ax, aw), (ay, ah)) = (within(x, w, sw), within(y, h, sh));
            if (aw, ah) == (w, h) {
                return self.read(gl, || f((0, 0), (x, y, w, h)));
            }
            if !new {
                return self.read(gl, || if aw > 0 && ah > 0 { f(((ax as i64 - x as i64) as i32, (ay as i64 - y as i64) as i32), (ax, ay, aw, ah)) } else { f((0, 0), (0, 0, 0, 0)) });
            }
        }
        // By way of an empty picture of that size.
        self.read(gl, || unsafe {
            let from = geti(gl, 0x0C02) as u32;
            let of = |what: u32| { let mut v = 0i32; (gl.glGetFramebufferAttachmentParameteriv)(0x8CA8, from, what, &mut v); v };
            let bits = (0x8212..=0x8215).map(of).max().unwrap_or(0);
            let kind = match of(0x8211) as u32 {
                0x1406 => if bits > 16 { 0x8814 } else { 0x881A },
                0x1404 => if bits > 16 { 0x8D82 } else if bits > 8 { 0x8D88 } else { 0x8D8E },
                0x1405 => if bits > 16 { 0x8D70 } else if bits > 8 { 0x8D76 } else { 0x8D7C },
                _ if of(0x8210) == 0x8C40 => 0x8C43,
                _ if of(0x8215) == 0 => 0x8051,
                _ => 0x8058,
            };
            let was = [geti(gl, GL_FRAMEBUFFER_BINDING), geti(gl, 0x8CAA), geti(gl, 0x8CA7)].map(|v| v as u32);
            let (fb, rb) = (gen1(gl.glGenFramebuffers), gen1(gl.glGenRenderbuffers));
            (gl.glBindRenderbuffer)(0x8D41, rb);
            (gl.glRenderbufferStorage)(0x8D41, kind, w, h);
            (gl.glBindFramebuffer)(0x8CA9, fb);
            (gl.glFramebufferRenderbuffer)(0x8CA9, 0x8CE0, 0x8D41, rb);
            // Without room for it nothing is copied at all.
            if (gl.glCheckFramebufferStatus)(0x8CA9) == 0x8CD5 {
                self.clear_after_present(b);
                let cut = (gl.glIsEnabled)(GL_SCISSOR_TEST) != 0;
                if cut { (gl.glDisable)(GL_SCISSOR_TEST) }
                let ((ax, aw), (ay, ah)) = size.map_or(((x, w), (y, h)), |(sw, sh)| (within(x, w, sw), within(y, h, sh)));
                if aw > 0 && ah > 0 {
                    let (tx, ty) = ((ax as i64 - x as i64) as i32, (ay as i64 - y as i64) as i32);
                    (gl.glBlitFramebuffer)(ax, ay, ax.saturating_add(aw), ay.saturating_add(ah), tx, ty, tx + aw, ty + ah, GL_COLOR_BUFFER_BIT, 0x2600);
                }
                if cut { (gl.glEnable)(GL_SCISSOR_TEST) }
                (gl.glBindFramebuffer)(0x8CA8, fb);
                f((0, 0), (0, 0, w, h));
            }
            (gl.glBindFramebuffer)(0x8CA9, was[0]);
            (gl.glBindFramebuffer)(0x8CA8, was[1]);
            (gl.glBindRenderbuffer)(0x8D41, was[2]);
            (gl.glDeleteFramebuffers)(1, &fb);
            (gl.glDeleteRenderbuffers)(1, &rb);
        })
    }

    fn clear_after_present(&self, b: &Backend) {
        unsafe {
            let mut cc = [0f32; 4];
            (b.gl.glGetFloatv)(GL_COLOR_CLEAR_VALUE, cc.as_mut_ptr());
            // All that a page can set to keep something from being cleared.
            let (mut color, mut depth, mut front, mut back) = ([1u8; 4], 1u8, 0i32, 0i32);
            (b.gl.glGetBooleanv)(0x0C23, color.as_mut_ptr());
            (b.gl.glGetBooleanv)(0x0B72, &mut depth);
            (b.gl.glGetIntegerv)(0x0B98, &mut front);
            (b.gl.glGetIntegerv)(0x8CA5, &mut back);
            let on: Vec<u32> = [GL_SCISSOR_TEST, 0x8C89].into_iter().filter(|&t| (b.gl.glIsEnabled)(t) != 0).collect();
            on.iter().for_each(|&t| (b.gl.glDisable)(t));
            (b.gl.glColorMask)(1, 1, 1, 1);
            (b.gl.glDepthMask)(1);
            (b.gl.glStencilMask)(u32::MAX);
            // Depth begins as far away as it goes.
            let (mut far, mut mark) = (1f32, 0i32);
            (b.gl.glGetFloatv)(0x0B73, &mut far);
            (b.gl.glGetIntegerv)(0x0B91, &mut mark);
            (b.gl.glClearColor)(0., 0., 0., 0.);
            (b.gl.glClearDepthf)(1.);
            (b.gl.glClearStencil)(0);
            (b.gl.glClear)(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT);
            (b.gl.glClearColor)(cc[0], cc[1], cc[2], cc[3]);
            (b.gl.glClearDepthf)(far);
            (b.gl.glClearStencil)(mark);
            (b.gl.glColorMask)(color[0], color[1], color[2], color[3]);
            (b.gl.glDepthMask)(depth);
            (b.gl.glStencilMaskSeparate)(0x0404, front as u32);
            (b.gl.glStencilMaskSeparate)(0x0405, back as u32);
            on.iter().for_each(|&t| (b.gl.glEnable)(t));
        }
    }

    /// Whether the vertex array in use can be drawn with: every attribute that is switched on, and for
    /// `indexed` the list of indices, has to lie in a buffer. Else the driver takes the offset for an
    /// address in this process, which robust access does not keep it from reading. The driver is asked,
    /// since what webgl.js keeps count of is the page's to change.
    fn drawable(&self, gl: &GlFns, indexed: bool) -> bool {
        if indexed && geti(gl, 0x8895) == 0 {
            return false;
        }
        let vao = geti(gl, 0x85B5) as u32;
        if self.fit.borrow().contains(&vao) {
            return true;
        }
        let of = |i: u32, what: u32| {
            let mut v = 0i32;
            unsafe { (gl.glGetVertexAttribiv)(i, what, &mut v) };
            v
        };
        let ok = (0..self.attribs).all(|i| of(i, 0x8622) == 0 || of(i, 0x889F) != 0);
        if ok {
            self.fit.borrow_mut().insert(vao);
        }
        ok
    }

    /// Whether an attribute may be told now where its numbers are. With no buffer bound the offset would be an
    /// address in this process, so then only none at all (0) gets through, which leaves the attribute without
    /// a buffer: the vertex array is looked over again before it is drawn with.
    fn pointable(&self, gl: &GlFns, offset: u32) -> bool {
        if geti(gl, 0x8894) != 0 {
            return true;
        }
        if offset == 0 {
            self.fit.borrow_mut().remove(&(geti(gl, 0x85B5) as u32));
        }
        offset == 0
    }
}

/// One number of the driver's state.
fn geti(gl: &GlFns, what: u32) -> i32 {
    let mut v = 0i32;
    unsafe { (gl.glGetIntegerv)(what, &mut v) };
    v
}

impl Drop for WebGl {
    fn drop(&mut self) {
        if let Some(b) = backend() {
            unsafe {
                if CURRENT.get() == self.ctx {
                    (b.egl.make_current)(b.dpy, null_mut(), null_mut(), null_mut());
                    CURRENT.set(null_mut());
                }
                (b.egl.destroy_surface)(b.dpy, self.surf);
                (b.egl.destroy_context)(b.dpy, self.ctx);
            }
        }
    }
}

/// Bytes of 0 to 255 for 0 to 1 as small floating-point numbers with `m` bits after the first.
fn small_float(v: f32, m: u32) -> u32 {
    let b = v.to_bits();
    let e = (b >> 23) as i32 - 127 + 15;
    // Nothing here is so small that it would take a number without a first bit.
    if e <= 0 { 0 } else { (((e as u32) << 23 | b & 0x7f_ffff) + (1 << (22 - m))) >> (23 - m) }
}
fn texels(rgba: &[u8], [w, h, x0, y0, tw, th, format, kind, flip, premul]: [i64; 10]) -> Option<Vec<u8>> {
    let fits = |v: i64| (0..=32768).contains(&v);
    if ![w, h, x0, y0, tw, th].into_iter().all(fits) || x0 + tw > w || y0 + th > h || (rgba.len() as i64) < w * h * 4 {
        return None;
    }
    let of: &[usize] = match format {
        0x1908 | 0x8c42 | 0x8d99 => &[0, 1, 2, 3],
        0x1907 | 0x8c40 | 0x8d98 => &[0, 1, 2],
        0x190a => &[0, 3],
        0x8227 | 0x8228 => &[0, 1],
        0x1906 => &[3],
        _ => &[0],
    };
    let size = match kind {
        0x8033 | 0x8034 | 0x8363 => 2,
        0x8368 | 0x8c3b | 0x8c3e => 4,
        0x1406 => 4 * of.len(),
        0x8d61 | 0x140b => 2 * of.len(),
        0x1401 => of.len(),
        _ => return None,
    };
    if tw * th * size as i64 > 1 << 30 {
        return None;
    }
    let half: Vec<[u8; 2]> = if matches!(kind, 0x8d61 | 0x140b) { (0..256).map(|v| (small_float(v as f32 / 255., 10) as u16).to_ne_bytes()).collect() } else { vec![] };
    let mut o = Vec::with_capacity((tw * th) as usize * size);
    for y in 0..th {
        // Upside down is the whole picture, and the part is taken from that.
        let sy = if flip != 0 { h - 1 - (y0 + y) } else { y0 + y };
        let at = ((sy * w + x0) * 4) as usize;
        let line = &rgba[at..at + tw as usize * 4];
        if premul == 0 && size == 4 && kind == 0x1401 {
            o.extend_from_slice(line);
            continue;
        }
        for c in line.as_chunks::<4>().0 {
            let mut c = *c;
            if premul != 0 && c[3] < 255 {
                let a = c[3] as u32;
                c[..3].iter_mut().for_each(|v| *v = ((*v as u32 * a + 127) / 255) as u8);
            }
            let top = |i: usize, n: u32| c[i] as u32 >> (8 - n);
            let part = |i: usize| c[i] as f32 / 255.;
            match kind {
                0x1401 => of.iter().for_each(|&i| o.push(c[i])),
                0x1406 => of.iter().for_each(|&i| o.extend(part(i).to_ne_bytes())),
                0x8d61 | 0x140b => of.iter().for_each(|&i| o.extend(half[c[i] as usize])),
                // Several colours in one number.
                0x8033 => o.extend(((top(0, 4) << 12 | top(1, 4) << 8 | top(2, 4) << 4 | top(3, 4)) as u16).to_ne_bytes()),
                0x8034 => o.extend(((top(0, 5) << 11 | top(1, 5) << 6 | top(2, 5) << 1 | top(3, 1)) as u16).to_ne_bytes()),
                0x8363 => o.extend(((top(0, 5) << 11 | top(1, 6) << 5 | top(2, 5)) as u16).to_ne_bytes()),
                0x8368 => {
                    let ten = |i: usize| (part(i) * 1023.).round() as u32;
                    o.extend((ten(0) | ten(1) << 10 | ten(2) << 20 | top(3, 2) << 30).to_ne_bytes());
                }
                0x8c3b => o.extend((small_float(part(0), 6) | small_float(part(1), 6) << 11 | small_float(part(2), 5) << 22).to_ne_bytes()),
                _ => {
                    // One exponent for all three, as the largest of them needs it.
                    let most = c[..3].iter().max().map_or(0., |&v| v as f32 / 255.);
                    let mut e = if most > 0. { (most.log2().floor() as i32 + 16).max(0) } else { 0 };
                    if (most * 2f32.powi(24 - e)).round() >= 512. {
                        e += 1;
                    }
                    let nine = |i: usize| (part(i) * 2f32.powi(24 - e)).round() as u32;
                    o.extend((nine(0) | nine(1) << 9 | nine(2) << 18 | (e as u32) << 27).to_ne_bytes());
                }
            }
        }
    }
    Some(o)
}

/// Flips GL's bottom-up rows and converts RGBA8 to premultiplied ARGB (`Bitmap` format).
fn pack_argb(rgba: &[u8], w: i32, h: i32, alpha: bool, premul: bool) -> Vec<u32> {
    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
    let mut out = vec![0u32; w * h];
    for y in 0..h {
        let srow = (h - 1 - y) * w * 4;
        let drow = y * w;
        for x in 0..w {
            let i = srow + x * 4;
            if i + 3 >= rgba.len() {
                return out;
            }
            let (r, g, bl, mut a) = (rgba[i] as u32, rgba[i + 1] as u32, rgba[i + 2] as u32, rgba[i + 3] as u32);
            if !alpha {
                a = 255;
            }
            let (r, g, bl) = if !premul && a < 255 { ((r * a + 127) / 255, (g * a + 127) / 255, (bl * a + 127) / 255) } else { (r, g, bl) };
            out[drow + x] = (a << 24) | (r << 16) | (g << 8) | bl;
        }
    }
    out
}

fn create_native(node: u32, w: i32, h: i32, attrs: &[f64], es3only: bool) -> Option<Rc<WebGl>> {
    let b = backend()?;
    let asked = |i: usize, or: f64| attrs.get(i).copied().unwrap_or(or) != 0.;
    let st_req = if asked(2, 0.) { 8 } else { 0 };
    let tries = vec![(24, st_req, 0), (24, 8, 0), (16, 0, 0), (0, 0, 0)];
    unsafe {
        for (d, st, smp) in tries {
            let ca = cfg_attrs(d, st, smp);
            let mut cfg = null_mut();
            let mut n = 0;
            if (b.egl.choose_config)(b.dpy, ca.as_ptr(), &mut cfg, 1, &mut n) == 0 || n < 1 {
                continue;
            }
            let pa = [0x3057, 1, 0x3056, 1, 0x3038];
            let surf = (b.egl.create_surface)(b.dpy, cfg, pa.as_ptr());
            if surf.is_null() {
                continue;
            }
            // Only those that never read beyond a buffer, whatever a page draws (EXT_create_context_robustness, EGL 1.5).
            // Nothing here checks what a draw reads against the sizes of its buffers, so there is no WebGL without
            // them, as in `wgl`.
            let mut ctx = (b.egl.create_context)(b.dpy, cfg, null_mut(), [0x3098, 3, 0x30BF, 1, 0x3038].as_ptr());
            if ctx.is_null() {
                ctx = (b.egl.create_context)(b.dpy, cfg, null_mut(), [0x3098, 3, 0x31B2, 1, 0x3038].as_ptr());
            }
            if ctx.is_null() || (b.egl.make_current)(b.dpy, surf, surf, ctx) == 0 {
                if !ctx.is_null() {
                    (b.egl.destroy_context)(b.dpy, ctx);
                }
                (b.egl.destroy_surface)(b.dpy, surf);
                continue;
            }
            CURRENT.set(ctx);
            if es3only {
                let mut major = 0i32;
                (b.gl.glGetIntegerv)(0x821B, &mut major);
                if major < 3 {
                    (b.egl.make_current)(b.dpy, null_mut(), null_mut(), null_mut());
                    CURRENT.set(null_mut());
                    (b.egl.destroy_context)(b.dpy, ctx);
                    (b.egl.destroy_surface)(b.dpy, surf);
                    continue;
                }
            }
            let mut ne = 0i32;
            (b.gl.glGetIntegerv)(GL_NUM_EXTENSIONS, &mut ne);
            let mut exts = Vec::new();
            for i in 0..ne.clamp(0, 4096) as u32 {
                let p = (b.gl.glGetStringi)(GL_EXTENSIONS, i);
                if !p.is_null() {
                    exts.push(CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned());
                }
            }
            let g = WebGl {
                node,
                w: Cell::new(0),
                h: Cell::new(0),
                surf,
                ctx,
                screen: Screen::new(&b.gl, asked(0, 1.), asked(1, 1.), asked(2, 0.), asked(3, 0.)),
                alpha: asked(0, 1.),
                exts,
                owner: Weak::new(),
                // Never fewer than OpenGL ES 3 has, so that an answer that failed leaves none unlooked at.
                attribs: geti(&b.gl, 0x8869).clamp(16, 256) as u32,
                fit: RefCell::new(HashSet::new()),
                layered: RefCell::new(HashSet::new()),
            };
            g.room(b, w, h);
            (b.gl.glViewport)(0, 0, g.w.get(), g.h.get());
            (b.gl.glScissor)(0, 0, g.w.get(), g.h.get());
            return Some(Rc::new(g));
        }
    }
    None
}

/// Bytes of a pixel, for the formats and kinds of numbers that pages may hand over or ask for.
fn pixel_size(format: u32, kind: u32) -> Option<usize> {
    let channels = match format {
        0x1903 | 0x8D94 | 0x1906 | 0x1909 | 0x1902 => 1,
        0x8227 | 0x8228 | 0x190A | 0x84F9 => 2,
        0x1907 | 0x8D98 | 0x8C40 => 3,
        0x1908 | 0x8D99 | 0x8C42 => 4,
        _ => return None,
    };
    Some(match kind {
        0x1400 | 0x1401 => channels,
        0x1402 | 0x1403 | 0x140B | 0x8D61 => 2 * channels,
        0x1404..=0x1406 => 4 * channels,
        // Several channels in one number.
        0x8033 | 0x8034 | 0x8363 => 2,
        0x8368 | 0x8C3B | 0x8C3E | 0x84FA => 4,
        0x8DAD => 8,
        _ => return None,
    })
}
/// How much the driver reads for a picture. It takes the page's word for the size, so this has to be there.
unsafe fn upload_len(gl: &GlFns, (w, h, d): (i32, i32, i32), format: u32, kind: u32) -> Option<usize> {
    let px = pixel_size(format, kind)?;
    let get = |p: u32| { let mut v = 0i32; (gl.glGetIntegerv)(p, &mut v); v.max(0) as usize };
    let or = |a: usize, b: usize| if a > 0 { a } else { b };
    let (w, h, d) = (usize::try_from(w).ok()?, usize::try_from(h).ok()?, usize::try_from(d).ok()?);
    if w == 0 || h == 0 || d == 0 {
        return Some(0);
    }
    let row = or(get(0x0CF2), w).checked_mul(px)?.checked_next_multiple_of(get(0x0CF5).max(1))?;
    let mut rows = get(0x0CF3).checked_add(h - 1)?;
    if d > 1 || get(0x806D) > 0 {
        rows = rows.checked_add(get(0x806D).checked_add(d - 1)?.checked_mul(or(get(0x806E), h))?)?;
    }
    rows.checked_mul(row)?.checked_add(get(0x0CF4).checked_add(w)?.checked_mul(px)?)
}
/// Noughts for storage that a page asks for without saying what goes into it, which would otherwise show what the
/// memory held before. How many is the page's to say, so there may be no room for them (`None`).
struct Zeros(*mut u8, std::alloc::Layout);
impl Zeros {
    fn new(n: usize) -> Option<Zeros> {
        let l = std::alloc::Layout::from_size_align(n.max(1), 1).ok()?;
        // SAFETY: the size is not 0.
        let p = unsafe { std::alloc::alloc_zeroed(l) };
        if p.is_null() { None } else { Some(Zeros(p, l)) }
    }
}
impl Drop for Zeros {
    fn drop(&mut self) {
        // SAFETY: from `alloc_zeroed` with this layout, and not null.
        unsafe { std::alloc::dealloc(self.0, self.1) };
    }
}
/// Calls `f` with the pixels of a new picture (`new`) or of a part of one, or returns what is wrong with them.
unsafe fn upload(gl: &GlFns, size: (i32, i32, i32), format: u32, kind: u32, data: Rest<Bytes>, new: bool, f: impl FnOnce(*const c_void)) -> u32 {
    let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new())).0;
    let mut from = 0i32;
    (gl.glGetIntegerv)(0x88EF, &mut from);
    let Some(need) = upload_len(gl, size, format, kind) else { return 0x0500 };
    // The address would count as a place in that buffer.
    if from != 0 || data.len() < need && !(new && data.is_empty()) {
        return 0x0502;
    }
    if data.is_empty() && need > 0 {
        // Without numbers it would show what was in the memory before, however large it is.
        let Some(zeros) = Zeros::new(need) else { return 0x0505 };
        f(zeros.0 as *const c_void);
    } else {
        f(if data.is_empty() { null() } else { data.as_ptr() as *const c_void });
    }
    0
}

thread_local! {
    /// Markers in the stream of commands, by the number of their context and their own.
    static FENCES: std::cell::RefCell<(u32, std::collections::HashMap<(u32, u32), usize>)> = Default::default();
}

fn cstr_clean(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

fn f32s(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect()
}
fn i32s(b: &[u8]) -> Vec<i32> {
    b.chunks_exact(4).map(|c| i32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect()
}
#[inline]
fn n(a: &[f64], i: usize) -> f64 { a.get(i).copied().unwrap_or(0.) }
#[inline]
fn u(a: &[f64], i: usize) -> u32 { n(a, i) as u32 }
#[inline]
fn it(a: &[f64], i: usize) -> i32 { n(a, i) as i32 }
#[inline]
fn fl(a: &[f64], i: usize) -> f32 { n(a, i) as f32 }

/// The context with this number, if it is this document's own. The number is the page's to write, and the
/// contexts of the documents before it on this thread have numbers too.
fn own_ctx(h: &Rc<Host>, id: u32) -> Option<Rc<WebGl>> {
    CONTEXTS.with(|m| m.borrow().get(&id).cloned()).filter(|g| std::ptr::eq(g.owner.as_ptr(), Rc::as_ptr(h)))
}
fn with_ctx<R>(h: &Rc<Host>, id: u32, def: R, f: impl FnOnce(&WebGl, &GlFns, &Backend) -> R) -> R {
    let Some(b) = backend() else { return def };
    let Some(g) = own_ctx(h, id) else { return def };
    if !g.make_current(b) {
        return def;
    }
    f(&g, &b.gl, b)
}

struct OwnBuf(*mut qjs::JSContext, qjs::JSValue);
impl Drop for OwnBuf {
    fn drop(&mut self) {
        // SAFETY: owned reference from `JS_GetTypedArrayBuffer`.
        unsafe { qjs::JS_FreeValue(self.0, self.1) };
    }
}

fn gen1(f: unsafe extern "C" fn(i32, *mut u32)) -> u32 {
    let mut v = 0u32;
    unsafe { f(1, &mut v) };
    v
}

fn comps(ty: u32) -> usize {
    match ty {
        0x8B50 | 0x8B53 | 0x8B57 => 2,
        0x8B51 | 0x8B54 | 0x8B58 => 3,
        0x8B52 | 0x8B55 | 0x8B59 => 4,
        0x8B5A => 4,
        0x8B5B => 9,
        0x8B5C => 16,
        // Those of OpenGL ES 3: vectors of whole numbers without sign, and matrices that are not square.
        0x8DC6 => 2,
        0x8DC7 => 3,
        0x8DC8 => 4,
        0x8B65 | 0x8B67 => 6,
        0x8B66 | 0x8B69 => 8,
        0x8B68 | 0x8B6A => 12,
        _ => 1,
    }
}

/// Clears the renderbuffer that is bound, which has just got new storage: that holds what the memory held before.
unsafe fn blank_renderbuffer(g: &WebGl, b: &Backend) {
    let gl = &b.gl;
    let rb = geti(gl, 0x8CA7) as u32;
    let of = |what: u32| { let mut v = 0i32; (gl.glGetRenderbufferParameteriv)(0x8D41, what, &mut v); v };
    if rb == 0 || of(0x8D42) <= 0 || of(0x8D43) <= 0 {
        return;
    }
    // Where it goes on a framebuffer of its own: depth with stencil, depth, stencil, or else colour.
    let at = match (of(0x8D54) > 0, of(0x8D55) > 0) { (true, true) => 0x821A, (true, false) => 0x8D00, (false, true) => 0x8D20, _ => 0x8CE0 };
    let draw = geti(gl, GL_FRAMEBUFFER_BINDING);
    let fb = gen1(gl.glGenFramebuffers);
    (gl.glBindFramebuffer)(0x8CA9, fb);
    (gl.glFramebufferRenderbuffer)(0x8CA9, at, 0x8D41, rb);
    if (gl.glCheckFramebufferStatus)(0x8CA9) == 0x8CD5 {
        g.clear_after_present(b);
    }
    (gl.glBindFramebuffer)(0x8CA9, draw as u32);
    (gl.glDeleteFramebuffers)(1, &fb);
}

/// How noughts are handed over for a sized kind of texture: the format and the kind of number that go with it.
/// None for the compressed ones and for those that OpenGL ES 3 does not have itself.
fn blank_form(internal: u32) -> Option<(u32, u32)> {
    Some(match internal {
        // One channel: R8, R8_SNORM, R16F, R32F, then whole numbers of 8, 16 and 32 bits without and with sign.
        0x8229 => (0x1903, 0x1401),
        0x8F94 => (0x1903, 0x1400),
        0x822D => (0x1903, 0x140B),
        0x822E => (0x1903, 0x1406),
        0x8232 => (0x8D94, 0x1401),
        0x8231 => (0x8D94, 0x1400),
        0x8234 => (0x8D94, 0x1403),
        0x8233 => (0x8D94, 0x1402),
        0x8236 => (0x8D94, 0x1405),
        0x8235 => (0x8D94, 0x1404),
        // Two, in the same order.
        0x822B => (0x8227, 0x1401),
        0x8F95 => (0x8227, 0x1400),
        0x822F => (0x8227, 0x140B),
        0x8230 => (0x8227, 0x1406),
        0x8238 => (0x8228, 0x1401),
        0x8237 => (0x8228, 0x1400),
        0x823A => (0x8228, 0x1403),
        0x8239 => (0x8228, 0x1402),
        0x823C => (0x8228, 0x1405),
        0x823B => (0x8228, 0x1404),
        // Three: RGB8, SRGB8 and RGB565, RGB8_SNORM, R11F_G11F_B10F, RGB9_E5 and RGB16F, RGB32F, whole numbers.
        0x8051 | 0x8C41 | 0x8D62 => (0x1907, 0x1401),
        0x8F96 => (0x1907, 0x1400),
        0x8C3A | 0x8C3D | 0x881B => (0x1907, 0x140B),
        0x8815 => (0x1907, 0x1406),
        0x8D7D => (0x8D98, 0x1401),
        0x8D8F => (0x8D98, 0x1400),
        0x8D77 => (0x8D98, 0x1403),
        0x8D89 => (0x8D98, 0x1402),
        0x8D71 => (0x8D98, 0x1405),
        0x8D83 => (0x8D98, 0x1404),
        // Four: RGBA8, SRGB8_ALPHA8, RGB5_A1 and RGBA4, RGBA8_SNORM, RGB10_A2, RGBA16F, RGBA32F, whole numbers.
        0x8058 | 0x8C43 | 0x8057 | 0x8056 => (0x1908, 0x1401),
        0x8F97 => (0x1908, 0x1400),
        0x8059 => (0x1908, 0x8368),
        0x881A => (0x1908, 0x140B),
        0x8814 => (0x1908, 0x1406),
        0x8D7C => (0x8D99, 0x1401),
        0x8D8E => (0x8D99, 0x1400),
        0x906F => (0x8D99, 0x8368),
        0x8D76 => (0x8D99, 0x1403),
        0x8D88 => (0x8D99, 0x1402),
        0x8D70 => (0x8D99, 0x1405),
        0x8D82 => (0x8D99, 0x1404),
        // Depth of 16, 24 and 32 bits, and depth with stencil.
        0x81A5 => (0x1902, 0x1403),
        0x81A6 => (0x1902, 0x1405),
        0x8CAC => (0x1902, 0x1406),
        0x88F0 => (0x84F9, 0x84FA),
        0x8CAD => (0x84F9, 0x8DAD),
        // 16 bits from 0 to 1, or from -1 to 1, for one to four channels.
        0x822A => (0x1903, 0x1403),
        0x822C => (0x8227, 0x1403),
        0x8054 => (0x1907, 0x1403),
        0x805B => (0x1908, 0x1403),
        0x8F98 => (0x1903, 0x1402),
        0x8F99 => (0x8227, 0x1402),
        0x8F9A => (0x1907, 0x1402),
        0x8F9B => (0x1908, 0x1402),
        _ => return None,
    })
}
/// The same for the compressed ones: how wide and high a block is, and how many bytes it has.
fn blank_block(internal: u32) -> Option<(i32, i32, usize)> {
    const ASTC: [(i32, i32); 14] = [(4, 4), (5, 4), (5, 5), (6, 5), (6, 6), (8, 5), (8, 6), (8, 8), (10, 5), (10, 6), (10, 8), (10, 10), (12, 10), (12, 12)];
    Some(match internal {
        // S3 without and with transparency, RGTC of one channel and two, BPTC.
        0x83F0 | 0x83F1 | 0x8C4C | 0x8C4D | 0x8DBB | 0x8DBC => (4, 4, 8),
        0x83F2 | 0x83F3 | 0x8C4E | 0x8C4F | 0x8DBD | 0x8DBE | 0x8E8C..=0x8E8F => (4, 4, 16),
        // EAC and ETC2.
        0x9270 | 0x9271 | 0x9274..=0x9277 => (4, 4, 8),
        0x9272 | 0x9273 | 0x9278 | 0x9279 => (4, 4, 16),
        0x93B0..=0x93BD => (ASTC[internal as usize - 0x93B0].0, ASTC[internal as usize - 0x93B0].1, 16),
        0x93D0..=0x93DD => (ASTC[internal as usize - 0x93D0].0, ASTC[internal as usize - 0x93D0].1, 16),
        _ => return None,
    })
}

/// `texStorage2D`, or with a depth `texStorage3D`, and then noughts into all of it: new storage holds what the
/// memory held before. Of a kind that is not known here there is none.
unsafe fn tex_storage(gl: &GlFns, target: u32, levels: i32, internal: u32, w: i32, h: i32, depth: Option<i32>) {
    let of = |what: u32| { let mut v = 0i32; (gl.glGetTexParameteriv)(target, what, &mut v); v };
    // Storage that cannot change any more: if it had that, this fails and what is in it stays.
    let had = of(0x912F);
    let (form, block) = (blank_form(internal), blank_block(internal));
    // OpenGL says that there is no such kind.
    let internal = if form.is_some() || block.is_some() { internal } else { 0 };
    match depth {
        Some(d) => (gl.glTexStorage3D)(target, levels, internal, w, h, d),
        None => (gl.glTexStorage2D)(target, levels, internal, w, h),
    }
    if had != 0 || of(0x912F) == 0 {
        return;
    }
    // How many bytes a level has.
    let bytes = |w: i32, h: i32| {
        let (w, h) = (w.clamp(0, 1 << 20), h.clamp(0, 1 << 20));
        let (w, h, each) = match (form, block) {
            (Some((format, kind)), _) => (w, h, pixel_size(format, kind)?),
            (_, Some((bw, bh, each))) => ((w + bw - 1) / bw, (h + bh - 1) / bh, each),
            _ => return None,
        };
        (w as usize).checked_mul(h as usize)?.checked_mul(each)
    };
    let Some(zeros) = bytes(w, h).and_then(Zeros::new) else { return };
    // The noughts lie plainly: nothing skipped, no gaps, and not in a buffer of the graphics card.
    const HOW: [u32; 6] = [0x0CF2, 0x0CF3, 0x0CF4, 0x0CF5, 0x806D, 0x806E];
    let was = HOW.map(|p| geti(gl, p));
    let from = geti(gl, 0x88EF);
    (gl.glBindBuffer)(0x88EC, 0);
    HOW.iter().for_each(|&p| (gl.glPixelStorei)(p, (p == 0x0CF5) as i32));
    // It got through, so there are as many levels as were asked for.
    for level in 0..levels.clamp(0, 31) {
        let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
        match depth {
            Some(d) => {
                // A block gets thinner with each level; the layers of an array stay as many.
                let ld = if target == 0x806F { (d >> level).max(1) } else { d };
                for z in 0..ld {
                    match (form, bytes(lw, lh)) {
                        (Some((format, kind)), _) => (gl.glTexSubImage3D)(target, level, 0, 0, z, lw, lh, 1, format, kind, zeros.0 as *const c_void),
                        (_, Some(n)) => (gl.glCompressedTexSubImage3D)(target, level, 0, 0, z, lw, lh, 1, internal, n as i32, zeros.0 as *const c_void),
                        _ => {}
                    }
                }
            }
            None => {
                // A cube has six sides.
                let sides = if target == 0x8513 { 6 } else { 1 };
                for side in 0..sides {
                    let to = if sides == 6 { 0x8515 + side } else { target };
                    match (form, bytes(lw, lh)) {
                        (Some((format, kind)), _) => (gl.glTexSubImage2D)(to, level, 0, 0, lw, lh, format, kind, zeros.0 as *const c_void),
                        (_, Some(n)) => (gl.glCompressedTexSubImage2D)(to, level, 0, 0, lw, lh, internal, n as i32, zeros.0 as *const c_void),
                        _ => {}
                    }
                }
            }
        }
    }
    HOW.iter().zip(was).for_each(|(&p, v)| (gl.glPixelStorei)(p, v));
    (gl.glBindBuffer)(0x88EC, from as u32);
}

/// The page's thread ends. Windows would otherwise only take the contexts away when hardly anything works any more there.
pub fn end() {
    let l = CONTEXTS.with(|m| std::mem::take(&mut *m.borrow_mut()));
    drop(l);
}
pub fn drop_node(node: u32) {
    CONTEXTS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|_, g| g.node != node);
    });
}

pub fn install<'js>(cx: &Ctx<'js>, h: &Rc<Host>, o: &Object<'js>) -> rquickjs::Result<()> {
    prims! { o, cx, h;
        wCreate |node: u32, w: i32, k: i32, attrs: Vec<f64>, es3only: bool| {
            let Some(mut g) = create_native(node, w, k, &attrs, es3only) else { return 0 };
            // Nothing else holds it yet, so this always gets in.
            if let Some(g) = Rc::get_mut(&mut g) {
                g.owner = Rc::downgrade(h);
            }
            let id = NEXT_ID.with(|c| { let id = c.get(); c.set(id.wrapping_add(1).max(1)); id });
            let alpha = g.alpha;
            CONTEXTS.with(|m| {
                let mut m = m.borrow_mut();
                // Those of documents that are gone are of no use to anyone.
                m.retain(|_, g| g.owner.strong_count() > 0);
                m.insert(id, g);
            });
            let mut c = Ctx2d::new(w.clamp(1, 8192), k.clamp(1, 8192), !alpha);
            c.dirty = true;
            h.s.borrow_mut().canvases.insert(node, c);
            h.doc.borrow_mut().need_paint = true;
            id
        };
        // How large the picture is that it gets.
        wResize |id: u32, w: i32, k: i32, alpha: bool| {
            let Some(g) = own_ctx(h, id) else { return vec![] };
            with_ctx(h, id, (), |g, _, b| g.room(b, w, k));
            let mut c = Ctx2d::new(w.clamp(1, 8192), k.clamp(1, 8192), !alpha);
            c.dirty = true;
            h.s.borrow_mut().canvases.insert(g.node, c);
            h.doc.borrow_mut().need_paint = true;
            vec![g.w.get(), g.h.get()]
        };
        wSize |id: u32| own_ctx(h, id).map(|g| vec![g.w.get(), g.h.get()]).unwrap_or_default();
        // Snapshot default framebuffer into the compositing canvas; clear it after compositing unless preserved.
        wPresent |id: u32, preserve: bool, premul: bool, tainted: bool| {
            with_ctx(h, id, (), |g, gl, b| {
                unsafe {
                    let (w, k) = (g.w.get(), g.h.get());
                    let into = geti(gl, 0x88ED) as u32;
                    (gl.glBindBuffer)(0x88EB, 0);
                    // Rows with no gaps between them, whatever alignment the page has set: the room is counted for that,
                    // and so is `pack_argb`. Nothing else about reading ever leaves 0, see `pixelStorei`.
                    let pack = geti(gl, 0x0D05);
                    (gl.glPixelStorei)(0x0D05, 1);
                    let mut rgba = vec![0u8; w as usize * k as usize * 4 + 16];
                    g.flat(gl, || (gl.glReadPixels)(0, 0, w, k, GL_RGBA, GL_UNSIGNED_BYTE, rgba.as_mut_ptr() as *mut c_void));
                    (gl.glPixelStorei)(0x0D05, pack);
                    (gl.glBindBuffer)(0x88EB, into);
                    if !preserve {
                        g.wipe(b);
                    }
                    let packed = pack_argb(&rgba, w, k, g.alpha, premul);
                    let node = g.node;
                    if let Some(c) = h.s.borrow_mut().canvases.get_mut(&node) {
                        let (cw, ck) = (c.c.bm.w, c.c.bm.h);
                        if (cw, ck) == (w, k) {
                            c.c.bm.px.copy_from_slice(&packed);
                        } else if cw > 0 {
                            // There was no room for all of it, so it gets as large as the canvas here.
                            for (y, row) in c.c.bm.px.chunks_exact_mut(cw as usize).enumerate() {
                                let from = y * k as usize / ck.max(1) as usize * w as usize;
                                row.iter_mut().enumerate().for_each(|(x, p)| *p = packed[from + x * w as usize / cw as usize]);
                            }
                        }
                        c.tainted |= tainted;
                        c.dirty = true;
                    }
                    h.doc.borrow_mut().need_paint = true;
                }
            });
        };
        wExtensions |id: u32| own_ctx(h, id).map(|g| g.exts.clone()).unwrap_or_default();
        // Lets the driver build shaders on the side, on as many threads as it likes. Tells if it can say when they are done.
        wSide |id: u32| with_ctx(h, id, false, |g, _, b| {
            let on = ["KHR", "ARB"].into_iter().find(|w| g.exts.iter().any(|e| e.strip_prefix("GL_").and_then(|e| e.strip_suffix("_parallel_shader_compile")) == Some(w)));
            let name = if on == Some("KHR") { c"glMaxShaderCompilerThreadsKHR" } else { c"glMaxShaderCompilerThreadsARB" };
            // SAFETY: the driver has the extension that brings this function.
            unsafe {
                let f = (b.egl.get_proc)(name.as_ptr());
                if on.is_some() && !f.is_null() {
                    std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32)>(f)(u32::MAX);
                }
            }
            on.is_some()
        });
        wStr |id: u32, name: u32| with_ctx(h, id, String::new(), |_, gl, _| unsafe {
            let p = (gl.glGetString)(name);
            if p.is_null() { return String::new() };
            CStr::from_ptr(p as *const c_char).to_string_lossy().into_owned()
        });
        wGetError |id: u32| with_ctx(h, id, 0, |_, gl, _| unsafe { (gl.glGetError)() });
        wParam |id: u32, pname: u32| with_ctx(h, id, vec![0.0], |g, gl, _| unsafe {
            // Room for far more than any one setting has: which is asked for is the page's to say in the end.
            let mut iv = [0i32; 256];
            let mut fv = [0f32; 16];
            let mut bv = [0u8; 16];
            match pname {
                0x0C22 | 0x8005 => { (gl.glGetFloatv)(pname, fv.as_mut_ptr()); return fv[..4].iter().map(|&x| x as f64).collect(); }
                0x0B70 | 0x846D | 0x846E => { (gl.glGetFloatv)(pname, fv.as_mut_ptr()); return fv[..2].iter().map(|&x| x as f64).collect(); }
                0x0B73 | 0x0B21 | 0x8038 | 0x2A00 | 0x80AA | 0x8E1B | 0x8E5B | 0x8E5C => { (gl.glGetFloatv)(pname, fv.as_mut_ptr()); return vec![fv[0] as f64]; }
                0x0C23 => { (gl.glGetBooleanv)(pname, bv.as_mut_ptr()); return bv[..4].iter().map(|&x| (x != 0) as u8 as f64).collect(); }
                0x0BE2 | 0x0B44 | 0x0B71 | 0x0BD0 | 0x8037 | 0x809E | 0x80A0 | 0x0C11 | 0x0B90 | 0x80AB | 0x0C44 | 0x864F => {
                    (gl.glGetBooleanv)(pname, bv.as_mut_ptr());
                    return vec![(bv[0] != 0) as u8 as f64];
                }
                0x0BA2 | 0x0C10 => { (gl.glGetIntegerv)(pname, iv.as_mut_ptr()); return iv[..4].iter().map(|&x| x as f64).collect(); }
                0x0D3A => { (gl.glGetIntegerv)(pname, iv.as_mut_ptr()); return iv[..2].iter().map(|&x| x as f64).collect(); }
                // Where what is drawn goes and what is read: the canvas is `BACK` for a page.
                0x8825 if g.on_canvas(gl, 0x8CA9) => return vec![if geti(gl, pname) == 0 { 0. } else { 0x0405 as f64 }],
                0x0C02 if g.on_canvas(gl, 0x8CA8) => return vec![if geti(gl, pname) == 0 { 0. } else { 0x0405 as f64 }],
                // How it can be read as well.
                0x8B9A | 0x8B9B => return vec![g.read(gl, || geti(gl, pname)) as f64],
                // Lists as long as the driver says: kinds of compressed textures, of program and of shader binaries.
                0x86A3 | 0x87FF | 0x8DF8 => {
                    let mut n = 0i32;
                    (gl.glGetIntegerv)(match pname { 0x86A3 => 0x86A2, 0x87FF => 0x87FE, _ => 0x8DF9 }, &mut n);
                    if n > 4096 { return vec![]; }
                    let n = n.clamp(0, 4096) as usize;
                    let mut v = vec![0i32; n.max(1)];
                    if n > 0 { (gl.glGetIntegerv)(pname, v.as_mut_ptr()); }
                    return v[..n].iter().map(|&x| x as f64).collect();
                }
                _ => { (gl.glGetIntegerv)(pname, iv.as_mut_ptr()); return vec![iv[0] as f64]; }
            }
        });
        wGen |id: u32, kind: u32| with_ctx(h, id, 0, |_, gl, _| unsafe {
            match kind {
                0 => gen1(gl.glGenBuffers),
                1 => gen1(gl.glGenFramebuffers),
                2 => gen1(gl.glGenRenderbuffers),
                3 => gen1(gl.glGenTextures),
                5 => gen1(gl.glGenSamplers),
                6 => gen1(gl.glGenQueries),
                7 => gen1(gl.glGenTransformFeedbacks),
                _ => gen1(gl.glGenVertexArrays),
            }
        });
        wCreateShader |id: u32, kind: u32| with_ctx(h, id, 0, |_, gl, _| unsafe { (gl.glCreateShader)(kind) });
        wShaderSource |id: u32, sh: u32, src: T| with_ctx(h, id, (), |_, gl, _| unsafe {
            let s = cstr_clean(src.0);
            let p = [s.as_ptr() as *const c_char];
            (gl.glShaderSource)(sh, 1, p.as_ptr(), null());
        });
        wCompileShader |id: u32, sh: u32| with_ctx(h, id, (), |_, gl, _| unsafe { (gl.glCompileShader)(sh) });
        wDeleteShader |id: u32, sh: u32| with_ctx(h, id, (), |_, gl, _| unsafe { (gl.glDeleteShader)(sh) });
        wShaderInfoLog |id: u32, sh: u32| with_ctx(h, id, String::new(), |_, gl, _| unsafe {
            let mut n = 0i32;
            (gl.glGetShaderiv)(sh, 0x8B84, &mut n);
            if n <= 0 { return String::new() };
            let mut buf = vec![0u8; n as usize + 1];
            let mut written = 0i32;
            (gl.glGetShaderInfoLog)(sh, n, &mut written, buf.as_mut_ptr());
            String::from_utf8_lossy(&buf[..(written.max(0) as usize).min(buf.len())]).into_owned()
        });
        wCreateProgram |id: u32| with_ctx(h, id, 0, |_, gl, _| unsafe { (gl.glCreateProgram)() });
        wLinkProgram |id: u32, p: u32| with_ctx(h, id, (), |_, gl, _| unsafe { (gl.glLinkProgram)(p) });
        wUseProgram |id: u32, p: u32| with_ctx(h, id, (), |_, gl, _| unsafe { (gl.glUseProgram)(p) });
        wDeleteProgram |id: u32, p: u32| with_ctx(h, id, (), |_, gl, _| unsafe { (gl.glDeleteProgram)(p) });
        wProgramInfoLog |id: u32, p: u32| with_ctx(h, id, String::new(), |_, gl, _| unsafe {
            let mut n = 0i32;
            (gl.glGetProgramiv)(p, 0x8B84, &mut n);
            if n <= 0 { return String::new() };
            let mut buf = vec![0u8; n as usize + 1];
            let mut written = 0i32;
            (gl.glGetProgramInfoLog)(p, n, &mut written, buf.as_mut_ptr());
            String::from_utf8_lossy(&buf[..(written.max(0) as usize).min(buf.len())]).into_owned()
        });
        wAttachShader |id: u32, p: u32, sh: u32, attach: bool| with_ctx(h, id, (), |_, gl, _| unsafe {
            if attach { (gl.glAttachShader)(p, sh) } else { (gl.glDetachShader)(p, sh) }
        });
        wValidateProgram |id: u32, p: u32| with_ctx(h, id, (), |_, gl, _| unsafe { (gl.glValidateProgram)(p) });
        wUniformLoc |id: u32, p: u32, name: T| with_ctx(h, id, -1, |_, gl, _| unsafe {
            let s = cstr_clean(name.0);
            (gl.glGetUniformLocation)(p, s.as_ptr())
        });
        wAttribLoc |id: u32, p: u32, name: T| with_ctx(h, id, -1, |_, gl, _| unsafe {
            let s = cstr_clean(name.0);
            (gl.glGetAttribLocation)(p, s.as_ptr())
        });
        wBindAttribLoc |id: u32, p: u32, index: u32, name: T| with_ctx(h, id, (), |_, gl, _| unsafe {
            let s = cstr_clean(name.0);
            (gl.glBindAttribLocation)(p, index, s.as_ptr());
        });
        // Returns [name, size, type] for an active attribute (attr=true) or uniform.
        wActiveInfo |c: Ctx<'js>, id: u32, p: u32, attr: bool, index: u32| (|| -> rquickjs::Result<Vec<Value<'js>>> {
            with_ctx(h, id, Ok(vec![]), |_, gl, _| {
                unsafe {
                    let mut maxn = 0i32;
                    (gl.glGetProgramiv)(p, if attr { 0x8B8A } else { 0x8B87 }, &mut maxn);
                    let cap = maxn.clamp(16, 65536) as usize;
                    let mut name = vec![0u8; cap + 1];
                    let mut len = 0i32;
                    let mut size = 0i32;
                    let mut ty = 0u32;
                    if attr {
                        (gl.glGetActiveAttrib)(p, index, cap as i32, &mut len, &mut size, &mut ty, name.as_mut_ptr());
                    } else {
                        (gl.glGetActiveUniform)(p, index, cap as i32, &mut len, &mut size, &mut ty, name.as_mut_ptr());
                    }
                    if len < 0 {
                        return Ok(vec![]);
                    }
                    let s = String::from_utf8_lossy(&name[..(len as usize).min(cap)]).into_owned();
                    Ok(vec![s.into_js(&c)?, size.into_js(&c)?, ty.into_js(&c)?])
                }
            })
        })();
        wShaderPrecision |id: u32, st: u32, pt: u32| with_ctx(h, id, vec![0, 0, 0], |_, gl, _| unsafe {
            let mut r = [0i32; 2];
            let mut p = 0i32;
            (gl.glGetShaderPrecisionFormat)(st, pt, r.as_mut_ptr(), &mut p);
            vec![r[0], r[1], p]
        });
        wTexImage3D |id: u32, target: u32, level: i32, internal: i32, w: i32, k: i32, depth: i32, border: i32, format: u32, kind: u32, data: Rest<Bytes>| with_ctx(h, id, 0u32, |_, gl, _| unsafe {
            upload(gl, (w, k, depth), format, kind, data, true, |p| (gl.glTexImage3D)(target, level, internal, w, k, depth, border, format, kind, p))
        });
        wTexSubImage3D |id: u32, target: u32, level: i32, x: i32, y: i32, z: i32, w: i32, k: i32, d: i32, format: u32, kind: u32, data: Rest<Bytes>| with_ctx(h, id, 0u32, |_, gl, _| unsafe {
            upload(gl, (w, k, d), format, kind, data, false, |p| (gl.glTexSubImage3D)(target, level, x, y, z, w, k, d, format, kind, p))
        });
        wDrawBuffers |id: u32, bufs: Vec<u32>| with_ctx(h, id, (), |g, gl, _| unsafe {
            if g.on_canvas(gl, 0x8CA9) && matches!(bufs[..], [0 | 0x0405]) {
                return (gl.glDrawBuffers)(1, &if bufs[0] == 0 { 0 } else { 0x8CE0 });
            }
            if bufs.is_empty() { (gl.glDrawBuffers)(0, null()) } else { (gl.glDrawBuffers)(bufs.len() as i32, bufs.as_ptr()); }
        });
        // A picture as the numbers that a texture takes, or nothing if that is too much. `how`: its size, the part that is
        // wanted (x, y, width, height), the format and the type of the numbers, whether it is turned upside down, and whether
        // colours are multiplied with their alpha.
        wTexels |data: Bytes, how: Vec<f64>| Nul(<[f64; 10]>::try_from(how).ok().and_then(|a| texels(&data.0, a.map(|v| v as i64))).map(Buf));
        // The highest of the numbers in a list of indices, which have `size` bytes each.
        wMost |data: Rest<Bytes>, size: u32| {
            let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new())).0;
            match size {
                1 => data.iter().copied().max().unwrap_or(0) as f64,
                2 => data.chunks_exact(2).map(|c| u16::from_ne_bytes([c[0], c[1]])).max().unwrap_or(0) as f64,
                _ => data.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).max().unwrap_or(0) as f64,
            }
        };
        wGetBufferSubData |c: Ctx<'js>, id: u32, target: u32, offset: i32, size: i32, out: Value<'js>| (|| -> rquickjs::Result<bool> {
            if offset < 0 || size < 0 { return Ok(false); }
            let cr = c.as_raw().as_ptr();
            unsafe {
                let (mut off, mut len, mut bpe): (qjs::size_t, qjs::size_t, qjs::size_t) = (0, 0, 0);
                let bval = qjs::JS_GetTypedArrayBuffer(cr, out.as_raw(), &mut off, &mut len, &mut bpe);
                if qjs::JS_IsException(bval) { return Err(rquickjs::Error::Exception); }
                let _own = OwnBuf(cr, bval);
                let mut blen: qjs::size_t = 0;
                let base = qjs::JS_GetArrayBuffer(cr, &mut blen, bval);
                if base.is_null() { return Ok(false); }
                let avail = (len as usize).min((blen as usize).saturating_sub(off as usize));
                let n = (size as usize).min(avail).min(1 << 28);
                let mut tmp = vec![0u8; n.max(1)];
                with_ctx(h, id, (), |_, gl, _| unsafe {
                    if n > 0 {
                        let mp = (gl.glMapBufferRange)(target, offset as isize, n as isize, 1); // GL_MAP_READ_BIT
                        if !mp.is_null() {
                            std::ptr::copy_nonoverlapping(mp as *const u8, tmp.as_mut_ptr(), n);
                            (gl.glUnmapBuffer)(target);
                        }
                    }
                });
                if n > 0 { std::ptr::copy_nonoverlapping(tmp.as_ptr(), (base as *mut u8).add(off as usize), n); }
                Ok(true)
            }
        })();
        wUniformUB |id: u32, kind: T, loc: i32, b: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            let b = b.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            let v: Vec<u32> = b.0.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect();
            match kind.0 {
                "1uiv" => (gl.glUniform1uiv)(loc, v.len() as i32, v.as_ptr()),
                "2uiv" => (gl.glUniform2uiv)(loc, (v.len() / 2) as i32, v.as_ptr()),
                "3uiv" => (gl.glUniform3uiv)(loc, (v.len() / 3) as i32, v.as_ptr()),
                "4uiv" => (gl.glUniform4uiv)(loc, (v.len() / 4) as i32, v.as_ptr()),
                "m2x3" => { let f = f32s(&b.0); (gl.glUniformMatrix2x3fv)(loc, (f.len() / 6) as i32, 0, f.as_ptr()); }
                "m2x4" => { let f = f32s(&b.0); (gl.glUniformMatrix2x4fv)(loc, (f.len() / 8) as i32, 0, f.as_ptr()); }
                "m3x2" => { let f = f32s(&b.0); (gl.glUniformMatrix3x2fv)(loc, (f.len() / 6) as i32, 0, f.as_ptr()); }
                "m3x4" => { let f = f32s(&b.0); (gl.glUniformMatrix3x4fv)(loc, (f.len() / 12) as i32, 0, f.as_ptr()); }
                "m4x2" => { let f = f32s(&b.0); (gl.glUniformMatrix4x2fv)(loc, (f.len() / 8) as i32, 0, f.as_ptr()); }
                "m4x3" => { let f = f32s(&b.0); (gl.glUniformMatrix4x3fv)(loc, (f.len() / 12) as i32, 0, f.as_ptr()); }
                _ => {}
            }
        });
        wUniformB |id: u32, kind: T, loc: i32, b: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            let b = b.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            match kind.0 {
                "1fv" => { let v = f32s(&b.0); (gl.glUniform1fv)(loc, (v.len() / 1) as i32, v.as_ptr()); }
                "2fv" => { let v = f32s(&b.0); (gl.glUniform2fv)(loc, (v.len() / 2) as i32, v.as_ptr()); }
                "3fv" => { let v = f32s(&b.0); (gl.glUniform3fv)(loc, (v.len() / 3) as i32, v.as_ptr()); }
                "4fv" => { let v = f32s(&b.0); (gl.glUniform4fv)(loc, (v.len() / 4) as i32, v.as_ptr()); }
                "m2" => { let v = f32s(&b.0); (gl.glUniformMatrix2fv)(loc, (v.len() / 4) as i32, 0, v.as_ptr()); }
                "m3" => { let v = f32s(&b.0); (gl.glUniformMatrix3fv)(loc, (v.len() / 9) as i32, 0, v.as_ptr()); }
                "m4" => { let v = f32s(&b.0); (gl.glUniformMatrix4fv)(loc, (v.len() / 16) as i32, 0, v.as_ptr()); }
                "1iv" => { let v = i32s(&b.0); (gl.glUniform1iv)(loc, (v.len() / 1) as i32, v.as_ptr()); }
                "2iv" => { let v = i32s(&b.0); (gl.glUniform2iv)(loc, (v.len() / 2) as i32, v.as_ptr()); }
                "3iv" => { let v = i32s(&b.0); (gl.glUniform3iv)(loc, (v.len() / 3) as i32, v.as_ptr()); }
                "4iv" => { let v = i32s(&b.0); (gl.glUniform4iv)(loc, (v.len() / 4) as i32, v.as_ptr()); }
                _ => {}
            }
        });
        wGetUniform |id: u32, p: u32, loc: i32, ty: u32, count: i32| with_ctx(h, id, vec![], |_, gl, _| unsafe {
            let is_int = matches!(ty, 0x1404 | 0x1405 | 0x8B53..=0x8B59 | 0x8B5E..=0x8B60 | 0x8B62 | 0x8DC1 | 0x8DC4..=0x8DC8 | 0x8DCA..=0x8DCF | 0x8DD2..=0x8DD7);
            let total = (comps(ty) * count.max(1) as usize).min(65536);
            // The driver writes all of what is at that place, whatever kind and count the page gives for it:
            // at most a matrix of 16. So there is always room for that, and what was asked for is cut out of it.
            if is_int {
                let mut v = vec![0i32; total.max(16)];
                (gl.glGetUniformiv)(p, loc, v.as_mut_ptr());
                v.truncate(total);
                v.into_iter().map(|x| x as f64).collect()
            } else {
                let mut v = vec![0f32; total.max(16)];
                (gl.glGetUniformfv)(p, loc, v.as_mut_ptr());
                v.truncate(total);
                v.into_iter().map(|x| x as f64).collect()
            }
        });
        wBufferData |id: u32, target: u32, usage: u32, data: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            let p = if data.0.is_empty() { null() } else { data.0.as_ptr() as *const c_void };
            (gl.glBufferData)(target, data.0.len() as isize, p, usage);
        });
        wBufferAlloc |id: u32, target: u32, size: i32, usage: u32| with_ctx(h, id, 0u32, |_, gl, _| unsafe {
            // Not what the memory held before, however large it is. Without room for the noughts there is no buffer.
            let Some(zeros) = Zeros::new(size.max(0) as usize) else { return 0x0505 };
            (gl.glBufferData)(target, size.max(0) as isize, zeros.0 as *const c_void, usage);
            0
        });
        wBufferSubData |id: u32, target: u32, offset: i32, data: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            let p = if data.0.is_empty() { null() } else { data.0.as_ptr() as *const c_void };
            (gl.glBufferSubData)(target, offset.max(0) as isize, data.0.len() as isize, p);
        });
        wTexParam |id: u32, target: u32, pname: u32, val: f64, is_f: bool| with_ctx(h, id, (), |_, gl, _| unsafe {
            if is_f { (gl.glTexParameterf)(target, pname, val as f32) } else { (gl.glTexParameteri)(target, pname, val as i32) }
        });
        wTexImage2D |id: u32, target: u32, level: i32, internal: i32, w: i32, k: i32, border: i32, format: u32, kind: u32, data: Rest<Bytes>| with_ctx(h, id, 0u32, |_, gl, _| unsafe {
            upload(gl, (w, k, 1), format, kind, data, true, |p| (gl.glTexImage2D)(target, level, internal, w, k, border, format, kind, p))
        });
        wTexSubImage2D |id: u32, target: u32, level: i32, x: i32, y: i32, w: i32, k: i32, format: u32, kind: u32, data: Rest<Bytes>| with_ctx(h, id, 0u32, |_, gl, _| unsafe {
            upload(gl, (w, k, 1), format, kind, data, false, |p| (gl.glTexSubImage2D)(target, level, x, y, w, k, format, kind, p))
        });
        wCompressedTexImage2D |id: u32, target: u32, level: i32, internal: u32, w: i32, k: i32, border: i32, data: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            let p = if data.0.is_empty() { null() } else { data.0.as_ptr() as *const c_void };
            (gl.glCompressedTexImage2D)(target, level, internal, w, k, border, data.0.len() as i32, p);
        });
        wCompressedTexSubImage2D |id: u32, target: u32, level: i32, x: i32, y: i32, w: i32, k: i32, format: u32, data: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            let p = if data.0.is_empty() { null() } else { data.0.as_ptr() as *const c_void };
            (gl.glCompressedTexSubImage2D)(target, level, x, y, w, k, format, data.0.len() as i32, p);
        });
        wReadPixels |c: Ctx<'js>, id: u32, x: i32, y: i32, w: i32, k: i32, format: u32, kind: u32, out: Value<'js>| (|| -> rquickjs::Result<u32> {
            let Some(px) = pixel_size(format, kind).filter(|_| w >= 0 && k >= 0) else { return Ok(0x0500) };
            let cr = c.as_raw().as_ptr();
            unsafe {
                let (mut off, mut len, mut bpe): (qjs::size_t, qjs::size_t, qjs::size_t) = (0, 0, 0);
                let bval = qjs::JS_GetTypedArrayBuffer(cr, out.as_raw(), &mut off, &mut len, &mut bpe);
                if qjs::JS_IsException(bval) {
                    return Err(rquickjs::Error::Exception);
                }
                let _own = OwnBuf(cr, bval);
                let mut blen: qjs::size_t = 0;
                let base = qjs::JS_GetArrayBuffer(cr, &mut blen, bval);
                if base.is_null() {
                    return Ok(0x0502);
                }
                let avail = (len as usize).min((blen as usize).saturating_sub(off as usize));
                let mut pack = 4i32;
                with_ctx(h, id, (), |_, gl, _| (gl.glGetIntegerv)(0x0D05, &mut pack));
                let (w1, h1) = (w as usize, k as usize);
                let (Some(row), Some(all)) = (w1.checked_mul(px), w1.checked_mul(px).and_then(|r| r.checked_next_multiple_of(pack.clamp(1, 8) as usize)).and_then(|r| r.checked_mul(h1))) else { return Ok(0x0502) };
                if w1 == 0 || h1 == 0 {
                    return Ok(0);
                }
                let stride = all / h1;
                if avail < stride * (h1 - 1) + row {
                    return Ok(0x0502);
                }
                // Into memory of our own: what the driver writes is not for it to say. What the page has there stays where
                // there is no picture.
                let mut tmp = vec![0u8; all + 16];
                let page = (base as *mut u8).add(off as usize);
                std::ptr::copy_nonoverlapping(page, tmp.as_mut_ptr(), stride * (h1 - 1) + row);
                let mut inside = (0, w, 0, k);
                let err = with_ctx(h, id, 0u32, |g, gl, b| {
                    if let Some((sw, sh)) = g.source(b) {
                        let cut = |at: i32, len: i32, all: i32| ((-(at as i64)).clamp(0, len as i64) as i32, (all as i64 - at as i64).clamp(0, len as i64) as i32);
                        let ((x0, x1), (y0, y1)) = (cut(x, w, sw), cut(y, k, sh));
                        inside = (x0, x1.max(x0), y0, y1.max(y0));
                    }
                    g.read(gl, || (gl.glReadPixels)(x, y, w, k, format, kind, tmp.as_mut_ptr() as *mut c_void));
                    0
                });
                let (from, len) = (inside.0 as usize * px, (inside.1 - inside.0) as usize * px);
                for j in inside.2 as usize..inside.3 as usize {
                    std::ptr::copy_nonoverlapping(tmp.as_ptr().add(j * stride + from), page.add(j * stride + from), len);
                }
                Ok(err)
            }
        })();
        // The same into a buffer of the graphics card, which knows how large that is.
        wReadPixelsTo |id: u32, x: i32, y: i32, w: i32, k: i32, format: u32, kind: u32, at: f64| with_ctx(h, id, (), |g, gl, _| unsafe {
            let mut to = 0i32;
            (gl.glGetIntegerv)(0x88ED, &mut to);
            if to != 0 && at >= 0. {
                g.read(gl, || (gl.glReadPixels)(x, y, w, k, format, kind, at as usize as *mut c_void));
            }
        });
        // A marker for how far the graphics card has come. Pages get a number for it and never the address itself.
        wFence |id: u32| with_ctx(h, id, 0u32, |_, gl, _| unsafe {
            let p = (gl.glFenceSync)(0x9117, 0) as usize;
            if p == 0 { return 0; }
            FENCES.with(|f| { let mut f = f.borrow_mut(); f.0 += 1; let k = f.0; f.1.insert((id, k), p); k })
        });
        wFenceWait |id: u32, k: u32, flags: u32, ns: f64| {
            let p = FENCES.with(|f| f.borrow().1.get(&(id, k)).copied());
            with_ctx(h, id, 0x911Du32, |_, gl, _| p.map_or(0x911D, |p| unsafe { (gl.glClientWaitSync)(p as *mut c_void, flags & 1, ns.clamp(0., 1e9) as u64) }))
        };
        wFenceEnd |id: u32, k: u32| {
            let p = FENCES.with(|f| f.borrow_mut().1.remove(&(id, k)));
            with_ctx(h, id, (), |_, gl, _| if let Some(p) = p { unsafe { (gl.glDeleteSync)(p as *mut c_void) } })
        };
        // What goes by name in a program.
        wNamed |id: u32, op: T, p: u32, names: Vec<String>, x: u32| with_ctx(h, id, vec![], |_, gl, _| unsafe {
            let l: Vec<CString> = names.iter().map(|s| cstr_clean(s)).collect();
            let ptrs: Vec<*const c_char> = l.iter().map(|s| s.as_ptr()).collect();
            match op.0 {
                "block" if !l.is_empty() => vec![(gl.glGetUniformBlockIndex)(p, ptrs[0]) as f64],
                "output" if !l.is_empty() => vec![(gl.glGetFragDataLocation)(p, ptrs[0]) as f64],
                "indices" => { let mut v = vec![u32::MAX; l.len()]; (gl.glGetUniformIndices)(p, l.len() as i32, ptrs.as_ptr(), v.as_mut_ptr()); v.into_iter().map(f64::from).collect() }
                "varyings" => { (gl.glTransformFeedbackVaryings)(p, l.len() as i32, ptrs.as_ptr(), x); vec![] }
                _ => vec![],
            }
        });
        wNameOf |id: u32, op: T, p: u32, index: u32| with_ctx(h, id, vec![], |_, gl, _| unsafe {
            let (mut name, mut len, mut size, mut ty) = (vec![0u8; 1024], 0i32, 0i32, 0u32);
            if op.0 == "block" { (gl.glGetActiveUniformBlockName)(p, index, 1024, &mut len, name.as_mut_ptr()); } else { (gl.glGetTransformFeedbackVarying)(p, index, 1024, &mut len, &mut size, &mut ty, name.as_mut_ptr()); }
            if len <= 0 { return vec![]; }
            name.truncate(len.min(1024) as usize);
            vec![String::from_utf8_lossy(&name).into_owned(), size.to_string(), ty.to_string()]
        });
        wCompressedTex3D |id: u32, a: Vec<f64>, data: Rest<Bytes>| with_ctx(h, id, (), |_, gl, _| unsafe {
            // The bytes and how many they are, not the list that they come in.
            let data = data.0.into_iter().next().unwrap_or(Bytes(Vec::new()));
            let p = if data.0.is_empty() { null() } else { data.0.as_ptr() as *const c_void };
            if a.len() == 7 { (gl.glCompressedTexImage3D)(u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3), it(&a, 4), it(&a, 5), it(&a, 6), data.0.len() as i32, p) }
            else { (gl.glCompressedTexSubImage3D)(u(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3), it(&a, 4), it(&a, 5), it(&a, 6), it(&a, 7), u(&a, 8), data.0.len() as i32, p) }
        });
        // Generic numeric GL state, draw, bind, delete and scalar query dispatcher. Which of them is called, and with
        // what numbers, is the page's to say in the end, so each has to be safe whatever they are.
        wCall |id: u32, op: T, a: Vec<f64>| with_ctx(h, id, vec![], |g, gl, b| {
            unsafe {
                match op.0 {
                    "enable" => (gl.glEnable)(u(&a, 0)),
                    "disable" => (gl.glDisable)(u(&a, 0)),
                    "blendColor" => (gl.glBlendColor)(fl(&a, 0), fl(&a, 1), fl(&a, 2), fl(&a, 3)),
                    "blendEquation" => (gl.glBlendEquation)(u(&a, 0)),
                    "blendEquationSeparate" => (gl.glBlendEquationSeparate)(u(&a, 0), u(&a, 1)),
                    "blendFunc" => (gl.glBlendFunc)(u(&a, 0), u(&a, 1)),
                    "blendFuncSeparate" => (gl.glBlendFuncSeparate)(u(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3)),
                    "cullFace" => (gl.glCullFace)(u(&a, 0)),
                    "depthFunc" => (gl.glDepthFunc)(u(&a, 0)),
                    "depthMask" => (gl.glDepthMask)(u(&a, 0) as u8),
                    "depthRange" => (gl.glDepthRangef)(fl(&a, 0), fl(&a, 1)),
                    "frontFace" => (gl.glFrontFace)(u(&a, 0)),
                    "lineWidth" => (gl.glLineWidth)(fl(&a, 0)),
                    "polygonOffset" => (gl.glPolygonOffset)(fl(&a, 0), fl(&a, 1)),
                    // Not every driver has these two, and then no page is told that they are there.
                    "polygonOffsetClamp" => {
                        let f = (b.egl.get_proc)(c"glPolygonOffsetClampEXT".as_ptr());
                        if !f.is_null() && g.exts.iter().any(|e| e == "GL_EXT_polygon_offset_clamp") {
                            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(f32, f32, f32)>(f)(fl(&a, 0), fl(&a, 1), fl(&a, 2));
                        }
                    }
                    "clipControl" => {
                        let f = (b.egl.get_proc)(c"glClipControlEXT".as_ptr());
                        if !f.is_null() && g.exts.iter().any(|e| e == "GL_EXT_clip_control") {
                            std::mem::transmute::<*mut c_void, unsafe extern "C" fn(u32, u32)>(f)(u(&a, 0), u(&a, 1));
                        }
                    }
                    "sampleCoverage" => (gl.glSampleCoverage)(fl(&a, 0), u(&a, 1) as u8),
                    "stencilFunc" => (gl.glStencilFunc)(u(&a, 0), it(&a, 1), u(&a, 2)),
                    "stencilFuncSeparate" => (gl.glStencilFuncSeparate)(u(&a, 0), u(&a, 1), it(&a, 2), u(&a, 3)),
                    "stencilMask" => (gl.glStencilMask)(u(&a, 0)),
                    "stencilMaskSeparate" => (gl.glStencilMaskSeparate)(u(&a, 0), u(&a, 1)),
                    "stencilOp" => (gl.glStencilOp)(u(&a, 0), u(&a, 1), u(&a, 2)),
                    "stencilOpSeparate" => (gl.glStencilOpSeparate)(u(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3)),
                    "viewport" => (gl.glViewport)(it(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3)),
                    "scissor" => (gl.glScissor)(it(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3)),
                    "colorMask" => (gl.glColorMask)(u(&a, 0) as u8, u(&a, 1) as u8, u(&a, 2) as u8, u(&a, 3) as u8),
                    "clear" => (gl.glClear)(u(&a, 0)),
                    "clearColor" => (gl.glClearColor)(fl(&a, 0), fl(&a, 1), fl(&a, 2), fl(&a, 3)),
                    "clearDepth" => (gl.glClearDepthf)(fl(&a, 0)),
                    "clearStencil" => (gl.glClearStencil)(it(&a, 0)),
                    // How what is handed over is laid out, and the alignment of what is read. Not the rest about
                    // reading (rows longer than asked, skipped ones): `wPresent` and `wReadPixels` count on its being 0.
                    "pixelStorei" => if matches!(u(&a, 0), 0x0CF2..=0x0CF5 | 0x0D05 | 0x806D | 0x806E) { (gl.glPixelStorei)(u(&a, 0), it(&a, 1)) },
                    "activeTexture" => (gl.glActiveTexture)(u(&a, 0)),
                    "hint" => (gl.glHint)(u(&a, 0), u(&a, 1)),
                    "finish" => (gl.glFinish)(),
                    "flush" => (gl.glFlush)(),
                    "bindBuffer" => (gl.glBindBuffer)(u(&a, 0), u(&a, 1)),
                    "bindFramebuffer" => (gl.glBindFramebuffer)(u(&a, 0), if u(&a, 1) == 0 { g.screen.fb } else { u(&a, 1) }),
                    "bindRenderbuffer" => (gl.glBindRenderbuffer)(u(&a, 0), u(&a, 1)),
                    "bindTexture" => (gl.glBindTexture)(u(&a, 0), u(&a, 1)),
                    // Attributes that had it are left without a buffer, so every vertex array is looked over again.
                    "deleteBuffer" => { let v = [u(&a, 0)]; (gl.glDeleteBuffers)(1, v.as_ptr()); g.fit.borrow_mut().clear(); },
                    "deleteFramebuffer" => {
                        let v = [u(&a, 0)];
                        (gl.glDeleteFramebuffers)(1, v.as_ptr());
                        // One that was bound leaves number 0 there.
                        for (what, target) in [(GL_FRAMEBUFFER_BINDING, 0x8CA9), (0x8CAA, 0x8CA8)] {
                            if geti(gl, what) == 0 { (gl.glBindFramebuffer)(target, g.screen.fb) }
                        }
                    }
                    "deleteRenderbuffer" => { let v = [u(&a, 0)]; (gl.glDeleteRenderbuffers)(1, v.as_ptr()); },
                    "deleteTexture" => { let v = [u(&a, 0)]; (gl.glDeleteTextures)(1, v.as_ptr()); g.layered.borrow_mut().remove(&v[0]); },
                    "deleteVertexArrayOES" => { let v = [u(&a, 0)]; (gl.glDeleteVertexArrays)(1, v.as_ptr()); g.fit.borrow_mut().remove(&v[0]); },
                    "bindVertexArrayOES" => (gl.glBindVertexArray)(u(&a, 0)),
                    // Only those that `drawable` looks at.
                    "enableVertexAttribArray" => if u(&a, 0) < g.attribs {
                        (gl.glEnableVertexAttribArray)(u(&a, 0));
                        // Switched on before it has a buffer, as pages do: the vertex array is looked over again before a draw.
                        let mut buffer = 0i32;
                        (gl.glGetVertexAttribiv)(u(&a, 0), 0x889F, &mut buffer);
                        if buffer == 0 { g.fit.borrow_mut().remove(&(geti(gl, 0x85B5) as u32)); }
                    }
                    "disableVertexAttribArray" => (gl.glDisableVertexAttribArray)(u(&a, 0)),
                    "vertexAttrib1f" => (gl.glVertexAttrib1f)(u(&a, 0), fl(&a, 1)),
                    "vertexAttrib2f" => (gl.glVertexAttrib2f)(u(&a, 0), fl(&a, 1), fl(&a, 2)),
                    "vertexAttrib3f" => (gl.glVertexAttrib3f)(u(&a, 0), fl(&a, 1), fl(&a, 2), fl(&a, 3)),
                    "vertexAttrib4f" => (gl.glVertexAttrib4f)(u(&a, 0), fl(&a, 1), fl(&a, 2), fl(&a, 3), fl(&a, 4)),
                    "vertexAttribPointer" => if g.pointable(gl, u(&a, 5)) { (gl.glVertexAttribPointer)(u(&a, 0), it(&a, 1), u(&a, 2), u(&a, 3) as u8, it(&a, 4), u(&a, 5) as usize as *const c_void) },
                    // A draw that may not be made answers with the error that pages get for it (INVALID_OPERATION).
                    "drawArrays" => if g.drawable(gl, false) { (gl.glDrawArrays)(u(&a, 0), it(&a, 1), it(&a, 2)) } else { return vec![1282.] },
                    "drawElements" => if g.drawable(gl, true) { (gl.glDrawElements)(u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3).max(0) as usize as *const c_void) } else { return vec![1282.] },
                    "drawArraysInstanced" => if g.drawable(gl, false) { (gl.glDrawArraysInstanced)(u(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3)) } else { return vec![1282.] },
                    "drawElementsInstanced" => if g.drawable(gl, true) { (gl.glDrawElementsInstanced)(u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3).max(0) as usize as *const c_void, it(&a, 4)) } else { return vec![1282.] },
                    "vertexAttribDivisor" => (gl.glVertexAttribDivisor)(u(&a, 0), u(&a, 1)),
                    "framebufferRenderbuffer" => g.on_surface(gl, u(&a, 0), || (gl.glFramebufferRenderbuffer)(u(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3))),
                    "framebufferTexture2D" => g.on_surface(gl, u(&a, 0), || (gl.glFramebufferTexture2D)(u(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3), it(&a, 4))),
                    "renderbufferStorage" => { (gl.glRenderbufferStorage)(u(&a, 0), u(&a, 1), it(&a, 2), it(&a, 3)); if u(&a, 0) == 0x8D41 { blank_renderbuffer(g, b) } }
                    "texParameteri" => (gl.glTexParameteri)(u(&a, 0), u(&a, 1), it(&a, 2)),
                    "texParameterf" => (gl.glTexParameterf)(u(&a, 0), u(&a, 1), fl(&a, 2)),
                    "generateMipmap" => (gl.glGenerateMipmap)(u(&a, 0)),
                    "copyTexImage2D" => g.copy(b, (it(&a, 3), it(&a, 4), it(&a, 5), it(&a, 6)), true, |_, (x, y, w, h)| (gl.glCopyTexImage2D)(u(&a, 0), it(&a, 1), u(&a, 2), x, y, w, h, it(&a, 7))),
                    "copyTexSubImage2D" => g.copy(b, (it(&a, 4), it(&a, 5), it(&a, 6), it(&a, 7)), false, |(dx, dy), (x, y, w, h)| (gl.glCopyTexSubImage2D)(u(&a, 0), it(&a, 1), it(&a, 2).saturating_add(dx), it(&a, 3).saturating_add(dy), x, y, w, h)),
                    "uniform1f" => (gl.glUniform1f)(it(&a, 0), fl(&a, 1)),
                    "uniform2f" => (gl.glUniform2f)(it(&a, 0), fl(&a, 1), fl(&a, 2)),
                    "uniform3f" => (gl.glUniform3f)(it(&a, 0), fl(&a, 1), fl(&a, 2), fl(&a, 3)),
                    "uniform4f" => (gl.glUniform4f)(it(&a, 0), fl(&a, 1), fl(&a, 2), fl(&a, 3), fl(&a, 4)),
                    "uniform1i" => (gl.glUniform1i)(it(&a, 0), it(&a, 1)),
                    "uniform2i" => (gl.glUniform2i)(it(&a, 0), it(&a, 1), it(&a, 2)),
                    "uniform3i" => (gl.glUniform3i)(it(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3)),
                    "uniform4i" => (gl.glUniform4i)(it(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3), it(&a, 4)),
                    "isVertexArray" => return vec![(gl.glIsVertexArray)(u(&a, 0)) as f64],
                    "vertexAttribIPointer" => if g.pointable(gl, u(&a, 4)) { (gl.glVertexAttribIPointer)(u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3), u(&a, 4) as usize as *const c_void) },
                    "renderbufferStorageMultisample" => { (gl.glRenderbufferStorageMultisample)(u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3), it(&a, 4)); if u(&a, 0) == 0x8D41 { blank_renderbuffer(g, b) } }
                    "blitFramebuffer" => {
                        let blit = |mask: u32| (gl.glBlitFramebuffer)(it(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3), it(&a, 4), it(&a, 5), it(&a, 6), it(&a, 7), mask, u(&a, 9));
                        // The colours of the canvas are there without its samples, depth and stencil only with them.
                        let mask = u(&a, 8);
                        if mask & GL_COLOR_BUFFER_BIT != 0 { g.read(gl, || blit(mask & !(GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT))) }
                        if mask & GL_COLOR_BUFFER_BIT == 0 || mask & (GL_DEPTH_BUFFER_BIT | GL_STENCIL_BUFFER_BIT) != 0 { blit(mask & !GL_COLOR_BUFFER_BIT) }
                    }
                    "copyTexSubImage3D" => g.copy(b, (it(&a, 5), it(&a, 6), it(&a, 7), it(&a, 8)), false, |(dx, dy), (x, y, w, h)| (gl.glCopyTexSubImage3D)(u(&a, 0), it(&a, 1), it(&a, 2).saturating_add(dx), it(&a, 3).saturating_add(dy), it(&a, 4), x, y, w, h)),
                    "texStorage2D" => tex_storage(gl, u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3), it(&a, 4), None),
                    "texStorage3D" => tex_storage(gl, u(&a, 0), it(&a, 1), u(&a, 2), it(&a, 3), it(&a, 4), Some(it(&a, 5))),
                    "framebufferTextureLayer" => {
                        g.layered.borrow_mut().insert(u(&a, 2));
                        g.on_surface(gl, u(&a, 0), || (gl.glFramebufferTextureLayer)(u(&a, 0), u(&a, 1), u(&a, 2), it(&a, 3), it(&a, 4)))
                    }
                    "bindBufferBase" => (gl.glBindBufferBase)(u(&a, 0), u(&a, 1), u(&a, 2)),
                    "bindBufferRange" => (gl.glBindBufferRange)(u(&a, 0), u(&a, 1), u(&a, 2), it(&a, 3) as isize, it(&a, 4) as isize),
                    "drawRangeElements" => if g.drawable(gl, true) { (gl.glDrawRangeElements)(u(&a, 0), u(&a, 1), u(&a, 2), it(&a, 3), u(&a, 4), it(&a, 5).max(0) as usize as *const c_void) } else { return vec![1282.] },
                    "readBuffer" => match u(&a, 0) {
                        0x0405 if g.on_canvas(gl, 0x8CA8) => (gl.glReadBuffer)(0x8CE0),
                        0 => (gl.glReadBuffer)(0),
                        from => g.on_surface(gl, 0x8CA8, || (gl.glReadBuffer)(from)),
                    },
                    "uniform1ui" => (gl.glUniform1ui)(it(&a, 0), u(&a, 1)),
                    "uniform2ui" => (gl.glUniform2ui)(it(&a, 0), u(&a, 1), u(&a, 2)),
                    "uniform3ui" => (gl.glUniform3ui)(it(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3)),
                    "uniform4ui" => (gl.glUniform4ui)(it(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3), u(&a, 4)),
                    "clearBufferfv" => { let v = [fl(&a, 2), fl(&a, 3), fl(&a, 4), fl(&a, 5)]; (gl.glClearBufferfv)(u(&a, 0), it(&a, 1), v.as_ptr()) }
                    "clearBufferiv" => { let v = [it(&a, 2), it(&a, 3), it(&a, 4), it(&a, 5)]; (gl.glClearBufferiv)(u(&a, 0), it(&a, 1), v.as_ptr()) }
                    "clearBufferuiv" => { let v = [u(&a, 2), u(&a, 3), u(&a, 4), u(&a, 5)]; (gl.glClearBufferuiv)(u(&a, 0), it(&a, 1), v.as_ptr()) }
                    "clearBufferfi" => (gl.glClearBufferfi)(u(&a, 0), it(&a, 1), fl(&a, 2), it(&a, 3)),
                    "deleteSampler" => (gl.glDeleteSamplers)(1, &u(&a, 0)),
                    "bindSampler" => (gl.glBindSampler)(u(&a, 0), u(&a, 1)),
                    "samplerParameteri" => (gl.glSamplerParameteri)(u(&a, 0), u(&a, 1), it(&a, 2)),
                    "samplerParameterf" => (gl.glSamplerParameterf)(u(&a, 0), u(&a, 1), fl(&a, 2)),
                    "getSamplerParameter" => { let mut v = [0f32; 4]; (gl.glGetSamplerParameterfv)(u(&a, 0), u(&a, 1), v.as_mut_ptr()); return vec![v[0] as f64]; }
                    "deleteQuery" => (gl.glDeleteQueries)(1, &u(&a, 0)),
                    "beginQuery" => (gl.glBeginQuery)(u(&a, 0), u(&a, 1)),
                    "endQuery" => (gl.glEndQuery)(u(&a, 0)),
                    "getQueryParameter" => { let mut v = 0u32; (gl.glGetQueryObjectuiv)(u(&a, 0), u(&a, 1), &mut v); return vec![v as f64]; }
                    "deleteTransformFeedback" => (gl.glDeleteTransformFeedbacks)(1, &u(&a, 0)),
                    "bindTransformFeedback" => (gl.glBindTransformFeedback)(0x8E22, u(&a, 0)),
                    "beginTransformFeedback" => (gl.glBeginTransformFeedback)(u(&a, 0)),
                    "endTransformFeedback" => (gl.glEndTransformFeedback)(),
                    "pauseTransformFeedback" => (gl.glPauseTransformFeedback)(),
                    "resumeTransformFeedback" => (gl.glResumeTransformFeedback)(),
                    "uniformBlockBinding" => (gl.glUniformBlockBinding)(u(&a, 0), u(&a, 1), u(&a, 2)),
                    "getActiveUniformBlockParameter" => {
                        let (what, mut n) = (u(&a, 2), 1i32);
                        // That many answers come for the numbers of its parts.
                        if what == 0x8A43 { n = 0; (gl.glGetActiveUniformBlockiv)(u(&a, 0), u(&a, 1), 0x8A42, &mut n); }
                        let mut v = vec![0i32; n.clamp(0, 1 << 16) as usize + 1];
                        (gl.glGetActiveUniformBlockiv)(u(&a, 0), u(&a, 1), what, v.as_mut_ptr());
                        v.pop();
                        return v.into_iter().map(f64::from).collect();
                    }
                    "getActiveUniforms" => {
                        let l: Vec<u32> = (2..a.len()).map(|i| u(&a, i)).collect();
                        let mut v = vec![0i32; l.len()];
                        (gl.glGetActiveUniformsiv)(u(&a, 0), l.len() as i32, l.as_ptr(), u(&a, 1), v.as_mut_ptr());
                        return v.into_iter().map(f64::from).collect();
                    }
                    "copyBufferSubData" => (gl.glCopyBufferSubData)(u(&a, 0), u(&a, 1), n(&a, 2) as isize, n(&a, 3) as isize, n(&a, 4) as isize),
                    "invalidateFramebuffer" => { let l: Vec<u32> = (1..a.len()).map(|i| u(&a, i)).collect(); g.on_surface(gl, u(&a, 0), || (gl.glInvalidateFramebuffer)(u(&a, 0), l.len() as i32, l.as_ptr())) }
                    "invalidateSubFramebuffer" => { let l: Vec<u32> = (5..a.len()).map(|i| u(&a, i)).collect(); g.on_surface(gl, u(&a, 0), || (gl.glInvalidateSubFramebuffer)(u(&a, 0), l.len() as i32, l.as_ptr(), it(&a, 1), it(&a, 2), it(&a, 3), it(&a, 4))) }
                    "vertexAttribI4i" => (gl.glVertexAttribI4i)(u(&a, 0), it(&a, 1), it(&a, 2), it(&a, 3), it(&a, 4)),
                    "vertexAttribI4ui" => (gl.glVertexAttribI4ui)(u(&a, 0), u(&a, 1), u(&a, 2), u(&a, 3), u(&a, 4)),
                    "getInternalformatSamples" => {
                        let mut n = 0i32;
                        (gl.glGetInternalformativ)(u(&a, 0), u(&a, 1), 0x9380, 1, &mut n);
                        let mut v = vec![0i32; n.clamp(0, 64) as usize];
                        if !v.is_empty() { (gl.glGetInternalformativ)(u(&a, 0), u(&a, 1), 0x80A9, v.len() as i32, v.as_mut_ptr()); }
                        return v.into_iter().map(f64::from).collect();
                    }
                    "isEnabled" => return vec![(gl.glIsEnabled)(u(&a, 0)) as f64],
                    "checkFramebufferStatus" => return vec![(gl.glCheckFramebufferStatus)(u(&a, 0)) as f64],
                    "getBufferParameter" => { let mut v = 0i32; (gl.glGetBufferParameteriv)(u(&a, 0), u(&a, 1), &mut v); return vec![v as f64]; }
                    "getRenderbufferParameter" => { let mut v = 0i32; (gl.glGetRenderbufferParameteriv)(u(&a, 0), u(&a, 1), &mut v); return vec![v as f64]; }
                    "getFramebufferAttachmentParameter" => { let mut v = 0i32; g.on_surface(gl, u(&a, 0), || (gl.glGetFramebufferAttachmentParameteriv)(u(&a, 0), u(&a, 1), u(&a, 2), &mut v)); return vec![v as f64]; }
                    // Only what WebGL has, which is one number each: filters, wrapping, levels, comparing, anisotropy and
                    // whether the storage is fixed. The colour of a border would be four, and there is room for that too.
                    "getTexParameter" => {
                        if u(&a, 1) == 0x84FE {
                            let mut v = [0f32; 4];
                            (gl.glGetTexParameterfv)(u(&a, 0), 0x84FE, v.as_mut_ptr());
                            return vec![v[0] as f64];
                        }
                        let mut v = [0i32; 4];
                        if matches!(u(&a, 1), 0x2800..=0x2803 | 0x8072 | 0x813A..=0x813D | 0x82DF | 0x84FE | 0x884C | 0x884D | 0x912F) { (gl.glGetTexParameteriv)(u(&a, 0), u(&a, 1), v.as_mut_ptr()); }
                        return vec![v[0] as f64];
                    }
                    "getShaderParameter" => { let mut v = 0i32; (gl.glGetShaderiv)(u(&a, 0), u(&a, 1), &mut v); return vec![v as f64]; }
                    // Room for three: newer drivers answer with that many for the size of a work group.
                    "getProgramParameter" => { let mut v = [0i32; 4]; (gl.glGetProgramiv)(u(&a, 0), u(&a, 1), v.as_mut_ptr()); return vec![v[0] as f64]; }
                    "getVertexAttrib" => {
                        if u(&a, 1) == 0x8626 {
                            let mut v = [0f32; 4];
                            (gl.glGetVertexAttribfv)(u(&a, 0), u(&a, 1), v.as_mut_ptr());
                            return v.iter().map(|&x| x as f64).collect();
                        }
                        let mut v = 0i32;
                        (gl.glGetVertexAttribiv)(u(&a, 0), u(&a, 1), &mut v);
                        return vec![v as f64];
                    }
                    "getVertexAttribOffset" => {
                        let mut p = null_mut();
                        (gl.glGetVertexAttribPointerv)(u(&a, 0), u(&a, 1), &mut p);
                        return vec![p as usize as f64];
                    }
                    _ => {}
                }
            }
            Vec::new()
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_as_numbers_of_textures() {
        // Two by two: red that one half sees through, green; blue, white.
        let px = [255, 0, 0, 128, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        let go = |part: [i64; 4], format, kind, flip, premul| super::texels(&px, [2, 2, part[0], part[1], part[2], part[3], format, kind, flip, premul]);
        assert_eq!(go([0, 0, 2, 2], 0x1908, 0x1401, 0, 0).unwrap(), px);
        assert_eq!(go([0, 0, 1, 1], 0x1908, 0x1401, 0, 1).unwrap(), [128, 0, 0, 128]);
        assert_eq!(go([0, 0, 2, 1], 0x1907, 0x1401, 1, 0).unwrap(), [0, 0, 255, 255, 255, 255]);
        assert_eq!(go([1, 1, 1, 1], 0x1908, 0x140b, 0, 0).unwrap(), [0x3c00u16.to_ne_bytes(); 4].concat());
        assert_eq!(go([1, 0, 1, 1], 0x1907, 0x8363, 0, 0).unwrap(), 0x07e0u16.to_ne_bytes());
        assert_eq!(go([1, 1, 1, 1], 0x1907, 0x8c3b, 0, 0).unwrap(), (0x3c0 | 0x3c0 << 11 | 0x1e0u32 << 22).to_ne_bytes());
        assert_eq!(go([1, 1, 1, 1], 0x1907, 0x8c3e, 0, 0).unwrap(), (256 | 256 << 9 | 256 << 18 | 16u32 << 27).to_ne_bytes());
        // More than there is, and what is no picture.
        assert!(go([1, 0, 2, 1], 0x1908, 0x1401, 0, 0).is_none());
        assert!(go([-1, 0, 1, 1], 0x1908, 0x1401, 0, 0).is_none());
        assert!(super::texels(&px[..8], [2, 2, 0, 0, 2, 2, 0x1908, 0x1401, 0, 0]).is_none());
        assert_eq!(super::small_float(1. / 255., 10), 0x1c04);
    }
    #[test]
    fn argb_pack_flips_and_premultiplies() {
        // Bottom row (GL y=0) is red, top row (GL y=1) is blue.
        let rgba = [255, 0, 0, 255, 0, 0, 255, 255]; // GL row 0 red, GL row 1 blue
        let px = pack_argb(&rgba, 1, 2, true, false);
        assert_eq!(px, vec![0xff00_00ff, 0xffff_0000]);
        let half = pack_argb(&[200, 100, 50, 128], 1, 1, true, false);
        assert_eq!(half[0] >> 24, 128);
        let opaque = pack_argb(&[1, 2, 3, 0], 1, 1, false, false);
        assert_eq!(opaque[0] >> 24, 255);
    }

    #[test]
    fn cube_texparam_native() {
        let Some(g) = create_native(0, 16, 16, &[1., 1., 1., 0.], true) else { return };
        let b = backend().unwrap();
        assert!(g.make_current(b));
        unsafe {
            let gl = &b.gl;
            let mut ts = [0u32; 2];
            (gl.glGenTextures)(2, ts.as_mut_ptr());
            (gl.glBindTexture)(0x0DE1, ts[0]);
            let raw = [0u8; 4];
            (gl.glTexImage2D)(0x0DE1, 0, 0x1908, 1, 1, 0, 0x1908, 0x1401, raw.as_ptr() as *const c_void);
            assert_eq!((gl.glGetError)(), 0, "2d texImage");
            (gl.glBindTexture)(0x8513, ts[1]);
            (gl.glTexParameteri)(0x8513, 0x2801, 0x2600);
            assert_eq!((gl.glGetError)(), 0, "cube texParameteri");
        }
    }

    #[test]
    fn headless_triangle_draw() {
        let Some(g) = create_native(0, 32, 32, &[1., 1., 1., 0.], true) else { return };
        let b = backend().unwrap();
        assert!(g.make_current(b));
        unsafe {
            let gl = &b.gl;
            let src = |t: u32, s: &str| {
                let sh = (gl.glCreateShader)(t);
                let cs = CString::new(s).unwrap();
                let ptrs = [cs.as_ptr()];
                (gl.glShaderSource)(sh, 1, ptrs.as_ptr(), null());
                (gl.glCompileShader)(sh);
                let mut ok = 0; (gl.glGetShaderiv)(sh, 0x8B81, &mut ok);
                assert_eq!(ok, 1);
                sh
            };
            let vs = src(0x8B31, "attribute vec2 p; void main(){ gl_Position=vec4(p,0.,1.); }");
            let fs = src(0x8B30, "precision mediump float; void main(){ gl_FragColor=vec4(0.,1.,0.,1.); }");
            let pr = (gl.glCreateProgram)();
            (gl.glAttachShader)(pr, vs); (gl.glAttachShader)(pr, fs); (gl.glLinkProgram)(pr);
            (gl.glUseProgram)(pr);
            let verts: Vec<u8> = [-1f32, -1., 3., -1., -1., 3.].iter().flat_map(|f| f.to_ne_bytes()).collect();
            let mut vb = 0u32; (gl.glGenBuffers)(1, &mut vb); (gl.glBindBuffer)(0x8892, vb);
            (gl.glBufferData)(0x8892, verts.len() as isize, verts.as_ptr() as *const c_void, 0x88E4);
            (gl.glEnableVertexAttribArray)(0);
            (gl.glVertexAttribPointer)(0, 2, 0x1406, 0, 0, null());
            (gl.glViewport)(0, 0, 32, 32);
            (gl.glClearColor)(0., 0., 0., 1.); (gl.glClear)(GL_COLOR_BUFFER_BIT);
            (gl.glDrawArrays)(0x0004, 0, 3);
            let mut px = [0u8; 4];
            (gl.glReadPixels)(16, 16, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, px.as_mut_ptr() as *mut c_void);
            assert_eq!(px, [0, 255, 0, 255], "{px:?}");
        }
    }

    /// Several tabs begin with it at the same moment, draw, and go away.
    #[test]
    fn many_at_once() {
        // Nor where the driver has no contexts that keep within their buffers: then there is no WebGL.
        if backend().is_none() || create_native(0, 8, 8, &[1., 1., 0., 0.], true).is_none() {
            return;
        }
        let l: Vec<_> = (0..6u8).map(|i| std::thread::spawn(move || {
            let b = backend().unwrap();
            for n in 0..12u8 {
                let g = create_native(0, 20 + i as i32, 20, &[1., 1., 1., 0.], true).expect("a context");
                let other = create_native(0, 8, 8, &[1., 1., 0., 0.], true).expect("another");
                assert!(other.make_current(b) && g.make_current(b));
                let mut px = [0u8; 4];
                unsafe {
                    (b.gl.glClearColor)(i as f32 / 255., n as f32 / 255., 1., 1.);
                    (b.gl.glClear)(GL_COLOR_BUFFER_BIT);
                    (b.gl.glReadPixels)(19, 19, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, px.as_mut_ptr() as *mut c_void);
                }
                assert_eq!(px, [i, n, 255, 255]);
            }
        })).collect();
        l.into_iter().for_each(|t| t.join().unwrap());
    }

    #[test]
    fn headless_gl_clear_and_read() {
        let Some(g) = create_native(0, 16, 16, &[1., 1., 1., 0.], true) else { return };
        let b = backend().unwrap();
        assert!(g.make_current(b));
        unsafe {
            (b.gl.glClearColor)(0.25, 0.5, 0.75, 1.0);
            (b.gl.glClear)(GL_COLOR_BUFFER_BIT);
            let mut px = [0u8; 4];
            (b.gl.glReadPixels)(0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, px.as_mut_ptr() as *mut c_void);
            assert!((px[0] as i32 - 64).abs() <= 1 && (px[1] as i32 - 128).abs() <= 1 && (px[2] as i32 - 191).abs() <= 1 && px[3] == 255, "{px:?}");
            let mut depth = 0i32;
            (b.gl.glGetIntegerv)(0x0D56, &mut depth);
            assert!(depth >= 16, "default framebuffer has depth bits: {depth}");
        }
    }
}
